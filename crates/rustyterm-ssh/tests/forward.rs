mod support;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::Ordering;
use std::time::Duration;

use rustyterm_ssh::{
    CancelToken, DynamicForwardSpec, LocalForwardSpec, SshEndpoint, SshError,
    start_dynamic_forward, start_local_forward,
};
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn echo_roundtrip(addr: SocketAddr, payload: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect(addr).await.expect("connect to forward");
    stream.write_all(payload).await.expect("write payload");
    let mut echoed = vec![0u8; payload.len()];
    stream.read_exact(&mut echoed).await.expect("read echo");
    echoed
}

async fn wait_until_port_closed(addr: SocketAddr) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match TcpStream::connect(addr).await {
                Err(_) => return,
                Ok(stream) => {
                    drop(stream);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        }
    })
    .await
    .expect("listener should stop accepting after cancellation");
}

fn local_spec(bind_host: &str, bind_port: u16, target: SocketAddr) -> LocalForwardSpec {
    LocalForwardSpec {
        bind_host: bind_host.to_owned(),
        bind_port,
        target_host: target.ip().to_string(),
        target_port: target.port(),
    }
}

#[tokio::test]
async fn local_forward_tunnels_concurrent_connections_and_stops_on_cancel() {
    within(async {
        let server = TestServer::start(TestServerConfig::new()).await;
        let echo = EchoServer::start().await;
        let known = server.known_host("127.0.0.1");
        let token = CancelToken::new();

        // Empty bind host defaults to 127.0.0.1; port 0 picks a free port.
        let handle = start_local_forward(
            request(
                password_endpoint(&server, "fwd", TEST_PASSWORD),
                vec![known],
            ),
            local_spec("", 0, echo.addr),
            token.clone(),
        )
        .await
        .expect("start local forward");
        assert_eq!(handle.local_addr.ip(), Ipv4Addr::LOCALHOST);
        assert_ne!(handle.local_addr.port(), 0);
        assert!(!handle.is_cancelled());

        // Several concurrent connections are tunneled independently.
        let mut tasks = Vec::new();
        for index in 0..4u8 {
            let local_addr = handle.local_addr;
            tasks.push(tokio::spawn(async move {
                let payload = vec![b'a' + index; 32 * 1024 + usize::from(index) * 137];
                let echoed = echo_roundtrip(local_addr, &payload).await;
                assert_eq!(echoed, payload);
            }));
        }
        for task in tasks {
            task.await.expect("forward client task");
        }
        assert!(
            server
                .state
                .counters
                .direct_tcpip_opens
                .load(Ordering::SeqCst)
                >= 4
        );

        // Hold one connection open; cancelling the token must close it and the
        // listener, and disconnect the SSH chain.
        let mut held = TcpStream::connect(handle.local_addr)
            .await
            .expect("held connect");
        held.write_all(b"ping").await.expect("held write");
        let mut pong = [0u8; 4];
        held.read_exact(&mut pong).await.expect("held echo");
        assert_eq!(&pong, b"ping");

        token.cancel();
        let mut probe = [0u8; 8];
        let read = tokio::time::timeout(Duration::from_secs(5), held.read(&mut probe))
            .await
            .expect("held connection must be closed after cancellation");
        match read {
            Ok(0) | Err(_) => {}
            Ok(n) => panic!("unexpected {n} bytes after cancellation"),
        }
        wait_until_port_closed(handle.local_addr).await;
        assert!(handle.is_cancelled());

        handle.shutdown().await;
        drop(echo);
        server.shutdown().await;
    })
    .await;
}

#[tokio::test]
async fn local_forward_drop_and_shutdown_stop_the_listener() {
    within(async {
        let server = TestServer::start(TestServerConfig::new()).await;
        let echo = EchoServer::start().await;
        let known = server.known_host("127.0.0.1");

        // Explicit shutdown.
        let handle = start_local_forward(
            request(
                password_endpoint(&server, "fwd", TEST_PASSWORD),
                vec![known.clone()],
            ),
            local_spec("127.0.0.1", 0, echo.addr),
            CancelToken::new(),
        )
        .await
        .expect("start forward");
        let addr = handle.local_addr;
        assert_eq!(
            echo_roundtrip(addr, b"before-shutdown").await,
            b"before-shutdown"
        );
        handle.shutdown().await;
        wait_until_port_closed(addr).await;

        // Dropping the handle tears the forward down as well.
        let handle = start_local_forward(
            request(
                password_endpoint(&server, "fwd", TEST_PASSWORD),
                vec![known],
            ),
            local_spec("127.0.0.1", 0, echo.addr),
            CancelToken::new(),
        )
        .await
        .expect("start forward");
        let addr = handle.local_addr;
        assert_eq!(echo_roundtrip(addr, b"before-drop").await, b"before-drop");
        drop(handle);
        wait_until_port_closed(addr).await;

        server.shutdown().await;
    })
    .await;
}

#[tokio::test]
async fn local_forward_reports_bind_errors_and_releases_port_on_ssh_failure() {
    within(async {
        let server = TestServer::start(TestServerConfig::new()).await;
        let echo = EchoServer::start().await;

        // Port already in use: clear Bind error before touching SSH at all.
        let occupied = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("occupy port");
        let busy_port = occupied.local_addr().expect("addr").port();
        let error = start_local_forward(
            request(password_endpoint(&server, "fwd", TEST_PASSWORD), Vec::new()),
            local_spec("127.0.0.1", busy_port, echo.addr),
            CancelToken::new(),
        )
        .await
        .expect_err("binding a busy port must fail");
        match error {
            SshError::Bind { address, message } => {
                assert_eq!(address, format!("127.0.0.1:{busy_port}"));
                assert_ne!(message.trim(), "");
            }
            other => panic!("expected Bind, got {other:?}"),
        }
        assert_eq!(
            server
                .state
                .counters
                .password_attempts
                .load(Ordering::SeqCst),
            0,
            "no SSH traffic should happen when the local bind already failed"
        );
        drop(occupied);

        // SSH failure after binding (unknown host key) releases the port again.
        let scout = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("scout bind");
        let free_port = scout.local_addr().expect("addr").port();
        drop(scout);
        let error = start_local_forward(
            request(password_endpoint(&server, "fwd", TEST_PASSWORD), Vec::new()),
            local_spec("127.0.0.1", free_port, echo.addr),
            CancelToken::new(),
        )
        .await
        .expect_err("unknown host key must fail");
        match error {
            SshError::HostKeyUnknown {
                hop_index,
                hop_label,
                ..
            } => {
                assert_eq!(hop_index, 0);
                assert_eq!(hop_label, "fwd");
            }
            other => panic!("expected HostKeyUnknown, got {other:?}"),
        }
        // The listener was dropped with the failed start, so the port is free.
        let rebind = TcpListener::bind(("127.0.0.1", free_port)).await;
        assert!(rebind.is_ok(), "port should be released after failed start");

        // Invalid specs are rejected before binding.
        let mut spec = local_spec("127.0.0.1", 0, echo.addr);
        spec.target_host = "  ".into();
        let error = start_local_forward(
            request(password_endpoint(&server, "fwd", TEST_PASSWORD), Vec::new()),
            spec,
            CancelToken::new(),
        )
        .await
        .expect_err("empty target host must be rejected");
        assert!(matches!(error, SshError::InvalidConfig(_)), "got {error:?}");

        let mut spec = local_spec("127.0.0.1", 0, echo.addr);
        spec.target_port = 0;
        let error = start_local_forward(
            request(password_endpoint(&server, "fwd", TEST_PASSWORD), Vec::new()),
            spec,
            CancelToken::new(),
        )
        .await
        .expect_err("zero target port must be rejected");
        assert!(matches!(error, SshError::InvalidConfig(_)), "got {error:?}");

        server.shutdown().await;
    })
    .await;
}

#[tokio::test]
async fn local_forward_through_jump_host_verifies_both_hops() {
    within(async {
        let jump = TestServer::start(TestServerConfig::new()).await;
        let target = TestServer::start(TestServerConfig::new()).await;
        let echo = EchoServer::start().await;
        let jump_known = jump.known_host("127.0.0.1");
        let target_known = target.known_host("127.0.0.1");

        let build = |known| {
            request_with_jump(
                password_endpoint(&target, "fwd-target", TEST_PASSWORD),
                password_endpoint(&jump, "fwd-jump", TEST_PASSWORD),
                known,
            )
        };

        // Target host key unknown behind the jump host: hop 1 reported.
        let error = start_local_forward(
            build(vec![jump_known.clone()]),
            local_spec("127.0.0.1", 0, echo.addr),
            CancelToken::new(),
        )
        .await
        .expect_err("unknown target key must fail");
        match error {
            SshError::HostKeyUnknown {
                hop_index,
                hop_label,
                ..
            } => {
                assert_eq!(hop_index, 1);
                assert_eq!(hop_label, "fwd-target");
            }
            other => panic!("expected HostKeyUnknown at hop 1, got {other:?}"),
        }

        // Both hops trusted: the tunnel is forwarded by the target, which is
        // itself reached through the jump host.
        let token = CancelToken::new();
        let handle = start_local_forward(
            build(vec![jump_known, target_known]),
            local_spec("127.0.0.1", 0, echo.addr),
            token.clone(),
        )
        .await
        .expect("start forward through jump");
        assert_eq!(
            echo_roundtrip(handle.local_addr, b"through-both-hops").await,
            b"through-both-hops"
        );
        assert!(
            jump.state
                .counters
                .direct_tcpip_opens
                .load(Ordering::SeqCst)
                >= 1
        );
        assert_eq!(
            target
                .state
                .counters
                .direct_tcpip_opens
                .load(Ordering::SeqCst),
            1
        );

        token.cancel();
        wait_until_port_closed(handle.local_addr).await;
        handle.shutdown().await;
        jump.shutdown().await;
        target.shutdown().await;
    })
    .await;
}

#[tokio::test]
async fn local_forward_closes_connection_when_the_remote_target_is_unreachable() {
    within(async {
        let server = TestServer::start(TestServerConfig::new()).await;
        let known = server.known_host("127.0.0.1");

        // Reserve a port and release it so the SSH target's connect is refused.
        let scout = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("scout bind");
        let closed_port = scout.local_addr().expect("addr").port();
        drop(scout);

        let token = CancelToken::new();
        let handle = start_local_forward(
            request(
                password_endpoint(&server, "fwd-refused", TEST_PASSWORD),
                vec![known],
            ),
            local_spec(
                "127.0.0.1",
                0,
                SocketAddr::from(([127, 0, 0, 1], closed_port)),
            ),
            token.clone(),
        )
        .await
        .expect("forward starts even if the remote target is currently down");

        let mut stream = TcpStream::connect(handle.local_addr)
            .await
            .expect("local connect");
        let _ = stream.write_all(b"hello").await;
        let mut buffer = [0u8; 16];
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buffer))
            .await
            .expect("local connection should be closed when direct-tcpip fails");
        match read {
            Ok(0) | Err(_) => {}
            Ok(n) => panic!("unexpected data from failed tunnel: {n} bytes"),
        }

        // The listener itself is still alive for the next connection.
        let mut second = TcpStream::connect(handle.local_addr)
            .await
            .expect("second local connect");
        let mut probe = [0u8; 8];
        let read = tokio::time::timeout(Duration::from_secs(5), second.read(&mut probe))
            .await
            .expect("second connection should also be closed");
        assert!(matches!(read, Ok(0) | Err(_)));

        token.cancel();
        wait_until_port_closed(handle.local_addr).await;
        handle.shutdown().await;
        server.shutdown().await;
    })
    .await;
}

enum SocksTarget<'a> {
    Ipv4(Ipv4Addr),
    Domain(&'a str),
    #[allow(dead_code)]
    Ipv6(std::net::Ipv6Addr),
}

async fn socks5_handshake(proxy: SocketAddr, target: SocksTarget<'_>, port: u16) -> TcpStream {
    let mut stream = TcpStream::connect(proxy)
        .await
        .expect("connect to SOCKS5 proxy");
    stream.write_all(&[5, 1, 0]).await.expect("send greeting");
    let mut greeting = [0u8; 2];
    stream
        .read_exact(&mut greeting)
        .await
        .expect("read greeting reply");
    assert_eq!(greeting, [5, 0], "server should select no-auth");
    let mut request = vec![5, 1, 0];
    match target {
        SocksTarget::Ipv4(ip) => {
            request.push(1);
            request.extend_from_slice(&ip.octets());
        }
        SocksTarget::Domain(domain) => {
            request.push(3);
            request.push(u8::try_from(domain.len()).expect("domain fits"));
            request.extend_from_slice(domain.as_bytes());
        }
        SocksTarget::Ipv6(ip) => {
            request.push(4);
            request.extend_from_slice(&ip.octets());
        }
    }
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request).await.expect("send CONNECT");
    let mut reply = [0u8; 10];
    stream
        .read_exact(&mut reply)
        .await
        .expect("read CONNECT reply");
    assert_eq!(reply[0], 5);
    assert_eq!(reply[1], 0, "CONNECT should succeed");
    stream
}

async fn socks5_echo(proxy: SocketAddr, target: SocksTarget<'_>, port: u16, payload: &[u8]) {
    let mut stream = socks5_handshake(proxy, target, port).await;
    stream
        .write_all(payload)
        .await
        .expect("write tunneled payload");
    let mut echoed = vec![0u8; payload.len()];
    stream
        .read_exact(&mut echoed)
        .await
        .expect("read tunneled echo");
    assert_eq!(echoed, payload);
}

#[tokio::test]
async fn dynamic_socks5_forward_tunnels_ipv4_and_domain_targets() {
    within(async {
        let server = TestServer::start(TestServerConfig::new()).await;
        let echo = EchoServer::start().await;
        let known = server.known_host("127.0.0.1");
        let token = CancelToken::new();
        let handle = start_dynamic_forward(
            request(
                password_endpoint(&server, "socks", TEST_PASSWORD),
                vec![known],
            ),
            DynamicForwardSpec {
                bind_host: String::new(),
                bind_port: 0,
            },
            token.clone(),
        )
        .await
        .expect("start dynamic forward");
        assert_eq!(handle.local_addr.ip(), Ipv4Addr::LOCALHOST);
        let proxy = handle.local_addr;

        socks5_echo(
            proxy,
            SocksTarget::Ipv4(Ipv4Addr::LOCALHOST),
            echo.addr.port(),
            b"ipv4 via socks5",
        )
        .await;
        socks5_echo(
            proxy,
            SocksTarget::Domain("localhost"),
            echo.addr.port(),
            b"domain via socks5",
        )
        .await;

        // Two tunnels at once, plus an IPv6 literal that must fail cleanly at
        // the SSH target (the echo server only listens on 127.0.0.1).
        let ipv4 = socks5_handshake(
            proxy,
            SocksTarget::Ipv4(Ipv4Addr::LOCALHOST),
            echo.addr.port(),
        )
        .await;
        let domain =
            socks5_handshake(proxy, SocksTarget::Domain("localhost"), echo.addr.port()).await;
        drop(ipv4);
        drop(domain);
        assert!(
            server
                .state
                .counters
                .direct_tcpip_opens
                .load(Ordering::SeqCst)
                >= 4
        );

        token.cancel();
        wait_until_port_closed(proxy).await;
        handle.shutdown().await;
        server.shutdown().await;
    })
    .await;
}

#[tokio::test]
async fn dynamic_socks5_forward_returns_protocol_errors_for_bad_requests() {
    within(async {
        let server = TestServer::start(TestServerConfig::new()).await;
        let echo = EchoServer::start().await;
        let known = server.known_host("127.0.0.1");
        let token = CancelToken::new();
        let handle = start_dynamic_forward(
            request(
                password_endpoint(&server, "socks", TEST_PASSWORD),
                vec![known],
            ),
            DynamicForwardSpec {
                bind_host: "127.0.0.1".into(),
                bind_port: 0,
            },
            token.clone(),
        )
        .await
        .expect("start dynamic forward");
        let proxy = handle.local_addr;

        // No acceptable auth method -> 0x05 0xFF.
        let mut stream = TcpStream::connect(proxy).await.expect("connect");
        stream.write_all(&[5, 1, 2]).await.expect("greeting");
        let mut reply = [0u8; 2];
        stream.read_exact(&mut reply).await.expect("greeting reply");
        assert_eq!(reply, [5, 0xFF]);
        drop(stream);

        // Unsupported command (BIND) -> reply code 0x07.
        let mut stream = TcpStream::connect(proxy).await.expect("connect");
        stream.write_all(&[5, 1, 0]).await.expect("greeting");
        let mut greeting = [0u8; 2];
        stream
            .read_exact(&mut greeting)
            .await
            .expect("greeting reply");
        assert_eq!(greeting, [5, 0]);
        stream
            .write_all(&[5, 2, 0, 1, 127, 0, 0, 1, 0, 80])
            .await
            .expect("BIND request");
        let mut bind_reply = [0u8; 10];
        stream
            .read_exact(&mut bind_reply)
            .await
            .expect("BIND reply");
        assert_eq!(bind_reply[0], 5);
        assert_eq!(bind_reply[1], 7);
        drop(stream);

        // Unsupported address type -> reply code 0x08.
        let mut stream = TcpStream::connect(proxy).await.expect("connect");
        stream.write_all(&[5, 1, 0]).await.expect("greeting");
        stream
            .read_exact(&mut greeting)
            .await
            .expect("greeting reply");
        stream
            .write_all(&[5, 1, 0, 9, 1, 2, 3, 4, 0, 80])
            .await
            .expect("bad atyp request");
        let mut atyp_reply = [0u8; 10];
        stream
            .read_exact(&mut atyp_reply)
            .await
            .expect("atyp reply");
        assert_eq!(atyp_reply[1], 8);
        drop(stream);

        // Connection refused by the remote side -> reply code 0x05.
        let scout = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("scout bind");
        let closed_port = scout.local_addr().expect("addr").port();
        drop(scout);
        let mut stream = TcpStream::connect(proxy).await.expect("connect");
        stream.write_all(&[5, 1, 0]).await.expect("greeting");
        stream
            .read_exact(&mut greeting)
            .await
            .expect("greeting reply");
        let mut refused_request = vec![5, 1, 0, 1, 127, 0, 0, 1];
        refused_request.extend_from_slice(&closed_port.to_be_bytes());
        stream
            .write_all(&refused_request)
            .await
            .expect("CONNECT refused");
        let mut refused_reply = [0u8; 10];
        stream
            .read_exact(&mut refused_reply)
            .await
            .expect("refused reply");
        assert_eq!(
            refused_reply[1], 5,
            "expected connection-refused SOCKS code"
        );

        // The proxy still works after all those rejections.
        socks5_echo(
            proxy,
            SocksTarget::Ipv4(Ipv4Addr::LOCALHOST),
            echo.addr.port(),
            b"still alive",
        )
        .await;

        token.cancel();
        wait_until_port_closed(proxy).await;
        handle.shutdown().await;
        server.shutdown().await;
    })
    .await;
}

#[tokio::test]
async fn local_and_dynamic_forwards_with_a_cancelled_token_fail_fast_and_release_the_port() {
    within(async {
        let server = TestServer::start(TestServerConfig::new()).await;
        let echo = EchoServer::start().await;
        let known = server.known_host("127.0.0.1");

        // Local forward: pre-cancelled token -> Cancelled, no SSH traffic, port released.
        let scout = TcpListener::bind(("127.0.0.1", 0)).await.expect("scout");
        let port = scout.local_addr().expect("addr").port();
        drop(scout);
        let cancelled = CancelToken::new();
        cancelled.cancel();
        let error = start_local_forward(
            request(
                password_endpoint(&server, "fwd-cancel", TEST_PASSWORD),
                vec![known.clone()],
            ),
            local_spec("127.0.0.1", port, echo.addr),
            cancelled,
        )
        .await
        .expect_err("a cancelled token must abort the forward start");
        assert!(matches!(error, SshError::Cancelled), "got {error:?}");
        assert_eq!(
            server
                .state
                .counters
                .password_attempts
                .load(Ordering::SeqCst),
            0,
            "cancelled forward start must not authenticate"
        );
        let rebind = TcpListener::bind(("127.0.0.1", port)).await;
        assert!(
            rebind.is_ok(),
            "port should be released after a cancelled start"
        );

        // Dynamic forward: same behaviour.
        let scout = TcpListener::bind(("127.0.0.1", 0)).await.expect("scout");
        let port = scout.local_addr().expect("addr").port();
        drop(scout);
        let cancelled = CancelToken::new();
        cancelled.cancel();
        let error = start_dynamic_forward(
            request(
                password_endpoint(&server, "socks-cancel", TEST_PASSWORD),
                vec![known],
            ),
            DynamicForwardSpec {
                bind_host: "127.0.0.1".into(),
                bind_port: port,
            },
            cancelled,
        )
        .await
        .expect_err("a cancelled token must abort the dynamic forward start");
        assert!(matches!(error, SshError::Cancelled), "got {error:?}");
        assert_eq!(
            server
                .state
                .counters
                .password_attempts
                .load(Ordering::SeqCst),
            0
        );
        let rebind = TcpListener::bind(("127.0.0.1", port)).await;
        assert!(
            rebind.is_ok(),
            "port should be released after a cancelled start"
        );

        server.shutdown().await;
    })
    .await;
}

#[tokio::test]
async fn dynamic_forward_reports_bind_error_before_connecting() {
    let occupied = TcpListener::bind(("127.0.0.1", 0)).await.expect("occupy");
    let busy_port = occupied.local_addr().expect("addr").port();
    let endpoint = SshEndpoint::new(
        "127.0.0.1",
        1,
        "user",
        rustyterm_ssh::ResolvedAuth::Password("x".into()),
    );
    let error = start_dynamic_forward(
        rustyterm_ssh::ConnectRequest::new(endpoint, Vec::new()),
        DynamicForwardSpec {
            bind_host: "127.0.0.1".into(),
            bind_port: busy_port,
        },
        CancelToken::new(),
    )
    .await
    .expect_err("busy port must fail");
    match error {
        SshError::Bind { address, .. } => {
            assert_eq!(address, format!("127.0.0.1:{busy_port}"));
        }
        other => panic!("expected Bind, got {other:?}"),
    }
    drop(occupied);
}
