//! Terminal session model and the demo shell.
//!
//! The model is UI-agnostic: a session is a list of styled [`Run`] lines, a prompt profile, an
//! editable input line with a byte cursor and command history. Rendering lives in
//! `ui/terminal.rs` and consumes this model, so swapping in `rustyterm_terminal` snapshots later
//! only replaces the buffer type and the input encoder.
//!
//! The shell is a canned demo: a small set of commands produce realistic output, and a snippet's
//! command gets a matching canned response. Nothing here touches the OS, network or clipboard.

use std::sync::Arc;

use uuid::Uuid;

use crate::backend::TerminalSnapshot;
use crate::theme::Palette;
use rune::Color;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Default,
    Dim,
    Faint,
    White,
    Green,
    Cyan,
    Blue,
    Yellow,
    Red,
    Magenta,
}

impl Tone {
    #[must_use]
    pub fn color(self, t: &Palette) -> Color {
        match self {
            Self::Default => t.term_fg,
            Self::Dim => t.term_dim,
            Self::Faint => t.term_faint,
            Self::White => t.term_white,
            Self::Green => t.term_green,
            Self::Cyan => t.term_cyan,
            Self::Blue => t.term_blue,
            Self::Yellow => t.term_yellow,
            Self::Red => t.term_red,
            Self::Magenta => t.term_magenta,
        }
    }
}

/// One styled span of terminal output.
#[derive(Clone, Debug)]
pub struct Run {
    pub text: String,
    pub tone: Tone,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl Run {
    #[must_use]
    pub fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
            bold: false,
            italic: false,
            underline: false,
        }
    }

    #[must_use]
    pub fn bold(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
            bold: true,
            italic: false,
            underline: false,
        }
    }

    #[must_use]
    pub fn dim(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
            bold: false,
            italic: true,
            underline: false,
        }
    }

    #[must_use]
    pub fn underlined(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
            bold: false,
            italic: false,
            underline: true,
        }
    }
}

pub type Line = Vec<Run>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionProfile {
    pub host_id: Option<Uuid>,
    pub label: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub home: String,
}

impl SessionProfile {
    #[must_use]
    pub fn new(
        host_id: Option<Uuid>,
        label: impl Into<String>,
        hostname: impl Into<String>,
        port: u16,
        username: impl Into<String>,
    ) -> Self {
        let username = username.into();
        let home = if username == "root" {
            "/root".to_owned()
        } else {
            format!("/home/{username}")
        };
        Self {
            host_id,
            label: label.into(),
            hostname: hostname.into(),
            port,
            username,
            home,
        }
    }

    /// `user@host:port`, used in dialogs and the connecting state.
    #[must_use]
    pub fn target_full(&self) -> String {
        format!("{}@{}:{}", self.username, self.hostname, self.port)
    }

    /// `user@host:port` only showing a non-default port.
    #[must_use]
    pub fn target_short(&self) -> String {
        if self.port == 22 {
            format!("{}@{}", self.username, self.hostname)
        } else {
            format!("{}@{}:{}", self.username, self.hostname, self.port)
        }
    }

    #[must_use]
    pub fn prompt_user_host(&self) -> String {
        format!("{}@{}", self.username, self.label)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConnStatus {
    Connecting,
    Connected,
    /// The service is waiting for the user to confirm an unknown host key (TOFU).
    WaitingHostKey,
    /// Restored from the saved workspace, or disconnected before a shell opened.
    Disconnected,
    /// The connection attempt failed; `LiveTab::error` carries the service message.
    Failed,
}

/// Service-side binding for a tab backed by a real `AppService` pane.
#[derive(Clone, Debug)]
pub struct LiveTab {
    /// The service pane id; `None` for tabs restored from the workspace that have not connected yet.
    pub pane_id: Option<Uuid>,
    /// Last error reported by `PaneInfo` (connection failure, untrusted host key, …).
    pub error: Option<String>,
    pub cols: u16,
    pub rows: u16,
    /// Latest terminal snapshot converted for rendering (only while connected).
    pub snapshot: Option<Arc<TerminalSnapshot>>,
}

/// A live terminal tab (demo or service-backed).
#[derive(Clone, Debug)]
pub struct Tab {
    pub id: usize,
    pub profile: SessionProfile,
    pub status: ConnStatus,
    /// Virtual-clock time (seconds) at which a connecting tab becomes connected (demo only).
    pub connect_at: f64,
    pub lines: Vec<Line>,
    pub input: String,
    /// Byte offset into `input`; always on a char boundary.
    pub cursor: usize,
    pub history: Vec<String>,
    pub hist_pos: Option<usize>,
    pub draft: String,
    /// `Some` when this tab is backed by an `AppService` pane (live mode).
    pub live: Option<LiveTab>,
}

/// What the caller should do after feeding a command to a tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Continue,
    CloseTab,
}

impl Tab {
    #[must_use]
    pub fn new(id: usize, profile: SessionProfile, now: f64, immediate: bool) -> Self {
        let mut tab = Self {
            id,
            profile,
            status: ConnStatus::Connecting,
            connect_at: now + 0.9 + 0.12 * (id % 3) as f64,
            lines: Vec::new(),
            input: String::new(),
            cursor: 0,
            history: Vec::new(),
            hist_pos: None,
            draft: String::new(),
            live: None,
        };
        if immediate {
            tab.status = ConnStatus::Connected;
            tab.connect_at = 0.0;
            tab.lines = session_lines(&tab.profile);
        }
        tab
    }

    /// A tab backed by a real service pane that is connecting or connected.
    #[must_use]
    pub fn live_connecting(
        id: usize,
        profile: SessionProfile,
        pane_id: Uuid,
        cols: u16,
        rows: u16,
    ) -> Self {
        Self {
            id,
            profile,
            status: ConnStatus::Connecting,
            connect_at: 0.0,
            lines: Vec::new(),
            input: String::new(),
            cursor: 0,
            history: Vec::new(),
            hist_pos: None,
            draft: String::new(),
            live: Some(LiveTab {
                pane_id: Some(pane_id),
                error: None,
                cols,
                rows,
                snapshot: None,
            }),
        }
    }

    /// A tab restored from the saved workspace: shown disconnected until the user connects it.
    #[must_use]
    pub fn live_restored(id: usize, profile: SessionProfile, cols: u16, rows: u16) -> Self {
        Self {
            id,
            profile,
            status: ConnStatus::Disconnected,
            connect_at: 0.0,
            lines: Vec::new(),
            input: String::new(),
            cursor: 0,
            history: Vec::new(),
            hist_pos: None,
            draft: String::new(),
            live: Some(LiveTab {
                pane_id: None,
                error: None,
                cols,
                rows,
                snapshot: None,
            }),
        }
    }

    /// Service-backed tab?
    #[must_use]
    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    /// Grid size in cells for a live tab (cols, rows).
    #[must_use]
    pub fn dims(&self) -> (u16, u16) {
        if let Some(live) = &self.live {
            if let Some(snapshot) = &live.snapshot {
                return (snapshot.cols, snapshot.rows);
            }
            return (live.cols, live.rows);
        }
        (120, 34)
    }

    pub fn finish_connecting(&mut self) {
        self.status = ConnStatus::Connected;
        self.lines = session_lines(&self.profile);
        self.input.clear();
        self.cursor = 0;
        self.hist_pos = None;
    }

    /// Replace the editable line (used when pasting a snippet).
    pub fn set_input(&mut self, text: &str) {
        self.input = sanitize_paste(text);
        self.cursor = self.input.len();
        self.hist_pos = None;
    }

    pub fn insert_text(&mut self, text: &str) {
        let clean = sanitize_paste(text);
        if clean.is_empty() {
            return;
        }
        self.input.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let prev = prev_boundary(&self.input, self.cursor);
        self.input.replace_range(prev..self.cursor, "");
        self.cursor = prev;
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.input.len() {
            return;
        }
        let next = next_boundary(&self.input, self.cursor);
        self.input.replace_range(self.cursor..next, "");
    }

    pub fn move_left(&mut self) {
        self.cursor = prev_boundary(&self.input, self.cursor);
    }

    pub fn move_right(&mut self) {
        self.cursor = next_boundary(&self.input, self.cursor);
    }

    pub fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let next = match self.hist_pos {
            None => {
                self.draft.clone_from(&self.input);
                Some(self.history.len() - 1)
            }
            Some(0) => Some(0),
            Some(i) => Some(i - 1),
        };
        if let Some(i) = next {
            self.hist_pos = Some(i);
            self.input.clone_from(&self.history[i]);
            self.cursor = self.input.len();
        }
    }

    pub fn history_next(&mut self) {
        let Some(i) = self.hist_pos else { return };
        if i + 1 < self.history.len() {
            self.hist_pos = Some(i + 1);
            self.input.clone_from(&self.history[i + 1]);
        } else {
            self.hist_pos = None;
            self.input.clone_from(&self.draft);
        }
        self.cursor = self.input.len();
    }

    /// Ctrl+C: abandon the current line and print a fresh prompt.
    pub fn interrupt(&mut self) {
        let mut line = echo_line(&self.profile, &self.input);
        line.push(Run::new("^C", Tone::Yellow));
        self.lines.push(line);
        self.input.clear();
        self.cursor = 0;
        self.hist_pos = None;
    }

    /// Enter: echo the prompt line, run the demo shell command and clear the input.
    pub fn submit(&mut self) -> Outcome {
        let cmd = self.input.trim().to_owned();
        self.hist_pos = None;
        self.input.clear();
        self.cursor = 0;
        if cmd == "clear" {
            self.lines.clear();
            return Outcome::Continue;
        }
        if !cmd.is_empty() && self.history.last().map(String::as_str) != Some(cmd.as_str()) {
            self.history.push(cmd.clone());
        }
        self.lines.push(echo_line(&self.profile, &cmd));
        if cmd.is_empty() {
            return Outcome::Continue;
        }
        if cmd == "exit" || cmd == "logout" {
            self.lines.push(vec![Run::new("logout", Tone::Dim)]);
            return Outcome::CloseTab;
        }
        let output = output_for(&self.profile, &cmd);
        self.lines.extend(output);
        Outcome::Continue
    }

    /// Run a command typed elsewhere (snippet Run); returns the outcome like Enter.
    pub fn run_command(&mut self, command: &str) -> Outcome {
        self.set_input(command);
        self.submit()
    }

    /// Everything a "Copy" should put on the clipboard: completed lines plus the prompt line.
    #[must_use]
    pub fn visible_text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            for run in line {
                out.push_str(&run.text);
            }
            out.push('\n');
        }
        if self.status == ConnStatus::Connected {
            out.push_str(&self.prompt_text());
            out.push_str(&self.input);
            out.push('\n');
        }
        out
    }

    #[must_use]
    pub fn prompt_text(&self) -> String {
        format!("{}@{}:~$ ", self.profile.username, self.profile.label)
    }
}

fn sanitize_paste(text: &str) -> String {
    text.chars()
        .filter(|&c| c != '\n' && c != '\r' && c != '\t')
        .collect::<String>()
        .chars()
        .filter(|&c| !c.is_control())
        .collect()
}

fn prev_boundary(s: &str, i: usize) -> usize {
    s[..i.min(s.len())]
        .char_indices()
        .next_back()
        .map_or(0, |(idx, _)| idx)
}

fn next_boundary(s: &str, i: usize) -> usize {
    let i = i.min(s.len());
    s[i..].chars().next().map_or(s.len(), |c| i + c.len_utf8())
}

#[must_use]
pub fn prompt_runs(profile: &SessionProfile) -> Line {
    vec![
        Run::bold(
            format!("{}@{}", profile.username, profile.label),
            Tone::Green,
        ),
        Run::new(":", Tone::Dim),
        Run::new("~", Tone::Cyan),
        Run::new("$ ", Tone::Default),
    ]
}

#[must_use]
pub fn echo_line(profile: &SessionProfile, cmd: &str) -> Line {
    let mut line = prompt_runs(profile);
    if !cmd.is_empty() {
        line.push(Run::new(cmd, Tone::White));
    }
    line
}

fn blank() -> Line {
    vec![Run::new(" ", Tone::Default)]
}

fn text_line(text: &str) -> Line {
    vec![Run::new(text, Tone::Default)]
}

/// Pre-baked session transcript for a freshly connected tab.
#[must_use]
pub fn session_lines(profile: &SessionProfile) -> Vec<Line> {
    match profile.label.as_str() {
        "prod-web-01" => prod_web_lines(profile),
        "prod-db-primary" => prod_db_lines(profile),
        "staging-api" => staging_lines(profile),
        _ => {
            let mut lines = vec![
                vec![
                    Run::bold(format!("Connected to {}", profile.label), Tone::White),
                    Run::new(format!("  ·  {}", profile.target_full()), Tone::Dim),
                ],
                vec![Run::new(
                    "Last login: Wed Dec 24 21:08:44 2026 from 10.24.0.4",
                    Tone::Dim,
                )],
                blank(),
            ];
            if profile.label == "bastion-eu" {
                lines.push(echo_line(profile, "uptime"));
                lines.extend(uptime_output());
                lines.push(blank());
            }
            lines
        }
    }
}

fn prod_web_lines(p: &SessionProfile) -> Vec<Line> {
    let mut lines: Vec<Line> = vec![
        vec![Run::bold(
            "Welcome to Ubuntu 24.04.1 LTS (GNU/Linux 6.8.0-51-generic x86_64)",
            Tone::White,
        )],
        blank(),
        vec![
            Run::new(" * ", Tone::Green),
            Run::bold("Documentation:", Tone::Default),
            Run::new("  https://help.ubuntu.com", Tone::Dim),
        ],
        vec![
            Run::new(" * ", Tone::Green),
            Run::bold("Management:", Tone::Default),
            Run::new("     https://landscape.canonical.com", Tone::Dim),
        ],
        vec![
            Run::new(" * ", Tone::Green),
            Run::bold("Support:", Tone::Default),
            Run::new("        https://ubuntu.com/pro", Tone::Dim),
        ],
        blank(),
        vec![
            Run::new("  System load:  ", Tone::Green),
            Run::new("0.08", Tone::Default),
            Run::new("              Processes:             ", Tone::Green),
            Run::new("214", Tone::Default),
        ],
        vec![
            Run::new("  Usage of /:   ", Tone::Green),
            Run::new("62.4% of 78.9GB", Tone::Yellow),
            Run::new("   Users logged in:       ", Tone::Green),
            Run::new("1", Tone::Default),
        ],
        vec![
            Run::new("  Memory usage: ", Tone::Green),
            Run::new("41%", Tone::Default),
            Run::new("               IPv4 address for eth0: ", Tone::Green),
            Run::new("10.24.8.11", Tone::Cyan),
        ],
        vec![
            Run::new("  Swap usage:   ", Tone::Green),
            Run::new("0%", Tone::Default),
        ],
        blank(),
        vec![Run::new(
            "Last login: Thu Dec 24 22:10:14 2026 from 10.24.0.4",
            Tone::Dim,
        )],
    ];
    lines.push(echo_line(p, "uptime"));
    lines.extend(uptime_output());
    lines.push(echo_line(p, "df -h /"));
    lines.extend(df_root());
    lines.push(echo_line(p, "docker ps"));
    lines.extend(docker_ps());
    lines.push(echo_line(p, "ls"));
    lines.extend(ls_output());
    lines.push(echo_line(p, "systemctl is-active nginx"));
    lines.push(vec![Run::new("active", Tone::Green)]);
    lines
}

fn prod_db_lines(p: &SessionProfile) -> Vec<Line> {
    let mut lines: Vec<Line> = vec![
        vec![Run::bold(
            "PostgreSQL 16.4 on x86_64-pc-linux-gnu",
            Tone::White,
        )],
        vec![Run::new(
            "Host 10.24.9.20:2222  ·  primary  ·  1 replica streaming",
            Tone::Dim,
        )],
        blank(),
    ];
    lines.push(echo_line(p, "pg_lsclusters"));
    lines.push(vec![Run::bold(
        "Ver Cluster Port Status Owner    Data directory",
        Tone::Dim,
    )]);
    lines.push(vec![
        Run::new("16  main    5432 ", Tone::Default),
        Run::new("online", Tone::Green),
        Run::new(" postgres /var/lib/postgresql/16/main", Tone::Default),
    ]);
    lines.push(echo_line(p, "psql -c \"select count(*) from orders;\""));
    lines.push(vec![Run::bold("  count", Tone::Dim)]);
    lines.push(vec![Run::new("---------", Tone::Dim)]);
    lines.push(vec![Run::new("  1842093", Tone::White)]);
    lines.push(vec![Run::new("(1 row)", Tone::Dim)]);
    lines.push(blank());
    lines.push(echo_line(p, "systemctl is-active postgresql"));
    lines.push(vec![Run::new("active", Tone::Green)]);
    lines
}

fn staging_lines(p: &SessionProfile) -> Vec<Line> {
    let mut lines: Vec<Line> = vec![
        vec![Run::bold(
            "Welcome to staging-api (Ubuntu 24.04.1 LTS)",
            Tone::White,
        )],
        vec![Run::new(
            "Last login: Wed Dec 24 09:41:02 2026 from 10.24.0.4",
            Tone::Dim,
        )],
        blank(),
    ];
    lines.push(echo_line(p, "docker compose ps"));
    lines.push(vec![Run::bold("NAME         STATUS     PORTS", Tone::Dim)]);
    lines.push(vec![
        Run::new("api          ", Tone::White),
        Run::new("running", Tone::Green),
        Run::new("    0.0.0.0:8080->8080/tcp", Tone::Default),
    ]);
    lines.push(vec![
        Run::new("worker       ", Tone::White),
        Run::new("running", Tone::Green),
    ]);
    lines.push(vec![
        Run::new("redis        ", Tone::White),
        Run::new("running", Tone::Green),
        Run::new("    127.0.0.1:6379->6379/tcp", Tone::Default),
    ]);
    lines
}

fn uptime_output() -> Vec<Line> {
    vec![vec![
        Run::new(" 14:32:07", Tone::Cyan),
        Run::new(" up ", Tone::Dim),
        Run::new("42 days,  3:17", Tone::White),
        Run::new(",  2 users,  load average: ", Tone::Dim),
        Run::new("0.08, 0.11, 0.09", Tone::Default),
    ]]
}

fn df_root() -> Vec<Line> {
    let bold_dim = |s: &str| Run::bold(s, Tone::Dim);
    vec![
        vec![bold_dim("Filesystem      Size  Used Avail Use% Mounted on")],
        vec![
            Run::new("/dev/sda1        79G   49G   26G ", Tone::Default),
            Run::new("62%", Tone::Yellow),
            Run::new(" /", Tone::Default),
        ],
        vec![Run::new(
            "tmpfs           3.9G     0  3.9G   0% /dev/shm",
            Tone::Default,
        )],
        vec![
            Run::new("/dev/sdb1       197G  112G   76G ", Tone::Default),
            Run::new("60%", Tone::Yellow),
            Run::new(" /var/lib/docker", Tone::Default),
        ],
    ]
}

fn docker_ps() -> Vec<Line> {
    let row = |name: &str, status: &str, ports: &str| -> Line {
        let mut line = vec![
            Run::bold(format!("{name:<13}"), Tone::White),
            Run::new(format!("{status:<13}"), Tone::Green),
        ];
        if !ports.is_empty() {
            line.push(Run::new(ports.to_owned(), Tone::Dim));
        }
        line
    };
    vec![
        vec![Run::bold("NAMES        STATUS       PORTS", Tone::Dim)],
        row(
            "edge-proxy",
            "Up 42 days",
            "0.0.0.0:80->80/tcp, 0.0.0.0:443->443/tcp",
        ),
        row("api-blue", "Up 6 days", "127.0.0.1:8081->8080/tcp"),
        row("api-green", "Up 2 hours", "127.0.0.1:8082->8080/tcp"),
        row("worker-jobs", "Up 6 days", ""),
    ]
}

fn ls_output() -> Vec<Line> {
    let dirs = |names: &[&str]| -> Vec<Run> {
        let mut runs = Vec::new();
        for name in names {
            runs.push(Run::bold(format!("{name}/"), Tone::Cyan));
            runs.push(Run::new("  ", Tone::Default));
        }
        runs
    };
    let mut first = dirs(&["logs", "releases", "scripts", "tmp"]);
    first.push(Run::new("backup-2026-12-24.tar.gz", Tone::Default));
    let second = vec![
        Run::new("deploy.sh", Tone::Default),
        Run::new("  ", Tone::Default),
        Run::new("docker-compose.yml", Tone::Default),
        Run::new("  ", Tone::Default),
        Run::new("nginx.conf", Tone::Default),
        Run::new("  ", Tone::Default),
        Run::new("notes.md", Tone::Default),
    ];
    vec![first, second]
}

fn table_line(left: &str, right: &str) -> Line {
    vec![
        Run::bold(format!("{left:<16}"), Tone::Dim),
        Run::new(right.to_owned(), Tone::Dim),
    ]
}

/// Canned response for a demo command. `help` and `history` are handled in `output_for`.
fn output_for(profile: &SessionProfile, cmd: &str) -> Vec<Line> {
    let lower = cmd.to_ascii_lowercase();
    let head = lower.split_whitespace().next().unwrap_or("");
    match head {
        "ls" => ls_output(),
        "pwd" => vec![text_line(&profile.home)],
        "whoami" => vec![text_line(&profile.username)],
        "hostname" => vec![text_line(&profile.label)],
        "uptime" => uptime_output(),
        "date" => vec![vec![Run::new(
            "Fri 25 Dec 2026 14:32:07 UTC",
            Tone::Default,
        )]],
        "df" => df_root(),
        "help" => vec![
            vec![Run::bold("Demo shell commands", Tone::White)],
            vec![Run::new(
                "  ls  pwd  whoami  hostname  uptime  date  df -h  docker ps  history  clear  exit",
                Tone::Default,
            )],
            vec![Run::new("  systemctl is-active <unit>", Tone::Default)],
            blank(),
            vec![
                Run::new("Ctrl+Shift+C", Tone::Yellow),
                Run::new(" copies the buffer  ·  ", Tone::Dim),
                Run::new("Ctrl+Shift+V", Tone::Yellow),
                Run::new(" pastes", Tone::Dim),
            ],
            vec![
                Run::new("Ctrl+C", Tone::Yellow),
                Run::new(" cancels the line  ·  ", Tone::Dim),
                Run::new("Ctrl+L", Tone::Yellow),
                Run::new(" clears the screen", Tone::Dim),
            ],
        ],
        "history" => history_output(cmd),
        "docker" if lower.starts_with("docker ps") => docker_ps(),
        "du" if lower.starts_with("du -xh") => vec![
            vec![
                Run::new("4.1G\t", Tone::Yellow),
                Run::new("/var/lib/docker", Tone::Default),
            ],
            vec![
                Run::new("1.2G\t", Tone::Yellow),
                Run::new("/var/log", Tone::Default),
            ],
            vec![
                Run::new("612M\t", Tone::Yellow),
                Run::new("/home/deploy/releases", Tone::Default),
            ],
            vec![
                Run::new("188M\t", Tone::Yellow),
                Run::new("/usr", Tone::Default),
            ],
            vec![
                Run::new("24M\t", Tone::Yellow),
                Run::new("/etc", Tone::Default),
            ],
        ],
        "who" if lower.starts_with("who;") => vec![
            vec![Run::new(
                "deploy   pts/0        2026-12-25 14:02 (10.24.0.4)",
                Tone::Default,
            )],
            vec![Run::new(
                "deploy   pts/1        2026-12-25 14:28 (10.24.0.4)",
                Tone::Default,
            )],
            vec![Run::new(
                "LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=812,fd=3))",
                Tone::Dim,
            )],
        ],
        "sudo" if lower.starts_with("sudo tail -f /var/log/nginx/error.log") => vec![
            vec![Run::new(
                "2026/12/25 14:31:52 [warn] 812#812: upstream api-blue response time 1.82s",
                Tone::Yellow,
            )],
            vec![Run::new(
                "2026/12/25 14:31:58 [error] 812#812: *4821 connect() failed (111) while connecting to upstream",
                Tone::Red,
            )],
            vec![Run::new("(demo stream paused after 2 lines)", Tone::Faint)],
        ],
        "sudo" if lower.starts_with("sudo systemctl restart rustyterm-api") => vec![
            vec![
                Run::new("● ", Tone::Green),
                Run::bold("rustyterm-api.service", Tone::White),
                Run::new(" - RustyTerm API", Tone::Dim),
            ],
            vec![Run::new(
                "     Loaded: loaded (/etc/systemd/system/rustyterm-api.service; enabled)",
                Tone::Dim,
            )],
            vec![
                Run::new("     Active: ", Tone::Dim),
                Run::new("active (running)", Tone::Green),
                Run::new(" since Fri 2026-12-25 14:32:09 UTC; 12ms ago", Tone::Dim),
            ],
            vec![Run::new("active", Tone::Green)],
        ],
        "sudo"
            if lower.contains("journalctl -u rustyterm-api")
                || lower.starts_with("journalctl -u rustyterm-api") =>
        {
            vec![
                vec![
                    Run::new(
                        "Dec 25 14:30:41 prod-web-01 rustyterm-api[2141]: ",
                        Tone::Dim,
                    ),
                    Run::new("GET /health 200 2ms", Tone::Default),
                ],
                vec![
                    Run::new(
                        "Dec 25 14:31:02 prod-web-01 rustyterm-api[2141]: ",
                        Tone::Dim,
                    ),
                    Run::new("GET /v1/hosts 200 14ms", Tone::Default),
                ],
                vec![
                    Run::new(
                        "Dec 25 14:31:44 prod-web-01 rustyterm-api[2141]: ",
                        Tone::Dim,
                    ),
                    Run::new("POST /v1/sessions 201 38ms", Tone::Default),
                ],
                vec![
                    Run::new("Dec 25 14:32:09 prod-web-01 systemd[1]: ", Tone::Dim),
                    Run::new("Started RustyTerm API.", Tone::Green),
                ],
            ]
        }
        "echo" if lower.starts_with("echo | openssl") => vec![
            vec![Run::new(
                "notBefore=Dec 14 09:12:00 2026 GMT",
                Tone::Default,
            )],
            vec![Run::new("notAfter=Mar 14 09:12:00 2027 GMT", Tone::Default)],
        ],
        "systemctl" => {
            let active = cmd.split_whitespace().nth(2).unwrap_or("");
            if lower.starts_with("systemctl is-active") {
                if active == "nginx"
                    || active == "postgresql"
                    || active == "ssh"
                    || active == "rustyterm-api"
                {
                    vec![vec![Run::new("active", Tone::Green)]]
                } else {
                    vec![vec![Run::new("inactive", Tone::Yellow)]]
                }
            } else {
                vec![vec![Run::new(
                    format!("Unknown operation for systemctl in the demo shell: {cmd}"),
                    Tone::Red,
                )]]
            }
        }
        "pg_lsclusters" => prod_db_lines(profile).into_iter().skip(4).take(2).collect(),
        "psql" => prod_db_lines(profile).into_iter().skip(7).take(4).collect(),
        _ => vec![vec![
            Run::new(format!("zsh: command not found: {head}"), Tone::Red),
            Run::new("  ·  type ", Tone::Dim),
            Run::new("help", Tone::Yellow),
            Run::new(" for demo commands", Tone::Dim),
        ]],
    }
}

fn history_output(_cmd: &str) -> Vec<Line> {
    vec![
        table_line("  1", "uptime"),
        table_line("  2", "df -h /"),
        table_line("  3", "docker ps"),
        table_line("  4", "ls"),
        table_line("  5", "systemctl is-active nginx"),
    ]
}
