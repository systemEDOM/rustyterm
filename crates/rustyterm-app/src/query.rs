//! Host search and filter ordering shared by the sidebar and command palette.

use rustyterm_core::{Group, Host};
use uuid::Uuid;

/// Filters and orders hosts for display.
///
/// - Empty query returns every host, favorites first, then label A→Z.
/// - Tokens are AND-ed. Each token matches label, display address
///   (`user@host:port`), hostname, username, tag or group name
///   (case-insensitive substring).
/// - `tag:<value>` restricts to a tag and `group:<value>` restricts to a group
///   name (prefixes are case-insensitive).
#[must_use]
pub fn filter_hosts(hosts: &[Host], groups: &[Group], query: &str) -> Vec<Uuid> {
    let group_name = |group_id: Option<Uuid>| -> Option<&str> {
        group_id.and_then(|id| groups.iter().find(|g| g.id == id).map(|g| g.name.as_str()))
    };
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();

    let mut matched: Vec<&Host> = hosts
        .iter()
        .filter(|host| {
            let label = host.label.to_lowercase();
            let hostname = host.hostname.to_lowercase();
            let username = host.username.to_lowercase();
            let address = format!("{username}@{hostname}:{}", host.port);
            let gname = group_name(host.group_id).map(str::to_lowercase);
            tokens.iter().all(|token| {
                if let Some(tag) = token.strip_prefix("tag:") {
                    !tag.is_empty() && host.tags.iter().any(|t| t.to_lowercase().contains(tag))
                } else if let Some(group) = token.strip_prefix("group:") {
                    !group.is_empty() && gname.as_deref().is_some_and(|g| g.contains(group))
                } else {
                    label.contains(token)
                        || hostname.contains(token)
                        || address.contains(token)
                        || username.contains(token)
                        || gname.as_deref().is_some_and(|g| g.contains(token))
                        || host.tags.iter().any(|t| t.to_lowercase().contains(token))
                }
            })
        })
        .collect();

    matched.sort_by(|a, b| {
        b.favorite
            .cmp(&a.favorite)
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    matched.into_iter().map(|host| host.id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustyterm_core::{AuthMethod, new_id, now_millis};

    fn host(
        label: &str,
        hostname: &str,
        username: &str,
        favorite: bool,
        group: Option<Uuid>,
    ) -> Host {
        Host {
            id: new_id(),
            label: label.into(),
            hostname: hostname.into(),
            port: 22,
            username: username.into(),
            auth_method: AuthMethod::Password,
            key_id: None,
            group_id: group,
            tags: vec!["prod".into()],
            favorite,
            notes: String::new(),
            created_at: now_millis(),
            updated_at: now_millis(),
        }
    }

    #[test]
    fn empty_query_orders_favorites_then_label() {
        let g = Group {
            id: new_id(),
            name: "Web".into(),
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
        };
        let a = host("alpha", "alpha.example.test", "deploy", false, Some(g.id));
        let b = host("Beta", "beta.example.test", "ops", true, None);
        let c = host("gamma", "gamma.example.test", "root", false, None);
        let all = vec![a.clone(), b.clone(), c.clone()];
        let ids = filter_hosts(&all, std::slice::from_ref(&g), "  ");
        assert_eq!(ids, vec![b.id, a.id, c.id]);
        assert!(filter_hosts(&[], &[], "x").is_empty());
    }

    #[test]
    fn tokens_and_prefixes_filter_case_insensitively() {
        let g = Group {
            id: new_id(),
            name: "Production".into(),
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
        };
        let web = host("web-01", "10.0.0.5", "deploy", false, Some(g.id));
        let db = host("db-01", "db.example.test", "postgres", false, None);
        let hosts = vec![web.clone(), db.clone()];
        assert_eq!(
            filter_hosts(&hosts, std::slice::from_ref(&g), "WEB"),
            vec![web.id]
        );
        assert_eq!(
            filter_hosts(&hosts, std::slice::from_ref(&g), "deploy@10.0.0.5"),
            vec![web.id]
        );
        assert_eq!(
            filter_hosts(
                &hosts,
                std::slice::from_ref(&g),
                "tag:prod group:production"
            ),
            vec![web.id]
        );
        assert_eq!(
            filter_hosts(&hosts, std::slice::from_ref(&g), "tag:prod postgres"),
            vec![db.id]
        );
        assert!(filter_hosts(&hosts, &[g], "tag:staging").is_empty());
    }
}
