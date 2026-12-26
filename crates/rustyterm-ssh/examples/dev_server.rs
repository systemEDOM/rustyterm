//! Local development SSH/SFTP server for manual and automated smoke tests.
//!
//! Run it with:
//!
//! ```powershell
//! cargo run -p rustyterm-ssh --features testing --example dev_server
//! ```
//!
//! Environment variables (all optional):
//!
//! | Variable | Default | Meaning |
//! | --- | --- | --- |
//! | `DEV_SSH_PORT` | `2222` | TCP port bound on `127.0.0.1` |
//! | `DEV_SSH_USER` | `dev` | Synthetic user name |
//! | `DEV_SSH_PASSWORD` | `devpass` | Synthetic password for that user |
//!
//! The server is entirely synthetic and self-contained:
//!
//! * host key and an authorized client key are generated fresh on every start,
//! * the SFTP root, the writable `dev_client_key` file and all state live in a
//!   fresh temporary directory (never `~/.ssh` or a real vault),
//! * password auth, public-key auth (with the generated key), an echoing PTY
//!   shell, `direct-tcpip` forwarding and rooted SFTP are enabled,
//! * the process runs until `Ctrl+C`, then shuts down and removes the temp dir.
//!
//! Output is line-oriented so smoke tests can parse it:
//!
//! ```text
//! LISTENING 127.0.0.1:2222
//! HOST_KEY_TYPE ssh-ed25519
//! HOST_KEY_FINGERPRINT SHA256:...
//! HOST_KEY ssh-ed25519 AAAA...
//! AUTH password user=dev (password from DEV_SSH_PASSWORD, default "devpass")
//! AUTH publickey user=dev key_path=<temp>/dev_client_key public_key=ssh-ed25519 AAAA...
//! SFTP_ROOT <temp>/sftp-root
//! FEATURES password,publickey,shell,pty,resize,exit,direct-tcpip,sftp
//! READY
//! ```

use std::net::SocketAddr;

use rustyterm_ssh::testing::{
    TestServer, TestServerConfig, fingerprint, generate_ed25519, private_key_openssh,
    public_key_openssh,
};

const DEFAULT_PORT: u16 = 2222;
const DEFAULT_USER: &str = "dev";
const DEFAULT_PASSWORD: &str = "devpass";
const BIND_HOST: &str = "127.0.0.1";

fn env_or(name: &str, default: &str) -> String {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => value,
        _ => default.to_owned(),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port = match std::env::var("DEV_SSH_PORT") {
        Ok(raw) if !raw.trim().is_empty() => {
            let parsed: u16 = raw.trim().parse().map_err(|_| {
                format!("DEV_SSH_PORT must be a number between 1 and 65535, got {raw:?}")
            })?;
            if parsed == 0 {
                return Err("DEV_SSH_PORT must be between 1 and 65535".into());
            }
            parsed
        }
        _ => DEFAULT_PORT,
    };
    let username = env_or("DEV_SSH_USER", DEFAULT_USER);
    if username.trim().is_empty() || username.chars().any(char::is_whitespace) {
        return Err("DEV_SSH_USER must be a non-empty name without whitespace".into());
    }
    let password = env_or("DEV_SSH_PASSWORD", DEFAULT_PASSWORD);

    // Synthetic state only: fresh temp dir for SFTP root and generated keys.
    let temp = tempfile::tempdir()?;
    let sftp_root = temp.path().join("sftp-root");
    std::fs::create_dir_all(&sftp_root)?;
    std::fs::write(
        sftp_root.join("README.txt"),
        b"RustyTerm dev SSH/SFTP server\r\nThis directory is a temporary SFTP root.\r\n",
    )?;

    // Authorized public key for smoke tests; written inside the temp dir only.
    let client_key = generate_ed25519();
    let client_key_path = temp.path().join("dev_client_key");
    std::fs::write(&client_key_path, private_key_openssh(&client_key))?;

    // Fresh synthetic host key on every start.
    let host_key = generate_ed25519();
    let host_fingerprint = fingerprint(host_key.public_key());
    let host_public = public_key_openssh(host_key.public_key());
    let client_public = public_key_openssh(client_key.public_key());

    let config = TestServerConfig::empty()
        .with_host_keys(vec![host_key])
        .with_user_password(&username, &password)
        .with_authorized_key(&username, client_key.public_key().clone())
        .with_sftp_root(sftp_root.clone())
        .with_welcome(format!(
            "Welcome to the RustyTerm dev SSH server, {username}.\r\nType 'exit' to disconnect.\r\n\r\n"
        ))
        .with_prompt("dev@rustyterm$ ");

    let bind_addr: SocketAddr = format!("{BIND_HOST}:{port}").parse()?;
    let server = match TestServer::try_start_on(config, bind_addr).await {
        Ok(server) => server,
        Err(error) => {
            eprintln!("ERROR could not listen on {BIND_HOST}:{port}: {error}");
            return Err(error.into());
        }
    };

    println!("LISTENING {BIND_HOST}:{}", server.port);
    println!("HOST_KEY_TYPE ssh-ed25519");
    println!("HOST_KEY_FINGERPRINT {host_fingerprint}");
    println!("HOST_KEY {host_public}");
    println!("AUTH password user={username} (password from DEV_SSH_PASSWORD, default \"devpass\")");
    println!(
        "AUTH publickey user={username} key_path={} public_key={client_public}",
        client_key_path.display()
    );
    println!("SFTP_ROOT {}", sftp_root.display());
    println!("FEATURES password,publickey,shell,pty,resize,exit,direct-tcpip,sftp");
    println!("READY");
    // Make sure piped stdout (smoke-test harnesses) sees the banner immediately.
    {
        use std::io::Write as _;
        std::io::stdout().flush()?;
    }

    tokio::signal::ctrl_c().await?;
    println!("SHUTTING_DOWN");
    server.shutdown().await;
    // `temp` drops here and removes the SFTP root and the synthetic client key.
    Ok(())
}
