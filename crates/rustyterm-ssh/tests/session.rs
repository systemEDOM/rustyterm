mod support;

use std::sync::atomic::Ordering;
use std::time::Duration;

use russh::keys::{Algorithm, EcdsaCurve};
use rustyterm_core::{KnownHost, new_id};
use rustyterm_ssh::{ConnectRequest, ResolvedAuth, SshEndpoint, SshError, SshEvent, connect};
use support::*;
use tokio::sync::mpsc;

fn trusted_from_info(hostname: &str, port: u16, key: &russh::keys::PrivateKey) -> KnownHost {
    known_host_entry(hostname, port, key)
}

#[test]
fn public_types_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<rustyterm_ssh::SshSession>();
    assert_send_sync::<rustyterm_ssh::SshError>();
    assert_send_sync::<rustyterm_ssh::SftpClient>();
    assert_send_sync::<rustyterm_ssh::LocalForwardHandle>();
    assert_send_sync::<rustyterm_ssh::CancelToken>();
    assert_send_sync::<rustyterm_ssh::SshEvent>();
}

#[tokio::test]
async fn unknown_host_key_returns_structured_error_then_connect_succeeds_after_trusting() {
    let server = TestServer::start(TestServerConfig::new()).await;

    let (tx, _rx) = mpsc::channel(64);
    let req = request(
        password_endpoint(&server, "web-1", TEST_PASSWORD),
        Vec::new(),
    );
    let error = within(connect(req, tx))
        .await
        .expect_err("unknown host key must fail");
    let info = match error {
        SshError::HostKeyUnknown {
            hop_index,
            hop_label,
            key,
        } => {
            assert_eq!(hop_index, 0);
            assert_eq!(hop_label, "web-1");
            key
        }
        other => panic!("expected HostKeyUnknown, got {other:?}"),
    };

    let expected = server.host_key_info("127.0.0.1");
    assert_eq!(info, expected);
    assert_eq!(info.hostname, "127.0.0.1");
    assert_eq!(info.port, server.port);
    assert_eq!(info.key_type, "ssh-ed25519");
    assert!(info.fingerprint_sha256.starts_with("SHA256:"));
    assert_eq!(
        info.fingerprint_sha256,
        fingerprint(server.host_key().public_key())
    );
    assert!(info.public_key.starts_with("ssh-ed25519 "));
    // Host-key rejection happens during key exchange: no credentials were sent.
    assert_eq!(
        server
            .state
            .counters
            .password_attempts
            .load(Ordering::SeqCst),
        0
    );
    assert_eq!(
        server
            .state
            .counters
            .successful_auths
            .load(Ordering::SeqCst),
        0
    );

    // Simulate the app persisting the observed key (with sloppy hostname
    // whitespace/case/trailing dot to exercise normalization) and retrying.
    let stored = KnownHost {
        id: new_id(),
        hostname: " 127.0.0.1. ".into(),
        port: info.port,
        key_type: info.key_type.clone(),
        public_key: info.public_key.clone(),
        fingerprint_sha256: info.fingerprint_sha256.clone(),
        added_at: 1,
    };
    let (tx, mut rx) = mpsc::channel(64);
    let req = request(
        password_endpoint(&server, "web-1", TEST_PASSWORD),
        vec![stored],
    );
    let session = within(connect(req, tx))
        .await
        .expect("connect should succeed once the key is trusted");
    wait_for_output(&mut rx, PROMPT).await;
    session.write(b"hi\r").await.expect("write");
    wait_for_output(&mut rx, b"hi\r").await;
    session.close().await.expect("close");
    assert_eq!(
        server
            .state
            .counters
            .successful_auths
            .load(Ordering::SeqCst),
        1
    );

    server.shutdown().await;
}

#[tokio::test]
async fn mismatched_host_key_is_a_hard_error_and_no_auth_is_sent() {
    let server = TestServer::start(TestServerConfig::new()).await;
    let other = generate_ed25519();
    let mut known = server.known_host("127.0.0.1");
    let wrong = host_key_info("127.0.0.1", server.port, &other);
    known.fingerprint_sha256 = wrong.fingerprint_sha256.clone();
    known.public_key = wrong.public_key.clone();

    let (tx, _rx) = mpsc::channel(16);
    let req = request(
        password_endpoint(&server, "web-1", TEST_PASSWORD),
        vec![known],
    );
    let error = within(connect(req, tx))
        .await
        .expect_err("mismatched host key must fail");
    match error {
        SshError::HostKeyMismatch {
            hop_index,
            hop_label,
            key,
            trusted_fingerprint,
        } => {
            assert_eq!(hop_index, 0);
            assert_eq!(hop_label, "web-1");
            assert_eq!(key, server.host_key_info("127.0.0.1"));
            assert_eq!(trusted_fingerprint, wrong.fingerprint_sha256);
        }
        other => panic!("expected HostKeyMismatch, got {other:?}"),
    }
    assert_eq!(
        server
            .state
            .counters
            .password_attempts
            .load(Ordering::SeqCst),
        0
    );
    assert_eq!(
        server
            .state
            .counters
            .successful_auths
            .load(Ordering::SeqCst),
        0
    );
    server.shutdown().await;
}

#[tokio::test]
async fn entry_for_another_key_type_does_not_shadow_the_negotiated_key() {
    // Server holds an ECDSA and an Ed25519 host key; the client prefers
    // Ed25519, so that is the negotiated key checked by `check_server_key`.
    let ecdsa = generate_key(Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP256,
    });
    let ed25519 = generate_ed25519();
    let server = TestServer::start(
        TestServerConfig::new().with_host_keys(vec![ecdsa.clone(), ed25519.clone()]),
    )
    .await;

    // Trusting only the ECDSA key must not make the negotiated Ed25519 key
    // trusted, and must not be reported as a mismatch either.
    let ecdsa_entry = trusted_from_info("127.0.0.1", server.port, &ecdsa);
    assert_eq!(ecdsa_entry.key_type, "ecdsa-sha2-nistp256");
    let (tx, _rx) = mpsc::channel(16);
    let req = request(
        password_endpoint(&server, "multi-key", TEST_PASSWORD),
        vec![ecdsa_entry.clone()],
    );
    let error = within(connect(req, tx))
        .await
        .expect_err("Ed25519 key is unknown even though ECDSA is trusted");
    match error {
        SshError::HostKeyUnknown { hop_index, key, .. } => {
            assert_eq!(hop_index, 0);
            assert_eq!(key.key_type, "ssh-ed25519");
            assert_eq!(key, host_key_info("127.0.0.1", server.port, &ed25519));
        }
        other => panic!("expected HostKeyUnknown, got {other:?}"),
    }
    assert_eq!(
        server
            .state
            .counters
            .password_attempts
            .load(Ordering::SeqCst),
        0
    );

    // Trusting both key types succeeds.
    let ed25519_entry = trusted_from_info("127.0.0.1", server.port, &ed25519);
    let (tx, mut rx) = mpsc::channel(64);
    let req = request(
        password_endpoint(&server, "multi-key", TEST_PASSWORD),
        vec![ecdsa_entry, ed25519_entry],
    );
    let session = within(connect(req, tx)).await.expect("connect");
    wait_for_output(&mut rx, PROMPT).await;
    session.close().await.expect("close");
    server.shutdown().await;
}

#[tokio::test]
async fn wrong_password_is_an_authentication_error() {
    let server = TestServer::start(TestServerConfig::new()).await;
    let known = server.known_host("127.0.0.1");
    let (tx, _rx) = mpsc::channel(16);
    let req = request(
        password_endpoint(&server, "web-1", "not-the-password"),
        vec![known],
    );
    let error = within(connect(req, tx))
        .await
        .expect_err("wrong password must fail");
    match error {
        SshError::Authentication {
            hop_index,
            hop_label,
            username,
            message,
        } => {
            assert_eq!(hop_index, 0);
            assert_eq!(hop_label, "web-1");
            assert_eq!(username, TEST_USER);
            assert!(
                !message.contains("not-the-password"),
                "error leaked the password: {message}"
            );
        }
        other => panic!("expected Authentication, got {other:?}"),
    }
    assert_eq!(
        server
            .state
            .counters
            .password_attempts
            .load(Ordering::SeqCst),
        1
    );
    assert_eq!(
        server
            .state
            .counters
            .successful_auths
            .load(Ordering::SeqCst),
        0
    );
    server.shutdown().await;
}

#[tokio::test]
async fn public_key_auth_works_with_plain_and_passphrase_protected_keys() {
    let client_key = generate_ed25519();
    let other_key = generate_ed25519();
    let server = TestServer::start(
        TestServerConfig::new().with_authorized_key(TEST_USER, client_key.public_key().clone()),
    )
    .await;
    let known = server.known_host("127.0.0.1");

    // Plain (unencrypted) private key.
    let (tx, mut rx) = mpsc::channel(64);
    let req = request(
        key_endpoint(&server, "key-plain", &client_key, None),
        vec![known.clone()],
    );
    let session = within(connect(req, tx)).await.expect("plain key auth");
    wait_for_output(&mut rx, PROMPT).await;
    session.close().await.expect("close");

    // Unauthorized key: clear authentication error.
    let (tx, _rx) = mpsc::channel(16);
    let req = request(
        key_endpoint(&server, "key-other", &other_key, None),
        vec![known.clone()],
    );
    let error = within(connect(req, tx))
        .await
        .expect_err("unauthorized key must fail");
    assert!(
        matches!(error, SshError::Authentication { hop_index: 0, .. }),
        "expected Authentication, got {error:?}"
    );

    // Passphrase-protected private key.
    let encrypted = client_key
        .encrypt(&mut russh::keys::key::safe_rng(), "correct horse")
        .expect("encrypt key");
    let (tx, mut rx) = mpsc::channel(64);
    let req = request(
        key_endpoint(&server, "key-encrypted", &encrypted, Some("correct horse")),
        vec![known.clone()],
    );
    let session = within(connect(req, tx)).await.expect("encrypted key auth");
    wait_for_output(&mut rx, PROMPT).await;
    session.close().await.expect("close");

    // Missing passphrase: clear key error, no panic.
    let (tx, _rx) = mpsc::channel(16);
    let req = request(
        key_endpoint(&server, "key-missing-pass", &encrypted, None),
        vec![known.clone()],
    );
    let error = within(connect(req, tx))
        .await
        .expect_err("missing passphrase must fail");
    assert!(matches!(error, SshError::InvalidKey(_)), "got {error:?}");
    assert!(error.to_string().contains("passphrase"), "{error}");

    // Wrong passphrase: clear key error, no panic and no secret in the message.
    let (tx, _rx) = mpsc::channel(16);
    let req = request(
        key_endpoint(
            &server,
            "key-wrong-pass",
            &encrypted,
            Some("not-the-real-passphrase"),
        ),
        vec![known],
    );
    let error = within(connect(req, tx))
        .await
        .expect_err("wrong passphrase must fail");
    assert!(matches!(error, SshError::InvalidKey(_)), "got {error:?}");
    let text = error.to_string();
    assert!(
        !text.contains("not-the-real-passphrase"),
        "error leaked the passphrase: {text}"
    );
    assert!(
        !text.contains("BEGIN OPENSSH"),
        "error leaked key material: {text}"
    );

    assert_eq!(
        server
            .state
            .counters
            .successful_auths
            .load(Ordering::SeqCst),
        2
    );
    server.shutdown().await;
}

#[tokio::test]
async fn jump_chain_verifies_every_hop_and_runs_the_shell_on_the_target() {
    let jump = TestServer::start(TestServerConfig::new()).await;
    let target = TestServer::start(TestServerConfig::new()).await;
    let jump_known = jump.known_host("127.0.0.1");
    let target_known = target.known_host("127.0.0.1");

    let build = |known: Vec<KnownHost>| {
        request_with_jump(
            password_endpoint(&target, "target", TEST_PASSWORD),
            password_endpoint(&jump, "jump", TEST_PASSWORD),
            known,
        )
    };

    // 1. Nothing trusted: hop 0 (the jump host) fails before authentication.
    let (tx, _rx) = mpsc::channel(16);
    let error = within(connect(build(Vec::new()), tx))
        .await
        .expect_err("jump host key is unknown");
    match error {
        SshError::HostKeyUnknown {
            hop_index,
            hop_label,
            key,
        } => {
            assert_eq!(hop_index, 0);
            assert_eq!(hop_label, "jump");
            assert_eq!(key, jump.host_key_info("127.0.0.1"));
        }
        other => panic!("expected HostKeyUnknown for hop 0, got {other:?}"),
    }
    assert_eq!(
        jump.state.counters.password_attempts.load(Ordering::SeqCst),
        0
    );
    assert_eq!(
        target
            .state
            .counters
            .password_attempts
            .load(Ordering::SeqCst),
        0
    );

    // 2. Only the jump host trusted: hop 1 (the target, reached through the
    //    jump host's direct-tcpip channel) fails before target authentication.
    let (tx, _rx) = mpsc::channel(16);
    let error = within(connect(build(vec![jump_known.clone()]), tx))
        .await
        .expect_err("target host key is unknown");
    match error {
        SshError::HostKeyUnknown {
            hop_index,
            hop_label,
            key,
        } => {
            assert_eq!(hop_index, 1);
            assert_eq!(hop_label, "target");
            assert_eq!(key, target.host_key_info("127.0.0.1"));
        }
        other => panic!("expected HostKeyUnknown for hop 1, got {other:?}"),
    }
    assert!(
        jump.state.counters.password_attempts.load(Ordering::SeqCst) >= 1,
        "jump host should have been authenticated"
    );
    assert!(
        jump.state
            .counters
            .direct_tcpip_opens
            .load(Ordering::SeqCst)
            >= 1,
        "target should have been reached through direct-tcpip on the jump host"
    );
    assert_eq!(
        target
            .state
            .counters
            .password_attempts
            .load(Ordering::SeqCst),
        0,
        "target must not receive credentials before its host key is trusted"
    );

    // 3. Target key mismatched: hard failure at hop 1, no target auth.
    let mut wrong_target = target.known_host("127.0.0.1");
    let bogus = host_key_info("127.0.0.1", target.port, &generate_ed25519());
    wrong_target.fingerprint_sha256 = bogus.fingerprint_sha256.clone();
    wrong_target.public_key = bogus.public_key.clone();
    let (tx, _rx) = mpsc::channel(16);
    let error = within(connect(build(vec![jump_known.clone(), wrong_target]), tx))
        .await
        .expect_err("mismatched target key must fail");
    match error {
        SshError::HostKeyMismatch {
            hop_index,
            hop_label,
            key,
            trusted_fingerprint,
        } => {
            assert_eq!(hop_index, 1);
            assert_eq!(hop_label, "target");
            assert_eq!(key, target.host_key_info("127.0.0.1"));
            assert_eq!(trusted_fingerprint, bogus.fingerprint_sha256);
        }
        other => panic!("expected HostKeyMismatch for hop 1, got {other:?}"),
    }
    assert_eq!(
        target
            .state
            .counters
            .password_attempts
            .load(Ordering::SeqCst),
        0
    );

    // 4. Both hops trusted: the shell runs on the target.
    let (tx, mut rx) = mpsc::channel(64);
    let req = build(vec![jump_known, target_known]);
    let session = within(connect(req, tx)).await.expect("jump chain connect");
    wait_for_output(&mut rx, PROMPT).await;
    session.write(b"through-the-jump\r").await.expect("write");
    wait_for_output(&mut rx, b"through-the-jump").await;
    assert_eq!(target.state.counters.shell_opens.load(Ordering::SeqCst), 1);
    assert_eq!(jump.state.counters.shell_opens.load(Ordering::SeqCst), 0);
    assert_eq!(
        target
            .state
            .counters
            .password_attempts
            .load(Ordering::SeqCst),
        1
    );
    assert_eq!(
        jump.state.counters.password_attempts.load(Ordering::SeqCst),
        3
    );
    session.close().await.expect("close");

    jump.shutdown().await;
    target.shutdown().await;
}

#[tokio::test]
async fn shell_streams_output_handles_resize_and_remote_exit() {
    let server = TestServer::start(TestServerConfig::new()).await;
    let known = server.known_host("127.0.0.1");
    // Small bounded channel: the reader must apply backpressure, not drop data.
    let (tx, mut rx) = mpsc::channel::<SshEvent>(4);
    let mut req = request(
        password_endpoint(&server, "web-1", TEST_PASSWORD),
        vec![known],
    );
    req.cols = 100;
    req.rows = 30;

    let session = within(connect(req, tx)).await.expect("connect");
    wait_for_output(&mut rx, PROMPT).await;

    let pty = server.state.pty.lock().expect("pty lock").clone();
    assert_eq!(
        pty,
        Some(PtyRecord {
            term: "xterm-256color".into(),
            cols: 100,
            rows: 30,
        })
    );

    // Cloned handles are cheap and share the same session.
    let clone = session.clone();
    session.write(b"hello world\r").await.expect("write");
    wait_for_output(&mut rx, b"hello world").await;
    clone
        .send_input(b"from-clone\r")
        .await
        .expect("clone write");
    wait_for_output(&mut rx, b"from-clone").await;

    // A large paste is split into <= 32 KiB events and echoed completely.
    let large = vec![b'x'; 100_000];
    session.write(&large).await.expect("large write");
    let mut echoed = 0usize;
    tokio::time::timeout(Duration::from_secs(20), async {
        while echoed < large.len() {
            match rx.recv().await {
                Some(SshEvent::Output(bytes)) => {
                    assert!(bytes.len() <= 32 * 1024, "chunk too large: {}", bytes.len());
                    for byte in &bytes {
                        if *byte == b'x' {
                            echoed += 1;
                        }
                    }
                }
                other => panic!("unexpected event while waiting for large echo: {other:?}"),
            }
        }
    })
    .await
    .expect("timed out waiting for the large echo");
    assert_eq!(echoed, large.len());

    // Resize is delivered to the server.
    session.resize(140, 45).await.expect("resize");
    wait_until(
        || {
            server
                .state
                .resizes
                .lock()
                .expect("resizes lock")
                .contains(&(140, 45))
        },
        "resize request at server",
    )
    .await;

    // Remote-initiated exit produces a Disconnected event with the exit status.
    session.write(b"exit\r").await.expect("write exit");
    let reason = wait_for_disconnect(&mut rx).await;
    assert!(
        reason.contains("status 0"),
        "unexpected disconnect reason: {reason}"
    );

    // Local close is idempotent and rejects further input.
    session.close().await.expect("close");
    clone.close().await.expect("close via clone");
    assert!(session.is_closed());
    match session.write(b"after-close").await {
        Err(SshError::Closed) => {}
        other => panic!("expected Closed error, got {other:?}"),
    }
    match session.resize(80, 24).await {
        Err(SshError::Closed) => {}
        other => panic!("expected Closed error, got {other:?}"),
    }

    server.shutdown().await;
}

#[tokio::test]
async fn local_close_is_silent_and_zero_size_falls_back_to_defaults() {
    let server = TestServer::start(TestServerConfig::new()).await;
    let known = server.known_host("127.0.0.1");
    let (tx, mut rx) = mpsc::channel::<SshEvent>(16);
    let mut req = request(
        password_endpoint(&server, "web-1", TEST_PASSWORD),
        vec![known],
    );
    req.cols = 0;
    req.rows = 0;

    let session = within(connect(req, tx)).await.expect("connect");
    wait_for_output(&mut rx, PROMPT).await;
    let pty = server
        .state
        .pty
        .lock()
        .expect("pty lock")
        .clone()
        .expect("pty");
    assert_eq!((pty.cols, pty.rows), (80, 24));

    session.close().await.expect("close");
    // The reader task is stopped before the channel closes, so a local close
    // does not emit a misleading Disconnected event.
    let next = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await;
    match next {
        Ok(None) | Err(_) => {}
        Ok(Some(event)) => panic!("unexpected event after local close: {event:?}"),
    }
    server.shutdown().await;
}

#[tokio::test]
#[allow(clippy::large_futures)]
async fn keepalives_keep_an_idle_session_alive() {
    within(async {
        let server = TestServer::start(TestServerConfig::new()).await;
        let known = server.known_host("127.0.0.1");
        let (tx, mut rx) = mpsc::channel::<SshEvent>(32);
        let req = request(
            password_endpoint(&server, "keepalive", TEST_PASSWORD),
            vec![known],
        )
        .with_keepalive(Some(1));
        let session = within(connect(req, tx)).await.expect("connect");
        wait_for_output(&mut rx, PROMPT).await;

        // More than keepalive_max (3) intervals with no traffic: the server
        // answers keepalives, so the connection must stay usable.
        tokio::time::sleep(Duration::from_millis(3600)).await;
        session
            .write(b"still-alive\r")
            .await
            .expect("write after idle");
        wait_for_output(&mut rx, b"still-alive").await;

        session.close().await.expect("close");
        server.shutdown().await;
    })
    .await;
}

#[tokio::test]
async fn invalid_requests_and_refused_connections_report_useful_errors() {
    let (tx, _rx) = mpsc::channel(1);
    let empty_host = SshEndpoint::new("  ", 22, "user", ResolvedAuth::Password("x".into()));
    let error = within(connect(ConnectRequest::new(empty_host, Vec::new()), tx))
        .await
        .expect_err("empty hostname must be rejected");
    assert!(matches!(error, SshError::InvalidConfig(_)), "got {error:?}");

    let (tx, _rx) = mpsc::channel(1);
    let zero_port = SshEndpoint::new("127.0.0.1", 0, "user", ResolvedAuth::Password("x".into()));
    let error = within(connect(ConnectRequest::new(zero_port, Vec::new()), tx))
        .await
        .expect_err("port 0 must be rejected");
    assert!(matches!(error, SshError::InvalidConfig(_)), "got {error:?}");
    assert!(error.to_string().contains("port 0"));

    // Reserve a port and release it so the connect is refused quickly.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let endpoint = SshEndpoint::new(
        "127.0.0.1",
        port,
        TEST_USER,
        ResolvedAuth::Password("x".into()),
    )
    .with_label("offline");
    let (tx, _rx) = mpsc::channel(1);
    let error = within(connect(ConnectRequest::new(endpoint, Vec::new()), tx))
        .await
        .expect_err("refused connection must fail");
    match error {
        SshError::Connect {
            hop_index,
            hop_label,
            message,
        } => {
            assert_eq!(hop_index, 0);
            assert_eq!(hop_label, "offline");
            assert!(message.contains(&port.to_string()), "message: {message}");
        }
        other => panic!("expected Connect, got {other:?}"),
    }
}
