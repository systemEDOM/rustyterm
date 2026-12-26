//! End-to-end application test against the synthetic in-process SSH/SFTP server.
//!
//! Exercises the real `AppService` path: vault creation, TOFU host-key prompt,
//! interactive shell, SFTP upload/download and a local port forward through SSH.
//! Uses only temporary directories, loopback sockets and generated keys.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use rustyterm_app::{
    AppPaths, AppService, ConnectionStatus, ForwardStatus, SftpStatus, TransferStatus,
};
use rustyterm_core::{AuthMethod, ForwardKind, HostInput, PortForwardInput};
use rustyterm_ssh::testing::{EchoServer, TestServer, TestServerConfig};
use rustyterm_terminal::{Key, KeyInput};

fn wait_for(service: &AppService, what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        if condition() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        let _ = service.events().wait_timeout(Duration::from_millis(40));
    }
}

#[test]
fn end_to_end_tofu_shell_sftp_and_local_forward() {
    let server_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("test server runtime");
    let temp = tempfile::tempdir().expect("tempdir");
    let sftp_root = temp.path().join("sftp-root");
    fs::create_dir_all(&sftp_root).expect("sftp root");
    fs::write(sftp_root.join("hello.txt"), b"hello from sftp\n").expect("seed sftp root");

    let config = TestServerConfig::empty()
        .with_user_password("dev", "devpass")
        .with_sftp_root(sftp_root.clone())
        .with_welcome("Welcome to the RustyTerm e2e shell\r\n")
        .with_prompt("dev@e2e$ ");
    let (server, echo) = server_rt.block_on(async {
        let server = TestServer::start(config).await;
        let echo = EchoServer::start().await;
        (server, echo)
    });
    let expected_key = server.host_key_info("127.0.0.1");

    let data_dir = temp.path().join("data");
    let service = AppService::new(AppPaths::at(&data_dir)).expect("service");
    service
        .create_vault("correct horse battery staple", false)
        .expect("create vault");

    let host = HostInput {
        label: "e2e-local".into(),
        hostname: "127.0.0.1".into(),
        port: server.port,
        username: "dev".into(),
        auth_method: AuthMethod::Password,
        key_id: None,
        group_id: None,
        tags: vec!["e2e".into()],
        favorite: false,
        notes: String::new(),
    };
    let host = service.save_host(host, Some("devpass")).expect("save host");

    // --- Connect: first attempt stops on unknown host key and shows TOFU ----
    let pane_id = service
        .connect_host(host.id, None, 100, 30)
        .expect("connect start");
    wait_for(&service, "TOFU prompt", || {
        !service.host_key_prompts().is_empty()
    });
    let prompts = service.host_key_prompts();
    assert_eq!(prompts.len(), 1);
    let prompt = prompts[0].clone();
    assert_eq!(
        prompt.key.fingerprint_sha256,
        expected_key.fingerprint_sha256
    );
    assert_eq!(prompt.key.key_type, expected_key.key_type);
    assert_eq!(
        service.pane_info(pane_id).expect("pane").status,
        ConnectionStatus::WaitingHostKey
    );
    // No known host is stored before confirmation.
    assert!(service.data().expect("data").known_hosts.is_empty());

    service
        .resolve_host_key_prompt(prompt.request_id, true)
        .expect("trust key");
    wait_for(&service, "pane connected", || {
        matches!(
            service.pane_info(pane_id),
            Some(info) if info.status == ConnectionStatus::Connected || info.status == ConnectionStatus::Failed
        )
    });
    let pane = service.pane_info(pane_id).expect("pane");
    assert_eq!(
        pane.status,
        ConnectionStatus::Connected,
        "pane error: {:?}",
        pane.error
    );
    assert_eq!(service.host_key_prompts().len(), 0);
    assert_eq!(service.data().expect("data").known_hosts.len(), 1);

    // --- Interactive shell: banner reaches the terminal snapshot ------------
    wait_for(&service, "shell prompt", || {
        service
            .terminal_text(pane_id)
            .is_some_and(|text| text.contains("dev@e2e$"))
    });
    let command = "hello-e2e";
    for ch in command.chars() {
        service
            .send_key(pane_id, KeyInput::char(ch))
            .expect("send char");
    }
    service
        .send_key(pane_id, KeyInput::key(Key::Enter))
        .expect("send enter");
    wait_for(&service, "remote echo", || {
        service
            .terminal_text(pane_id)
            .is_some_and(|text| text.contains(command))
    });
    // Paste path + bracketed-safe encoding also reaches the shell.
    service.paste(pane_id, "paste-ok".into()).expect("paste");
    wait_for(&service, "pasted echo", || {
        service
            .terminal_text(pane_id)
            .is_some_and(|text| text.contains("paste-ok"))
    });

    // --- SFTP: connect (host key already trusted), list, upload, download ----
    service.sftp_connect(host.id).expect("sftp start");
    wait_for(&service, "sftp connected", || {
        matches!(
            service.sftp_view(host.id).status,
            SftpStatus::Connected | SftpStatus::Error(_)
        )
    });
    let view = service.sftp_view(host.id);
    assert_eq!(
        view.status,
        SftpStatus::Connected,
        "sftp error: {:?}",
        view.error
    );
    assert!(
        view.entries.iter().any(|entry| entry.name == "hello.txt"),
        "entries: {:?}",
        view.entries
            .iter()
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>()
    );
    let upload_source = temp.path().join("upload-source.txt");
    fs::write(&upload_source, b"uploaded through sftp\n").expect("write upload source");
    let upload_id = service
        .sftp_upload(host.id, upload_source, view.cwd.clone())
        .expect("queue upload");
    wait_for(&service, "upload finished", || {
        service
            .transfers()
            .iter()
            .any(|transfer| transfer.id == upload_id && transfer.status == TransferStatus::Done)
    });
    assert_eq!(
        fs::read_to_string(sftp_root.join("upload-source.txt")).expect("uploaded file"),
        "uploaded through sftp\n"
    );
    assert!(!sftp_root.join("upload-source.txt.part").exists());

    let download_dir = temp.path().join("downloads");
    fs::create_dir_all(&download_dir).expect("download dir");
    let download_id = service
        .sftp_download(host.id, "hello.txt".into(), download_dir.clone())
        .expect("queue download");
    wait_for(&service, "download finished", || {
        service
            .transfers()
            .iter()
            .any(|transfer| transfer.id == download_id && transfer.status == TransferStatus::Done)
    });
    assert_eq!(
        fs::read_to_string(download_dir.join("hello.txt")).expect("downloaded file"),
        "hello from sftp\n"
    );
    assert!(!download_dir.join("hello.txt.part").exists());

    // --- Local port forwarding through the authenticated session -------------
    // Reserve a free loopback port, then let the forward bind it.
    let probe = TcpListener::bind("127.0.0.1:0").expect("probe port");
    let bind_port = probe.local_addr().expect("probe addr").port();
    drop(probe);
    let rule = service
        .create_port_forward(PortForwardInput {
            host_id: host.id,
            name: "e2e-echo".into(),
            kind: ForwardKind::Local,
            bind_host: "127.0.0.1".into(),
            bind_port,
            target_host: Some("127.0.0.1".into()),
            target_port: Some(echo.addr.port()),
            auto_start: false,
        })
        .expect("create forward");
    service.start_forward(rule.id).expect("start forward");
    wait_for(&service, "forward running", || {
        matches!(
            service.forward_info(rule.id),
            Some(info) if info.status == ForwardStatus::Running || info.status == ForwardStatus::Failed
        )
    });
    let forward = service.forward_info(rule.id).expect("forward info");
    assert_eq!(
        forward.status,
        ForwardStatus::Running,
        "forward error: {:?}",
        forward.error
    );
    let local_addr: SocketAddr = forward
        .local_addr
        .expect("forward address")
        .parse()
        .expect("parse forward address");
    let mut stream =
        TcpStream::connect_timeout(&local_addr, Duration::from_secs(5)).expect("connect forward");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    stream
        .write_all(b"ping-through-forward")
        .expect("write forward");
    let mut response = [0u8; 20];
    stream.read_exact(&mut response).expect("read forward echo");
    assert_eq!(&response, b"ping-through-forward");
    drop(stream);
    service.stop_forward(rule.id);
    wait_for(&service, "forward stopped", || {
        service.forward_info(rule.id).is_none()
    });

    // --- Teardown -------------------------------------------------------------
    service.close_pane(pane_id).expect("close pane");
    assert!(service.pane_info(pane_id).is_none());
    service.sftp_disconnect(host.id);
    assert_eq!(service.sftp_view(host.id).status, SftpStatus::Disconnected);
    service.lock().expect("lock");
    drop(service);
    server_rt.block_on(server.shutdown());
    drop(echo);
}
