//! State transitions for overlays, SFTP and import/export.
//!
//! Every method here is a pure in-memory demo operation on `AppState`: no I/O, no crypto, no
//! secrets. UI event handlers call these methods; tests call the same methods (or simulate the
//! corresponding clicks and keys).

use rune::{LiveRegion, TextEdit, Tx};
use rustyterm_core::{
    AuthMethod, ForwardKind, Group, Host, KnownHost, PortForward, Snippet, SshKey, new_id,
    now_millis,
};
use uuid::Uuid;

use crate::model::{
    FileEntry, FileKind, ImportPreviewCounts, forward_route, fps, kind_for_name, synth_fingerprint,
};
use crate::state::*;
use crate::terminal::ConnStatus;

// =============================================================================================
// Host editor
// =============================================================================================

impl AppState {
    /// Copy a short label (fingerprint, path) to the clipboard and remember it for terminal paste.
    pub fn copy_labeled(&mut self, text: &str, toast: &str, tx: &mut Tx) {
        if text.is_empty() {
            return;
        }
        self.clip = text.to_owned();
        tx.copy(text.to_owned());
        self.push_toast(ToastKind::Success, toast.to_owned());
    }

    /// Copy a fingerprint from a host-key dialog.
    pub fn copy_fingerprint(&mut self, tx: &mut Tx) {
        let fp = self.hostkey.fingerprint.clone();
        self.copy_labeled(&fp, "Fingerprint copied", tx);
    }

    /// Sidebar row click: open or focus the host's session, or raise host-key verification.
    pub fn open_host_click(&mut self, host_id: Uuid, return_key: &str, tx: &mut Tx) {
        match self.open_host(host_id, return_key) {
            OpenResult::Existing(tab) => {
                self.focus_initialized = true;
                tx.focus(format!("term-{tab}"), false);
            }
            OpenResult::Connecting(_)
            | OpenResult::Verify
            | OpenResult::Missing
            | OpenResult::Failed => {}
        }
    }
}

impl AppState {
    pub fn host_validate(&mut self) -> bool {
        let mut errors = HostErrors::default();
        let label = self.host_form.label.text.trim();
        let hostname = self.host_form.hostname.text.trim();
        let port = self.host_form.port.text.trim();
        let username = self.host_form.username.text.trim();
        if label.is_empty() {
            errors.label = Some("Give this host a label.");
        }
        if hostname.is_empty() {
            errors.hostname = Some("Enter a hostname or IP address.");
        } else if hostname.chars().any(char::is_whitespace) {
            errors.hostname = Some("Hostnames can't contain spaces.");
        }
        if port.is_empty() || port.parse::<u16>().ok().filter(|p| *p > 0).is_none() {
            errors.port = Some("Use a port between 1 and 65535.");
        }
        if username.is_empty() {
            errors.username = Some("Enter the SSH username.");
        }
        if self.host_form.auth == AuthMethod::Key && self.host_form.key_id.is_none() {
            errors.key = Some("Choose a key, or generate one in the keychain.");
        }
        let ok = !errors.any();
        self.host_form.errors = errors;
        ok
    }

    fn host_persist(&mut self) -> Uuid {
        let form = &self.host_form;
        let label = form.label.text.trim().to_owned();
        let hostname = form.hostname.text.trim().to_owned();
        let port = form.port.text.trim().parse::<u16>().unwrap_or(22);
        let username = form.username.text.trim().to_owned();
        let notes = form.notes.text.trim().to_owned();
        let tags: Vec<String> = form
            .tags
            .text
            .split(',')
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .collect();
        let auth_method = form.auth;
        let key_id = if auth_method == AuthMethod::Key {
            form.key_id
        } else {
            None
        };
        let group_id = form.group_id;
        let favorite = form.favorite;
        let editing = form.editing;
        let stamp = now_millis();

        if let Some(id) = editing
            && let Some(host) = self.data.hosts.iter_mut().find(|h| h.id == id)
        {
            host.label = label;
            host.hostname = hostname;
            host.port = port;
            host.username = username;
            host.auth_method = auth_method;
            host.key_id = key_id;
            host.group_id = group_id;
            host.tags = tags;
            host.favorite = favorite;
            host.notes = notes;
            host.updated_at = stamp;
            return id;
        }
        let id = new_id();
        self.data.hosts.push(Host {
            id,
            label,
            hostname,
            port,
            username,
            auth_method,
            key_id,
            group_id,
            tags,
            favorite,
            notes,
            created_at: stamp,
            updated_at: stamp,
        });
        id
    }

    /// Save the host form. When `connect` is set, the new or updated host is opened right away
    /// (which may raise host-key verification for a host RustyTerm has not seen before).
    pub fn host_save(&mut self, connect: bool, tx: &mut Tx) {
        if self.is_live() {
            self.live_host_save(connect, tx);
            return;
        }
        if !self.host_validate() {
            tx.announce("Check the highlighted host fields.", LiveRegion::Assertive);
            return;
        }
        let id = self.host_persist();
        self.push_toast(ToastKind::Success, "Host saved");
        self.host_form.confirm_delete = false;
        self.host_form.new_group.replace_text("");
        self.host_form.group_error = None;
        self.overlay = Overlay::None;
        if connect {
            let return_key = self.focus_return_key();
            if let OpenResult::Existing(tab) = self.open_host(id, &return_key) {
                tx.focus(format!("term-{tab}"), true);
            }
        }
    }

    pub fn host_select_auth(&mut self, auth: AuthMethod) {
        self.host_form.auth = auth;
        self.host_form.errors.key = None;
    }

    pub fn host_select_key(&mut self, id: Uuid) {
        self.host_form.key_id = Some(id);
        self.host_form.errors.key = None;
    }

    pub fn host_select_group(&mut self, id: Option<Uuid>) {
        self.host_form.group_id = id;
    }

    /// Validate the inline new-group field against the current snapshot: trimmed non-empty,
    /// case-insensitive duplicate check, and the same length/control-character rules the vault
    /// applies through `rustyterm_core::validate_name`. On failure sets `group_error`.
    pub(crate) fn host_new_group_name(&mut self) -> Option<String> {
        let name = self.host_form.new_group.text.trim().to_owned();
        if name.is_empty() {
            self.host_form.group_error = Some("Enter a group name.".into());
            return None;
        }
        let key = name.to_lowercase();
        if self
            .data
            .groups
            .iter()
            .any(|g| g.name.trim().to_lowercase() == key)
        {
            self.host_form.group_error = Some(format!("A group named \"{name}\" already exists."));
            return None;
        }
        match rustyterm_core::validate_name("group name", &name) {
            Ok(name) => Some(name),
            Err(_) => {
                self.host_form.group_error =
                    Some(if name.chars().count() > rustyterm_core::MAX_NAME_LEN {
                        format!(
                            "Group names can be at most {} characters.",
                            rustyterm_core::MAX_NAME_LEN
                        )
                    } else {
                        "Group names can't contain control characters.".into()
                    });
                None
            }
        }
    }

    /// Create a group from the inline field in the host editor's Organization section and select
    /// it for the host. Live mode delegates to `live_host_add_group`; demo appends to the
    /// in-memory data. Other host form fields (including a typed password) are left untouched.
    pub fn host_add_group(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_host_add_group(tx);
            return;
        }
        self.host_form.group_error = None;
        let Some(name) = self.host_new_group_name() else {
            if let Some(err) = self.host_form.group_error.clone() {
                tx.announce(err, LiveRegion::Assertive);
            }
            return;
        };
        let stamp = now_millis();
        let sort_order = self
            .data
            .groups
            .iter()
            .map(|g| g.sort_order)
            .max()
            .map_or(0, |max| max + 1);
        let group = Group {
            id: new_id(),
            name: name.clone(),
            sort_order,
            created_at: stamp,
            updated_at: stamp,
        };
        self.data.groups.push(group.clone());
        self.host_form.group_id = Some(group.id);
        self.host_form.new_group.replace_text("");
        self.host_form.group_error = None;
        self.push_toast(ToastKind::Success, "Group added and selected");
        tx.announce(
            format!("Group {name} added and selected"),
            LiveRegion::Polite,
        );
    }

    pub fn host_toggle_favorite(&mut self) {
        self.host_form.favorite = !self.host_form.favorite;
    }

    pub fn host_ask_delete(&mut self) {
        if self.host_form.editing.is_some() {
            self.host_form.confirm_delete = true;
        }
    }

    pub fn host_cancel_delete(&mut self) {
        self.host_form.confirm_delete = false;
    }

    pub fn host_delete(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_host_delete(tx);
            return;
        }
        let Some(id) = self.host_form.editing else {
            return;
        };
        self.data.hosts.retain(|h| h.id != id);
        self.data.forwards.retain(|f| f.host_id != id);
        self.fwd_running
            .retain(|fid| self.data.forwards.iter().any(|f| f.id == *fid));
        self.close_tabs_for_host_pub(id);
        self.host_form.confirm_delete = false;
        self.overlay = Overlay::None;
        self.push_toast(ToastKind::Success, "Host deleted");
        let active = self.focused_tab().or(self.active_tab);
        if let Some(tab) = active {
            tx.focus(format!("term-{tab}"), false);
        }
    }

    /// Close every tab bound to a host (used when the host is deleted).
    pub fn close_tabs_for_host_pub(&mut self, host_id: Uuid) {
        if self.is_live() {
            // `delete_host` already closes service panes; closing again is harmless and also
            // covers callers that remove tabs without the service.
            let panes: Vec<Uuid> = self
                .tabs
                .iter()
                .filter(|t| t.profile.host_id == Some(host_id))
                .filter_map(|t| t.live.as_ref().and_then(|live| live.pane_id))
                .collect();
            if let Some(service) = self.live_service() {
                for pane_id in panes {
                    let _ = service.close_pane(pane_id);
                }
            }
        }
        self.tabs.retain(|t| t.profile.host_id != Some(host_id));
        if self
            .split_tab
            .is_some_and(|s| !self.tabs.iter().any(|t| t.id == s))
        {
            self.split_tab = None;
        }
        if self
            .active_tab
            .is_some_and(|a| !self.tabs.iter().any(|t| t.id == a))
        {
            self.active_tab = self.tabs.first().map(|t| t.id);
        }
        let focused = self.focused_tab();
        self.focused_terminal = focused;
    }

    pub fn toggle_sidebar_favorite(&mut self, host_id: Uuid) {
        if self.is_live() {
            self.live_toggle_favorite(host_id);
            return;
        }
        if let Some(host) = self.data.hosts.iter_mut().find(|h| h.id == host_id) {
            host.favorite = !host.favorite;
        }
    }
}

// =============================================================================================
// Keychain
// =============================================================================================

impl AppState {
    pub fn key_select(&mut self, id: Uuid) {
        self.keychain.selected = Some(id);
        self.keychain.form = KeyForm::None;
        self.keychain.name_error = None;
        self.keychain.action_error = None;
        self.keychain.confirm_remove = false;
    }

    pub fn key_form_start(&mut self, form: KeyForm) {
        self.keychain.form = form;
        self.keychain.name.replace_text("");
        self.keychain.passphrase.replace_text("");
        self.keychain.key_text.replace_text("");
        self.keychain.name_error = None;
        self.keychain.action_error = None;
        self.keychain.confirm_remove = false;
        self.keychain.import_type = 0;
    }

    pub fn key_form_cancel(&mut self) {
        self.keychain.form = KeyForm::None;
        self.keychain.name_error = None;
        self.keychain.passphrase.replace_text("");
        self.keychain.key_text.replace_text("");
    }

    pub fn key_set_import_type(&mut self, idx: usize) {
        self.keychain.import_type = idx.min(1);
    }

    pub(crate) fn key_validate_name(&mut self) -> Option<String> {
        let name = self.keychain.name.text.trim().to_owned();
        if name.is_empty() {
            self.keychain.name_error = Some("Give this key a name.");
            return None;
        }
        if self
            .data
            .keys
            .iter()
            .any(|k| k.name.eq_ignore_ascii_case(&name))
        {
            self.keychain.name_error = Some("A key with this name already exists.");
            return None;
        }
        self.keychain.name_error = None;
        Some(name)
    }

    pub fn key_generate(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_key_generate(tx);
            return;
        }
        let Some(name) = self.key_validate_name() else {
            return;
        };
        let id = new_id();
        let fp = synth_fingerprint(&format!("generated:{name}:{}", now_millis()));
        let blob: String = fp.chars().skip(7).take(40).collect();
        let passphrase = !self.keychain.passphrase.text.is_empty();
        self.data.keys.push(SshKey {
            id,
            name: name.clone(),
            key_type: "ssh-ed25519".into(),
            fingerprint_sha256: fp,
            public_key: format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI{blob} {name}@rustyterm"),
            has_passphrase: passphrase,
            created_at: now_millis(),
            updated_at: now_millis(),
        });
        self.keychain.selected = Some(id);
        self.keychain.form = KeyForm::None;
        self.keychain.passphrase.replace_text("");
        self.push_toast(
            ToastKind::Success,
            format!("Ed25519 key “{name}” generated"),
        );
        tx.announce(format!("Key {name} generated"), LiveRegion::Polite);
    }

    pub fn key_import(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_key_import(tx);
            return;
        }
        let Some(name) = self.key_validate_name() else {
            return;
        };
        let id = new_id();
        let (key_type, prefix) = if self.keychain.import_type == 0 {
            ("ssh-ed25519", "AAAAC3NzaC1lZDI1NTE5AAAAI")
        } else {
            ("ssh-rsa", "AAAAB3NzaC1yc2EAAAADAQABAAABAQ")
        };
        let fp = synth_fingerprint(&format!("imported:{name}:{}", now_millis()));
        let blob: String = fp.chars().skip(7).take(40).collect();
        let passphrase = !self.keychain.passphrase.text.is_empty();
        self.data.keys.push(SshKey {
            id,
            name: name.clone(),
            key_type: key_type.into(),
            fingerprint_sha256: fp,
            public_key: format!("{key_type} {prefix}{blob} {name}@imported"),
            has_passphrase: passphrase,
            created_at: now_millis(),
            updated_at: now_millis(),
        });
        self.keychain.selected = Some(id);
        self.keychain.form = KeyForm::None;
        self.keychain.passphrase.replace_text("");
        self.push_toast(
            ToastKind::Success,
            format!("Key “{name}” imported into the vault"),
        );
        tx.announce(format!("Key {name} imported"), LiveRegion::Polite);
    }

    pub fn key_ask_remove(&mut self) {
        if self.keychain.selected.is_some() {
            self.keychain.confirm_remove = true;
            self.keychain.action_error = None;
        }
    }

    pub fn key_cancel_remove(&mut self) {
        self.keychain.confirm_remove = false;
    }

    pub fn key_remove(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_key_remove(tx);
            return;
        }
        let Some(id) = self.keychain.selected else {
            return;
        };
        let used_by: Vec<String> = self
            .data
            .hosts
            .iter()
            .filter(|h| h.key_id == Some(id))
            .map(|h| h.label.clone())
            .collect();
        if !used_by.is_empty() {
            self.keychain.confirm_remove = false;
            self.keychain.action_error = Some(format!(
                "Still used by {} host{}. Point them at another key first.",
                used_by.len(),
                if used_by.len() == 1 { "" } else { "s" }
            ));
            return;
        }
        let name = self
            .data
            .keys
            .iter()
            .find(|k| k.id == id)
            .map(|k| k.name.clone())
            .unwrap_or_default();
        self.data.keys.retain(|k| k.id != id);
        self.keychain.selected = self.data.keys.first().map(|k| k.id);
        self.keychain.confirm_remove = false;
        self.keychain.action_error = None;
        self.push_toast(ToastKind::Success, format!("Key “{name}” removed"));
        tx.announce(format!("Key {name} removed"), LiveRegion::Polite);
    }

    pub fn copy_public_key(&mut self, key_id: Uuid, tx: &mut Tx) {
        if self.is_live() {
            self.live_copy_public_key(key_id, tx);
            return;
        }
        let Some(key) = self.data.keys.iter().find(|k| k.id == key_id) else {
            return;
        };
        let text = key.public_key.clone();
        let name = key.name.clone();
        self.clip = text.clone();
        tx.copy(text);
        self.push_toast(ToastKind::Success, format!("Public key “{name}” copied"));
    }
}

// =============================================================================================
// Known hosts
// =============================================================================================

impl AppState {
    pub fn known_ask_delete(&mut self, id: Uuid) {
        self.known.delete = Some(id);
    }

    pub fn known_cancel_delete(&mut self) {
        self.known.delete = None;
    }

    pub fn known_confirm_delete(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_known_delete(tx);
            return;
        }
        let Some(id) = self.known.delete.take() else {
            return;
        };
        let target = self
            .data
            .known_hosts
            .iter()
            .find(|k| k.id == id)
            .map(|k| format!("{}:{}", k.hostname, k.port))
            .unwrap_or_default();
        self.data.known_hosts.retain(|k| k.id != id);
        self.push_toast(
            ToastKind::Success,
            format!("Removed trusted key for {target}"),
        );
        tx.announce("Trusted host key removed", LiveRegion::Polite);
    }
}

// =============================================================================================
// Snippets
// =============================================================================================

impl AppState {
    pub fn snippet_load(&mut self, id: Uuid) {
        let Some(s) = self.data.snippets.iter().find(|s| s.id == id) else {
            return;
        };
        self.snippets.editing_id = Some(id);
        self.snippets.name = TextEdit::new(s.name.clone());
        self.snippets.command = TextEdit::new(s.command.clone());
        self.snippets.description = TextEdit::new(s.description.clone());
        self.snippets.error = None;
        self.snippets.confirm_delete = false;
        self.snippets.run_confirm = false;
        self.snippets.action_error = None;
    }

    pub fn snippet_new(&mut self) {
        self.snippets.editing_id = None;
        self.snippets.name.replace_text("");
        self.snippets.command.replace_text("");
        self.snippets.description.replace_text("");
        self.snippets.error = None;
        self.snippets.confirm_delete = false;
        self.snippets.run_confirm = false;
        self.snippets.action_error = None;
    }

    pub fn snippet_save(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_snippet_save(tx);
            return;
        }
        let name = self.snippets.name.text.trim().to_owned();
        let command = self.snippets.command.text.trim_end().to_owned();
        let description = self.snippets.description.text.trim().to_owned();
        if name.is_empty() {
            self.snippets.error = Some("Give this snippet a name.");
            tx.announce("Snippet name is required.", LiveRegion::Assertive);
            return;
        }
        if command.trim().is_empty() {
            self.snippets.error = Some("Add the command this snippet should run.");
            tx.announce("Snippet command is required.", LiveRegion::Assertive);
            return;
        }
        let stamp = now_millis();
        let id = if let Some(id) = self.snippets.editing_id {
            if let Some(s) = self.data.snippets.iter_mut().find(|s| s.id == id) {
                s.name = name;
                s.command = command;
                s.description = description;
                s.updated_at = stamp;
                id
            } else {
                let id = new_id();
                self.data.snippets.push(Snippet {
                    id,
                    name,
                    command,
                    description,
                    created_at: stamp,
                    updated_at: stamp,
                });
                id
            }
        } else {
            let id = new_id();
            self.data.snippets.push(Snippet {
                id,
                name,
                command,
                description,
                created_at: stamp,
                updated_at: stamp,
            });
            id
        };
        self.snippets.editing_id = Some(id);
        self.snippets.error = None;
        self.snippets.confirm_delete = false;
        self.push_toast(ToastKind::Success, "Snippet saved");
    }

    pub fn snippet_ask_delete(&mut self) {
        if self.snippets.editing_id.is_some() {
            self.snippets.confirm_delete = true;
        }
    }

    pub fn snippet_cancel_delete(&mut self) {
        self.snippets.confirm_delete = false;
    }

    pub fn snippet_confirm_delete(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_snippet_confirm_delete(tx);
            return;
        }
        let Some(id) = self.snippets.editing_id else {
            return;
        };
        self.data.snippets.retain(|s| s.id != id);
        self.snippets.confirm_delete = false;
        if let Some(next) = self.data.snippets.first().map(|s| s.id) {
            self.snippet_load(next);
        } else {
            self.snippet_new();
        }
        self.push_toast(ToastKind::Success, "Snippet deleted");
        tx.announce("Snippet deleted", LiveRegion::Polite);
    }

    fn connected_focused_tab(&self) -> Option<usize> {
        let id = self.focused_tab()?;
        self.tab(id)
            .filter(|t| t.status == ConnStatus::Connected)
            .map(|t| t.id)
    }

    pub fn snippet_paste(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_snippet_paste(tx);
            return;
        }
        let Some(tab_id) = self.connected_focused_tab() else {
            self.snippets.action_error =
                Some("Connect to a host before pasting into a terminal.".into());
            return;
        };
        let command = self.snippets.command.text.clone();
        if command.trim().is_empty() {
            self.snippets.error = Some("Add the command this snippet should run.");
            return;
        }
        let clean: String = command
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .collect();
        if let Some(tab) = self.tab_mut(tab_id) {
            tab.set_input(clean.trim());
        }
        self.view = MainView::Terminal;
        self.focus_initialized = true;
        self.overlay = Overlay::None;
        self.push_toast(ToastKind::Info, "Snippet pasted — press Enter to run");
        tx.focus(format!("term-{tab_id}"), true);
    }

    pub fn snippet_ask_run(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_snippet_ask_run(tx);
            return;
        }
        if self.connected_focused_tab().is_none() {
            self.snippets.action_error = Some("Connect to a host before running snippets.".into());
            return;
        }
        if self.snippets.command.text.trim().is_empty() {
            self.snippets.error = Some("Add the command this snippet should run.");
            return;
        }
        self.snippets.action_error = None;
        self.snippets.run_confirm = true;
        let _ = tx;
    }

    pub fn snippet_cancel_run(&mut self) {
        self.snippets.run_confirm = false;
    }

    pub fn snippet_confirm_run(&mut self, tx: &mut Tx) {
        let command = self.snippets.command.text.clone();
        self.snippets.run_confirm = false;
        self.overlay = Overlay::None;
        self.view = MainView::Terminal;
        if !self.run_in_focused_terminal(&command, tx) {
            if self.is_live() {
                self.push_toast(
                    ToastKind::Danger,
                    "Couldn't run the snippet — connect to a terminal first",
                );
            } else {
                self.push_toast(ToastKind::Info, "Connect to a host before running snippets");
            }
        }
    }
}

// =============================================================================================
// Port forwarding
// =============================================================================================

impl AppState {
    pub fn fwd_is_running(&self, id: Uuid) -> bool {
        self.fwd_running.contains(&id)
    }

    pub fn fwd_active_count(&self) -> usize {
        self.data
            .forwards
            .iter()
            .filter(|f| self.fwd_running.contains(&f.id))
            .count()
    }

    pub fn fwd_new(&mut self) {
        let mut form = ForwardState {
            form_open: true,
            ..ForwardState::default()
        };
        form.host_id = self.data.hosts.first().map(|h| h.id);
        self.fwd = form;
    }

    pub fn fwd_edit(&mut self, id: Uuid) {
        let Some(f) = self.data.forwards.iter().find(|f| f.id == id).cloned() else {
            return;
        };
        self.fwd = ForwardState {
            form_open: true,
            editing_id: Some(id),
            name: TextEdit::new(f.name),
            kind: f.kind,
            bind_host: TextEdit::new(f.bind_host),
            bind_port: TextEdit::new(f.bind_port.to_string()),
            target_host: TextEdit::new(f.target_host.unwrap_or_default()),
            target_port: TextEdit::new(f.target_port.map(|p| p.to_string()).unwrap_or_default()),
            host_id: Some(f.host_id),
            auto_start: f.auto_start,
            errors: FwdErrors::default(),
            confirm_delete: false,
        };
    }

    pub fn fwd_cancel_form(&mut self) {
        self.fwd.form_open = false;
        self.fwd.editing_id = None;
        self.fwd.errors = FwdErrors::default();
        self.fwd.confirm_delete = false;
    }

    pub fn fwd_select_kind(&mut self, kind: ForwardKind) {
        self.fwd.kind = kind;
        self.fwd.errors.target_host = None;
        self.fwd.errors.target_port = None;
    }

    pub fn fwd_select_host(&mut self, host_id: Uuid) {
        self.fwd.host_id = Some(host_id);
        self.fwd.errors.host = None;
    }

    pub(crate) fn fwd_validate(&mut self) -> bool {
        let mut e = FwdErrors::default();
        let name = self.fwd.name.text.trim();
        let bind_host = self.fwd.bind_host.text.trim();
        if name.is_empty() {
            e.name = Some("Name this rule.");
        }
        if bind_host.is_empty() {
            e.bind_host = Some("Enter a bind address.");
        }
        if self
            .fwd
            .bind_port
            .text
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
            .is_none()
        {
            e.bind_port = Some("1–65535");
        }
        if self.fwd.kind != ForwardKind::Dynamic {
            let target_host = self.fwd.target_host.text.trim();
            if target_host.is_empty() {
                e.target_host = Some("Enter the destination host.");
            }
            if self
                .fwd
                .target_port
                .text
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .is_none()
            {
                e.target_port = Some("1–65535");
            }
        }
        if self.fwd.host_id.is_none()
            || self
                .fwd
                .host_id
                .is_some_and(|id| !self.data.hosts.iter().any(|h| h.id == id))
        {
            e.host = Some("Choose the host that carries this tunnel.");
        }
        let ok = !e.any();
        self.fwd.errors = e;
        ok
    }

    pub fn fwd_save(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_fwd_save(tx);
            return;
        }
        if !self.fwd_validate() {
            tx.announce(
                "Check the highlighted forwarding fields.",
                LiveRegion::Assertive,
            );
            return;
        }
        let Some(host_id) = self.fwd.host_id else {
            return;
        };
        let dynamic = self.fwd.kind == ForwardKind::Dynamic;
        let name = self.fwd.name.text.trim().to_owned();
        let bind_host = self.fwd.bind_host.text.trim().to_owned();
        let bind_port = self.fwd.bind_port.text.trim().parse::<u16>().unwrap_or(0);
        let target_host = if dynamic {
            None
        } else {
            Some(self.fwd.target_host.text.trim().to_owned())
        };
        let target_port = if dynamic {
            None
        } else {
            self.fwd.target_port.text.trim().parse::<u16>().ok()
        };
        let auto_start = self.fwd.auto_start;
        let stamp = now_millis();
        if let Some(id) = self.fwd.editing_id {
            if let Some(f) = self.data.forwards.iter_mut().find(|f| f.id == id) {
                f.host_id = host_id;
                f.name = name;
                f.kind = self.fwd.kind.clone();
                f.bind_host = bind_host;
                f.bind_port = bind_port;
                f.target_host = target_host;
                f.target_port = target_port;
                f.auto_start = auto_start;
                f.updated_at = stamp;
            }
        } else {
            self.data.forwards.push(PortForward {
                id: new_id(),
                host_id,
                name,
                kind: self.fwd.kind.clone(),
                bind_host,
                bind_port,
                target_host,
                target_port,
                auto_start,
                created_at: stamp,
                updated_at: stamp,
            });
        }
        self.fwd.form_open = false;
        self.fwd.editing_id = None;
        self.fwd.errors = FwdErrors::default();
        self.fwd.confirm_delete = false;
        self.push_toast(ToastKind::Success, "Forward rule saved");
    }

    pub fn fwd_toggle(&mut self, id: Uuid, tx: &mut Tx) {
        if self.is_live() {
            self.live_fwd_toggle(id, tx);
            return;
        }
        let Some(f) = self.data.forwards.iter().find(|f| f.id == id).cloned() else {
            return;
        };
        let route = forward_route(&f);
        if let Some(pos) = self.fwd_running.iter().position(|x| *x == id) {
            self.fwd_running.remove(pos);
            self.push_toast(ToastKind::Info, format!("Forward stopped: {route}"));
        } else {
            self.fwd_running.push(id);
            self.push_toast(ToastKind::Success, format!("Forward started: {route}"));
        }
        let _ = tx;
    }

    pub fn fwd_toggle_auto(&mut self, id: Uuid) {
        if self.is_live() {
            self.live_fwd_toggle_auto(id);
            return;
        }
        if let Some(f) = self.data.forwards.iter_mut().find(|f| f.id == id) {
            f.auto_start = !f.auto_start;
        }
    }

    pub fn fwd_ask_delete(&mut self) {
        if self.fwd.editing_id.is_some() {
            self.fwd.confirm_delete = true;
        }
    }

    pub fn fwd_cancel_delete(&mut self) {
        self.fwd.confirm_delete = false;
    }

    pub fn fwd_confirm_delete(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_fwd_confirm_delete(tx);
            return;
        }
        let Some(id) = self.fwd.editing_id else {
            return;
        };
        self.data.forwards.retain(|f| f.id != id);
        self.fwd_running.retain(|x| *x != id);
        self.fwd.form_open = false;
        self.fwd.editing_id = None;
        self.fwd.confirm_delete = false;
        self.push_toast(ToastKind::Success, "Forward rule deleted");
        let _ = tx;
    }
}

// =============================================================================================
// Settings helpers
// =============================================================================================

impl AppState {
    /// Step the terminal font size within 11–17 pt in the demo (10–28 pt live policy bounds).
    pub fn step_term_font(&mut self, delta: f32) {
        let (lo, hi) = if self.is_live() {
            (10.0, 28.0)
        } else {
            (11.0, 17.0)
        };
        let next = (self.settings.term_px + delta).clamp(lo, hi);
        self.settings.term_px = next;
        self.settings_changed();
    }
}

// =============================================================================================
// Import / Export
// =============================================================================================

impl AppState {
    pub fn ie_switch_tab(&mut self, tab: IeTab) {
        self.ie.tab = tab;
        self.ie.export_errors = IeErrors::default();
        self.ie.import_error = None;
    }

    pub fn ie_set_export_plain(&mut self, plain: bool) {
        self.ie.export_plain = plain;
        self.ie.export_errors = IeErrors::default();
        if plain {
            self.ie.export_done = false;
        }
    }

    pub fn ie_toggle_export_ack(&mut self) {
        self.ie.export_ack = !self.ie.export_ack;
        self.ie.export_errors.ack = None;
    }

    pub fn ie_export_validate(&mut self) -> bool {
        let mut e = IeErrors::default();
        let name = self.ie.export_name.text.trim();
        if name.is_empty() {
            e.name = Some("Name the export file.");
        } else if !name.ends_with(".rustyterm") {
            e.name = Some("Export files end in .rustyterm.");
        }
        if self.ie.export_plain {
            if !self.ie.export_ack {
                e.ack = Some("Confirm that you understand the file will be readable.");
            }
        } else {
            let pw = self.ie.export_pw.text.as_str();
            if pw.chars().count() < 10 {
                e.pw = Some("Use at least 10 characters for the export password.");
            }
            if self.ie.export_pw2.text != pw || self.ie.export_pw2.text.is_empty() {
                e.confirm = Some("Passwords don't match.");
            }
        }
        let ok = !e.any();
        self.ie.export_errors = e;
        ok
    }

    pub fn ie_export_submit(&mut self, tx: &mut Tx) {
        if !self.ie_export_validate() {
            tx.announce(
                "Check the highlighted export fields.",
                LiveRegion::Assertive,
            );
            return;
        }
        self.ie.export_done = true;
        let msg = if self.ie.export_plain {
            "Plain-text export ready"
        } else {
            "Encrypted export ready"
        };
        self.push_toast(ToastKind::Success, msg);
    }

    pub fn ie_export_another(&mut self) {
        let tab = self.ie.tab;
        self.ie = ImportExportState {
            tab,
            ..ImportExportState::default()
        };
    }

    pub fn ie_choose_import_file(&mut self, file: ImportFile) {
        self.ie.import_file = file;
        self.ie.import_stage = ImportStage::Pick;
        self.ie.import_error = None;
        self.ie.import_done = None;
        self.ie.import_conflict_keep = false;
    }

    pub fn ie_import_preview(&mut self, tx: &mut Tx) {
        if self.ie.import_file == ImportFile::Encrypted {
            let pw = self.ie.import_pw.text.as_str();
            if pw.is_empty() {
                self.ie.import_error =
                    Some("Enter the export password to decrypt this file.".into());
                tx.announce("Export password is required.", LiveRegion::Assertive);
                return;
            }
            if pw == "wrong" {
                self.ie.import_error =
                    Some("That password didn't decrypt this file. Check it and try again.".into());
                tx.announce("Could not decrypt the export.", LiveRegion::Assertive);
                return;
            }
        }
        self.ie.import_error = None;
        self.ie.import_conflict_keep = false;
        self.ie.import_stage = ImportStage::Preview;
        self.ie.import_done = None;
    }

    pub fn ie_import_back(&mut self) {
        self.ie.import_stage = ImportStage::Pick;
        self.ie.import_done = None;
    }

    pub fn ie_toggle_conflict_keep(&mut self) {
        if self.ie.import_done.is_none() {
            self.ie.import_conflict_keep = !self.ie.import_conflict_keep;
        }
    }

    /// Confirm the demo import from the UI: applies changes and gives feedback.
    pub fn ie_import_confirm(&mut self, tx: &mut Tx) {
        if self.apply_demo_import() {
            self.push_toast(
                ToastKind::Success,
                "Import complete — 11 items applied, 1 trusted key kept",
            );
            tx.announce(
                "Import complete. Local trusted key was kept.",
                LiveRegion::Polite,
            );
        }
    }

    /// Apply the demo import: add new rows, replace the two overlapping ones, keep the local
    /// trusted key for `ci-runner-03`, and leave every local-only row untouched. Returns `false`
    /// when the host-key conflict is unresolved or the import already ran.
    pub fn apply_demo_import(&mut self) -> bool {
        if !self.ie.import_conflict_keep || self.ie.import_done.is_some() {
            return false;
        }
        let stamp = now_millis();
        let g_prod = self
            .data
            .groups
            .iter()
            .find(|g| g.name == "Production")
            .map(|g| g.id);
        let g_personal = self
            .data
            .groups
            .iter()
            .find(|g| g.name == "Personal")
            .map(|g| g.id);
        let k_prod = self
            .data
            .keys
            .iter()
            .find(|k| k.name == "prod-deploy")
            .map(|k| k.id);

        // New hosts from the export.
        if !self.data.hosts.iter().any(|h| h.label == "edge-cache-01") {
            self.data.hosts.push(Host {
                id: new_id(),
                label: "edge-cache-01".into(),
                hostname: "10.24.8.30".into(),
                port: 22,
                username: "edge".into(),
                auth_method: AuthMethod::Key,
                key_id: k_prod,
                group_id: g_prod,
                tags: vec!["cache".into(), "varnish".into()],
                favorite: false,
                notes: "Imported from laptop export.".into(),
                created_at: stamp,
                updated_at: stamp,
            });
        }
        if !self.data.hosts.iter().any(|h| h.label == "queue-worker-02") {
            self.data.hosts.push(Host {
                id: new_id(),
                label: "queue-worker-02".into(),
                hostname: "10.24.8.41".into(),
                port: 22,
                username: "worker".into(),
                auth_method: AuthMethod::Key,
                key_id: k_prod,
                group_id: g_prod,
                tags: vec!["queue".into(), "worker".into()],
                favorite: false,
                notes: "Imported from laptop export.".into(),
                created_at: stamp,
                updated_at: stamp,
            });
        }
        if !self.data.hosts.iter().any(|h| h.label == "dev-sandbox") {
            self.data.hosts.push(Host {
                id: new_id(),
                label: "dev-sandbox".into(),
                hostname: "192.168.56.10".into(),
                port: 22,
                username: "dev".into(),
                auth_method: AuthMethod::Password,
                key_id: None,
                group_id: g_personal,
                tags: vec!["sandbox".into()],
                favorite: false,
                notes: "Imported from laptop export.".into(),
                created_at: stamp,
                updated_at: stamp,
            });
        }
        // Replaced host.
        if let Some(h) = self
            .data
            .hosts
            .iter_mut()
            .find(|h| h.label == "staging-api")
        {
            h.notes =
                "Imported from laptop export. Runs the compose stack one release ahead.".into();
            h.updated_at = stamp;
        }

        // Keys (skip ops-ed25519: same name and fingerprint already present).
        for (name, key_type, fp, passphrase, comment) in [
            (
                "laptop-ed25519",
                "ssh-ed25519",
                fps::KEY_LAPTOP,
                false,
                "you@laptop",
            ),
            (
                "backup-ed25519",
                "ssh-ed25519",
                fps::KEY_BACKUP,
                true,
                "backup@laptop",
            ),
        ] {
            if !self.data.keys.iter().any(|k| k.fingerprint_sha256 == fp) {
                let blob: String = fp.chars().skip(7).take(40).collect();
                self.data.keys.push(SshKey {
                    id: new_id(),
                    name: name.into(),
                    key_type: key_type.into(),
                    fingerprint_sha256: fp.into(),
                    public_key: format!("{key_type} AAAAC3NzaC1lZDI1NTE5AAAAI{blob} {comment}"),
                    has_passphrase: passphrase,
                    created_at: stamp,
                    updated_at: stamp,
                });
            }
        }

        // Known hosts: add two, skip the mismatched ci-runner-03 entry.
        let known_add = |s: &mut Self, hostname: &str, port: u16, comment: &str| {
            if s.data
                .known_hosts
                .iter()
                .any(|k| k.hostname.eq_ignore_ascii_case(hostname) && k.port == port)
            {
                return;
            }
            let fp = synth_fingerprint(&format!("{hostname}:{port}"));
            let blob: String = fp.chars().skip(7).take(40).collect();
            s.data.known_hosts.push(KnownHost {
                id: new_id(),
                hostname: hostname.into(),
                port,
                key_type: "ssh-ed25519".into(),
                public_key: format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI{blob} {comment}"),
                fingerprint_sha256: fp,
                added_at: stamp,
            });
        };
        known_add(self, "10.24.8.30", 22, "10.24.8.30:22");
        known_add(self, "10.24.8.41", 22, "10.24.8.41:22");

        // Snippets: one new, one replaced (Docker container health).
        if let Some(s) = self
            .data
            .snippets
            .iter_mut()
            .find(|s| s.name == "Docker container health")
        {
            s.description =
                "Imported: list running containers with status and published ports.".into();
            s.updated_at = stamp;
        }
        if !self
            .data
            .snippets
            .iter()
            .any(|s| s.name == "Check TLS certificate expiry")
        {
            self.data.snippets.push(Snippet {
                id: new_id(),
                name: "Check TLS certificate expiry".into(),
                command: "echo | openssl s_client -connect example.com:443 2>/dev/null | openssl x509 -noout -dates".into(),
                description: "Print notBefore and notAfter for a TLS endpoint.".into(),
                created_at: stamp,
                updated_at: stamp,
            });
        }

        // Port forwards: one new rule on prod-web-02.
        if let Some(host) = self
            .data
            .hosts
            .iter()
            .find(|h| h.label == "prod-web-02")
            .cloned()
            && !self.data.forwards.iter().any(|f| f.name == "Preview site")
        {
            self.data.forwards.push(PortForward {
                id: new_id(),
                host_id: host.id,
                name: "Preview site".into(),
                kind: ForwardKind::Local,
                bind_host: "127.0.0.1".into(),
                bind_port: 4321,
                target_host: Some("localhost".into()),
                target_port: Some(4321),
                auto_start: false,
                created_at: stamp,
                updated_at: stamp,
            });
        }

        self.ie.import_done = Some(ImportReport {
            hosts_added: 3,
            hosts_replaced: 1,
            keys_added: 2,
            known_added: 2,
            known_conflict_skipped: true,
            snippets_added: 1,
            snippets_replaced: 1,
            forwards_added: 1,
            skipped: 4,
        });
        true
    }
}

/// Counts shown in the import preview table; single source for the view and tests.
#[must_use]
pub fn import_counts() -> ImportPreviewCounts {
    ImportPreviewCounts::demo()
}

// =============================================================================================
// SFTP
// =============================================================================================

impl SftpState {
    #[must_use]
    pub fn entries(&self, side: Side) -> &[FileEntry] {
        let dirs = match side {
            Side::Local => &self.local_dirs,
            Side::Remote => &self.remote_dirs,
        };
        let key = match side {
            Side::Local => self.local_key(),
            Side::Remote => self.remote_key(),
        };
        dirs.get(&key).map_or(&[], Vec::as_slice)
    }

    #[must_use]
    pub fn selected_name(&self, side: Side) -> Option<&str> {
        match side {
            Side::Local => self.local_sel.as_deref(),
            Side::Remote => self.remote_sel.as_deref(),
        }
    }

    #[must_use]
    pub fn selected_entry(&self, side: Side) -> Option<&FileEntry> {
        let name = self.selected_name(side)?;
        self.entries(side).iter().find(|e| e.name == name)
    }

    #[must_use]
    pub fn active_entries(&self) -> &[FileEntry] {
        self.entries(self.active_side)
    }

    #[must_use]
    pub fn active_selected(&self) -> Option<&FileEntry> {
        self.selected_entry(self.active_side)
    }
}

pub(crate) fn valid_entry_name(name: &str) -> Result<&str, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        Err("Enter a name.")
    } else if name == "." || name == ".." || name.contains('/') || name.contains('\\') {
        Err("Names can't contain slashes.")
    } else {
        Ok(name)
    }
}

impl AppState {
    pub fn sftp_activate(&mut self, side: Side) {
        self.sftp.active_side = side;
    }

    /// Click a row in either pane: folders navigate, files select (and mark the pane active).
    pub fn sftp_click(&mut self, side: Side, name: &str) {
        if self.is_live() {
            self.live_sftp_click(side, name);
            return;
        }
        self.sftp.active_side = side;
        let entry = self
            .sftp
            .entries(side)
            .iter()
            .find(|e| e.name == name)
            .cloned();
        let Some(entry) = entry else { return };
        if entry.kind == FileKind::Dir {
            match side {
                Side::Local => {
                    self.sftp.local_path.push(entry.name);
                    self.sftp.local_sel = None;
                }
                Side::Remote => {
                    self.sftp.remote_path.push(entry.name);
                    self.sftp.remote_sel = None;
                }
            }
            self.sftp.folder_open = false;
            self.sftp.rename_open = false;
        } else {
            match side {
                Side::Local => self.sftp.local_sel = Some(entry.name),
                Side::Remote => self.sftp.remote_sel = Some(entry.name),
            }
        }
    }

    /// Navigate via a breadcrumb: `depth` is the number of path segments to keep (0 = root).
    pub fn sftp_breadcrumb(&mut self, side: Side, depth: usize) {
        if self.is_live() {
            self.live_sftp_breadcrumb(side, depth);
            return;
        }
        match side {
            Side::Local => {
                self.sftp
                    .local_path
                    .truncate(depth.min(self.sftp.local_path.len()));
                self.sftp.local_sel = None;
            }
            Side::Remote => {
                self.sftp
                    .remote_path
                    .truncate(depth.min(self.sftp.remote_path.len()));
                self.sftp.remote_sel = None;
            }
        }
        self.sftp.active_side = side;
        self.sftp.folder_open = false;
        self.sftp.rename_open = false;
    }

    pub fn sftp_refresh(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_sftp_refresh();
            let _ = tx;
            return;
        }
        let side = match self.sftp.active_side {
            Side::Local => "Local",
            Side::Remote => "Remote",
        };
        let key = match self.sftp.active_side {
            Side::Local => self.sftp.local_key(),
            Side::Remote => self.sftp.remote_key(),
        };
        let dirs = match self.sftp.active_side {
            Side::Local => &mut self.sftp.local_dirs,
            Side::Remote => &mut self.sftp.remote_dirs,
        };
        if let Some(list) = dirs.get_mut(&key) {
            list.sort_by(|a, b| {
                let ad = a.kind == FileKind::Dir;
                let bd = b.kind == FileKind::Dir;
                bd.cmp(&ad).then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
            });
        }
        self.push_toast(ToastKind::Info, format!("{side} folder refreshed"));
        let _ = tx;
    }

    pub fn sftp_start_new_folder(&mut self) {
        self.sftp.folder_open = true;
        self.sftp.rename_open = false;
        self.sftp.folder_edit.replace_text("");
        self.sftp.folder_error = None;
        self.sftp.rename_error = None;
    }

    pub fn sftp_cancel_inline(&mut self) {
        self.sftp.folder_open = false;
        self.sftp.rename_open = false;
        self.sftp.folder_error = None;
        self.sftp.rename_error = None;
    }

    pub fn sftp_create_folder(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_sftp_create_folder();
            let _ = tx;
            return;
        }
        if !self.sftp.folder_open {
            return;
        }
        let name = match valid_entry_name(&self.sftp.folder_edit.text) {
            Ok(n) => n.to_owned(),
            Err(msg) => {
                self.sftp.folder_error = Some(msg);
                return;
            }
        };
        let side = self.sftp.active_side;
        let key = match side {
            Side::Local => self.sftp.local_key(),
            Side::Remote => self.sftp.remote_key(),
        };
        let dirs = match side {
            Side::Local => &mut self.sftp.local_dirs,
            Side::Remote => &mut self.sftp.remote_dirs,
        };
        let list = dirs.entry(key).or_default();
        if list.iter().any(|e| e.name.eq_ignore_ascii_case(&name)) {
            self.sftp.folder_error = Some("An item with this name already exists.");
            return;
        }
        list.push(FileEntry::dir(&name, "25 Dec 2026"));
        self.sftp.folder_open = false;
        self.sftp.folder_error = None;
        self.push_toast(ToastKind::Success, format!("Folder “{name}” created"));
        let _ = tx;
    }

    pub fn sftp_start_rename(&mut self) {
        let Some(entry) = self.sftp.active_selected().cloned() else {
            self.push_toast(ToastKind::Info, "Select a file or folder to rename");
            return;
        };
        self.sftp.rename_open = true;
        self.sftp.folder_open = false;
        self.sftp.rename_side = self.sftp.active_side;
        self.sftp.rename_from = entry.name.clone();
        self.sftp.rename_edit = TextEdit::new(entry.name);
        self.sftp.rename_error = None;
        self.sftp.folder_error = None;
    }

    pub fn sftp_apply_rename(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_sftp_apply_rename();
            let _ = tx;
            return;
        }
        if !self.sftp.rename_open {
            return;
        }
        let side = self.sftp.rename_side;
        let from = self.sftp.rename_from.clone();
        let new_name = match valid_entry_name(&self.sftp.rename_edit.text) {
            Ok(n) => n.to_owned(),
            Err(msg) => {
                self.sftp.rename_error = Some(msg);
                return;
            }
        };
        if new_name == from {
            self.sftp.rename_open = false;
            return;
        }
        let key = match side {
            Side::Local => self.sftp.local_key(),
            Side::Remote => self.sftp.remote_key(),
        };
        let dirs = match side {
            Side::Local => &mut self.sftp.local_dirs,
            Side::Remote => &mut self.sftp.remote_dirs,
        };
        let list = dirs.entry(key).or_default();
        if list.iter().any(|e| e.name.eq_ignore_ascii_case(&new_name)) {
            self.sftp.rename_error = Some("An item with this name already exists.");
            return;
        }
        if let Some(entry) = list.iter_mut().find(|e| e.name == from) {
            entry.name.clone_from(&new_name);
            if entry.kind != FileKind::Dir {
                entry.kind = kind_for_name(&new_name);
            }
        }
        match side {
            Side::Local => self.sftp.local_sel = Some(new_name.clone()),
            Side::Remote => self.sftp.remote_sel = Some(new_name.clone()),
        }
        self.sftp.active_side = side;
        self.sftp.rename_open = false;
        self.sftp.rename_error = None;
        self.push_toast(ToastKind::Success, format!("Renamed to “{new_name}”"));
        let _ = tx;
    }

    pub fn sftp_delete(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_sftp_delete();
            let _ = tx;
            return;
        }
        let side = self.sftp.active_side;
        let Some(name) = self.sftp.selected_name(side).map(str::to_owned) else {
            self.push_toast(ToastKind::Info, "Select a file or folder to delete");
            return;
        };
        let key = match side {
            Side::Local => self.sftp.local_key(),
            Side::Remote => self.sftp.remote_key(),
        };
        let dirs = match side {
            Side::Local => &mut self.sftp.local_dirs,
            Side::Remote => &mut self.sftp.remote_dirs,
        };
        if let Some(list) = dirs.get_mut(&key) {
            list.retain(|e| e.name != name);
        }
        match side {
            Side::Local => self.sftp.local_sel = None,
            Side::Remote => self.sftp.remote_sel = None,
        }
        self.sftp.folder_open = false;
        self.sftp.rename_open = false;
        self.push_toast(ToastKind::Success, format!("Deleted “{name}”"));
        let _ = tx;
    }

    fn enqueue_transfer(&mut self, dir: TransferDir) {
        let source_side = match dir {
            TransferDir::Upload => Side::Local,
            TransferDir::Download => Side::Remote,
        };
        let Some(entry) = self.sftp.selected_entry(source_side).cloned() else {
            let what = match dir {
                TransferDir::Upload => "Select a local file to upload",
                TransferDir::Download => "Select a remote file to download",
            };
            self.push_toast(ToastKind::Info, what);
            return;
        };
        if entry.kind == FileKind::Dir {
            self.push_toast(
                ToastKind::Info,
                "Folders can't be transferred in the demo — select a file",
            );
            return;
        }
        let (dest_side, dest_path, dest_label) = match dir {
            TransferDir::Upload => (Side::Remote, self.sftp.remote_key(), self.sftp.remote_key()),
            TransferDir::Download => (
                Side::Local,
                self.sftp.local_key(),
                self.sftp
                    .local_path
                    .last()
                    .cloned()
                    .unwrap_or_else(|| "Downloads".into()),
            ),
        };
        let id = self.sftp.take_id();
        let total = entry.size.max(1);
        let duration = 1.6 + (id % 4) as f64 * 0.45;
        let speed = total as f64 / duration;
        let mut dest_entry = entry.clone();
        dest_entry.modified = "25 Dec 2026".into();
        let name = entry.name.clone();
        self.sftp.transfers.push(Transfer {
            id,
            name: name.clone(),
            dir,
            dest_side,
            dest_path,
            dest_label: dest_label.clone(),
            entry: dest_entry,
            total,
            done: 0.0,
            speed,
            status: TransferStatus::Active,
            error: None,
        });
        let verb = match dir {
            TransferDir::Upload => "Uploading",
            TransferDir::Download => "Downloading",
        };
        self.push_toast(ToastKind::Info, format!("{verb} “{name}” → {dest_label}"));
    }

    pub fn sftp_upload(&mut self) {
        if self.is_live() {
            self.live_sftp_upload();
            return;
        }
        self.enqueue_transfer(TransferDir::Upload);
    }

    pub fn sftp_download(&mut self) {
        if self.is_live() {
            self.live_sftp_download();
            return;
        }
        self.enqueue_transfer(TransferDir::Download);
    }

    pub fn sftp_cancel_transfer(&mut self, id: usize) {
        if self.is_live() {
            self.live_sftp_cancel_transfer(id);
            return;
        }
        if let Some(tr) = self
            .sftp
            .transfers
            .iter_mut()
            .find(|t| t.id == id && t.status == TransferStatus::Active)
        {
            tr.status = TransferStatus::Cancelled;
            let name = tr.name.clone();
            self.push_toast(ToastKind::Info, format!("Transfer cancelled: {name}"));
        }
    }

    pub fn sftp_clear_finished(&mut self) {
        if self.is_live() {
            self.live_sftp_clear_finished();
            return;
        }
        self.sftp
            .transfers
            .retain(|t| t.status == TransferStatus::Active);
    }

    /// Called by `poll` when a transfer reaches 100 %: deliver the entry into its destination dir.
    pub fn land_transfer(&mut self, idx: usize) {
        let Some(tr) = self.sftp.transfers.get(idx) else {
            return;
        };
        let (dir, name, dest_side, dest_path, entry, dest_label) = (
            tr.dir,
            tr.name.clone(),
            tr.dest_side,
            tr.dest_path.clone(),
            tr.entry.clone(),
            tr.dest_label.clone(),
        );
        let dirs = match dest_side {
            Side::Local => &mut self.sftp.local_dirs,
            Side::Remote => &mut self.sftp.remote_dirs,
        };
        let list = dirs.entry(dest_path).or_default();
        if let Some(existing) = list.iter_mut().find(|e| e.name == entry.name) {
            existing.size = entry.size;
            existing.kind = entry.kind;
            existing.modified = entry.modified.clone();
        } else {
            list.push(entry);
        }
        let msg = match dir {
            TransferDir::Upload => format!("Uploaded “{name}” to {dest_label}"),
            TransferDir::Download => format!("Downloaded “{name}” to {dest_label}"),
        };
        self.push_toast(ToastKind::Success, msg);
    }

    /// Files toolbar button / Ctrl+Shift+S / "Dock Files" menu item: open or close the Files
    /// panel. Wide workspaces dock it beside the terminal; narrow ones show it full-window.
    pub fn toggle_files_panel(&mut self, tx: &mut Tx) {
        if self.files_panel_open() {
            self.close_files_panel_and_focus(tx);
        } else {
            self.open_files_dock();
        }
    }

    /// Open the Files panel beside the terminal (rendered full-window on narrow workspaces).
    /// Live mode attaches SFTP to the active tab's host and connects lazily; demo mode shows the
    /// in-memory sample trees. Without an open host tab it explains itself with a toast.
    pub fn open_files_dock(&mut self) {
        if self.active_tab.is_none() {
            self.push_toast(ToastKind::Info, "Open a host session before browsing files");
            return;
        }
        if self.is_live() {
            let host = self
                .active_tab
                .and_then(|id| self.tab(id))
                .and_then(|tab| tab.profile.host_id);
            match host {
                Some(host_id) => self.enter_live_sftp_panel(host_id),
                None => {
                    self.push_toast(ToastKind::Info, "Open a host session before browsing files")
                }
            }
            return;
        }
        self.files_dock = true;
        self.sftp_cancel_inline();
    }

    /// Close the Files panel (dock or full-window view) and return to the terminal.
    pub fn close_files_panel(&mut self) {
        self.files_dock = false;
        self.view = MainView::Terminal;
        self.sftp_cancel_inline();
        self.live_cancel_row_drag();
    }

    /// Close the Files panel and put keyboard focus back on the focused terminal.
    pub fn close_files_panel_and_focus(&mut self, tx: &mut Tx) {
        self.close_files_panel();
        if let Some(id) = self.focused_tab() {
            tx.focus(format!("term-{id}"), false);
        }
    }

    /// Split menu → "Split terminal": close the menu and toggle the terminal split.
    pub fn split_menu_terminal(&mut self, tx: &mut Tx) {
        if self.overlay == Overlay::SplitMenu {
            self.overlay = Overlay::None;
        }
        self.toggle_split(tx);
    }

    /// Split menu → "Dock Files": close the menu and toggle the Files panel.
    pub fn split_menu_files(&mut self, tx: &mut Tx) {
        if self.overlay == Overlay::SplitMenu {
            self.overlay = Overlay::None;
        }
        self.toggle_files_panel(tx);
    }

    /// Open the Files panel (command palette "Browse files" and direct callers): the dock beside
    /// the terminal, or the full-window view on narrow windows. Live mode needs an open host
    /// tab; without one it explains itself with a toast and stays on the terminal.
    pub fn open_sftp_view(&mut self) {
        if self.files_panel_open() {
            return;
        }
        self.open_files_dock();
    }

    /// Close the Files panel and go back to the terminal ("Back to terminal" button).
    pub fn leave_sftp(&mut self) {
        self.close_files_panel();
    }
}
