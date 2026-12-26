//! Demo domain data and small formatting helpers.
//!
//! Everything here is synthetic: hosts, public keys, fingerprints and snippets are invented for
//! the prototype. No private key material, passwords or real endpoints exist in this module.
//! When the real backend is wired, `DemoData` is replaced by `rustyterm-app` queries; the shapes
//! mirror `rustyterm_core` so views do not change.

use std::collections::HashMap;

use rustyterm_core::{
    AuthMethod, ForwardKind, Group, Host, KnownHost, PortForward, Snippet, SshKey, new_id,
};
use uuid::Uuid;

/// Fixed "created" timestamps (milliseconds since the Unix epoch) so demo dates are stable.
/// All of them fall in 2026: 2026-01-01T00:00:00Z is `1_767_225_600_000`.
pub const T_NOV_18: i64 = 1_794_960_000_000; // 18 Nov 2026
pub const T_DEC_02: i64 = 1_796_169_600_000; // 02 Dec 2026
pub const T_DEC_08: i64 = 1_796_688_000_000; // 08 Dec 2026
pub const T_DEC_14: i64 = 1_797_206_400_000; // 14 Dec 2026
pub const T_DEC_20: i64 = 1_797_724_800_000; // 20 Dec 2026
pub const T_DEC_23: i64 = 1_797_984_000_000; // 23 Dec 2026

/// Synthetic fingerprints (never derived from real keys).
pub mod fps {
    pub const PROD_WEB_01: &str = "SHA256:9Yb3kQ2mXr7vNp4tLc8wZf1sHd6jFgEu0iAoK5nR2xB";
    pub const PROD_WEB_02: &str = "SHA256:4Tg8mWq1sKz6xNc3vPb9rLf2yHd7jEuAa0iXoM5nR1qC";
    pub const DB_PRIMARY: &str = "SHA256:Kp2vR7xN4mQ9tYb1cWz8sHd3jF6aGuE0iXoK5rM2nBvQ";
    pub const STAGING_API: &str = "SHA256:2Wq9mXr4kTz7xNc1vPb6sLf3yHd8jEuAa0iXoM2nR5qD";
    pub const BASTION: &str = "SHA256:Lc7vNp2xQr9mTb4tYw8sHd1jF3aGuE5iXoK6rM2nBzR";
    pub const CI_RUNNER: &str = "SHA256:6Hz3mVq8sKz2xNc9vPb5rLf1yHd4jEuAa7iXoM9nR3qF";
    /// What `ci-runner-03` presents now: deliberately different from `CI_RUNNER`.
    pub const CI_RUNNER_CHANGED: &str = "SHA256:7hV1pQzR0mNc5xTg8kLb2yWs4dJf6aEu9iXoK3rM1nC";

    pub const KEY_PROD_DEPLOY: &str = "SHA256:0dPq7xR2mVk9sTb4tYw1sHd8jF3aGuE6iXoK2rM5nLc";
    pub const KEY_STAGING_CI: &str = "SHA256:8mWq3xNz6kTb1sYw9rHd4jF2aGuE7iXoK5rM3nPv";
    pub const KEY_OPS: &str = "SHA256:5rVp8xQm2kTz4sNb7wHd9jF1aGuE3iXoK6rM8nLc";
    pub const KEY_LEGACY_RSA: &str = "SHA256:1xKz6mVq9sTb3tYw5rHd2jF7aGuE8iXoK4rM1nPv";
    pub const KEY_LAPTOP: &str = "SHA256:3pQm7xRz2kVb9sNc4wHd6jF1aGuE5iXoK8rM3nTb";
    pub const KEY_BACKUP: &str = "SHA256:8tWq2xNz5kMb7sYc1rHd3jF6aGuE9iXoK2rM4nVc";
}

/// Deterministic synthetic fingerprint for hosts that are not in the known-hosts list yet.
pub fn synth_fingerprint(seed: &str) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut state: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in seed.bytes() {
        state ^= u64::from(byte);
        state = state.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let mut out = String::from("SHA256:");
    for _ in 0..43 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let idx = ((state >> 33) as usize) % ALPHABET.len();
        out.push(char::from(ALPHABET[idx]));
    }
    out
}

fn synth_public_key(key_type: &str, seed: &str, comment: &str) -> String {
    let blob = synth_fingerprint(seed).replace("SHA256:", "");
    let blob: String = blob.chars().take(43).collect();
    format!("{key_type} AAAAC3NzaC1lZDI1NTE5AAAAI{blob} {comment}")
}

pub fn key_public(blob: &str, comment: &str) -> String {
    format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI{blob} {comment}")
}

/// The synthetic data set held by the demo backend.
#[derive(Clone)]
pub struct DemoData {
    pub groups: Vec<Group>,
    pub hosts: Vec<Host>,
    pub keys: Vec<SshKey>,
    pub known_hosts: Vec<KnownHost>,
    pub snippets: Vec<Snippet>,
    pub forwards: Vec<PortForward>,
    /// Host labels whose server key will deliberately mismatch the trusted entry.
    pub mismatch_hosts: Vec<String>,
}

impl DemoData {
    /// An empty data set for a live vault before the first sync with `AppService`.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            groups: Vec::new(),
            hosts: Vec::new(),
            keys: Vec::new(),
            known_hosts: Vec::new(),
            snippets: Vec::new(),
            forwards: Vec::new(),
            mismatch_hosts: Vec::new(),
        }
    }

    #[must_use]
    pub fn seed() -> Self {
        let g_prod = new_id();
        let g_stage = new_id();
        let g_infra = new_id();
        let g_data = new_id();
        let g_personal = new_id();
        let groups = vec![
            Group {
                id: g_prod,
                name: "Production".into(),
                sort_order: 0,
                created_at: T_NOV_18,
                updated_at: T_NOV_18,
            },
            Group {
                id: g_stage,
                name: "Staging".into(),
                sort_order: 1,
                created_at: T_NOV_18,
                updated_at: T_NOV_18,
            },
            Group {
                id: g_infra,
                name: "Infrastructure".into(),
                sort_order: 2,
                created_at: T_NOV_18,
                updated_at: T_NOV_18,
            },
            Group {
                id: g_data,
                name: "Data".into(),
                sort_order: 3,
                created_at: T_DEC_02,
                updated_at: T_DEC_02,
            },
            Group {
                id: g_personal,
                name: "Personal".into(),
                sort_order: 4,
                created_at: T_DEC_08,
                updated_at: T_DEC_08,
            },
        ];

        let k_prod = new_id();
        let k_staging = new_id();
        let k_ops = new_id();
        let k_legacy = new_id();
        let keys = vec![
            SshKey {
                id: k_prod,
                name: "prod-deploy".into(),
                key_type: "ssh-ed25519".into(),
                fingerprint_sha256: fps::KEY_PROD_DEPLOY.into(),
                public_key: key_public("OMq7xR2mVk9sTb4tYw1sHd8jF3aGuE6iXoK2rM", "deploy@rustyterm"),
                has_passphrase: true,
                created_at: T_NOV_18,
                updated_at: T_NOV_18,
            },
            SshKey {
                id: k_staging,
                name: "staging-ci".into(),
                key_type: "ssh-ed25519".into(),
                fingerprint_sha256: fps::KEY_STAGING_CI.into(),
                public_key: key_public("8mWq3xNz6kTb1sYw9rHd4jF2aGuE7iXoK5rM3n", "ci@staging"),
                has_passphrase: false,
                created_at: T_DEC_02,
                updated_at: T_DEC_02,
            },
            SshKey {
                id: k_ops,
                name: "ops-ed25519".into(),
                key_type: "ssh-ed25519".into(),
                fingerprint_sha256: fps::KEY_OPS.into(),
                public_key: key_public("5rVp8xQm2kTz4sNb7wHd9jF1aGuE3iXoK6rM8n", "ops@rustyterm"),
                has_passphrase: true,
                created_at: T_DEC_08,
                updated_at: T_DEC_08,
            },
            SshKey {
                id: k_legacy,
                name: "legacy-rsa-4096".into(),
                key_type: "ssh-rsa".into(),
                fingerprint_sha256: fps::KEY_LEGACY_RSA.into(),
                public_key: "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAACAQC7demoOnlySyntheticKeyMaterialForPrototype000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000 legacy@rustyterm".into(),
                has_passphrase: true,
                created_at: T_NOV_18,
                updated_at: T_NOV_18,
            },
        ];

        let host = |label: &str,
                    hostname: &str,
                    port: u16,
                    username: &str,
                    auth: AuthMethod,
                    key: Option<Uuid>,
                    group: Uuid,
                    tags: &[&str],
                    favorite: bool,
                    notes: &str,
                    created: i64| Host {
            id: new_id(),
            label: label.into(),
            hostname: hostname.into(),
            port,
            username: username.into(),
            auth_method: auth,
            key_id: key,
            group_id: Some(group),
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            favorite,
            notes: notes.into(),
            created_at: created,
            updated_at: created,
        };

        let hosts = vec![
            host(
                "prod-web-01",
                "10.24.8.11",
                22,
                "deploy",
                AuthMethod::Key,
                Some(k_prod),
                g_prod,
                &["web", "nginx", "eu-west"],
                true,
                "Primary edge node behind the EU load balancer. nginx + api-blue/api-green containers.",
                T_NOV_18,
            ),
            host(
                "prod-web-02",
                "10.24.8.12",
                22,
                "deploy",
                AuthMethod::Key,
                Some(k_prod),
                g_prod,
                &["web", "nginx", "eu-west"],
                true,
                "Secondary edge node. Drains traffic during deploys from prod-web-01.",
                T_DEC_02,
            ),
            host(
                "prod-db-primary",
                "10.24.9.20",
                2222,
                "dba",
                AuthMethod::Password,
                None,
                g_prod,
                &["postgres", "primary"],
                true,
                "PostgreSQL 16 primary. Reach through bastion-eu; never expose port 5432 publicly.",
                T_NOV_18,
            ),
            host(
                "staging-api",
                "staging.api.internal",
                22,
                "ubuntu",
                AuthMethod::Key,
                Some(k_staging),
                g_stage,
                &["api", "docker"],
                false,
                "Staging runs the same compose stack as production, one release ahead.",
                T_DEC_08,
            ),
            host(
                "bastion-eu",
                "bastion.eu.rustyterm.dev",
                22,
                "ops",
                AuthMethod::Key,
                Some(k_ops),
                g_infra,
                &["jump", "bastion"],
                true,
                "Jump host for the 10.24.0.0/16 network. Audit log lives in /var/log/auth.log.",
                T_NOV_18,
            ),
            host(
                "metrics-01",
                "10.24.30.5",
                22,
                "monitoring",
                AuthMethod::Password,
                None,
                g_infra,
                &["grafana", "prometheus"],
                false,
                "Prometheus + Grafana. First connection needs host-key confirmation.",
                T_DEC_14,
            ),
            host(
                "ci-runner-03",
                "10.30.4.3",
                22,
                "runner",
                AuthMethod::Key,
                Some(k_staging),
                g_stage,
                &["ci", "build"],
                false,
                "Ephemeral build runner. Its host key was recently reinstalled.",
                T_DEC_14,
            ),
            host(
                "backup-vault",
                "10.24.40.9",
                22,
                "backup",
                AuthMethod::Key,
                Some(k_ops),
                g_data,
                &["restic", "s3"],
                false,
                "Restic repository host. Nightly snapshots start at 02:15 UTC.",
                T_DEC_20,
            ),
            host(
                "pi-lab",
                "192.168.1.42",
                22,
                "pi",
                AuthMethod::Password,
                None,
                g_personal,
                &["homelab", "arm64"],
                false,
                "Home lab node: Pi-hole and a tiny Gitea mirror.",
                T_DEC_23,
            ),
        ];

        let known = |hostname: &str, port: u16, key_type: &str, fp: &str, added: i64| KnownHost {
            id: new_id(),
            hostname: hostname.into(),
            port,
            key_type: key_type.into(),
            public_key: synth_public_key(key_type, fp, hostname),
            fingerprint_sha256: fp.into(),
            added_at: added,
        };

        let known_hosts = vec![
            known("10.24.8.11", 22, "ssh-ed25519", fps::PROD_WEB_01, T_NOV_18),
            known("10.24.8.12", 22, "ssh-ed25519", fps::PROD_WEB_02, T_DEC_02),
            known(
                "10.24.9.20",
                2222,
                "ecdsa-sha2-nistp256",
                fps::DB_PRIMARY,
                T_NOV_18,
            ),
            known(
                "staging.api.internal",
                22,
                "ssh-ed25519",
                fps::STAGING_API,
                T_DEC_08,
            ),
            known(
                "bastion.eu.rustyterm.dev",
                22,
                "ssh-ed25519",
                fps::BASTION,
                T_NOV_18,
            ),
            known("10.30.4.3", 22, "ssh-ed25519", fps::CI_RUNNER, T_DEC_14),
        ];

        let snippet = |name: &str, command: &str, description: &str, created: i64| Snippet {
            id: new_id(),
            name: name.into(),
            command: command.into(),
            description: description.into(),
            created_at: created,
            updated_at: created,
        };

        let snippets = vec![
            snippet(
                "Disk usage by directory",
                "du -xh --max-depth=1 / | sort -rh | head -20",
                "Find the largest directories without leaving the filesystem.",
                T_DEC_08,
            ),
            snippet(
                "Docker container health",
                "docker ps --format 'table {{.Names}}\\t{{.Status}}\\t{{.Ports}}'",
                "List running containers with status and published ports.",
                T_DEC_08,
            ),
            snippet(
                "API service journal",
                "sudo journalctl -u rustyterm-api -n 40 --no-pager",
                "Last 40 log lines from the API unit.",
                T_DEC_14,
            ),
            snippet(
                "Active SSH sessions",
                "who; ss -tnp | grep ':22'",
                "Who is logged in and which SSH sockets are open.",
                T_DEC_20,
            ),
            snippet(
                "Restart API service",
                "sudo systemctl restart rustyterm-api && systemctl is-active rustyterm-api",
                "Roll the API unit and confirm it came back.",
                T_DEC_20,
            ),
        ];

        let fwd = |host_id: Uuid,
                   name: &str,
                   kind: ForwardKind,
                   bind_host: &str,
                   bind_port: u16,
                   target_host: Option<&str>,
                   target_port: Option<u16>,
                   auto_start: bool,
                   created: i64| PortForward {
            id: new_id(),
            host_id,
            name: name.into(),
            kind,
            bind_host: bind_host.into(),
            bind_port,
            target_host: target_host.map(str::to_owned),
            target_port,
            auto_start,
            created_at: created,
            updated_at: created,
        };

        let h_bastion = hosts[4].id;
        let h_db = hosts[2].id;
        let h_staging = hosts[3].id;
        let h_ci = hosts[6].id;
        let forwards = vec![
            fwd(
                h_bastion,
                "Grafana dashboard",
                ForwardKind::Local,
                "127.0.0.1",
                3000,
                Some("10.24.30.5"),
                Some(3000),
                true,
                T_DEC_08,
            ),
            fwd(
                h_bastion,
                "Postgres primary",
                ForwardKind::Local,
                "127.0.0.1",
                5433,
                Some("10.24.9.20"),
                Some(5432),
                false,
                T_DEC_02,
            ),
            fwd(
                h_staging,
                "Staging API",
                ForwardKind::Local,
                "127.0.0.1",
                8080,
                Some("localhost"),
                Some(8080),
                true,
                T_DEC_14,
            ),
            fwd(
                h_ci,
                "Registry callback",
                ForwardKind::Remote,
                "127.0.0.1",
                9000,
                Some("localhost"),
                Some(5000),
                false,
                T_DEC_14,
            ),
            fwd(
                h_bastion,
                "SOCKS proxy",
                ForwardKind::Dynamic,
                "127.0.0.1",
                1080,
                None,
                None,
                false,
                T_DEC_20,
            ),
        ];

        let _ = h_db;

        Self {
            groups,
            hosts,
            keys,
            known_hosts,
            snippets,
            forwards,
            mismatch_hosts: vec!["ci-runner-03".into()],
        }
    }

    pub fn group_name(&self, id: Option<Uuid>) -> Option<&str> {
        let id = id?;
        self.groups
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.name.as_str())
    }

    pub fn key_name(&self, id: Option<Uuid>) -> Option<&str> {
        let id = id?;
        self.keys
            .iter()
            .find(|k| k.id == id)
            .map(|k| k.name.as_str())
    }

    pub fn host_index(&self, id: Uuid) -> Option<usize> {
        self.hosts.iter().position(|h| h.id == id)
    }

    pub fn group_index(&self, id: Uuid) -> Option<usize> {
        self.groups.iter().position(|g| g.id == id)
    }

    pub fn key_index(&self, id: Uuid) -> Option<usize> {
        self.keys.iter().position(|k| k.id == id)
    }

    pub fn known_for(&self, hostname: &str, port: u16) -> Option<&KnownHost> {
        self.known_hosts
            .iter()
            .find(|k| k.port == port && k.hostname.eq_ignore_ascii_case(hostname))
    }

    /// The server key a demo host presents. Mismatch hosts present a different key than trusted;
    /// unknown hosts present a deterministic synthetic key; known hosts present their trusted key.
    pub fn presented_key(
        &self,
        label: &str,
        hostname: &str,
        port: u16,
    ) -> (String, String, String) {
        if self.mismatch_hosts.iter().any(|m| m == label) {
            return (
                "ssh-ed25519".into(),
                fps::CI_RUNNER_CHANGED.into(),
                synth_public_key("ssh-ed25519", fps::CI_RUNNER_CHANGED, hostname),
            );
        }
        if let Some(k) = self.known_for(hostname, port) {
            return (
                k.key_type.clone(),
                k.fingerprint_sha256.clone(),
                k.public_key.clone(),
            );
        }
        let fp = synth_fingerprint(&format!("{hostname}:{port}"));
        (
            "ssh-ed25519".into(),
            fp.clone(),
            synth_public_key("ssh-ed25519", &fp, &format!("{hostname}:{port}")),
        )
    }
}

/// The in-memory demo file tree keyed by absolute folder path.
pub type DirMap = HashMap<String, Vec<crate::model::FileEntry>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileKind {
    Dir,
    File,
    Config,
    Script,
    Markdown,
    Archive,
    Image,
    Binary,
}

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub name: String,
    pub kind: FileKind,
    pub size: u64,
    pub modified: String,
}

impl FileEntry {
    pub fn dir(name: &str, modified: &str) -> Self {
        Self {
            name: name.into(),
            kind: FileKind::Dir,
            size: 0,
            modified: modified.into(),
        }
    }

    pub fn file(name: &str, kind: FileKind, size: u64, modified: &str) -> Self {
        Self {
            name: name.into(),
            kind,
            size,
            modified: modified.into(),
        }
    }
}

/// File-kind default when the extension is not recognised.
pub fn kind_for_name(name: &str) -> FileKind {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".sh") {
        FileKind::Script
    } else if lower.ends_with(".conf")
        || lower.ends_with(".yml")
        || lower.ends_with(".yaml")
        || lower.ends_with(".toml")
        || lower.ends_with(".ini")
    {
        FileKind::Config
    } else if lower.ends_with(".md")
        || lower.ends_with(".txt")
        || lower.ends_with(".log")
        || lower.ends_with(".csv")
        || lower.ends_with(".sums")
    {
        FileKind::Markdown
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") || lower.ends_with(".zip") {
        FileKind::Archive
    } else if lower.ends_with(".png") || lower.ends_with(".svg") || lower.ends_with(".jpg") {
        FileKind::Image
    } else {
        FileKind::File
    }
}

/// Local file tree rooted at `C:` — the download side of the SFTP panel.
#[must_use]
pub fn local_dirs() -> DirMap {
    let mut m = HashMap::new();
    m.insert(
        "/".to_string(),
        vec![FileEntry::dir("Users", "12 Nov 2026")],
    );
    m.insert(
        "/Users".to_string(),
        vec![FileEntry::dir("you", "12 Nov 2026")],
    );
    m.insert(
        "/Users/you".to_string(),
        vec![
            FileEntry::dir("Desktop", "24 Dec 2026"),
            FileEntry::dir("Documents", "24 Dec 2026"),
            FileEntry::dir("Downloads", "25 Dec 2026"),
        ],
    );
    m.insert("/Users/you/Desktop".to_string(), vec![]);
    m.insert(
        "/Users/you/Documents".to_string(),
        vec![
            FileEntry::file(
                "runbook-ssh-keys.md",
                FileKind::Markdown,
                9_420,
                "21 Dec 2026",
            ),
            FileEntry::file(
                "rustyterm-export-2026-12-25.rustyterm",
                FileKind::Archive,
                42_800,
                "25 Dec 2026",
            ),
            FileEntry::file(
                "team-onboarding.md",
                FileKind::Markdown,
                14_208,
                "14 Dec 2026",
            ),
        ],
    );
    m.insert(
        "/Users/you/Downloads".to_string(),
        vec![
            FileEntry::file(
                "prod-backup-2026-12-20.tar.gz",
                FileKind::Archive,
                48_200_000,
                "20 Dec 2026",
            ),
            FileEntry::file(
                "hosts-inventory.csv",
                FileKind::Markdown,
                2_412,
                "22 Dec 2026",
            ),
            FileEntry::file(
                "incident-2026-12-18.log",
                FileKind::Markdown,
                319_488,
                "18 Dec 2026",
            ),
            FileEntry::file("logo-mark.svg", FileKind::Image, 1_840, "09 Dec 2026"),
            FileEntry::file(
                "rustyterm-release-notes.md",
                FileKind::Markdown,
                6_246,
                "24 Dec 2026",
            ),
        ],
    );
    m
}

/// Counts shown in the import preview table. Kept in one place so the table, the confirm button
/// label and the demo import apply function stay in agreement.
#[derive(Clone, Copy, Debug)]
pub struct ImportPreviewCounts {
    pub hosts_new: usize,
    pub hosts_replace: usize,
    pub hosts_skip: usize,
    pub keys_new: usize,
    pub keys_replace: usize,
    pub keys_skip: usize,
    pub known_new: usize,
    pub known_conflict: usize,
    pub snippets_new: usize,
    pub snippets_replace: usize,
    pub snippets_skip: usize,
    pub forwards_new: usize,
    pub forwards_skip: usize,
}

impl ImportPreviewCounts {
    #[must_use]
    pub fn demo() -> Self {
        Self {
            hosts_new: 3,
            hosts_replace: 1,
            hosts_skip: 0,
            keys_new: 2,
            keys_replace: 0,
            keys_skip: 1,
            known_new: 2,
            known_conflict: 1,
            snippets_new: 1,
            snippets_replace: 1,
            snippets_skip: 1,
            forwards_new: 1,
            forwards_skip: 2,
        }
    }

    /// Items applied after the host-key conflict is resolved by keeping the local trusted key.
    #[must_use]
    pub fn apply_count(&self) -> usize {
        self.hosts_new
            + self.hosts_replace
            + self.keys_new
            + self.keys_replace
            + self.known_new
            + self.snippets_new
            + self.snippets_replace
            + self.forwards_new
    }

    #[must_use]
    pub fn total(&self) -> usize {
        self.apply_count()
            + self.hosts_skip
            + self.keys_skip
            + self.snippets_skip
            + self.forwards_skip
            + self.known_conflict
    }
}

/// Remote file tree for the demo server's `/home/deploy`.
#[must_use]
pub fn remote_dirs() -> DirMap {
    let mut m = HashMap::new();
    m.insert("/".to_string(), vec![FileEntry::dir("home", "18 Nov 2026")]);
    m.insert(
        "/home".to_string(),
        vec![FileEntry::dir("deploy", "18 Nov 2026")],
    );
    m.insert(
        "/home/deploy".to_string(),
        vec![
            FileEntry::dir("logs", "25 Dec 2026"),
            FileEntry::dir("releases", "23 Dec 2026"),
            FileEntry::dir("scripts", "20 Dec 2026"),
            FileEntry::dir("tmp", "25 Dec 2026"),
            FileEntry::file(
                "backup-2026-12-24.tar.gz",
                FileKind::Archive,
                212_336_640,
                "24 Dec 2026",
            ),
            FileEntry::file("deploy.sh", FileKind::Script, 4_182, "20 Dec 2026"),
            FileEntry::file("docker-compose.yml", FileKind::Config, 2_874, "23 Dec 2026"),
            FileEntry::file("nginx.conf", FileKind::Config, 5_912, "18 Dec 2026"),
            FileEntry::file("notes.md", FileKind::Markdown, 3_108, "23 Dec 2026"),
        ],
    );
    m.insert(
        "/home/deploy/releases".to_string(),
        vec![
            FileEntry::dir("v0.2.0", "23 Dec 2026"),
            FileEntry::dir("v0.1.9", "02 Dec 2026"),
            FileEntry::file("CHANGELOG.md", FileKind::Markdown, 12_640, "23 Dec 2026"),
        ],
    );
    m.insert(
        "/home/deploy/releases/v0.2.0".to_string(),
        vec![
            FileEntry::file("SHA256SUMS", FileKind::Markdown, 1_104, "23 Dec 2026"),
            FileEntry::file("rustyterm-api", FileKind::Binary, 38_240_256, "23 Dec 2026"),
            FileEntry::file(
                "web-dist.tar.gz",
                FileKind::Archive,
                8_912_000,
                "23 Dec 2026",
            ),
        ],
    );
    m.insert(
        "/home/deploy/scripts".to_string(),
        vec![
            FileEntry::file("deploy.sh", FileKind::Script, 5_632, "20 Dec 2026"),
            FileEntry::file("healthcheck.sh", FileKind::Script, 1_946, "14 Dec 2026"),
            FileEntry::file("rotate-logs.sh", FileKind::Script, 2_208, "08 Dec 2026"),
        ],
    );
    m.insert(
        "/home/deploy/logs".to_string(),
        vec![
            FileEntry::file("access.log", FileKind::Markdown, 19_084_288, "25 Dec 2026"),
            FileEntry::file("deploy.log", FileKind::Markdown, 45_875, "23 Dec 2026"),
            FileEntry::file("error.log", FileKind::Markdown, 2_203_648, "25 Dec 2026"),
        ],
    );
    m.insert("/home/deploy/tmp".to_string(), vec![]);
    m
}

/// `16384` → `"16.0 KB"`, `48_200_000` → `"46.0 MB"`.
pub fn format_size(bytes: u64) -> String {
    const K: f64 = 1024.0;
    let b = bytes as f64;
    if b >= K * K * K {
        format!("{:.1} GB", b / (K * K * K))
    } else if b >= K * K {
        format!("{:.1} MB", b / (K * K))
    } else if b >= K {
        format!("{:.1} KB", b / K)
    } else {
        format!("{bytes} B")
    }
}

/// `18 Dec 2026` from Unix milliseconds (UTC, deterministic, no external date crate).
pub fn format_date(ms: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = ms.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    if m <= 2 {
        y += 1;
    }
    let month = MONTHS[(m - 1).clamp(0, 11) as usize];
    format!("{d} {month} {y}")
}

/// A short label for a host row: `user@host:port`, with the port only when it is not 22.
pub fn host_target(hostname: &str, port: u16, username: &str) -> String {
    if port == 22 {
        format!("{username}@{hostname}")
    } else {
        format!("{username}@{hostname}:{port}")
    }
}

/// A short label for a forward rule's route.
pub fn forward_route(f: &PortForward) -> String {
    match f.kind {
        ForwardKind::Local | ForwardKind::Remote => {
            let target = f.target_host.as_deref().unwrap_or("—");
            let target_port = f
                .target_port
                .map_or_else(|| "—".to_owned(), |p| p.to_string());
            format!("{}:{} → {target}:{target_port}", f.bind_host, f.bind_port)
        }
        ForwardKind::Dynamic => format!("{}:{} → SOCKS5", f.bind_host, f.bind_port),
    }
}
