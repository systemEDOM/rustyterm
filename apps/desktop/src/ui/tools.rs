//! Tool overlays: Snippets, Port forwarding and Settings.

use rune::{Color, Cursor, El, ScrollSpec, TextStyle, Tx, col, el, row, text, text_input};

use crate::icons::{Icon, icon};
use crate::live_updater::{
    CHECK_FOOTNOTE, CURRENT_VERSION, UpdatePhase, notes_preview, restart_blocked_reason,
};
use crate::model::forward_route;
use crate::state::{AppState, ForwardState, ThemePref};
use crate::theme::{Palette, metrics::*, ts};
use crate::ui::{
    BtnKind, IconBtnKind, LayerAlign, NoteTone, Tone, badge, btn_icon, btn_off_icon, btn_sm,
    btn_sm_icon, dialog_header, dialog_surface, field, form_section, icon_btn, icon_btn_sz,
    inline_switch, mono_field, note, overlay_layer, segmented, switch_row, text_field,
};
use rustyterm_core::ForwardKind;

// =============================================================================================
// Snippets
// =============================================================================================

fn mono_area(t: &Palette, edit: &rune::TextEdit) -> El {
    text_input(edit, TextStyle::new(12.5, 400.0).lh(19.0).mono())
        .w_full()
        .h(112.0)
        .px(10.0)
        .py(8.0)
        .radius(R_SM)
        .fill(t.input_bg)
        .border(1.0, t.hairline)
        .focus_border(t.focus)
        .color(t.text)
        .return_inserts_newline(true)
}

fn snippet_list_row(s: &AppState, t: &Palette, i: usize) -> El {
    let snip = &s.data.snippets[i];
    let id = snip.id;
    let selected = s.snippets.editing_id == Some(id);
    row()
        .key(format!("snippet-row-{i}"))
        .role("option")
        .label(snip.name.clone())
        .a11y_selected(selected)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(8.0)
        .px(9.0)
        .py(8.0)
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
        .press_fill(t.press)
        .border(
            1.0,
            if selected {
                t.accent_line
            } else {
                Color::TRANSPARENT
            },
        )
        .focus_ring(2.0, 1.0, t.focus)
        .on_press(move |s: &mut AppState| s.snippet_load(id))
        .child(
            el().size(28.0, 28.0)
                .radius(R_SM)
                .fill(if selected { t.panel } else { t.raised })
                .border(1.0, t.hairline_soft)
                .center()
                .child(icon(
                    Icon::Snippets,
                    if selected { t.accent_text } else { t.muted },
                    14.0,
                )),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(snip.name.clone())
                        .font(ts::BODY_MEDIUM)
                        .color(t.text)
                        .truncate(),
                )
                .child(
                    text(snip.command.clone())
                        .font(ts::MONO_MICRO)
                        .color(t.muted)
                        .truncate(),
                ),
        )
}

pub fn snippets_overlay(s: &AppState, t: &Palette) -> El {
    let sn = &s.snippets;
    let editing = sn.editing_id.is_some();

    // ---- Left list ---------------------------------------------------------------------------
    let mut list = col()
        .key("snippet-list")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .gap(2.0)
        .padding(8.0);
    if s.data.snippets.is_empty() {
        list = list.child(
            col()
                .w_full()
                .items_center()
                .gap(6.0)
                .pt(28.0)
                .px(14.0)
                .child(
                    text("No snippets yet")
                        .font(ts::BODY_MEDIUM)
                        .color(t.text_soft),
                )
                .child(
                    text(
                        "Save a command you reach for often, then paste or run it in any session.",
                    )
                    .font(ts::SMALL)
                    .color(t.muted)
                    .align(rune::Align::Center)
                    .wrap(),
                ),
        );
    } else {
        for i in 0..s.data.snippets.len() {
            list = list.child(snippet_list_row(s, t, i));
        }
    }

    let left = col()
        .key("snippets-left")
        .w(276.0)
        .h_full()
        .min_h(0.0)
        .fill(t.bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.hairline_soft)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(6.0)
                .px(12.0)
                .py(10.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
                .child(
                    btn_sm_icon(
                        t,
                        "snippet-new",
                        "New snippet",
                        Icon::Plus,
                        BtnKind::Primary,
                    )
                    .on_press(|s: &mut AppState| s.snippet_new()),
                )
                .child(el().grow(1.0))
                .child(
                    text(format!("{} saved", s.data.snippets.len()))
                        .font(ts::SMALL)
                        .color(t.muted),
                ),
        )
        .child(list);

    // ---- Right editor ------------------------------------------------------------------------
    let target_label = match s.focused_tab().and_then(|id| s.tab(id)) {
        Some(tab) if tab.status == crate::terminal::ConnStatus::Connected => {
            format!("{}@{}", tab.profile.username, tab.profile.label)
        }
        _ => "no connected session".to_owned(),
    };

    let name_input = text_field(t, &sn.name)
        .key("snippet-name")
        .label("Name")
        .placeholder("e.g. Tail nginx errors", t.faint)
        .on_edit(|s: &mut AppState| &mut s.snippets.name)
        .on_input_change(|s: &mut AppState, _| s.snippets.error = None);
    let command_input = mono_area(t, &sn.command)
        .key("snippet-command")
        .label("Command")
        .placeholder("uptime", t.faint)
        .on_edit(|s: &mut AppState| &mut s.snippets.command)
        .on_input_change(|s: &mut AppState, _| s.snippets.error = None);
    let desc_input = text_field(t, &sn.description)
        .key("snippet-description")
        .label("Description")
        .placeholder("What does it do, and when do you reach for it?", t.faint)
        .on_edit(|s: &mut AppState| &mut s.snippets.description);

    let mut form = col().w_full().gap(12.0)
        .child(text(if editing { "Edit snippet" } else { "New snippet" }).font(ts::SMALL_MEDIUM).color(t.muted))
        .child(field(t, "snippet-name", "Name", None, None, name_input))
        .child(field(t, "snippet-command", "Command", Some("Runs in the focused terminal exactly as written. Newlines are joined with spaces when pasted."), None, command_input))
        .child(field(t, "snippet-description", "Description", None, None, desc_input));

    if let Some(err) = sn.error {
        form = form.child(el().key("snippet-error").role("alert").w_full().child(note(
            t,
            "snippet-error-note",
            NoteTone::Danger,
            Icon::Warning,
            None,
            err,
        )));
    }
    if let Some(err) = &sn.action_error {
        form = form.child(
            el().key("snippet-action-error")
                .role("alert")
                .w_full()
                .child(note(
                    t,
                    "snippet-action-error-note",
                    NoteTone::Danger,
                    Icon::Warning,
                    None,
                    err.clone(),
                )),
        );
    }

    form = form.child(
        row()
            .w_full()
            .items_center()
            .gap(8.0)
            .padding(10.0)
            .radius(R_MD)
            .fill(t.raised)
            .border(1.0, t.hairline_soft)
            .child(icon(Icon::Terminal, t.muted, 15.0))
            .child(
                text(format!(
                    "Paste and Run act in the focused terminal: {target_label}"
                ))
                .font(ts::SMALL)
                .color(t.muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
            ),
    );

    if sn.run_confirm {
        let target = match s.focused_tab().and_then(|id| s.tab(id)) {
            Some(tab) => format!("{}@{}", tab.profile.username, tab.profile.label),
            None => "the focused terminal".to_owned(),
        };
        form = form.child(
            row()
                .key("snippet-run-confirm")
                .w_full()
                .items_center()
                .gap(9.0)
                .padding(11.0)
                .radius(R_MD)
                .fill(t.accent_soft)
                .border(1.0, t.accent_line)
                .child(icon(Icon::Bolt, t.accent_text, 16.0))
                .child(
                    text(format!("Run this command in {target}?"))
                        .font(ts::SMALL_MEDIUM)
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(
                    btn_sm(t, "snippet-run-cancel", "Cancel", BtnKind::Ghost)
                        .on_press(|s: &mut AppState| s.snippet_cancel_run()),
                )
                .child(
                    btn_sm_icon(
                        t,
                        "snippet-run-go",
                        "Run command",
                        Icon::Bolt,
                        BtnKind::Primary,
                    )
                    .on_press(|s: &mut AppState, tx: &mut Tx| s.snippet_confirm_run(tx)),
                ),
        );
    }

    let right = col()
        .key("snippets-right")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(
            col()
                .key("snippet-editor-scroll")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(col().w_full().px(20.0).py(16.0).gap(12.0).child(form)),
        );

    let body = row()
        .key("snippets-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_stretch()
        .child(left)
        .child(right);

    // ---- Footer ------------------------------------------------------------------------------
    let footer: El = if sn.confirm_delete {
        row()
            .key("snippets-footer")
            .w_full()
            .items_center()
            .gap(8.0)
            .px(20.0)
            .py(12.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
            .child(
                text("Delete this snippet? This can't be undone.")
                    .font(ts::SMALL_MEDIUM)
                    .color(t.danger_text)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(
                btn_sm(t, "snippet-delete-cancel", "Cancel", BtnKind::Ghost)
                    .on_press(|s: &mut AppState| s.snippet_cancel_delete()),
            )
            .child(
                btn_sm_icon(
                    t,
                    "snippet-delete-confirm",
                    "Delete snippet",
                    Icon::Trash,
                    BtnKind::Danger,
                )
                .on_press(|s: &mut AppState, tx: &mut Tx| s.snippet_confirm_delete(tx)),
            )
    } else {
        let delete_btn: El = if editing {
            btn_sm_icon(
                t,
                "snippet-delete",
                "Delete",
                Icon::Trash,
                BtnKind::SoftDanger,
            )
            .on_press(|s: &mut AppState| s.snippet_ask_delete())
        } else {
            el().hidden(true)
        };
        row()
            .key("snippets-footer")
            .w_full()
            .items_center()
            .gap(8.0)
            .px(20.0)
            .py(12.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
            .child(delete_btn)
            .child(el().grow(1.0))
            .child(
                btn_sm_icon(t, "snippet-paste", "Paste", Icon::Copy, BtnKind::Subtle)
                    .on_press(|s: &mut AppState, tx: &mut Tx| s.snippet_paste(tx)),
            )
            .child(
                btn_sm_icon(t, "snippet-run", "Run", Icon::Bolt, BtnKind::Subtle)
                    .on_press(|s: &mut AppState, tx: &mut Tx| s.snippet_ask_run(tx)),
            )
            .child(
                btn_sm_icon(
                    t,
                    "snippet-save",
                    "Save snippet",
                    Icon::Check,
                    BtnKind::Primary,
                )
                .on_press(|s: &mut AppState, tx: &mut Tx| s.snippet_save(tx)),
            )
    };

    let dialog = dialog_surface(t, "snippets-dialog", "snippets-title", 900.0, Some(600.0))
        .modal_tx(true, AppState::close_overlay)
        .on_escape(AppState::close_overlay)
        .focus_return(s.overlay_return.clone())
        .child(
            col()
                .w_full()
                .px(20.0)
                .pt(18.0)
                .pb(14.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
                .child(dialog_header(
                    t,
                    "Snippets",
                    Some("Reusable commands you can paste into or run in the focused session."),
                    "snippets-title",
                )),
        )
        .child(body)
        .child(footer);

    overlay_layer("overlay-layer-snippets", t, LayerAlign::Center, dialog)
}

// =============================================================================================
// Port forwarding
// =============================================================================================

fn kind_tone(kind: &ForwardKind) -> Tone {
    match kind {
        ForwardKind::Local => Tone::Accent,
        ForwardKind::Remote => Tone::Info,
        ForwardKind::Dynamic => Tone::Success,
    }
}

fn fwd_host_label(s: &AppState, host_id: uuid::Uuid) -> String {
    s.data
        .hosts
        .iter()
        .find(|h| h.id == host_id)
        .map(|h| h.label.clone())
        .unwrap_or_else(|| "Unknown host".into())
}

fn fwd_card(s: &AppState, t: &Palette, i: usize) -> El {
    let f = &s.data.forwards[i];
    let id = f.id;
    let host = fwd_host_label(s, f.host_id);
    let running = s.fwd_is_running(id);
    let route = forward_route(f);
    let host_name = host.clone();
    let edit_key = format!("fwd-edit-{i}");

    let toggle: El = if running {
        btn_sm_icon(
            t,
            &format!("fwd-toggle-{i}"),
            "Stop",
            Icon::Minus,
            BtnKind::Subtle,
        )
        .help(format!("Stop forwarding {}", f.name))
        .on_press(move |s: &mut AppState, tx: &mut Tx| s.fwd_toggle(id, tx))
    } else {
        btn_sm_icon(
            t,
            &format!("fwd-toggle-{i}"),
            "Start",
            Icon::Bolt,
            BtnKind::Active,
        )
        .help(format!("Start forwarding {}", f.name))
        .on_press(move |s: &mut AppState, tx: &mut Tx| s.fwd_toggle(id, tx))
    };

    col()
        .key(format!("fwd-card-{i}"))
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .radius(R_MD)
        .fill(t.panel)
        .border(1.0, t.hairline)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(badge(t, f.kind.label(), kind_tone(&f.kind)))
                .child(
                    text(f.name.clone())
                        .font(ts::BODY_MEDIUM)
                        .color(t.text)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    row()
                        .items_center()
                        .gap(5.0)
                        .child(icon(Icon::Server, t.muted, 12.0))
                        .child(
                            text(format!("via {host_name}"))
                                .font(ts::SMALL)
                                .color(t.muted),
                        ),
                )
                .child(if running {
                    badge(t, "Running", Tone::Success)
                } else {
                    badge(t, "Stopped", Tone::Neutral)
                }),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .gap(9.0)
                .child(
                    text(route)
                        .font(ts::MONO_MICRO)
                        .color(t.text_soft)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(text("Auto-start").font(ts::MICRO).color(t.muted))
                .child(
                    inline_switch(
                        t,
                        &format!("fwd-auto-{i}"),
                        &format!("Start {} automatically with the session", f.name),
                        f.auto_start,
                    )
                    .on_press(move |s: &mut AppState| s.fwd_toggle_auto(id)),
                )
                .child(toggle)
                .child(
                    icon_btn_sz(
                        t,
                        &edit_key,
                        Icon::Pencil,
                        &format!("Edit {}", f.name),
                        IconBtnKind::Ghost,
                        28.0,
                        14.0,
                    )
                    .on_press(move |s: &mut AppState| s.fwd_edit(id)),
                ),
        )
}

fn fwd_form(s: &AppState, t: &Palette) -> El {
    let f: &ForwardState = &s.fwd;
    let editing = f.editing_id.is_some();
    let kind_idx = match &f.kind {
        ForwardKind::Local => 0,
        ForwardKind::Remote => 1,
        ForwardKind::Dynamic => 2,
    };

    let name_input = text_field(t, &f.name)
        .key("fwd-name")
        .label("Name")
        .placeholder("e.g. Grafana dashboard", t.faint)
        .on_edit(|s: &mut AppState| &mut s.fwd.name)
        .on_input_change(|s: &mut AppState, _| s.fwd.errors.name = None);
    let bind_host_input = text_field(t, &f.bind_host)
        .key("fwd-bind-host")
        .label("Bind address")
        .placeholder("127.0.0.1", t.faint)
        .on_edit(|s: &mut AppState| &mut s.fwd.bind_host)
        .on_input_change(|s: &mut AppState, _| s.fwd.errors.bind_host = None);
    let bind_port_input = mono_field(t, &f.bind_port)
        .key("fwd-bind-port")
        .label("Bind port")
        .placeholder("8080", t.faint)
        .on_edit(|s: &mut AppState| &mut s.fwd.bind_port)
        .on_input_change(|s: &mut AppState, _| s.fwd.errors.bind_port = None);
    let target_host_input = text_field(t, &f.target_host)
        .key("fwd-target-host")
        .label("Target host")
        .placeholder("localhost", t.faint)
        .on_edit(|s: &mut AppState| &mut s.fwd.target_host)
        .on_input_change(|s: &mut AppState, _| s.fwd.errors.target_host = None);
    let target_port_input = mono_field(t, &f.target_port)
        .key("fwd-target-port")
        .label("Target port")
        .placeholder("80", t.faint)
        .on_edit(|s: &mut AppState| &mut s.fwd.target_port)
        .on_input_change(|s: &mut AppState, _| s.fwd.errors.target_port = None);

    let mut form = col()
        .px(16.0)
        .py(14.0)
        .gap(12.0)
        .w_full()
        .child(field(
            t,
            "fwd-name",
            "Name",
            None,
            f.errors.name,
            name_input,
        ))
        .child(
            col()
                .w_full()
                .items_start()
                .gap(5.0)
                .child(
                    text("Forward type")
                        .font(ts::LABEL)
                        .color(t.text_soft)
                        .a11y_hidden(),
                )
                .child(segmented(
                    t,
                    "fwd-kind",
                    "Forward type",
                    306.0,
                    &[
                        ("local", "Local -L"),
                        ("remote", "Remote -R"),
                        ("dynamic", "Dynamic -D"),
                    ],
                    kind_idx,
                    |s, i| {
                        s.fwd_select_kind(match i {
                            0 => ForwardKind::Local,
                            1 => ForwardKind::Remote,
                            _ => ForwardKind::Dynamic,
                        });
                    },
                )),
        )
        .child(
            row()
                .w_full()
                .items_start()
                .gap(8.0)
                .child(
                    field(
                        t,
                        "fwd-bind-host",
                        "Bind address",
                        None,
                        f.errors.bind_host,
                        bind_host_input,
                    )
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(
                    field(
                        t,
                        "fwd-bind-port",
                        "Port",
                        None,
                        f.errors.bind_port,
                        bind_port_input,
                    )
                    .w(92.0)
                    .shrink(),
                ),
        );

    if f.kind == ForwardKind::Dynamic {
        form = form.child(note(
            t,
            "fwd-dynamic-note",
            NoteTone::Info,
            Icon::Globe,
            Some("SOCKS5 proxy"),
            "Dynamic forwarding listens on the bind address and routes traffic through the host. No target host is needed.",
        ));
    } else {
        form = form.child(
            row()
                .w_full()
                .items_start()
                .gap(8.0)
                .child(
                    field(
                        t,
                        "fwd-target-host",
                        "Target host",
                        None,
                        f.errors.target_host,
                        target_host_input,
                    )
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(
                    field(
                        t,
                        "fwd-target-port",
                        "Port",
                        None,
                        f.errors.target_port,
                        target_port_input,
                    )
                    .w(92.0)
                    .shrink(),
                ),
        );
    }

    // Host picker
    let mut host_list = col()
        .key("fwd-host-list")
        .w_full()
        .max_h(132.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .gap(2.0)
        .padding(4.0)
        .radius(R_MD)
        .fill(t.input_bg)
        .border(
            1.0,
            if f.errors.host.is_some() {
                t.danger
            } else {
                t.hairline
            },
        );
    for (i, h) in s.data.hosts.iter().enumerate() {
        let id = h.id;
        let selected = f.host_id == Some(id);
        let target = crate::model::host_target(&h.hostname, h.port, &h.username);
        host_list = host_list.child(
            row()
                .key(format!("fwd-host-{i}"))
                .role("radio")
                .label(h.label.clone())
                .checked(selected)
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w_full()
                .items_center()
                .gap(8.0)
                .px(7.0)
                .py(5.0)
                .radius(R_XS)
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
                .on_press(move |s: &mut AppState| s.fwd_select_host(id))
                .child(el().size(14.0, 14.0).radius(7.0).fill(t.input_bg).border(
                    if selected { 4.5 } else { 1.5 },
                    if selected { t.accent } else { t.hairline },
                ))
                .child(
                    text(h.label.clone())
                        .font(ts::SMALL_MEDIUM)
                        .color(t.text)
                        .truncate(),
                )
                .child(el().grow(1.0))
                .child(
                    text(target)
                        .font(ts::MONO_MICRO)
                        .color(t.muted)
                        .truncate()
                        .max_w(140.0),
                ),
        );
    }
    let host_list = host_list.children(f.errors.host.map(|e| {
        text(e.to_owned())
            .key("fwd-host-error")
            .role("alert")
            .font(ts::SMALL)
            .color(t.danger_text)
            .px(7.0)
            .pb(5.0)
    }));
    let host_list = if f.errors.host.is_some() {
        host_list.described_by("fwd-host-error")
    } else {
        host_list
    };

    form = form
        .child(
            col()
                .w_full()
                .items_start()
                .gap(5.0)
                .child(
                    text("Via host")
                        .font(ts::LABEL)
                        .color(if f.errors.host.is_some() {
                            t.danger_text
                        } else {
                            t.text_soft
                        })
                        .a11y_hidden(),
                )
                .child(host_list),
        )
        .child(
            switch_row(
                t,
                "fwd-auto-start",
                "Auto-start",
                Some("Start this tunnel when the host session connects."),
                f.auto_start,
                true,
            )
            .on_press(|s: &mut AppState| s.fwd.auto_start = !s.fwd.auto_start),
        )
        .child(el().h(2.0));

    let delete_bar: Option<El> = if editing && f.confirm_delete {
        Some(
            row()
                .key("fwd-delete-confirm-row")
                .w_full()
                .items_center()
                .gap(6.0)
                .padding(9.0)
                .radius(R_SM)
                .fill(t.danger_soft)
                .border(1.0, t.danger.alpha(0.36))
                .child(
                    text("Delete this rule?")
                        .font(ts::SMALL_MEDIUM)
                        .color(t.danger_text)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    btn_sm(t, "fwd-delete-cancel", "Cancel", BtnKind::Ghost)
                        .on_press(|s: &mut AppState| s.fwd_cancel_delete()),
                )
                .child(
                    btn_sm(t, "fwd-delete-confirm", "Delete", BtnKind::Danger)
                        .on_press(|s: &mut AppState, tx: &mut Tx| s.fwd_confirm_delete(tx)),
                ),
        )
    } else {
        None
    };

    let bottom_actions = row()
        .w_full()
        .items_center()
        .gap(6.0)
        .children(if editing && !f.confirm_delete {
            Some(
                btn_sm_icon(t, "fwd-delete", "Delete", Icon::Trash, BtnKind::SoftDanger)
                    .on_press(|s: &mut AppState| s.fwd_ask_delete()),
            )
        } else {
            None
        })
        .child(el().grow(1.0))
        .child(
            btn_sm(t, "fwd-cancel", "Cancel", BtnKind::Ghost)
                .on_press(|s: &mut AppState| s.fwd_cancel_form()),
        )
        .child(
            btn_sm_icon(
                t,
                "fwd-save",
                if editing { "Save rule" } else { "Add rule" },
                Icon::Check,
                BtnKind::Primary,
            )
            .on_press(|s: &mut AppState, tx: &mut Tx| s.fwd_save(tx)),
        );

    col()
        .key("fwd-form")
        .w(348.0)
        .h_full()
        .min_h(0.0)
        .fill(t.bg)
        .border_sides([0.0, 0.0, 0.0, 1.0], t.hairline_soft)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .px(16.0)
                .py(11.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
                .child(
                    text(if editing {
                        "Edit forwarding rule"
                    } else {
                        "New forwarding rule"
                    })
                    .font(ts::BODY_SEMI)
                    .color(t.text)
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(
                    icon_btn(
                        t,
                        "fwd-form-close",
                        Icon::X,
                        "Close rule form",
                        IconBtnKind::Ghost,
                    )
                    .on_press(|s: &mut AppState| s.fwd_cancel_form()),
                ),
        )
        .child(
            col()
                .key("fwd-form-scroll")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(form),
        )
        .child(
            col()
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(8.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
                .children(delete_bar)
                .child(bottom_actions),
        )
}

pub fn forwarding_overlay(s: &AppState, t: &Palette) -> El {
    let running = s.fwd_active_count();
    let total = s.data.forwards.len();

    let summary = row()
        .key("fwd-summary")
        .w_full()
        .items_center()
        .gap(8.0)
        .px(16.0)
        .py(9.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(if running > 0 {
            badge(t, format!("{running} running"), Tone::Success)
        } else {
            badge(t, "None running", Tone::Neutral)
        })
        .child(badge(t, format!("{total} rules"), Tone::Neutral))
        .child(
            text("Local -L and Remote -R forward TCP; Dynamic -D opens a SOCKS5 proxy.")
                .font(ts::SMALL)
                .color(t.muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            btn_sm_icon(t, "fwd-new", "New rule", Icon::Plus, BtnKind::Primary)
                .on_press(|s: &mut AppState| s.fwd_new()),
        );

    let mut rows = col().key("fwd-rows").w_full().gap(8.0).padding(12.0);
    if s.data.forwards.is_empty() {
        rows = rows.child(
            col().key("fwd-empty").w_full().items_center().gap(8.0).pt(46.0).px(24.0)
                .child(el().size(48.0, 48.0).radius(R_LG).fill(t.raised).border(1.0, t.hairline).center().child(icon(Icon::Forward, t.muted, 23.0)))
                .child(text("No forwarding rules yet").font(ts::BODY_MEDIUM).color(t.text_soft))
                .child(text("Create a rule to reach a service behind your SSH session, or to expose a local port to a remote host.").font(ts::SMALL).color(t.muted).align(rune::Align::Center).wrap().max_w(380.0))
                .child(el().h(2.0))
                .child(btn_sm_icon(t, "fwd-empty-new", "New rule", Icon::Plus, BtnKind::Primary).on_press(|s: &mut AppState| s.fwd_new())),
        );
    } else {
        for i in 0..s.data.forwards.len() {
            rows = rows.child(fwd_card(s, t, i));
        }
    }

    let list = col()
        .key("fwd-list")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(summary)
        .child(
            col()
                .key("fwd-scroll")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(rows),
        );

    let body = row()
        .key("fwd-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_stretch()
        .child(list)
        .children(s.fwd.form_open.then(|| fwd_form(s, t)));

    let dialog = dialog_surface(t, "forwarding-dialog", "forwarding-title", 960.0, Some(600.0))
        .modal_tx(true, AppState::close_overlay)
        .on_escape(AppState::close_overlay)
        .focus_return(s.overlay_return.clone())
        .child(
            col().w_full().px(20.0).pt(18.0).pb(14.0).border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
                .child(dialog_header(t, "Port forwarding", Some("Tunnels carried over your SSH sessions. Start, stop and organise rules per host."), "forwarding-title")),
        )
        .child(body);

    overlay_layer("overlay-layer-forwarding", t, LayerAlign::Center, dialog)
}

// =============================================================================================
// Settings
// =============================================================================================

fn setting_row(t: &Palette, label: &str, helper: &str, control: El) -> El {
    row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(16.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(label.to_owned()).font(ts::BODY_MEDIUM).color(t.text))
                .child(
                    text(helper.to_owned())
                        .font(ts::SMALL)
                        .color(t.muted)
                        .wrap(),
                ),
        )
        .child(control)
}

fn settings_section(t: &Palette, title: &str, rows: Vec<El>) -> El {
    col().w_full().gap(8.0).child(form_section(t, title)).child(
        col()
            .w_full()
            .gap(6.0)
            .padding(12.0)
            .radius(R_MD)
            .fill(t.raised)
            .border(1.0, t.hairline_soft)
            .children(rows),
    )
}

pub fn settings_overlay(s: &AppState, t: &Palette) -> El {
    let st = &s.settings;
    let live = s.is_live();
    let theme_idx = match st.theme {
        ThemePref::Dark => 0,
        ThemePref::Light => 1,
        ThemePref::System => 2,
    };
    let scroll_opts = [2_000usize, 10_000, 50_000];
    let scroll_idx = scroll_opts
        .iter()
        .position(|v| *v == st.scrollback)
        .unwrap_or(1);
    let lock_opts = [5u32, 15, 30, 60];
    let lock_idx = lock_opts
        .iter()
        .position(|v| *v == st.auto_lock_min)
        .unwrap_or(1);

    let appearance = settings_section(
        t,
        "Appearance",
        vec![
            setting_row(
                t,
                "Theme",
                "System follows your OS appearance. The sidebar stays brand navy; the terminal keeps its deep navy canvas.",
                segmented(
                    t,
                    "settings-theme",
                    "Theme",
                    228.0,
                    &[("dark", "Dark"), ("light", "Light"), ("system", "System")],
                    theme_idx,
                    |s, i| {
                        s.settings.theme = match i {
                            0 => ThemePref::Dark,
                            1 => ThemePref::Light,
                            _ => ThemePref::System,
                        };
                        s.settings_changed();
                    },
                ),
            ),
            switch_row(
                t,
                "settings-reduce-motion",
                "Reduce motion",
                Some("Snap transitions and reveals instead of sliding them."),
                st.reduce_motion,
                true,
            )
            .on_press(|s: &mut AppState| s.settings.reduce_motion = !s.settings.reduce_motion),
        ],
    );

    let terminal = settings_section(
        t,
        "Terminal",
        vec![
            setting_row(
                t,
                "Font size",
                "JetBrains Mono, measured in points. Applies to every open session immediately.",
                row()
                    .items_center()
                    .gap(6.0)
                    .child(
                        icon_btn_sz(
                            t,
                            "settings-font-dec",
                            Icon::Minus,
                            "Smaller terminal text",
                            IconBtnKind::Subtle,
                            28.0,
                            14.0,
                        )
                        .on_press(|s: &mut AppState| s.step_term_font(-1.0)),
                    )
                    .child(
                        text(if (st.term_px.fract()).abs() > 0.01 {
                            format!("{:.1} pt", st.term_px)
                        } else {
                            format!("{:.0} pt", st.term_px)
                        })
                        .font(ts::MONO_MEDIUM)
                        .color(t.text)
                        .w(52.0)
                        .align(rune::Align::Center),
                    )
                    .child(
                        icon_btn_sz(
                            t,
                            "settings-font-inc",
                            Icon::Plus,
                            "Larger terminal text",
                            IconBtnKind::Subtle,
                            28.0,
                            14.0,
                        )
                        .on_press(|s: &mut AppState| s.step_term_font(1.0)),
                    ),
            ),
            setting_row(
                t,
                "Scrollback limit",
                if live {
                    "Lines kept per session. Applies to sessions opened after the change."
                } else {
                    "Lines kept per session. The demo shell keeps a short buffer; this value is stored for the real terminal."
                },
                segmented(
                    t,
                    "settings-scrollback",
                    "Scrollback limit",
                    258.0,
                    &[("2000", "2,000"), ("10000", "10,000"), ("50000", "50,000")],
                    scroll_idx,
                    |s, i| {
                        s.settings.scrollback = [2_000usize, 10_000, 50_000][i.min(2)];
                        s.settings_changed();
                    },
                ),
            ),
        ],
    );

    let mut security_rows = vec![
        setting_row(
            t,
            "Auto-lock",
            if live {
                "Lock the vault after this much idle time. Requires a master password to unlock again."
            } else {
                "Lock the vault after this much idle time. The demo stores the preference only."
            },
            segmented(
                t,
                "settings-autolock",
                "Auto-lock after",
                258.0,
                &[
                    ("5", "5 min"),
                    ("15", "15 min"),
                    ("30", "30 min"),
                    ("60", "60 min"),
                ],
                lock_idx,
                |s, i| {
                    s.settings.auto_lock_min = [5u32, 15, 30, 60][i.min(3)];
                    s.settings_changed();
                },
            ),
        ),
        switch_row(
            t,
            "settings-lock-disconnects",
            "Lock disconnects sessions",
            Some("When the vault locks, open SSH sessions close and scrollback is cleared."),
            st.lock_disconnects,
            true,
        )
        .on_press(|s: &mut AppState| {
            s.settings.lock_disconnects = !s.settings.lock_disconnects;
            s.settings_changed();
        }),
    ];
    if live {
        security_rows.push(
            switch_row(
                t,
                "settings-restore-workspace",
                "Restore tabs on unlock",
                Some("Reopen saved host tabs as disconnected sessions when the vault unlocks. Sessions never connect on their own."),
                st.restore_workspace,
                true,
            )
            .on_press(|s: &mut AppState| {
                s.settings.restore_workspace = !s.settings.restore_workspace;
                s.settings_changed();
            }),
        );
        security_rows.push(
            switch_row(
                t,
                "settings-confirm-snippets",
                "Confirm before running snippets",
                Some("Ask before sending a snippet's command and Enter to a live terminal."),
                st.confirm_snippet_run,
                true,
            )
            .on_press(|s: &mut AppState| {
                s.settings.confirm_snippet_run = !s.settings.confirm_snippet_run;
                s.settings_changed();
            }),
        );
        // Master password change + Windows unlock (live only; both run on the job runner).
        security_rows.extend(live_security_rows(s, t));
    }
    security_rows.push(note(
        t,
        "settings-security-note",
        NoteTone::Info,
        Icon::ShieldCheck,
        Some("Secrets stay sealed"),
        "Host passwords, private keys and key passphrases are encrypted by the vault. They are never shown in the sidebar, terminal, exports or logs unless you unlock them.",
    ));
    let security = settings_section(t, "Security", security_rows);
    // Updates is live-only: the demo backend never checks the network, and demo scenes stay
    // pixel-identical.
    let updates = live.then(|| live_updates_section(s, t));

    let about_row = row()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(if live {
                        format!("RustyTerm {CURRENT_VERSION} · local vault, live SSH sessions")
                    } else {
                        format!("RustyTerm {CURRENT_VERSION} · demo build")
                    })
                    .font(ts::BODY_MEDIUM)
                    .color(t.text),
                )
                .child(
                    text("Rune UI pinned fe9b5cf · Montserrat & JetBrains Mono under SIL OFL 1.1 · No telemetry, no accounts, no cloud sync.")
                        .font(ts::SMALL)
                        .color(t.muted)
                        .wrap(),
                ),
        )
        .children((!live).then(|| {
            btn_sm_icon(t, "settings-reset-demo", "Reset demo data", Icon::Refresh, BtnKind::Subtle).on_press(|s: &mut AppState, tx: &mut Tx| {
                *s = AppState::demo();
                s.push_toast(crate::state::ToastKind::Success, "Demo data reset");
                tx.instant();
            })
        }));
    let about = settings_section(t, "About", vec![about_row]);

    let body = col()
        .key("settings-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .w_full()
                .px(24.0)
                .py(18.0)
                .gap(18.0)
                .child(appearance)
                .child(terminal)
                .child(security)
                .children(updates)
                .child(about),
        );

    let dialog = dialog_surface(t, "settings-dialog", "settings-title", 760.0, Some(640.0))
        .modal_tx(true, AppState::close_overlay)
        .on_escape(AppState::close_overlay)
        .focus_return(s.overlay_return.clone())
        .child(
            col().w_full().px(20.0).pt(18.0).pb(14.0).border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
                .child(dialog_header(t, "Settings", Some(if live {
                    "Appearance, terminal defaults and vault behaviour. Changes are saved to the encrypted vault."
                } else {
                    "Appearance, terminal defaults and vault behaviour. Changes apply immediately in the demo."
                }), "settings-title")),
        )
        .child(body);

    overlay_layer("overlay-layer-settings", t, LayerAlign::Center, dialog)
}

/// Live Settings → Security: change master password and toggle Windows unlock. Every field is
/// write-only (`.secure()`, cleared by the submit handler before the job starts).
fn live_security_rows(s: &AppState, t: &Palette) -> Vec<El> {
    let sec = &s.live_ui.sec;
    let busy = s.security_busy_label();
    let mut rows: Vec<El> = Vec::new();

    if let Some(err) = &sec.error {
        rows.push(
            el().key("security-error")
                .role("alert")
                .w_full()
                .child(note(
                    t,
                    "security-error-note",
                    NoteTone::Danger,
                    Icon::Warning,
                    None,
                    err.clone(),
                )),
        );
    } else if let Some(ok) = &sec.success {
        rows.push(el().key("security-success").w_full().child(note(
            t,
            "security-success-note",
            NoteTone::Success,
            Icon::Check,
            None,
            ok.clone(),
        )));
    }

    // ---- Master password change -------------------------------------------------------------
    let current = text_field(t, &sec.current_pw)
        .key("security-current-password")
        .label("Current password")
        .placeholder("Current master password", t.faint)
        .secure()
        .on_edit(|s: &mut AppState| &mut s.live_ui.sec.current_pw)
        .on_input_change(|s: &mut AppState, _| s.sec_clear_messages());
    let new_pw = text_field(t, &sec.new_pw)
        .key("security-new-password")
        .label("New password")
        .placeholder("At least 10 characters", t.faint)
        .secure()
        .on_edit(|s: &mut AppState| &mut s.live_ui.sec.new_pw)
        .on_input_change(|s: &mut AppState, _| s.sec_clear_messages());
    let confirm = text_field(t, &sec.confirm_pw)
        .key("security-confirm-password")
        .label("Confirm new password")
        .placeholder("Type it again", t.faint)
        .secure()
        .on_edit(|s: &mut AppState| &mut s.live_ui.sec.confirm_pw)
        .on_input_change(|s: &mut AppState, _| s.sec_clear_messages())
        .on_submit(|s: &mut AppState, tx: &mut Tx| s.change_master_password_submit(tx));
    let change_btn = if let Some(label) = busy {
        btn_off_icon(
            t,
            "security-change-password",
            label,
            Icon::Lock,
            BtnKind::Primary,
        )
    } else {
        btn_icon(
            t,
            "security-change-password",
            "Change master password",
            Icon::Lock,
            BtnKind::Primary,
        )
        .on_press(|s: &mut AppState, tx: &mut Tx| s.change_master_password_submit(tx))
    };
    rows.push(
        col()
            .key("security-password-card")
            .w_full()
            .gap(10.0)
            .padding(12.0)
            .radius(R_MD)
            .fill(t.raised)
            .border(1.0, t.hairline_soft)
            .child(
                text("Change master password")
                    .font(ts::BODY_SEMI)
                    .color(t.text),
            )
            .child(
                text("Re-wraps the vault key with a new password. Hosts, keys and existing exports stay the same; the next unlock needs the new password.")
                    .font(ts::SMALL)
                    .color(t.muted)
                    .wrap(),
            )
            .child(
                row()
                    .w_full()
                    .items_start()
                    .gap(10.0)
                    .child(
                        field(
                            t,
                            "security-current-password",
                            "Current password",
                            None,
                            None,
                            current,
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(
                        field(
                            t,
                            "security-new-password",
                            "New password",
                            None,
                            None,
                            new_pw,
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(
                        field(
                            t,
                            "security-confirm-password",
                            "Confirm new password",
                            None,
                            None,
                            confirm,
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_end()
                    .child(change_btn),
            ),
    );

    // ---- Windows unlock ---------------------------------------------------------------------
    let remember_on = s.live_remember_enabled();
    let remember_pw = text_field(t, &sec.remember_pw)
        .key("security-remember-password")
        .label("Master password")
        .placeholder("Confirm with your master password", t.faint)
        .secure()
        .on_edit(|s: &mut AppState| &mut s.live_ui.sec.remember_pw)
        .on_input_change(|s: &mut AppState, _| s.sec_clear_messages());
    let toggle_btn = if let Some(label) = busy {
        btn_off_icon(
            t,
            if remember_on {
                "security-disable-remember"
            } else {
                "security-enable-remember"
            },
            label,
            Icon::Shield,
            BtnKind::Secondary,
        )
    } else if remember_on {
        btn_icon(
            t,
            "security-disable-remember",
            "Turn off Windows unlock",
            Icon::Shield,
            BtnKind::Secondary,
        )
        .on_press(|s: &mut AppState, tx: &mut Tx| s.remember_device_toggle_submit(false, tx))
    } else {
        btn_icon(
            t,
            "security-enable-remember",
            "Turn on Windows unlock",
            Icon::Shield,
            BtnKind::Secondary,
        )
        .on_press(|s: &mut AppState, tx: &mut Tx| s.remember_device_toggle_submit(true, tx))
    };
    rows.push(
        col()
            .key("security-remember-card")
            .w_full()
            .gap(10.0)
            .padding(12.0)
            .radius(R_MD)
            .fill(t.raised)
            .border(1.0, t.hairline_soft)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(8.0)
                    .child(
                        text("Windows unlock")
                            .font(ts::BODY_SEMI)
                            .color(t.text)
                            .grow(1.0),
                    )
                    .child(if remember_on {
                        badge(t, "On for this PC", Tone::Success)
                    } else {
                        badge(t, "Off", Tone::Neutral)
                    }),
            )
            .child(
                text(if remember_on {
                    "This PC can unlock the vault with your Windows account (Windows Credential Manager). Turning it off means every unlock asks for the master password. An explicit lock also removes it."
                } else {
                    "Store a device key in Windows Credential Manager so this PC can unlock the vault with your Windows account. Your master password is required to turn it on."
                })
                .font(ts::SMALL)
                .color(t.muted)
                .wrap(),
            )
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(8.0)
                    .child(
                        field(
                            t,
                            "security-remember-password",
                            "Master password",
                            None,
                            None,
                            remember_pw,
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(toggle_btn),
            ),
    );
    rows
}

/// Live Settings → Updates (ui-spec §5.14): current version, phase status line with the action
/// that fits it, the two persisted toggles and the footnote. Release notes are shown as a
/// truncated plain-text preview of the remote text.
fn live_updates_section(s: &AppState, t: &Palette) -> El {
    let phase = &s.live_ui.updater.phase;

    let version_row = el()
        .key("settings-updates-version")
        .w_full()
        .child(setting_row(
            t,
            "Current version",
            "The RustyTerm build installed on this PC.",
            badge(t, format!("v{CURRENT_VERSION}"), Tone::Neutral),
        ));

    let (icon_kind, icon_color): (Icon, Color) = match phase {
        UpdatePhase::Idle | UpdatePhase::Checking => (Icon::Refresh, t.accent_text),
        UpdatePhase::UpToDate => (Icon::Check, t.success_text),
        UpdatePhase::Available { .. } | UpdatePhase::Downloading { .. } => {
            (Icon::Download, t.accent_text)
        }
        UpdatePhase::Ready { .. } => (Icon::Check, t.success_text),
        UpdatePhase::ManualDownload { .. } => (Icon::Globe, t.accent_text),
        UpdatePhase::Error { .. } => (Icon::Warning, t.danger_text),
    };
    let (title, detail, is_error): (String, String, bool) = match phase {
        UpdatePhase::Idle => (
            "Not checked yet".into(),
            "Check GitHub Releases for a newer signed build.".into(),
            false,
        ),
        UpdatePhase::Checking => (
            "Checking for updates…".into(),
            "Looking up the latest release on GitHub.".into(),
            false,
        ),
        UpdatePhase::UpToDate => (
            "You're up to date".into(),
            format!("RustyTerm {CURRENT_VERSION} is the latest release."),
            false,
        ),
        UpdatePhase::Available { version, .. } => (
            format!("Update v{version} available"),
            "Download and verify it in the background. Nothing restarts until you choose Restart now."
                .into(),
            false,
        ),
        UpdatePhase::Downloading { version, .. } => (
            format!("Downloading v{version}…"),
            "Verifying the release signature and checksum, then staging it next to RustyTerm."
                .into(),
            false,
        ),
        UpdatePhase::Ready { version, .. } => (
            "Update ready".into(),
            format!(
                "v{version} is verified and staged. It installs when you restart, or at the next launch."
            ),
            false,
        ),
        UpdatePhase::ManualDownload { version, reason, .. } => (
            if version.is_empty() {
                "Manual update".into()
            } else {
                format!("Update v{version} available — download from GitHub")
            },
            reason.clone(),
            false,
        ),
        UpdatePhase::Error { message } => ("Update check failed".into(), message.clone(), true),
    };

    let mut actions = row().items_center().gap(6.0);
    match phase {
        UpdatePhase::Idle => {
            actions = actions.child(updates_check_button(s, t, "Check for updates"));
        }
        UpdatePhase::Checking => {
            actions = actions.child(btn_off_icon(
                t,
                "settings-update-now",
                "Checking…",
                Icon::Refresh,
                BtnKind::Secondary,
            ));
        }
        UpdatePhase::UpToDate => {
            actions = actions.child(updates_check_button(s, t, "Check again"));
        }
        UpdatePhase::Available { .. } => {
            if s.live_ui.updater.active.is_some() {
                actions = actions.child(btn_off_icon(
                    t,
                    "settings-update-download",
                    "Download",
                    Icon::Download,
                    BtnKind::Primary,
                ));
            } else {
                actions = actions.child(
                    btn_icon(
                        t,
                        "settings-update-download",
                        "Download",
                        Icon::Download,
                        BtnKind::Primary,
                    )
                    .on_press(|s: &mut AppState, _tx: &mut Tx| {
                        s.live_updater_download_from_settings();
                    }),
                );
            }
        }
        UpdatePhase::Downloading { .. } => {
            actions = actions.child(btn_off_icon(
                t,
                "settings-update-download",
                "Downloading…",
                Icon::Download,
                BtnKind::Primary,
            ));
        }
        UpdatePhase::Ready { html_url, .. } => {
            actions = actions.child(updates_restart_button(s, t));
            let url = html_url.clone();
            actions = actions.child(
                btn_icon(
                    t,
                    "settings-update-notes",
                    "Release notes",
                    Icon::FileText,
                    BtnKind::Ghost,
                )
                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                    s.live_update_open_release(&url, tx);
                }),
            );
        }
        UpdatePhase::ManualDownload { html_url, .. } => {
            let url = html_url.clone();
            actions = actions.child(
                btn_icon(
                    t,
                    "settings-update-github",
                    "Download from GitHub",
                    Icon::Globe,
                    BtnKind::Secondary,
                )
                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                    s.live_update_open_release(&url, tx);
                }),
            );
        }
        UpdatePhase::Error { .. } => {
            actions = actions.child(updates_check_button(s, t, "Check for updates"));
        }
    }

    let card = row()
        .key("settings-updates-card")
        .w_full()
        .items_start()
        .gap(10.0)
        .padding(12.0)
        .radius(R_MD)
        .fill(t.raised)
        .border(1.0, t.hairline_soft)
        .child(el().mt(1.0).child(icon(icon_kind, icon_color, 16.0)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(title)
                        .key("settings-updates-status")
                        .font(ts::BODY_MEDIUM)
                        .color(if is_error { t.danger_text } else { t.text })
                        .wrap(),
                )
                .child(text(detail).font(ts::SMALL).color(t.muted).wrap()),
        )
        .child(actions);

    let notes = match phase {
        UpdatePhase::Available { notes, .. } | UpdatePhase::Ready { notes, .. } => {
            notes_preview(notes)
        }
        _ => String::new(),
    };
    let status: El = if notes.is_empty() {
        card
    } else {
        col().w_full().gap(8.0).child(card).child(
            col()
                .key("settings-updates-notes-preview")
                .w_full()
                .gap(4.0)
                .padding(10.0)
                .radius(R_MD)
                .fill(t.bg)
                .border(1.0, t.hairline_soft)
                .child(text("Release notes").font(ts::LABEL).color(t.muted))
                .child(text(notes).font(ts::SMALL).color(t.text_soft).wrap()),
        )
    };

    let check_toggle = switch_row(
        t,
        "settings-update-check",
        "Check for updates on startup",
        Some("Ask GitHub for a newer release after you unlock the vault, at most once every 24 hours."),
        s.settings.check_updates_on_startup,
        true,
    )
    .on_press(|s: &mut AppState| {
        s.settings.check_updates_on_startup = !s.settings.check_updates_on_startup;
        s.settings_changed();
    });
    let auto_toggle = switch_row(
        t,
        "settings-update-auto",
        "Download updates automatically",
        Some("Download, verify and stage new releases in the background. RustyTerm still restarts only when you choose Restart now."),
        s.settings.auto_download_updates,
        true,
    )
    .on_press(|s: &mut AppState| {
        s.settings.auto_download_updates = !s.settings.auto_download_updates;
        s.settings_changed();
    });
    let footnote = note(
        t,
        "settings-updates-footnote",
        NoteTone::Info,
        Icon::Info,
        None,
        CHECK_FOOTNOTE,
    );

    settings_section(
        t,
        "Updates",
        vec![version_row, status, check_toggle, auto_toggle, footnote],
    )
}

fn updates_check_button(s: &AppState, t: &Palette, label: &str) -> El {
    if s.live_ui.updater.active.is_some() {
        btn_off_icon(
            t,
            "settings-update-now",
            label,
            Icon::Refresh,
            BtnKind::Secondary,
        )
    } else {
        btn_icon(
            t,
            "settings-update-now",
            label,
            Icon::Refresh,
            BtnKind::Secondary,
        )
        .on_press(|s: &mut AppState, _tx: &mut Tx| {
            s.live_updater_check(false);
        })
    }
}

fn updates_restart_button(s: &AppState, t: &Palette) -> El {
    if let Some(reason) = restart_blocked_reason(s) {
        btn_off_icon(
            t,
            "settings-update-restart",
            "Restart now",
            Icon::Refresh,
            BtnKind::Primary,
        )
        .help(reason)
    } else {
        btn_icon(
            t,
            "settings-update-restart",
            "Restart now",
            Icon::Refresh,
            BtnKind::Primary,
        )
        .on_press(|s: &mut AppState, tx: &mut Tx| s.live_update_restart_now(tx))
    }
}
