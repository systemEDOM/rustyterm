//! Basic, safe importer for user-selected OpenSSH client config files (v0.2).
//!
//! The parser never touches the filesystem or `~/.ssh`: callers pass bytes from
//! a file the user explicitly picked. `IdentityFile` paths are recorded as hints
//! only and private keys are never opened or imported. Wildcards, `Match`,
//! `Include`, forwarding directives and `ProxyJump` are skipped and reported.

use rustyterm_core::{
    AuthMethod, HostInput, normalize_host_input, validate_hostname, validate_name,
    validate_username,
};
use thiserror::Error;

/// Hard cap for a config file accepted from the UI (1 MiB).
pub const MAX_OPENSSH_CONFIG_BYTES: usize = 1024 * 1024;
/// Hard cap on candidate hosts produced from one file.
pub const MAX_OPENSSH_HOSTS: usize = 2_000;
/// Hard cap on skipped entries retained for the preview.
pub const MAX_OPENSSH_SKIPPED: usize = 500;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum OpenSshError {
    #[error("config file is too large (limit {MAX_OPENSSH_CONFIG_BYTES} bytes)")]
    TooLarge,
    #[error("config file is not valid UTF-8 text")]
    InvalidUtf8,
}

/// A validated candidate host parsed from one concrete `Host` alias.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenSshHost {
    /// The alias from the `Host` line; used as the default label.
    pub alias: String,
    pub input: HostInput,
    /// Value of `IdentityFile`, kept only as an informational hint. The file is never opened.
    pub identity_file_hint: Option<String>,
    /// 1-based line of the `Host` declaration.
    pub source_line: usize,
}

/// Something the basic importer deliberately did not import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenSshSkip {
    pub line: usize,
    pub detail: String,
}

/// Result of parsing an OpenSSH config.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenSshImport {
    pub hosts: Vec<OpenSshHost>,
    pub skipped: Vec<OpenSshSkip>,
    /// True when some skipped entries were omitted because the report cap was reached.
    pub skipped_truncated: bool,
    /// True when the candidate host cap stopped parsing further Host blocks.
    pub hosts_truncated: bool,
}

/// Parses raw bytes from a user-selected file, enforcing size and UTF-8 limits.
pub fn parse_openssh_config_bytes(bytes: &[u8]) -> Result<OpenSshImport, OpenSshError> {
    if bytes.len() > MAX_OPENSSH_CONFIG_BYTES {
        return Err(OpenSshError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| OpenSshError::InvalidUtf8)?;
    Ok(parse_openssh_config(text))
}

/// Parses OpenSSH client config text into concrete host candidates.
///
/// Rules (see `docs/data-formats.md` §8):
/// - `Host` blocks with concrete aliases produce candidates. Aliases containing
///   `*` or `?` (including `Host *`) are skipped.
/// - `HostName` defaults to the alias; `User` is required; `Port` defaults to 22.
/// - First value wins inside a block for `HostName`, `User`, `Port` and `IdentityFile`.
/// - `Match` blocks and their directives are skipped until the next `Host`.
/// - `Include`, `ProxyJump`, forwarding directives and unknown directives are
///   skipped and reported; they are never executed or followed.
#[must_use]
pub fn parse_openssh_config(text: &str) -> OpenSshImport {
    let mut out = OpenSshImport::default();
    let mut block: Option<Block> = None;
    let mut in_match = false;

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = strip_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        let Some((keyword, value)) = split_directive(line) else {
            if !in_match {
                push_skip(&mut out, line_no, "unrecognized line".to_owned());
            }
            continue;
        };
        let keyword_lower = keyword.to_ascii_lowercase();

        if keyword_lower == "host" {
            in_match = false;
            if let Some(finished) = block.take() {
                finish_block(finished, &mut out);
            }
            let aliases = split_arguments(value);
            if aliases.is_empty() {
                push_skip(&mut out, line_no, "`Host` has no alias".to_owned());
                block = None;
                continue;
            }
            block = Some(Block {
                aliases: expand_aliases(&aliases),
                source_line: line_no,
                hostname: None,
                user: None,
                port: None,
                port_invalid: false,
                identity_file: None,
            });
            continue;
        }

        if keyword_lower == "match" {
            if let Some(finished) = block.take() {
                finish_block(finished, &mut out);
            }
            in_match = true;
            push_skip(
                &mut out,
                line_no,
                "`Match` blocks are not supported by the basic importer".to_owned(),
            );
            continue;
        }

        if in_match {
            // Conditional block: report the first skipped line only so imports
            // remain readable instead of emitting one entry per directive.
            continue;
        }

        let Some(current) = block.as_mut() else {
            // Global directives before any Host block are not applied to concrete
            // hosts by the basic importer; report them so nothing is silent.
            push_skip(
                &mut out,
                line_no,
                format!("global directive `{keyword}` before any concrete Host was ignored"),
            );
            continue;
        };

        match keyword_lower.as_str() {
            "hostname" => {
                if current.hostname.is_none() {
                    current.hostname = Some(unquote(value).to_owned());
                }
            }
            "user" => {
                if current.user.is_none() {
                    current.user = Some(unquote(value).to_owned());
                }
            }
            "port" => {
                if current.port.is_none() && !current.port_invalid {
                    match value.trim().parse::<u16>() {
                        Ok(port) if port > 0 => current.port = Some(port),
                        _ => {
                            current.port_invalid = true;
                            push_skip(
                                &mut out,
                                line_no,
                                format!("invalid `Port` value `{}`", value.trim()),
                            );
                        }
                    }
                }
            }
            "identityfile" => {
                if current.identity_file.is_none() {
                    let v = unquote(value).trim();
                    if !v.is_empty() {
                        current.identity_file = Some(v.to_owned());
                    }
                }
            }
            "include" | "proxyjump" | "localforward" | "remoteforward" | "dynamicforward"
            | "proxycommand" => {
                push_skip(
                    &mut out,
                    line_no,
                    format!("`{keyword}` is not supported by the basic importer"),
                );
            }
            _ => {
                // Known-but-unneeded OpenSSH options (ForwardAgent, IdentitiesOnly,
                // ServerAliveInterval, ...) are reported without failing the import.
                push_skip(
                    &mut out,
                    line_no,
                    format!("directive `{keyword}` is not imported"),
                );
            }
        }
    }

    if let Some(finished) = block.take() {
        finish_block(finished, &mut out);
    }
    out
}

#[derive(Default)]
struct Block {
    aliases: Vec<AliasEntry>,
    source_line: usize,
    hostname: Option<String>,
    user: Option<String>,
    port: Option<u16>,
    port_invalid: bool,
    identity_file: Option<String>,
}

enum AliasEntry {
    Concrete(String),
    Pattern(String),
}

fn expand_aliases(aliases: &[String]) -> Vec<AliasEntry> {
    aliases
        .iter()
        .map(|alias| {
            let alias = unquote(alias).trim();
            if alias.contains('*') || alias.contains('?') || alias.starts_with('!') {
                AliasEntry::Pattern(alias.to_owned())
            } else {
                AliasEntry::Concrete(alias.to_owned())
            }
        })
        .collect()
}

fn finish_block(block: Block, out: &mut OpenSshImport) {
    let Block {
        aliases,
        source_line,
        hostname,
        user,
        port,
        port_invalid,
        identity_file,
    } = block;

    let mut concrete = Vec::new();
    let mut patterns = Vec::new();
    for alias in aliases {
        match alias {
            AliasEntry::Concrete(name) if !name.is_empty() => concrete.push(name),
            AliasEntry::Concrete(_) => {}
            AliasEntry::Pattern(pattern) => patterns.push(pattern),
        }
    }
    for pattern in &patterns {
        push_skip(
            out,
            source_line,
            format!("pattern alias `{pattern}` is not supported by the basic importer"),
        );
    }
    if concrete.is_empty() {
        if patterns.is_empty() {
            push_skip(out, source_line, "`Host` has no aliases".to_owned());
        }
        return;
    }
    if port_invalid {
        push_skip(
            out,
            source_line,
            "Host block skipped because its `Port` value is invalid".to_owned(),
        );
        return;
    }
    let Some(user_raw) = user else {
        push_skip(
            out,
            source_line,
            "Host block skipped because it has no `User` directive".to_owned(),
        );
        return;
    };
    let user = match validate_username(unquote(&user_raw)) {
        Ok(user) => user,
        Err(err) => {
            push_skip(out, source_line, format!("Host block skipped: {err}"));
            return;
        }
    };
    let port = port.unwrap_or(22);

    for alias in concrete {
        if out.hosts.len() >= MAX_OPENSSH_HOSTS {
            out.hosts_truncated = true;
            push_skip(
                out,
                source_line,
                format!(
                    "candidate host limit ({MAX_OPENSSH_HOSTS}) reached; remaining hosts skipped"
                ),
            );
            break;
        }
        let label = match validate_name("label", &alias) {
            Ok(label) => label,
            Err(err) => {
                push_skip(out, source_line, format!("alias `{alias}` skipped: {err}"));
                continue;
            }
        };
        let hostname_raw = hostname.as_deref().unwrap_or(&alias);
        let hostname = match validate_hostname(hostname_raw) {
            Ok(hostname) => hostname,
            Err(err) => {
                push_skip(out, source_line, format!("alias `{alias}` skipped: {err}"));
                continue;
            }
        };
        let input = HostInput {
            label,
            hostname,
            port,
            username: user.clone(),
            auth_method: AuthMethod::Password,
            key_id: None,
            group_id: None,
            tags: Vec::new(),
            favorite: false,
            notes: String::new(),
        };
        match normalize_host_input(input) {
            Ok(input) => out.hosts.push(OpenSshHost {
                alias,
                input,
                identity_file_hint: identity_file.clone(),
                source_line,
            }),
            Err(err) => push_skip(out, source_line, format!("alias `{alias}` skipped: {err}")),
        }
    }
}

fn push_skip(out: &mut OpenSshImport, line: usize, detail: String) {
    if out.skipped.len() < MAX_OPENSSH_SKIPPED {
        out.skipped.push(OpenSshSkip { line, detail });
    } else {
        out.skipped_truncated = true;
    }
}

fn strip_comment(line: &str) -> &str {
    // OpenSSH comments start with `#` at the start of a token. Comments only
    // drop text; nothing in the value is ever executed.
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_ws = true;
    for (i, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double && prev_ws => return &line[..i],
            _ => {}
        }
        prev_ws = ch.is_whitespace();
    }
    line
}

fn split_directive(line: &str) -> Option<(&str, &str)> {
    let mut split_at = None;
    let mut in_single = false;
    let mut in_double = false;
    for (i, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '=' | ' ' | '\t' if !in_single && !in_double => {
                split_at = Some((i, ch));
                break;
            }
            _ => {}
        }
    }
    let (i, _) = split_at?;
    let keyword = line[..i].trim();
    if keyword.is_empty() {
        return None;
    }
    let rest = &line[i + 1..];
    let rest = rest.trim_start_matches([' ', '\t']);
    let value = rest
        .strip_prefix('=')
        .map_or(rest, |after| after.trim_start_matches([' ', '\t']));
    Some((keyword, value))
}

fn split_arguments(value: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    for ch in value.chars() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

fn unquote(value: &str) -> &str {
    let v = value.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = v.strip_prefix(quote).and_then(|s| s.strip_suffix(quote)) {
            return inner;
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
# global defaults
ServerAliveInterval 30

Host prod web
    HostName prod.example.test
    User deploy
    Port 2222
    IdentityFile ~/.ssh/id_prod # hint only

Host bastion
    HostName bastion.example.test
    User ops
    ProxyJump jump.example.test

Host *
    User ignored

Host broken
    HostName broken.example.test

Host badport
    HostName bad.example.test
    User root
    Port 99999

Match host prod
    User other

Host after-match
    HostName after.example.test
    User release
    Port=2200
"#;

    #[test]
    fn parses_concrete_hosts_and_reports_skips() {
        let parsed = parse_openssh_config(SAMPLE);
        let aliases: Vec<_> = parsed.hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(aliases, vec!["prod", "web", "bastion", "after-match"]);
        let prod = &parsed.hosts[0];
        assert_eq!(prod.input.label, "prod");
        assert_eq!(prod.input.hostname, "prod.example.test");
        assert_eq!(prod.input.username, "deploy");
        assert_eq!(prod.input.port, 2222);
        assert_eq!(prod.input.auth_method, AuthMethod::Password);
        assert_eq!(prod.identity_file_hint.as_deref(), Some("~/.ssh/id_prod"));
        let web = &parsed.hosts[1];
        assert_eq!(web.input.label, "web");
        assert_eq!(web.input.hostname, "prod.example.test");
        let bastion = &parsed.hosts[2];
        assert_eq!(bastion.identity_file_hint, None);
        let after = &parsed.hosts[3];
        assert_eq!(after.input.port, 2200, "Port=value syntax works");
        assert_eq!(after.input.hostname, "after.example.test");

        let details: Vec<_> = parsed.skipped.iter().map(|s| s.detail.as_str()).collect();
        assert!(details.iter().any(|d| d.contains("ServerAliveInterval")));
        assert!(details.iter().any(|d| d.contains("ProxyJump")));
        assert!(
            details
                .iter()
                .any(|d| d.contains("Host block skipped because it has no `User`"))
        );
        assert!(details.iter().any(|d| d.contains("pattern alias `*`")));
        assert!(details.iter().any(|d| d.contains("Port")));
        assert!(details.iter().any(|d| d.contains("`Match`")));
        assert!(!details.iter().any(|d| d.contains("after-match")));
    }

    #[test]
    fn hostname_defaults_to_concrete_alias_and_quotes_are_unwrapped() {
        let parsed =
            parse_openssh_config("Host \"my-box\"\n  User = \"ada\"\n  HostName = 10.0.0.5\n");
        assert_eq!(parsed.hosts.len(), 1);
        let host = &parsed.hosts[0];
        assert_eq!(host.input.label, "my-box");
        assert_eq!(host.input.hostname, "10.0.0.5");
        assert_eq!(host.input.username, "ada");

        let defaulted = parse_openssh_config("Host box.example.test\n User ada\n");
        assert_eq!(defaulted.hosts[0].input.hostname, "box.example.test");
    }

    #[test]
    fn unsafe_or_invalid_values_are_skipped_not_executed() {
        let parsed = parse_openssh_config(
            "Host bad\n HostName bad host\n User ada\n\nHost baduser\n HostName ok.example.test\n User bad user\n",
        );
        assert!(parsed.hosts.is_empty());
        assert!(
            parsed
                .skipped
                .iter()
                .any(|s| s.detail.contains("alias `bad`"))
        );
        assert!(
            parsed
                .skipped
                .iter()
                .any(|s| s.detail.contains("Host block skipped"))
        );
    }

    #[test]
    fn byte_limits_and_utf8_are_enforced() {
        assert_eq!(
            parse_openssh_config_bytes(&vec![b'a'; MAX_OPENSSH_CONFIG_BYTES + 1]),
            Err(OpenSshError::TooLarge)
        );
        assert_eq!(
            parse_openssh_config_bytes(&[0xff, 0xfe]),
            Err(OpenSshError::InvalidUtf8)
        );
        assert!(parse_openssh_config_bytes(b"Host a\n HostName a.test\n User u\n").is_ok());
    }

    #[test]
    fn global_directives_never_leak_into_hosts() {
        let parsed = parse_openssh_config("User global\nHost a\n HostName a.test\n User local\n");
        assert_eq!(parsed.hosts[0].input.username, "local");
        assert!(
            parsed
                .skipped
                .iter()
                .any(|s| s.detail.contains("global directive `User`"))
        );
    }
}
