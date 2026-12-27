//! Host editor: a right-hand side sheet for creating or editing a host.
//!
//! The password field is masked (`secure`) with a reveal toggle and is never stored: the demo
//! ignores it, mirroring the rule that secrets live only in the vault once the backend is wired.
//! Validation runs on save and marks each field with an inline, described message.

use rune::{Color, El, ScrollSpec, Tx, col, el, row, text};

use crate::icons::{Icon, icon};
use crate::state::{AppState, HostErrors};
use crate::theme::{Palette, metrics::*, ts};
use crate::ui::{
    BtnKind, IconBtnKind, LayerAlign, NoteTone, btn, btn_sm, btn_sm_icon, field, form_section,
    icon_btn, mono_field, note, overlay_layer, segmented, switch_row, text_area, text_field,
};
use rustyterm_core::AuthMethod;

fn radio_dot(t: &Palette, selected: bool) -> El {
    el().size(16.0, 16.0)
        .radius(8.0)
        .fill(t.input_bg)
        .border(
            if selected { 5.0 } else { 1.5 },
            if selected { t.accent } else { t.hairline },
        )
        .motion(rune::tok::motion::SNAPPY)
}

fn auth_index(auth: AuthMethod) -> usize {
    match auth {
        AuthMethod::Password => 0,
        AuthMethod::Key => 1,
        AuthMethod::Agent => 2,
    }
}

fn key_error_el(t: &Palette, errors: &HostErrors) -> Option<El> {
    errors.key.map(|e| {
        text(e.to_owned())
            .key("host-key-error")
            .role("alert")
            .font(ts::SMALL)
            .color(t.danger_text)
    })
}

pub fn host_editor_overlay(s: &AppState, t: &Palette) -> El {
    let f = &s.host_form;
    let editing = f.editing.is_some();
    let title = if editing { "Edit host" } else { "New host" };
    let subtitle = if editing {
        "Changes are saved to your local vault."
    } else {
        "Add an SSH endpoint to your sidebar. You can connect right after saving."
    };
    let has_err = f.errors.any();

    let label_input = text_field(t, &f.label)
        .key("host-label")
        .label("Label")
        .placeholder("prod-web-01", t.faint)
        .required(true)
        .on_edit(|s: &mut AppState| &mut s.host_form.label)
        .on_input_change(|s: &mut AppState, _| s.host_form.errors.label = None);
    let hostname_input = text_field(t, &f.hostname)
        .key("host-hostname")
        .label("Hostname or IP")
        .placeholder("10.24.8.11 or web.example.com", t.faint)
        .required(true)
        .on_edit(|s: &mut AppState| &mut s.host_form.hostname)
        .on_input_change(|s: &mut AppState, _| s.host_form.errors.hostname = None);
    let port_input = mono_field(t, &f.port)
        .key("host-port")
        .label("Port")
        .placeholder("22", t.faint)
        .required(true)
        .on_edit(|s: &mut AppState| &mut s.host_form.port)
        .on_input_change(|s: &mut AppState, _| s.host_form.errors.port = None);
    let user_input = text_field(t, &f.username)
        .key("host-username")
        .label("Username")
        .placeholder("deploy", t.faint)
        .required(true)
        .on_edit(|s: &mut AppState| &mut s.host_form.username)
        .on_input_change(|s: &mut AppState, _| s.host_form.errors.username = None);
    let password_input = text_field(t, &f.password)
        .key("host-password")
        .label("Password")
        .placeholder(
            if editing {
                "Leave blank to keep the saved password"
            } else {
                "Stored sealed in the vault"
            },
            t.faint,
        )
        .secure()
        .revealed(f.show_password)
        .grow(1.0)
        .shrink()
        .on_edit(|s: &mut AppState| &mut s.host_form.password);
    let password_toggle = icon_btn(
        t,
        "host-show-password",
        if f.show_password {
            Icon::EyeOff
        } else {
            Icon::Eye
        },
        if f.show_password {
            "Hide password"
        } else {
            "Show password"
        },
        IconBtnKind::Subtle,
    )
    .on_press(|s: &mut AppState| s.host_form.show_password = !s.host_form.show_password);

    let tags_input = text_field(t, &f.tags)
        .key("host-tags")
        .label("Tags")
        .placeholder("web, nginx, eu-west", t.faint)
        .on_edit(|s: &mut AppState| &mut s.host_form.tags);
    let notes_input = text_area(t, &f.notes)
        .key("host-notes")
        .label("Notes")
        .placeholder(
            "What runs on this server? Anything worth remembering before you log in.",
            t.faint,
        )
        .h(76.0)
        .return_inserts_newline(true)
        .on_edit(|s: &mut AppState| &mut s.host_form.notes);

    // ---- Body --------------------------------------------------------------------------------
    let mut body = col()
        .key("host-editor-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .px(22.0)
        .py(18.0)
        .gap(13.0)
        .child(form_section(t, "Connection"))
        .child(field(
            t,
            "host-label",
            "Label",
            Some("Shown in the sidebar, e.g. prod-web-01."),
            f.errors.label,
            label_input,
        ))
        .child(
            row()
                .w_full()
                .items_start()
                .gap(10.0)
                .child(
                    field(
                        t,
                        "host-hostname",
                        "Hostname or IP",
                        None,
                        f.errors.hostname,
                        hostname_input,
                    )
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(
                    field(t, "host-port", "Port", None, f.errors.port, port_input)
                        .w(92.0)
                        .shrink(),
                ),
        )
        .child(field(
            t,
            "host-username",
            "Username",
            None,
            f.errors.username,
            user_input,
        ))
        .child(form_section(t, "Authentication"))
        .child(segmented(
            t,
            "host-auth",
            "Authentication method",
            424.0,
            &[
                ("password", "Password"),
                ("key", "SSH key"),
                ("agent", "Agent"),
            ],
            auth_index(f.auth),
            |s, i| {
                s.host_select_auth(match i {
                    0 => AuthMethod::Password,
                    1 => AuthMethod::Key,
                    _ => AuthMethod::Agent,
                });
            },
        ));

    match f.auth {
        AuthMethod::Password => {
            let hint = if editing {
                "Leave blank to keep the saved password. It is sealed in the vault and never shown in the sidebar or logs."
            } else {
                "Sealed in the vault; never shown in the sidebar or logs."
            };
            body = body.child(
                col()
                    .w_full()
                    .items_start()
                    .gap(5.0)
                    .child(
                        text("Password")
                            .font(ts::LABEL)
                            .color(t.text_soft)
                            .a11y_hidden(),
                    )
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .gap(6.0)
                            .child(password_input)
                            .child(password_toggle),
                    )
                    .child(text(hint).font(ts::SMALL).color(t.muted).wrap()),
            );
        }
        AuthMethod::Key => {
            let mut list = col()
                .key("host-key-list")
                .w_full()
                .max_h(158.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .gap(2.0)
                .padding(4.0)
                .radius(R_MD)
                .fill(t.input_bg)
                .border(
                    1.0,
                    if f.errors.key.is_some() {
                        t.danger
                    } else {
                        t.hairline
                    },
                );
            if s.data.keys.is_empty() {
                list = list.child(
                    text("No keys yet. Generate or import one in the keychain.")
                        .font(ts::SMALL)
                        .color(t.muted)
                        .padding(6.0),
                );
            }
            for (i, key) in s.data.keys.iter().enumerate() {
                let selected = f.key_id == Some(key.id);
                let id = key.id;
                let meta = format!("{}  ·  {}", key.key_type, key.fingerprint_sha256);
                let mut r = row()
                    .key(format!("host-key-{i}"))
                    .role("radio")
                    .label(key.name.clone())
                    .checked(selected)
                    .a11y_selected(selected)
                    .focusable(true)
                    .press_on_return()
                    .cursor(rune::Cursor::Pointer)
                    .w_full()
                    .items_center()
                    .gap(8.0)
                    .px(8.0)
                    .py(7.0)
                    .radius(R_SM)
                    .fill(if selected {
                        t.accent_soft
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover_fill(if selected {
                        t.accent.alpha(0.18)
                    } else {
                        t.hover
                    })
                    .focus_ring(2.0, 1.0, t.focus)
                    .on_press(move |s: &mut AppState| s.host_select_key(id))
                    .child(radio_dot(t, selected))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(1.0)
                            .child(
                                text(key.name.clone())
                                    .font(ts::BODY_MEDIUM)
                                    .color(t.text)
                                    .truncate(),
                            )
                            .child(text(meta).font(ts::MONO_MICRO).color(t.muted).truncate()),
                    );
                if key.has_passphrase {
                    r = r.child(icon(Icon::Lock, t.muted, 13.0));
                }
                list = list.child(r);
            }
            let list = list.children(key_error_el(t, &f.errors).map(|e| e.px(8.0).pb(6.0)));
            let list = if f.errors.key.is_some() {
                list.described_by("host-key-error")
            } else {
                list
            };
            body = body.child(
                col()
                    .w_full()
                    .items_start()
                    .gap(6.0)
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(8.0)
                            .child(
                                text("SSH key")
                                    .font(ts::LABEL)
                                    .color(if f.errors.key.is_some() {
                                        t.danger_text
                                    } else {
                                        t.text_soft
                                    })
                                    .a11y_hidden(),
                            )
                            .child(
                                btn_sm_icon(
                                    t,
                                    "host-manage-keys",
                                    "Manage keys",
                                    Icon::Key,
                                    BtnKind::Ghost,
                                )
                                .help("Open the keychain; closing it returns to this host sheet")
                                .on_press(|s: &mut AppState| s.open_keychain_from_editor()),
                            ),
                    )
                    .child(list)
                    .child(
                        text("Passphrase-protected keys show a lock.")
                            .font(ts::SMALL)
                            .color(t.muted)
                            .wrap(),
                    ),
            );
        }
        AuthMethod::Agent => {
            body = body.child(note(
                t,
                "host-agent-note",
                NoteTone::Info,
                Icon::Key,
                Some("Use the SSH agent"),
                "RustyTerm asks the ssh-agent on this device to sign the challenge. No key material is copied into the vault for this host.",
            ));
        }
    }

    let mut group_chips = row().w_full().flex_wrap().gap(6.0);
    group_chips = group_chips.child(
        el().key("host-group-none")
            .role("radio")
            .label("No group")
            .checked(f.group_id.is_none())
            .focusable(true)
            .press_on_return()
            .cursor(rune::Cursor::Pointer)
            .h(26.0)
            .px(9.0)
            .center()
            .radius(13.0)
            .fill(if f.group_id.is_none() {
                t.accent_soft
            } else {
                Color::TRANSPARENT
            })
            .hover_fill(t.hover)
            .border(
                1.0,
                if f.group_id.is_none() {
                    t.accent_line
                } else {
                    t.hairline
                },
            )
            .focus_ring(2.0, 1.0, t.focus)
            .on_press(|s: &mut AppState| s.host_select_group(None))
            .child(
                text("No group")
                    .font(ts::SMALL_MEDIUM)
                    .color(if f.group_id.is_none() {
                        t.accent_text
                    } else {
                        t.muted
                    }),
            ),
    );
    for g in &s.data.groups {
        let id = g.id;
        let sel = f.group_id == Some(id);
        group_chips = group_chips.child(
            el().key(format!("host-group-{}", g.name))
                .role("radio")
                .label(g.name.clone())
                .checked(sel)
                .focusable(true)
                .press_on_return()
                .cursor(rune::Cursor::Pointer)
                .h(26.0)
                .px(9.0)
                .center()
                .radius(13.0)
                .fill(if sel {
                    t.accent_soft
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(t.hover)
                .border(1.0, if sel { t.accent_line } else { t.hairline })
                .focus_ring(2.0, 1.0, t.focus)
                .on_press(move |s: &mut AppState| s.host_select_group(Some(id)))
                .child(text(g.name.clone()).font(ts::SMALL_MEDIUM).color(if sel {
                    t.accent_text
                } else {
                    t.muted
                })),
        );
    }

    // Inline "create group" row: a fresh vault has no groups, so the Organization section lets
    // the user name and select a new group without leaving the host sheet.
    let group_help = if s.data.groups.is_empty() {
        "No groups yet. This host stays ungrouped unless you create a group below."
    } else {
        "Optional. Choose a group to organize hosts in the sidebar, or create one here."
    };
    let mut new_group_input = text_field(t, &f.new_group)
        .key("host-new-group")
        .label("New group name")
        .help("Name a new group for this host. Press Enter or use Add group; the new group is selected for this host.")
        .placeholder("Production", t.faint)
        .invalid(f.group_error.is_some())
        .grow(1.0)
        .min_w(0.0)
        .on_edit(|s: &mut AppState| &mut s.host_form.new_group)
        .on_input_change(|s: &mut AppState, _| s.host_form.group_error = None)
        .on_submit(|s: &mut AppState, tx: &mut Tx| s.host_add_group(tx));
    if f.group_error.is_some() {
        new_group_input = new_group_input.described_by("host-group-error");
    }
    let add_group_btn = btn_sm_icon(
        t,
        "host-add-group",
        "Add group",
        Icon::Plus,
        BtnKind::Subtle,
    )
    .help("Create the group and select it for this host")
    .on_press(|s: &mut AppState, tx: &mut Tx| s.host_add_group(tx));

    let mut group_field = col()
        .w_full()
        .items_start()
        .gap(5.0)
        .child(
            text("Group")
                .font(ts::LABEL)
                .color(t.text_soft)
                .a11y_hidden(),
        )
        .child(
            text(group_help)
                .key("host-group-help")
                .font(ts::SMALL)
                .color(t.muted)
                .wrap(),
        )
        .child(group_chips)
        .child(
            row()
                .key("host-group-create")
                .w_full()
                .items_center()
                .gap(6.0)
                .child(new_group_input)
                .child(add_group_btn),
        );
    if let Some(err) = &f.group_error {
        group_field = group_field.child(
            text(err.clone())
                .key("host-group-error")
                .role("alert")
                .font(ts::SMALL)
                .color(t.danger_text)
                .wrap(),
        );
    }

    body = body
        .child(form_section(t, "Organization"))
        .child(group_field)
        .child(field(
            t,
            "host-tags",
            "Tags",
            Some("Comma separated, e.g. web, nginx, eu-west."),
            None,
            tags_input,
        ))
        .child(field(t, "host-notes", "Notes", None, None, notes_input))
        .child(
            switch_row(
                t,
                "host-favorite",
                "Favorite",
                Some("Pin to the top of the sidebar and rank first in the palette."),
                f.favorite,
                true,
            )
            .on_press(|s: &mut AppState| s.host_toggle_favorite()),
        );

    // ---- Header ------------------------------------------------------------------------------
    let header = row()
        .key("host-editor-header")
        .w_full()
        .items_start()
        .gap(12.0)
        .px(22.0)
        .pt(20.0)
        .pb(14.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(title)
                        .key("host-editor-title")
                        .role("heading")
                        .level(2)
                        .font(ts::H1)
                        .color(t.text),
                )
                .child(text(subtitle).font(ts::SMALL).color(t.muted).wrap()),
        )
        .child(
            icon_btn(
                t,
                "host-editor-close",
                Icon::X,
                "Close host editor",
                IconBtnKind::Ghost,
            )
            .on_press(AppState::close_overlay),
        );

    // ---- Footer ------------------------------------------------------------------------------
    let footer =
        if f.confirm_delete {
            row()
                .key("host-editor-footer")
                .w_full()
                .items_center()
                .gap(8.0)
                .px(22.0)
                .py(14.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
                .child(
                    text("Delete this host and close its sessions?")
                        .font(ts::SMALL_MEDIUM)
                        .color(t.danger_text)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(
                    btn_sm(t, "host-delete-cancel", "Cancel", BtnKind::Ghost)
                        .on_press(|s: &mut AppState| s.host_cancel_delete()),
                )
                .child(
                    btn_sm_icon(
                        t,
                        "host-delete-confirm",
                        "Delete",
                        Icon::Trash,
                        BtnKind::Danger,
                    )
                    .on_press(|s: &mut AppState, tx: &mut Tx| s.host_delete(tx)),
                )
        } else {
            let delete_control = if editing {
                btn_sm_icon(t, "host-delete", "Delete", Icon::Trash, BtnKind::SoftDanger)
                    .on_press(|s: &mut AppState| s.host_ask_delete())
            } else {
                el().hidden(true)
            };
            let mut foot = col()
                .key("host-editor-footer")
                .w_full()
                .gap(8.0)
                .px(22.0)
                .py(14.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft);
            if has_err {
                foot = foot.child(
                    text("Some fields need attention before this host can be saved.")
                        .key("host-form-error")
                        .role("alert")
                        .font(ts::SMALL)
                        .color(t.danger_text),
                );
            }
            // Service-side save/delete error (e.g. a duplicate host or key still in use): pinned in
            // the footer so it is visible without scrolling the sheet.
            if let Some(err) = &f.action_error {
                foot = foot.child(el().key("host-action-error").role("alert").w_full().child(
                    note(
                        t,
                        "host-action-error-note",
                        NoteTone::Danger,
                        Icon::Warning,
                        None,
                        err.clone(),
                    ),
                ));
            }
            foot.child(
                row()
                    .w_full()
                    .items_center()
                    .gap(8.0)
                    .child(delete_control)
                    .child(el().grow(1.0))
                    .child(
                        btn(t, "host-cancel", "Cancel", BtnKind::Ghost)
                            .on_press(AppState::close_overlay),
                    )
                    .child(
                        btn(t, "host-save", "Save", BtnKind::Secondary)
                            .on_press(|s: &mut AppState, tx: &mut Tx| s.host_save(false, tx)),
                    )
                    .child(
                        btn(t, "host-save-connect", "Save & connect", BtnKind::Primary)
                            .default_button()
                            .on_press(|s: &mut AppState, tx: &mut Tx| s.host_save(true, tx)),
                    ),
            )
        };

    let sheet = col()
        .key("host-editor-sheet")
        .role("dialog")
        .labelled_by("host-editor-title")
        .w(468.0)
        .h_full()
        .min_h(0.0)
        .fill(t.panel)
        .radius(R_XL)
        .border(1.0, t.overlay_border)
        .shadow(22.0, 56.0, t.shadow)
        .shadow(2.0, 8.0, t.shadow_soft)
        .modal_tx(true, AppState::close_overlay)
        .on_escape(AppState::close_overlay)
        .focus_return(s.overlay_return.clone())
        .child(header)
        .child(body)
        .child(footer);

    overlay_layer("overlay-layer-host-editor", t, LayerAlign::Right, sheet)
}
