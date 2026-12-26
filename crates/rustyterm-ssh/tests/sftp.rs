mod support;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use rustyterm_ssh::{
    CancelToken, ProgressSink, SftpClient, SftpErrorKind, SftpKind, SftpProgress, SshError,
};
use support::*;
use tempfile::TempDir;

fn recording_progress() -> (ProgressSink, Arc<Mutex<Vec<SftpProgress>>>) {
    let updates = Arc::new(Mutex::new(Vec::new()));
    let sink_updates = Arc::clone(&updates);
    let sink: ProgressSink = Arc::new(move |progress| {
        sink_updates.lock().expect("progress lock").push(progress);
    });
    (sink, updates)
}

fn test_bytes(len: usize) -> Vec<u8> {
    // Deterministic, non-repeating bytes so ordering/corruption bugs surface.
    let mut state: u32 = 0x1234_5678;
    let mut bytes = Vec::with_capacity(len);
    for _ in 0..len {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        bytes.push((state >> 24) as u8);
    }
    bytes
}

#[tokio::test]
async fn sftp_verifies_host_key_and_supports_the_full_file_lifecycle() {
    let remote_root = TempDir::new().expect("remote root");
    let local_root = TempDir::new().expect("local root");
    let server =
        TestServer::start(TestServerConfig::new().with_sftp_root(remote_root.path().to_path_buf()))
            .await;

    // Unknown host key: structured error, no authentication.
    let error = within(SftpClient::connect(request(
        password_endpoint(&server, "sftp-1", TEST_PASSWORD),
        Vec::new(),
    )))
    .await
    .expect_err("unknown host key must fail");
    match error {
        SshError::HostKeyUnknown {
            hop_index,
            hop_label,
            key,
        } => {
            assert_eq!(hop_index, 0);
            assert_eq!(hop_label, "sftp-1");
            assert_eq!(key, server.host_key_info("127.0.0.1"));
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

    // Trusted host key: connect and start the SFTP subsystem.
    let known = server.known_host("127.0.0.1");
    let client = within(SftpClient::connect(request(
        password_endpoint(&server, "sftp-1", TEST_PASSWORD),
        vec![known],
    )))
    .await
    .expect("sftp connect");
    assert_eq!(server.state.counters.sftp_opens.load(Ordering::SeqCst), 1);

    assert_eq!(client.home_dir().await.expect("home_dir"), "/");
    assert_eq!(client.list_dir("/").await.expect("list root").len(), 0);

    // Directory creation (single and recursive).
    client.create_dir("/docs").await.expect("create_dir");
    let again = client
        .create_dir("/docs")
        .await
        .expect_err("creating an existing directory must fail");
    assert!(
        matches!(
            again,
            SshError::Sftp {
                operation: "create_dir",
                ..
            }
        ),
        "got {again:?}"
    );
    client
        .create_dir_all("/a/b/c")
        .await
        .expect("create_dir_all");
    // create_dir_all is idempotent on existing directories.
    client
        .create_dir_all("/a/b/c")
        .await
        .expect("create_dir_all again");
    let nested = client.list_dir("/a/b").await.expect("list /a/b");
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0].name, "c");
    assert_eq!(nested[0].path, "/a/b/c");
    assert_eq!(nested[0].kind, SftpKind::Dir);

    // Upload a multi-chunk file with progress.
    let payload = test_bytes(200_000);
    let local_upload = local_root.path().join("upload.bin");
    std::fs::write(&local_upload, &payload).expect("write local upload file");
    let (sink, updates) = recording_progress();
    let uploaded = client
        .upload(&local_upload, "/docs/data.bin", Some(sink), None)
        .await
        .expect("upload");
    assert_eq!(uploaded, payload.len() as u64);
    let remote_copy = std::fs::read(remote_root.path().join("docs").join("data.bin"))
        .expect("remote file should exist");
    assert_eq!(remote_copy, payload);
    assert!(
        !remote_root
            .path()
            .join("docs")
            .join("data.bin.part")
            .exists(),
        "a successful upload must rename its .part file to the destination"
    );
    let updates = updates.lock().expect("progress lock").clone();
    assert!(
        updates.len() >= 2,
        "expected several progress updates, got {updates:?}"
    );
    assert_eq!(
        updates.first().copied(),
        Some(SftpProgress {
            transferred: 0,
            total: Some(payload.len() as u64)
        })
    );
    assert_eq!(
        updates.last().copied(),
        Some(SftpProgress {
            transferred: payload.len() as u64,
            total: Some(payload.len() as u64)
        })
    );
    assert!(
        updates
            .windows(2)
            .all(|pair| pair[0].transferred <= pair[1].transferred)
    );

    // Entry metadata: size, kind, modified time, permissions.
    let docs = client.list_dir("/docs").await.expect("list /docs");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].name, "data.bin");
    assert_eq!(docs[0].path, "/docs/data.bin");
    assert_eq!(docs[0].kind, SftpKind::File);
    assert_eq!(docs[0].size, payload.len() as u64);
    assert!(docs[0].modified.is_some_and(|mtime| mtime > 0));
    assert_eq!(docs[0].permissions, Some(0o644));

    // Download to a not-yet-existing local directory; the existing target is
    // replaced atomically through a `.part` file.
    let local_download = local_root
        .path()
        .join("downloads")
        .join("nested")
        .join("out.bin");
    std::fs::create_dir_all(local_download.parent().expect("parent")).expect("create local dirs");
    std::fs::write(&local_download, b"stale contents").expect("pre-fill target");
    let (sink, updates) = recording_progress();
    let downloaded = client
        .download("/docs/data.bin", &local_download, Some(sink), None)
        .await
        .expect("download");
    assert_eq!(downloaded, payload.len() as u64);
    assert_eq!(
        std::fs::read(&local_download).expect("read download"),
        payload
    );
    let part_path = local_download.with_file_name("out.bin.part");
    assert!(!part_path.exists(), ".part file must be renamed away");
    let updates = updates.lock().expect("progress lock").clone();
    assert_eq!(
        updates.first().copied(),
        Some(SftpProgress {
            transferred: 0,
            total: Some(payload.len() as u64)
        })
    );
    assert_eq!(
        updates.last().copied(),
        Some(SftpProgress {
            transferred: payload.len() as u64,
            total: Some(payload.len() as u64)
        })
    );

    // Download into a missing directory tree is created automatically.
    let fresh_download = local_root.path().join("fresh").join("dir").join("copy.bin");
    let bytes = client
        .download("/docs/data.bin", &fresh_download, None, None)
        .await
        .expect("download into fresh dirs");
    assert_eq!(bytes, payload.len() as u64);
    assert_eq!(
        std::fs::read(&fresh_download).expect("read fresh download"),
        payload
    );

    // Relative upload paths resolve against home ("/") and create parents.
    let notes = local_root.path().join("notes.txt");
    std::fs::write(&notes, b"relative upload").expect("write notes");
    client
        .upload(&notes, "rel/nested/notes.txt", None, None)
        .await
        .expect("relative upload");
    assert_eq!(
        std::fs::read(
            remote_root
                .path()
                .join("rel")
                .join("nested")
                .join("notes.txt")
        )
        .expect("remote notes"),
        b"relative upload"
    );
    let rel_listing = client
        .list_dir("rel/nested")
        .await
        .expect("list relative dir");
    assert_eq!(rel_listing.len(), 1);
    assert_eq!(rel_listing[0].name, "notes.txt");
    assert_eq!(rel_listing[0].path, "rel/nested/notes.txt");

    // Sorting is case-insensitive by name.
    for name in ["zeta.txt", "Alpha.txt", "beta.txt"] {
        let local = local_root.path().join(name);
        std::fs::write(&local, name.as_bytes()).expect("write sort sample");
        client
            .upload(&local, &format!("/docs/{name}"), None, None)
            .await
            .expect("upload sort sample");
    }
    let names: Vec<String> = client
        .list_dir("/docs")
        .await
        .expect("list sorted")
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(names, ["Alpha.txt", "beta.txt", "data.bin", "zeta.txt"]);

    // Zero-byte files round-trip cleanly.
    let empty_local = local_root.path().join("empty.bin");
    std::fs::write(&empty_local, b"").expect("write empty file");
    let (sink, updates) = recording_progress();
    assert_eq!(
        client
            .upload(&empty_local, "/docs/empty.bin", Some(sink), None)
            .await
            .expect("upload empty"),
        0
    );
    assert_eq!(
        updates.lock().expect("lock").last().copied(),
        Some(SftpProgress {
            transferred: 0,
            total: Some(0)
        })
    );
    let empty_download = local_root.path().join("empty-download.bin");
    assert_eq!(
        client
            .download("/docs/empty.bin", &empty_download, None, None)
            .await
            .expect("download empty"),
        0
    );
    assert_eq!(
        std::fs::metadata(&empty_download)
            .expect("empty download exists")
            .len(),
        0
    );

    // Rename.
    client
        .rename("/docs/data.bin", "/docs/renamed.bin")
        .await
        .expect("rename");
    assert!(!remote_root.path().join("docs").join("data.bin").exists());
    assert!(remote_root.path().join("docs").join("renamed.bin").exists());
    let docs = client.list_dir("/docs").await.expect("list after rename");
    assert!(docs.iter().any(|entry| entry.name == "renamed.bin"));
    assert!(!docs.iter().any(|entry| entry.name == "data.bin"));

    // Error mapping: missing paths are reported as NotFound.
    match client.list_dir("/does-not-exist").await {
        Err(SshError::Sftp {
            operation: "list_dir",
            kind: SftpErrorKind::NotFound,
            ..
        }) => {}
        other => panic!("expected NotFound list_dir, got {other:?}"),
    }
    match client
        .download(
            "/docs/missing.bin",
            &local_root.path().join("missing.bin"),
            None,
            None,
        )
        .await
    {
        Err(SshError::Sftp {
            operation: "download",
            kind: SftpErrorKind::NotFound,
            ..
        }) => {}
        other => panic!("expected NotFound download, got {other:?}"),
    }
    assert!(!local_root.path().join("missing.bin").exists());
    assert!(!local_root.path().join("missing.bin.part").exists());
    // A missing remote file fails before any local directory is created.
    let absent_tree = local_root.path().join("not-created").join("missing.bin");
    match client
        .download("/definitely-missing.bin", &absent_tree, None, None)
        .await
    {
        Err(SshError::Sftp {
            operation: "download",
            kind: SftpErrorKind::NotFound,
            ..
        }) => {}
        other => panic!("expected NotFound download, got {other:?}"),
    }
    assert!(!local_root.path().join("not-created").exists());

    // Removing a non-empty directory fails; removing contents first succeeds.
    let err = client
        .remove_dir("/rel/nested")
        .await
        .expect_err("non-empty rmdir");
    assert!(
        matches!(
            err,
            SshError::Sftp {
                operation: "remove_dir",
                ..
            }
        ),
        "got {err:?}"
    );
    client
        .remove_file("/rel/nested/notes.txt")
        .await
        .expect("remove notes");
    client
        .remove_dir("/rel/nested")
        .await
        .expect("remove empty dir");
    assert!(!remote_root.path().join("rel").join("nested").exists());

    // remove_file on a missing path maps to NotFound.
    match client.remove_file("/docs/renamed.bin").await {
        Ok(()) => {}
        other => panic!("remove renamed.bin failed: {other:?}"),
    }
    match client.remove_file("/docs/renamed.bin").await {
        Err(SshError::Sftp {
            operation: "remove_file",
            kind: SftpErrorKind::NotFound,
            ..
        }) => {}
        other => panic!("expected NotFound remove_file, got {other:?}"),
    }

    client.close().await.expect("sftp close");
    drop(client);
    server.shutdown().await;
}

#[tokio::test]
async fn sftp_through_a_jump_host_verifies_every_hop() {
    let remote_root = TempDir::new().expect("remote root");
    let jump = TestServer::start(TestServerConfig::new()).await;
    let target =
        TestServer::start(TestServerConfig::new().with_sftp_root(remote_root.path().to_path_buf()))
            .await;
    let jump_known = jump.known_host("127.0.0.1");
    let target_known = target.known_host("127.0.0.1");

    let build = |known: Vec<rustyterm_core::KnownHost>| {
        request_with_jump(
            password_endpoint(&target, "sftp-target", TEST_PASSWORD),
            password_endpoint(&jump, "sftp-jump", TEST_PASSWORD),
            known,
        )
    };

    // Jump host trusted, target not: structured error at hop 1, no target auth.
    let error = within(SftpClient::connect(build(vec![jump_known.clone()])))
        .await
        .expect_err("target host key is unknown");
    match error {
        SshError::HostKeyUnknown {
            hop_index,
            hop_label,
            key,
        } => {
            assert_eq!(hop_index, 1);
            assert_eq!(hop_label, "sftp-target");
            assert_eq!(key, target.host_key_info("127.0.0.1"));
        }
        other => panic!("expected HostKeyUnknown at hop 1, got {other:?}"),
    }
    assert_eq!(
        target
            .state
            .counters
            .password_attempts
            .load(Ordering::SeqCst),
        0
    );
    assert!(
        jump.state
            .counters
            .direct_tcpip_opens
            .load(Ordering::SeqCst)
            >= 1,
        "target should be tunneled through the jump host"
    );

    // Both trusted: SFTP works through the chain.
    let client = within(SftpClient::connect(build(vec![jump_known, target_known])))
        .await
        .expect("sftp through jump");
    assert_eq!(client.home_dir().await.expect("home"), "/");
    client
        .create_dir("/from-jump")
        .await
        .expect("mkdir through jump");
    let entries = client.list_dir("/").await.expect("list through jump");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "from-jump");
    assert_eq!(entries[0].path, "/from-jump");
    assert!(remote_root.path().join("from-jump").is_dir());
    assert_eq!(target.state.counters.sftp_opens.load(Ordering::SeqCst), 1);

    drop(client);
    jump.shutdown().await;
    target.shutdown().await;
}

#[tokio::test]
async fn sftp_transfers_report_progress_and_honour_cancellation() {
    let remote_root = TempDir::new().expect("remote root");
    let local_root = TempDir::new().expect("local root");
    let server =
        TestServer::start(TestServerConfig::new().with_sftp_root(remote_root.path().to_path_buf()))
            .await;
    let known = server.known_host("127.0.0.1");
    let client = within(SftpClient::connect(request(
        password_endpoint(&server, "sftp-cancel", TEST_PASSWORD),
        vec![known],
    )))
    .await
    .expect("sftp connect");

    let payload = test_bytes(512 * 1024);
    let local_big = local_root.path().join("big.bin");
    std::fs::write(&local_big, &payload).expect("write big local file");

    // Upload cancelled after the first chunk: returns Cancelled and removes the
    // `.part` file without ever creating the destination.
    let token = CancelToken::new();
    let sink_token = token.clone();
    let seen = Arc::new(Mutex::new(Vec::<SftpProgress>::new()));
    let sink_seen = Arc::clone(&seen);
    let sink: ProgressSink = Arc::new(move |progress| {
        sink_seen.lock().expect("progress lock").push(progress);
        if progress.transferred >= 64 * 1024 {
            sink_token.cancel();
        }
    });
    let error = client
        .upload(&local_big, "/cancel-upload.bin", Some(sink), Some(token))
        .await
        .expect_err("cancelled upload must fail");
    assert!(matches!(error, SshError::Cancelled), "got {error:?}");
    let updates = seen.lock().expect("lock").clone();
    assert!(
        updates.len() >= 2,
        "progress before cancellation: {updates:?}"
    );
    assert!(
        updates
            .iter()
            .all(|update| update.total == Some(payload.len() as u64))
    );
    assert!(
        !remote_root.path().join("cancel-upload.bin").exists(),
        "a cancelled upload must not create the destination"
    );
    assert!(
        !remote_root.path().join("cancel-upload.bin.part").exists(),
        "a cancelled upload must remove its .part file"
    );

    // Pre-cancelled token: fails immediately without creating a remote file.
    let cancelled = CancelToken::new();
    cancelled.cancel();
    let error = client
        .upload(&local_big, "/never-created.bin", None, Some(cancelled))
        .await
        .expect_err("pre-cancelled upload must fail");
    assert!(matches!(error, SshError::Cancelled), "got {error:?}");
    assert!(!remote_root.path().join("never-created.bin").exists());
    assert!(!remote_root.path().join("never-created.bin.part").exists());

    // A cancelled upload over an existing destination leaves the destination
    // untouched (the old content is only replaced after a fully written .part).
    let original_contents = b"original destination contents";
    let local_small = local_root.path().join("original.bin");
    std::fs::write(&local_small, original_contents).expect("write small local file");
    assert_eq!(
        client
            .upload(&local_small, "/existing.bin", None, None)
            .await
            .expect("seed existing destination"),
        original_contents.len() as u64
    );
    let token = CancelToken::new();
    let sink_token = token.clone();
    let sink: ProgressSink = Arc::new(move |progress| {
        if progress.transferred >= 64 * 1024 {
            sink_token.cancel();
        }
    });
    let error = client
        .upload(&local_big, "/existing.bin", Some(sink), Some(token))
        .await
        .expect_err("cancelled overwrite upload must fail");
    assert!(matches!(error, SshError::Cancelled), "got {error:?}");
    assert_eq!(
        std::fs::read(remote_root.path().join("existing.bin"))
            .expect("existing destination readable"),
        original_contents,
        "cancelled upload must not modify an existing destination"
    );
    assert!(
        !remote_root.path().join("existing.bin.part").exists(),
        "cancelled overwrite upload must remove its .part file"
    );

    // Missing local file: local I/O error, nothing created remotely.
    let error = client
        .upload(
            &local_root.path().join("missing-local.bin"),
            "/missing-local.bin",
            None,
            None,
        )
        .await
        .expect_err("missing local file must fail");
    assert!(
        matches!(
            error,
            SshError::LocalIo {
                operation: "open local file for upload",
                ..
            }
        ),
        "got {error:?}"
    );
    assert!(!remote_root.path().join("missing-local.bin").exists());

    // Successful full upload used for the download tests.
    let uploaded = client
        .upload(&local_big, "/big.bin", None, None)
        .await
        .expect("full upload");
    assert_eq!(uploaded, payload.len() as u64);

    // Download cancelled mid-transfer: no final file and no leftover .part.
    let token = CancelToken::new();
    let sink_token = token.clone();
    let updates = Arc::new(Mutex::new(Vec::<SftpProgress>::new()));
    let sink_updates = Arc::clone(&updates);
    let sink: ProgressSink = Arc::new(move |progress| {
        sink_updates.lock().expect("progress lock").push(progress);
        if progress.transferred >= 64 * 1024 {
            sink_token.cancel();
        }
    });
    let target = local_root.path().join("cancelled-download.bin");
    let error = client
        .download("/big.bin", &target, Some(sink), Some(token))
        .await
        .expect_err("cancelled download must fail");
    assert!(matches!(error, SshError::Cancelled), "got {error:?}");
    assert!(updates.lock().expect("lock").len() >= 2);
    assert!(
        !target.exists(),
        "cancelled download must not create the target"
    );
    assert!(
        !local_root
            .path()
            .join("cancelled-download.bin.part")
            .exists(),
        "cancelled download must remove its .part file"
    );

    // Pre-cancelled download: no files at all.
    let cancelled = CancelToken::new();
    cancelled.cancel();
    let target = local_root.path().join("never-downloaded.bin");
    let error = client
        .download("/big.bin", &target, None, Some(cancelled))
        .await
        .expect_err("pre-cancelled download must fail");
    assert!(matches!(error, SshError::Cancelled), "got {error:?}");
    assert!(!target.exists());
    assert!(!local_root.path().join("never-downloaded.bin.part").exists());

    // Sanity: after all the cancellations the session still works.
    let ok_target = local_root.path().join("ok.bin");
    assert_eq!(
        client
            .download("/big.bin", &ok_target, None, None)
            .await
            .expect("download after cancel"),
        payload.len() as u64
    );
    assert_eq!(
        std::fs::read(&ok_target).expect("read ok download"),
        payload
    );

    // Unreachable remote directory on upload surfaces as an SFTP error.
    let error = client
        .upload(&local_big, "/big.bin/child.bin", None, None)
        .await
        .expect_err("uploading under a file must fail");
    assert!(
        matches!(
            error,
            SshError::Sftp {
                operation: "upload",
                ..
            }
        ),
        "got {error:?}"
    );

    drop(client);
    server.shutdown().await;
}

#[tokio::test]
async fn sftp_upload_overwrite_falls_back_when_strict_rename_refuses_existing_destination() {
    let remote_root = TempDir::new().expect("remote root");
    let local_root = TempDir::new().expect("local root");
    let server = TestServer::start(
        TestServerConfig::new()
            .with_sftp_root(remote_root.path().to_path_buf())
            .with_strict_v3_rename(true),
    )
    .await;
    let known = server.known_host("127.0.0.1");
    let client = within(SftpClient::connect(request(
        password_endpoint(&server, "sftp-strict", TEST_PASSWORD),
        vec![known],
    )))
    .await
    .expect("sftp connect");

    // A new destination works with the plain standard rename.
    let local_fresh = local_root.path().join("fresh.bin");
    std::fs::write(&local_fresh, b"fresh").expect("write fresh");
    assert_eq!(
        client
            .upload(&local_fresh, "/fresh.bin", None, None)
            .await
            .expect("upload fresh"),
        5
    );
    assert_eq!(
        std::fs::read(remote_root.path().join("fresh.bin")).expect("read fresh"),
        b"fresh"
    );

    // Overwrite on a strict server: rename(.part → existing) fails once, the
    // library removes the destination and retries the rename.
    let payload = test_bytes(70_000);
    let local_new = local_root.path().join("fresh-new.bin");
    std::fs::write(&local_new, &payload).expect("write overwrite");
    assert_eq!(
        client
            .upload(&local_new, "/fresh.bin", None, None)
            .await
            .expect("strict overwrite"),
        payload.len() as u64
    );
    assert_eq!(
        std::fs::read(remote_root.path().join("fresh.bin")).expect("read replaced"),
        payload
    );
    assert!(!remote_root.path().join("fresh.bin.part").exists());

    // A destination that cannot be replaced (an existing directory) fails
    // cleanly: the directory is preserved and the `.part` file is removed.
    client.create_dir("/keepdir").await.expect("create dir");
    let error = client
        .upload(&local_fresh, "/keepdir", None, None)
        .await
        .expect_err("upload over a directory must fail");
    assert!(
        matches!(
            error,
            SshError::Sftp {
                operation: "upload",
                ..
            }
        ),
        "got {error:?}"
    );
    assert!(
        remote_root.path().join("keepdir").is_dir(),
        "existing directory must be preserved"
    );
    assert!(
        !remote_root.path().join("keepdir.part").exists(),
        "failed finalize must remove its .part file"
    );

    drop(client);
    server.shutdown().await;
}

#[tokio::test]
async fn part_file_for_keeps_the_file_name_in_the_same_directory() {
    // Guard the download temp path helper indirectly: after a successful
    // download, the `.part` sibling must not exist and the file name is intact.
    let remote_root = TempDir::new().expect("remote root");
    let local_root = TempDir::new().expect("local root");
    std::fs::write(remote_root.path().join("hello.txt"), b"hello").expect("seed remote file");
    let server =
        TestServer::start(TestServerConfig::new().with_sftp_root(remote_root.path().to_path_buf()))
            .await;
    let known = server.known_host("127.0.0.1");
    let client = within(SftpClient::connect(request(
        password_endpoint(&server, "sftp-part", TEST_PASSWORD),
        vec![known],
    )))
    .await
    .expect("sftp connect");
    let target = local_root.path().join("hello.txt");
    client
        .download("/hello.txt", &target, None, None)
        .await
        .expect("download");
    assert_eq!(std::fs::read(&target).expect("read"), b"hello");
    let siblings: Vec<String> = std::fs::read_dir(local_root.path())
        .expect("read local dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(siblings, vec!["hello.txt".to_owned()]);
    drop(client);
    server.shutdown().await;
}

#[tokio::test]
async fn sftp_upload_replaces_destination_through_part_file_and_keeps_destination_on_failure() {
    let remote_root = TempDir::new().expect("remote root");
    let local_root = TempDir::new().expect("local root");
    let server =
        TestServer::start(TestServerConfig::new().with_sftp_root(remote_root.path().to_path_buf()))
            .await;
    let known = server.known_host("127.0.0.1");
    let client = within(SftpClient::connect(request(
        password_endpoint(&server, "sftp-overwrite", TEST_PASSWORD),
        vec![known],
    )))
    .await
    .expect("sftp connect");

    // Seed an existing destination, then overwrite it with a multi-chunk upload.
    let destination = remote_root.path().join("report.bin");
    std::fs::write(&destination, b"old report").expect("seed destination");
    let payload = test_bytes(200_000);
    let local_new = local_root.path().join("report.bin");
    std::fs::write(&local_new, &payload).expect("write new report");
    let uploaded = client
        .upload(&local_new, "/report.bin", None, None)
        .await
        .expect("overwrite upload");
    assert_eq!(uploaded, payload.len() as u64);
    assert_eq!(
        std::fs::read(&destination).expect("read overwritten destination"),
        payload
    );
    assert!(
        !remote_root.path().join("report.bin.part").exists(),
        "renamed .part must be gone after success"
    );
    let root_names: Vec<String> = client
        .list_dir("/")
        .await
        .expect("list root")
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(
        root_names,
        vec!["report.bin".to_owned()],
        "no .part entry should remain visible after upload"
    );

    // Relative destination: `.part` is created as a sibling and renamed away.
    let local_rel = local_root.path().join("notes.txt");
    std::fs::write(&local_rel, b"relative upload via part").expect("write rel");
    assert_eq!(
        client
            .upload(&local_rel, "nested/dir/notes.txt", None, None)
            .await
            .expect("relative upload"),
        24
    );
    assert_eq!(
        std::fs::read(
            remote_root
                .path()
                .join("nested")
                .join("dir")
                .join("notes.txt")
        )
        .expect("read rel"),
        b"relative upload via part"
    );
    assert!(
        !remote_root
            .path()
            .join("nested")
            .join("dir")
            .join("notes.txt.part")
            .exists()
    );

    // A failing upload (destination parent is a regular file) never touches
    // the existing file and leaves no `.part` sibling behind.
    let error = client
        .upload(&local_new, "/report.bin/child.bin", None, None)
        .await
        .expect_err("upload under a file must fail");
    assert!(
        matches!(
            error,
            SshError::Sftp {
                operation: "upload",
                ..
            }
        ),
        "got {error:?}"
    );
    assert_eq!(
        std::fs::read(&destination).expect("destination intact"),
        payload
    );
    assert!(!remote_root.path().join("report.bin.part").exists());
    assert!(
        !remote_root
            .path()
            .join("report.bin")
            .join("child.bin.part")
            .exists()
    );

    drop(client);
    server.shutdown().await;
}
