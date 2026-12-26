//! Seeds a throwaway RustyTerm vault for manual/UI smoke tests against the
//! synthetic `dev_server` example.
//!
//! Usage (never point this at your real data directory):
//!   cargo run -p rustyterm-app --example seed_dev_vault -- <data_dir> <master_password> [dev_server_port]
//!
//! It creates `<data_dir>/vault.db` with one host (`local-dev`, 127.0.0.1:<port>,
//! user `dev`, password `devpass`), a group, a snippet and a local forward rule.
//! The synthetic host password is the documented dev_server default.

use std::path::PathBuf;
use std::process::ExitCode;

use rustyterm_app::{AppPaths, AppService};
use rustyterm_core::{AuthMethod, ForwardKind, HostInput, PortForwardInput};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(data_dir) = args.next() else {
        eprintln!("usage: seed_dev_vault <data_dir> <master_password> [port]");
        return ExitCode::from(2);
    };
    let Some(password) = args.next() else {
        eprintln!("usage: seed_dev_vault <data_dir> <master_password> [port]");
        return ExitCode::from(2);
    };
    let port: u16 = args.next().and_then(|p| p.parse().ok()).unwrap_or(2222);
    if password.chars().count() < 10 {
        eprintln!("master password must be at least 10 characters");
        return ExitCode::from(2);
    }
    match seed(PathBuf::from(data_dir), &password, port) {
        Ok(()) => {
            println!("seeded development vault (host local-dev on 127.0.0.1:{port})");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("failed to seed vault: {err}");
            ExitCode::FAILURE
        }
    }
}

fn seed(data_dir: PathBuf, master_password: &str, port: u16) -> rustyterm_app::AppResult<()> {
    let service = AppService::new(AppPaths::at(data_dir))?;
    service.create_vault(master_password, false)?;
    let group = service.create_group("Local dev")?;
    let key = service.generate_key("dev-placeholder-ed25519", None)?;
    let host = service.save_host(
        HostInput {
            label: "local-dev".into(),
            hostname: "127.0.0.1".into(),
            port,
            username: "dev".into(),
            auth_method: AuthMethod::Password,
            key_id: None,
            group_id: Some(group.id),
            tags: vec!["local".into(), "dev".into()],
            favorite: true,
            notes: "Synthetic dev_server host. Password is the documented devpass default.".into(),
        },
        Some("devpass"),
    )?;
    service.create_snippet(
        "List files",
        "ls -la",
        "Paste or run in the focused terminal",
    )?;
    service.create_port_forward(PortForwardInput {
        host_id: host.id,
        name: "example-local".into(),
        kind: ForwardKind::Local,
        bind_host: "127.0.0.1".into(),
        bind_port: 18080,
        target_host: Some("127.0.0.1".into()),
        target_port: Some(80),
        auto_start: false,
    })?;
    let _ = key;
    service.lock()?;
    Ok(())
}
