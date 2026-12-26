//! Input validation, normalization and import/export natural keys.

use crate::error::{CoreError, CoreResult};
use crate::model::{ForwardKind, HostInput, PortForwardInput};

/// Maximum length for display labels and names.
pub const MAX_NAME_LEN: usize = 200;
/// Maximum hostname length accepted by DNS (including a trailing dot is not supported).
pub const MAX_HOSTNAME_LEN: usize = 253;
/// Maximum username length in practice.
pub const MAX_USERNAME_LEN: usize = 128;
/// Maximum snippet/command size accepted locally.
pub const MAX_SNIPPET_LEN: usize = 64 * 1024;

/// Normalizes a hostname for comparisons: trims whitespace and lowercases ASCII.
#[must_use]
pub fn normalize_hostname(hostname: &str) -> String {
    hostname.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// Validates and normalizes a hostname (without interpreting it as a URL).
///
/// Supports DNS names, IPv4 and bracketed/unbracketed IPv6 literals.
pub fn validate_hostname(hostname: &str) -> CoreResult<String> {
    let trimmed = hostname.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidInput("hostname is required".into()));
    }
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    if unbracketed.is_empty() || unbracketed.len() > MAX_HOSTNAME_LEN {
        return Err(CoreError::InvalidInput(format!(
            "hostname must be 1..={MAX_HOSTNAME_LEN} characters"
        )));
    }
    if unbracketed
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\' | '@' | '?' | '#'))
    {
        return Err(CoreError::InvalidInput(
            "hostname contains characters that are not allowed in a host name".into(),
        ));
    }
    Ok(unbracketed.to_owned())
}

/// Validates a TCP port (1..=65535).
pub fn validate_port(port: u16) -> CoreResult<u16> {
    if port == 0 {
        return Err(CoreError::InvalidInput(
            "port must be between 1 and 65535".into(),
        ));
    }
    Ok(port)
}

/// Validates a non-empty DNS label or host alias used for a bind/target host.
pub fn validate_forward_host(host: &str) -> CoreResult<String> {
    let trimmed = host.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_HOSTNAME_LEN {
        return Err(CoreError::InvalidInput(
            "binding/target host must be a non-empty hostname or IP".into(),
        ));
    }
    if trimmed
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\' | '@'))
    {
        return Err(CoreError::InvalidInput(
            "binding/target host contains invalid characters".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates an SSH username.
pub fn validate_username(username: &str) -> CoreResult<String> {
    let trimmed = username.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_USERNAME_LEN {
        return Err(CoreError::InvalidInput(format!(
            "username must be 1..={MAX_USERNAME_LEN} characters"
        )));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(CoreError::InvalidInput(
            "username cannot contain whitespace or control characters".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates a display name (label, group, snippet, key or forwarding rule).
pub fn validate_name(field: &str, value: &str) -> CoreResult<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidInput(format!("{field} is required")));
    }
    if trimmed.chars().count() > MAX_NAME_LEN {
        return Err(CoreError::InvalidInput(format!(
            "{field} must be at most {MAX_NAME_LEN} characters"
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(CoreError::InvalidInput(format!(
            "{field} cannot contain control characters"
        )));
    }
    Ok(trimmed.to_owned())
}

/// Normalizes a host for storage, applying defaults and validation.
///
/// An empty label falls back to `user@host`; tags are trimmed, de-duplicated
/// case-insensitively and sorted for deterministic output.
pub fn normalize_host_input(mut input: HostInput) -> CoreResult<HostInput> {
    input.hostname = validate_hostname(&input.hostname)?;
    input.port = validate_port(input.port)?;
    input.username = validate_username(&input.username)?;
    input.label = if input.label.trim().is_empty() {
        format!("{}@{}", input.username, input.hostname)
    } else {
        validate_name("label", &input.label)?
    };
    if input.notes.chars().count() > 16_384 {
        return Err(CoreError::InvalidInput(
            "notes must be at most 16384 characters".into(),
        ));
    }
    let mut tags = Vec::new();
    for tag in input.tags {
        let tag = tag
            .trim()
            .trim_start_matches('#')
            .trim()
            .to_ascii_lowercase();
        if tag.is_empty() || tag.chars().count() > 48 || tag.chars().any(char::is_control) {
            return Err(CoreError::InvalidInput(
                "each tag must be 1..=48 printable characters".into(),
            ));
        }
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    tags.sort();
    input.tags = tags;
    Ok(input)
}

/// Natural key for a host: normalized hostname, port and username.
///
/// Labels are display metadata and are deliberately excluded so renaming a host
/// locally does not create a duplicate on the next import.
#[must_use]
pub fn host_natural_key(hostname: &str, port: u16, username: &str) -> String {
    format!(
        "{}|{}|{}",
        normalize_hostname(hostname),
        port,
        username.trim().to_ascii_lowercase()
    )
}

/// Natural key for a host domain object or input.
#[must_use]
pub fn host_key_of(host: &HostInput) -> String {
    host_natural_key(&host.hostname, host.port, &host.username)
}

/// Natural key for a snippet (case-insensitive name).
#[must_use]
pub fn snippet_natural_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// Natural key for a trusted host key.
#[must_use]
pub fn known_host_natural_key(hostname: &str, port: u16, key_type: &str) -> String {
    format!(
        "{}|{}|{}",
        normalize_hostname(hostname),
        port,
        key_type.trim()
    )
}

/// Natural key for a group (case-insensitive name).
#[must_use]
pub fn group_natural_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// Validates and normalizes a snippet input.
pub fn validate_snippet(
    name: &str,
    command: &str,
    description: &str,
) -> CoreResult<(String, String, String)> {
    let name = validate_name("snippet name", name)?;
    let command = command.trim_end_matches(['\r', '\n']).to_owned();
    if command.trim().is_empty() {
        return Err(CoreError::InvalidInput(
            "snippet command is required".into(),
        ));
    }
    if command.len() > MAX_SNIPPET_LEN {
        return Err(CoreError::InvalidInput(format!(
            "snippet command must be at most {MAX_SNIPPET_LEN} bytes"
        )));
    }
    let description = description.trim().to_owned();
    if description.chars().count() > 2_000 {
        return Err(CoreError::InvalidInput(
            "snippet description must be at most 2000 characters".into(),
        ));
    }
    Ok((name, command, description))
}

/// Validates and normalizes a port-forwarding rule.
pub fn normalize_port_forward_input(mut input: PortForwardInput) -> CoreResult<PortForwardInput> {
    input.bind_host = validate_forward_host(&input.bind_host)?;
    input.bind_port = validate_port(input.bind_port)?;
    input.name = if input.name.trim().is_empty() {
        format!("{}:{}", input.bind_host, input.bind_port)
    } else {
        validate_name("forward name", &input.name)?
    };
    match input.kind {
        ForwardKind::Local | ForwardKind::Remote => {
            let target = input.target_host.as_deref().ok_or_else(|| {
                CoreError::InvalidInput(
                    "target host is required for local/remote forwarding".into(),
                )
            })?;
            input.target_host = Some(validate_forward_host(target)?);
            let port = input.target_port.ok_or_else(|| {
                CoreError::InvalidInput(
                    "target port is required for local/remote forwarding".into(),
                )
            })?;
            input.target_port = Some(validate_port(port)?);
        }
        ForwardKind::Dynamic => {
            // A dynamic (SOCKS) forward has no fixed target; reject stale targets
            // instead of silently storing misleading data.
            if input.target_host.is_some() || input.target_port.is_some() {
                return Err(CoreError::InvalidInput(
                    "dynamic forwarding does not take a target host or port".into(),
                ));
            }
        }
    }
    Ok(input)
}

/// Validates a numeric port from text, returning a clear error for invalid input.
pub fn parse_port(text: &str) -> CoreResult<u16> {
    let parsed: u16 = text
        .trim()
        .parse()
        .map_err(|_| CoreError::InvalidInput("port must be a number between 1 and 65535".into()))?;
    validate_port(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AuthMethod, HostInput};

    fn host(hostname: &str, port: u16, username: &str) -> HostInput {
        HostInput {
            label: String::new(),
            hostname: hostname.into(),
            port,
            username: username.into(),
            auth_method: AuthMethod::Password,
            key_id: None,
            group_id: None,
            tags: vec![],
            favorite: false,
            notes: String::new(),
        }
    }

    #[test]
    fn host_normalization_applies_defaults_and_tags() {
        let normalized = normalize_host_input(HostInput {
            tags: vec![" Prod ".into(), "#prod".into(), "web".into()],
            ..host(" Example.COM ", 22, " deploy ")
        })
        .expect("valid host");
        assert_eq!(normalized.hostname, "Example.COM");
        assert_eq!(normalized.label, "deploy@Example.COM");
        assert_eq!(normalized.tags, vec!["prod", "web"]);
    }

    #[test]
    fn natural_keys_are_case_insensitive_and_exclude_labels() {
        let a = host("Example.COM", 22, "Deploy");
        let b = HostInput {
            label: "renamed".into(),
            ..host("example.com", 22, "deploy")
        };
        assert_eq!(host_key_of(&a), host_key_of(&b));
        assert_eq!(host_key_of(&a), "example.com|22|deploy");
    }

    #[test]
    fn rejects_bad_hostnames_and_ports() {
        assert!(validate_hostname("   ").is_err());
        assert!(validate_hostname("a b").is_err());
        assert!(validate_hostname("user@host").is_err());
        assert!(validate_port(0).is_err());
        assert_eq!(validate_hostname("[::1]").unwrap(), "::1");
    }

    #[test]
    fn dynamic_forward_rejects_target() {
        let input = PortForwardInput {
            host_id: crate::new_id(),
            name: "socks".into(),
            kind: ForwardKind::Dynamic,
            bind_host: "127.0.0.1".into(),
            bind_port: 1080,
            target_host: Some("example.com".into()),
            target_port: Some(80),
            auto_start: false,
        };
        assert!(normalize_port_forward_input(input).is_err());
    }

    #[test]
    fn local_forward_requires_target() {
        let input = PortForwardInput {
            host_id: crate::new_id(),
            name: "db".into(),
            kind: ForwardKind::Local,
            bind_host: "127.0.0.1".into(),
            bind_port: 15432,
            target_host: None,
            target_port: Some(5432),
            auto_start: false,
        };
        assert!(normalize_port_forward_input(input).is_err());
    }
}
