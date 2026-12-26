//! Import / Export wizard overlay.
//!
//! Export: scope summary → protection choice → destination → validation → ready state.
//! Import: pick a sample file → password → preview grouped by type with an explicit blocking
//! host-key conflict → apply → report. The demo keeps "files" in memory; nothing touches disk.

use std::path::Path;

use rune::{Color, Cursor, El, ScrollSpec, Tx, col, el, row, text};

use crate::backend::{
    EntityCounts, ImportAction, ImportCounts, ImportEntity, ImportEntry, OpenSshPlan,
    OpenSshPlanEntry,
};
use crate::icons::{Icon, icon};
use crate::live_ie::{LiveIeMode, LiveImportStage, LiveOpenSshStage, import_file_meta};
use crate::model::{ImportPreviewCounts, fps};
use crate::state::{AppState, IeTab, ImportFile, ImportStage};
use crate::theme::{Palette, metrics::*, ts};
use crate::ui::{
    BtnKind, LayerAlign, NoteTone, Tone, badge, btn, btn_icon, btn_off_icon, btn_sm, dialog_header,
    dialog_surface, field, form_section, kbd, note, overlay_layer, segmented, switch_row,
    text_field,
};

fn radio_dot(t: &Palette, selected: bool, disabled: bool) -> El {
    let accent = if disabled { t.faint } else { t.accent };
    el().size(16.0, 16.0).radius(8.0).fill(t.input_bg).border(
        if selected { 5.0 } else { 1.5 },
        if selected { accent } else { t.hairline },
    )
}

fn count_cell(t: &Palette, n: usize, zero_dash: bool) -> El {
    if n == 0 && zero_dash {
        text("—".to_owned()).font(ts::SMALL).color(t.faint)
    } else if n == 0 {
        text("0".to_owned()).font(ts::MONO_MICRO).color(t.faint)
    } else {
        text(n.to_string()).font(ts::MONO_MEDIUM).color(t.text)
    }
}

fn preview_row(
    t: &Palette,
    key: &str,
    name: &str,
    ic: Icon,
    counts: (usize, usize, usize, usize),
    last: bool,
) -> El {
    let (new, replace, skip, conflict) = counts;
    let mut r = row()
        .key(key.to_owned())
        .w_full()
        .h(42.0)
        .min_h(42.0)
        .items_center()
        .gap(8.0)
        .px(12.0)
        .fill(if conflict > 0 {
            t.danger.alpha(0.10)
        } else {
            Color::TRANSPARENT
        });
    if !last {
        r = r.border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft);
    }
    r.child(icon(
        ic,
        if conflict > 0 { t.danger_text } else { t.muted },
        15.0,
    ))
    .child(
        text(name.to_owned())
            .font(ts::BODY_MEDIUM)
            .color(t.text)
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
    )
    .child(el().w(70.0).child(count_cell(t, new, false)))
    .child(el().w(70.0).child(count_cell(t, replace, true)))
    .child(el().w(56.0).child(count_cell(t, skip, true)))
    .child(el().w(128.0).child(if conflict > 0 {
        badge(t, format!("{conflict} conflict"), Tone::Danger)
    } else {
        text("—".to_owned()).font(ts::SMALL).color(t.faint)
    }))
}

fn preview_header(t: &Palette) -> El {
    row()
        .key("import-preview-head")
        .w_full()
        .h(32.0)
        .min_h(32.0)
        .items_center()
        .gap(8.0)
        .px(12.0)
        .fill(t.raised)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(el().w(23.0))
        .child(text("Item").font(ts::LABEL).color(t.muted).grow(1.0))
        .child(text("New").font(ts::LABEL).color(t.muted).w(70.0))
        .child(text("Replace").font(ts::LABEL).color(t.muted).w(70.0))
        .child(text("Skip").font(ts::LABEL).color(t.muted).w(56.0))
        .child(text("Conflict").font(ts::LABEL).color(t.muted).w(128.0))
}

fn ie_tabs(t: &Palette, tab: IeTab) -> El {
    row()
        .key("ie-tabs")
        .w_full()
        .items_center()
        .gap(10.0)
        .px(24.0)
        .py(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(segmented(
            t,
            "ie-tab",
            "Import or export",
            252.0,
            &[("export", "Export vault"), ("import", "Import file")],
            if tab == IeTab::Export { 0 } else { 1 },
            |s, i| s.ie_switch_tab(if i == 0 { IeTab::Export } else { IeTab::Import }),
        ))
        .child(
            text(match tab {
                IeTab::Export => "A portable .rustyterm file of this vault's data.",
                IeTab::Import => "Preview every change before anything is written.",
            })
            .font(ts::SMALL)
            .color(t.muted)
            .truncate()
            .grow(1.0)
            .min_w(0.0),
        )
}

// ---------------------------------------------------------------------------------------------
// Export tab
// ---------------------------------------------------------------------------------------------

fn scope_chip(t: &Palette, ic: Icon, label: &str, n: usize) -> El {
    row()
        .h(30.0)
        .items_center()
        .gap(6.0)
        .px(9.0)
        .radius(R_SM)
        .fill(t.panel)
        .border(1.0, t.hairline)
        .child(icon(ic, t.muted, 14.0))
        .child(
            text(format!("{n} {label}"))
                .font(ts::SMALL_MEDIUM)
                .color(t.text_soft),
        )
}

fn export_done_view(s: &AppState, t: &Palette) -> El {
    let ie = &s.ie;
    let d = &s.data;
    let fwds = d.forwards.len();
    let path = format!(
        "C:\\Users\\you\\Documents\\RustyTerm\\{}",
        ie.export_name.text.trim()
    );
    let protection = if ie.export_plain {
        note(
            t,
            "export-ready-plain-note",
            NoteTone::Warning,
            Icon::Warning,
            Some("This file is plain text"),
            "Anyone who opens it can read your hosts, key metadata, snippets and tunnels. Delete it as soon as the transfer is done.",
        )
    } else {
        note(
            t,
            "export-ready-encrypted-note",
            NoteTone::Success,
            Icon::ShieldCheck,
            Some("Encrypted with your export password"),
            "Same v1 envelope as the vault: Argon2id key derivation, XChaCha20-Poly1305 authenticated encryption. Keep the password somewhere separate from the file.",
        )
    };

    col()
        .key("export-done")
        .w_full()
        .items_start()
        .gap(14.0)
        .child(
            row()
                .items_center()
                .gap(11.0)
                .child(
                    el().size(42.0, 42.0)
                        .radius(R_MD)
                        .fill(t.success_soft)
                        .border(1.0, t.success.alpha(0.4))
                        .center()
                        .child(icon(Icon::Check, t.success_text, 21.0)),
                )
                .child(
                    col()
                        .gap(2.0)
                        .child(
                            text("Export ready")
                                .role("heading")
                                .level(3)
                                .font(ts::H1)
                                .color(t.text),
                        )
                        .child(
                            text(format!("{} · ready to save", ie.export_name.text.trim()))
                                .font(ts::SMALL)
                                .color(t.muted),
                        ),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .padding(12.0)
                .radius(R_MD)
                .fill(t.input_bg)
                .border(1.0, t.hairline)
                .child(text("Destination").font(ts::LABEL).color(t.muted))
                .child(text(path).font(ts::MONO).color(t.text_soft).wrap_anywhere())
                .child(
                    text("Demo build: the file is assembled in memory and not written to disk.")
                        .font(ts::SMALL)
                        .color(t.muted)
                        .wrap(),
                ),
        )
        .child(
            row()
                .flex_wrap()
                .gap(6.0)
                .child(scope_chip(t, Icon::Server, "hosts", d.hosts.len()))
                .child(scope_chip(t, Icon::Key, "keys", d.keys.len()))
                .child(scope_chip(
                    t,
                    Icon::ShieldCheck,
                    "known hosts",
                    d.known_hosts.len(),
                ))
                .child(scope_chip(t, Icon::Snippets, "snippets", d.snippets.len()))
                .child(scope_chip(t, Icon::Forward, "forwards", fwds)),
        )
        .child(protection)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .mt(2.0)
                .child(
                    btn_icon(t, "ie-done", "Done", Icon::Check, BtnKind::Primary)
                        .on_press(AppState::close_overlay),
                )
                .child(
                    btn_icon(
                        t,
                        "ie-export-another",
                        "Export another",
                        Icon::Refresh,
                        BtnKind::Secondary,
                    )
                    .on_press(|s: &mut AppState| s.ie_export_another()),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn mode_card(
    t: &Palette,
    key: &str,
    title: &str,
    tag: &str,
    tone: Tone,
    body: &str,
    selected: bool,
    caution: bool,
) -> El {
    // A selected "Plain text" card is tinted with the danger colour so the risky choice never
    // looks like the recommended one.
    let sel_accent = if caution { t.danger } else { t.accent };
    let sel_fill = if caution {
        t.danger.alpha(0.10)
    } else {
        t.accent_soft
    };
    let sel_border = if caution {
        t.danger.alpha(0.5)
    } else {
        t.accent_line
    };
    let sel_hover = if caution {
        t.danger.alpha(0.15)
    } else {
        t.accent.alpha(0.18)
    };
    let radio = el().size(16.0, 16.0).radius(8.0).fill(t.input_bg).border(
        if selected { 5.0 } else { 1.5 },
        if selected { sel_accent } else { t.hairline },
    );
    col()
        .key(key)
        .role("radio")
        .label(title.to_owned())
        .checked(selected)
        .a11y_selected(selected)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .padding(12.0)
        .radius(R_MD)
        .fill(if selected { sel_fill } else { t.raised })
        .hover_fill(if selected { sel_hover } else { t.hover })
        .border(1.0, if selected { sel_border } else { t.hairline })
        .focus_ring(2.0, 2.0, t.focus)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(radio)
                .child(
                    text(title.to_owned())
                        .font(ts::BODY_MEDIUM)
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(badge(t, tag, tone)),
        )
        .child(text(body.to_owned()).font(ts::SMALL).color(t.muted).wrap())
}

fn export_body(s: &AppState, t: &Palette) -> El {
    let ie = &s.ie;
    let d = &s.data;
    if ie.export_done {
        return col()
            .key("ie-body")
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
                    .child(export_done_view(s, t)),
            );
    }

    let fwds = d.forwards.len();
    let scope = col().w_full().gap(8.0).padding(12.0).radius(R_MD).fill(t.raised).border(1.0, t.hairline_soft)
        .child(
            row().w_full().items_center().gap(8.0)
                .child(text("What's included").font(ts::BODY_SEMI).color(t.text).grow(1.0))
                .child(badge(t, "Settings excluded", Tone::Neutral)),
        )
        .child(
            row().w_full().flex_wrap().gap(6.0)
                .child(scope_chip(t, Icon::Server, "hosts", d.hosts.len()))
                .child(scope_chip(t, Icon::Key, "SSH keys", d.keys.len()))
                .child(scope_chip(t, Icon::ShieldCheck, "known hosts", d.known_hosts.len()))
                .child(scope_chip(t, Icon::Snippets, "snippets", d.snippets.len()))
                .child(scope_chip(t, Icon::Globe, "groups", d.groups.len()))
                .child(scope_chip(t, Icon::Forward, "forward rules", fwds)),
        )
        .child(text("Settings, window layout, transfer history and session scrollback are never exported.").font(ts::SMALL).color(t.muted).wrap());

    let encrypted_selected = !ie.export_plain;
    let modes = row().w_full().items_stretch().gap(10.0)
        .child(
            mode_card(
                t,
                "export-mode-encrypted",
                "Encrypted",
                "Recommended",
                Tone::Accent,
                "Sealed with a password you choose. The same envelope as your vault: Argon2id + XChaCha20-Poly1305.",
                encrypted_selected,
                false,
            )
            .on_press(|s: &mut AppState| s.ie_set_export_plain(false)),
        )
        .child(
            mode_card(
                t,
                "export-mode-plain",
                "Plain text",
                "Not recommended",
                Tone::Danger,
                "Anyone who opens the file can read your hosts, key metadata, snippets and tunnels.",
                !encrypted_selected,
                true,
            )
            .on_press(|s: &mut AppState| s.ie_set_export_plain(true)),
        );

    let mut form = col()
        .w_full()
        .gap(11.0)
        .child(scope)
        .child(form_section(t, "Protection"))
        .child(modes);

    if ie.export_plain {
        let mut ack = switch_row(
            t,
            "export-plain-ack",
            "I understand secrets in this file will be readable",
            Some("Only use plain text for a temporary transfer you will delete right after."),
            ie.export_ack,
            true,
        )
        .on_press(|s: &mut AppState| s.ie_toggle_export_ack());
        if let Some(e) = ie.export_errors.ack {
            ack = ack.border(1.0, t.danger.alpha(0.5));
            form = form.child(ack).child(
                text(e)
                    .key("export-ack-error")
                    .role("alert")
                    .font(ts::SMALL)
                    .color(t.danger_text)
                    .wrap(),
            );
        } else {
            form = form.child(ack);
        }
    } else {
        let pw = text_field(t, &ie.export_pw)
            .key("export-password")
            .label("Password")
            .placeholder("At least 10 characters", t.faint)
            .secure()
            .on_edit(|s: &mut AppState| &mut s.ie.export_pw)
            .on_input_change(|s: &mut AppState, _| {
                s.ie.export_errors.pw = None;
                s.ie.export_errors.confirm = None;
            });
        let pw2 = text_field(t, &ie.export_pw2)
            .key("export-password-confirm")
            .label("Confirm password")
            .placeholder("Type it again", t.faint)
            .secure()
            .on_edit(|s: &mut AppState| &mut s.ie.export_pw2)
            .on_input_change(|s: &mut AppState, _| s.ie.export_errors.confirm = None);
        form = form
            .child(
                row()
                    .w_full()
                    .items_start()
                    .gap(10.0)
                    .child(
                        field(
                            t,
                            "export-password",
                            "Password",
                            None,
                            ie.export_errors.pw,
                            pw,
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(
                        field(
                            t,
                            "export-password-confirm",
                            "Confirm password",
                            None,
                            ie.export_errors.confirm,
                            pw2,
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    ),
            )
            .child(
                text("You'll need this password to import the file. It isn't stored anywhere.")
                    .font(ts::SMALL)
                    .color(t.muted)
                    .wrap(),
            );
    }

    let name = text_field(t, &ie.export_name)
        .key("export-name")
        .label("File name")
        .placeholder("rustyterm-export-2026-12-25.rustyterm", t.faint)
        .on_edit(|s: &mut AppState| &mut s.ie.export_name)
        .on_input_change(|s: &mut AppState, _| s.ie.export_errors.name = None);

    form = form.child(form_section(t, "Destination")).child(field(
        t,
        "export-name",
        "File name",
        Some("Saved to C:\\Users\\you\\Documents\\RustyTerm. Demo build: kept in memory."),
        ie.export_errors.name,
        name,
    ));

    col()
        .key("ie-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().px(24.0).py(14.0).child(form))
}

// ---------------------------------------------------------------------------------------------
// Import tab
// ---------------------------------------------------------------------------------------------

fn file_option(t: &Palette, key: &str, file: ImportFile, taupe_badge: Tone, selected: bool) -> El {
    col()
        .key(key)
        .role("radio")
        .label(file.name())
        .checked(selected)
        .a11y_selected(selected)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .min_w(0.0)
        .gap(5.0)
        .padding(12.0)
        .radius(R_MD)
        .fill(if selected { t.accent_soft } else { t.raised })
        .hover_fill(if selected {
            t.accent.alpha(0.18)
        } else {
            t.hover
        })
        .border(1.0, if selected { t.accent_line } else { t.hairline })
        .focus_ring(2.0, 2.0, t.focus)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(radio_dot(t, selected, false))
                .child(icon(
                    Icon::FileText,
                    if selected { t.accent_text } else { t.muted },
                    15.0,
                ))
                .child(
                    text(file.name())
                        .font(ts::MONO_MICRO)
                        .color(t.text)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(badge(
                    t,
                    if file == ImportFile::Encrypted {
                        "Encrypted"
                    } else {
                        "Plain text"
                    },
                    taupe_badge,
                )),
        )
        .child(text(file.meta()).font(ts::SMALL).color(t.muted).truncate())
}

fn conflict_fingerprint(t: &Palette, label: &str, fp: &str, danger: bool) -> El {
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(
            text(label.to_owned())
                .font(ts::SMALL)
                .color(t.muted)
                .w(88.0),
        )
        .child(
            text(fp.to_owned())
                .font(ts::MONO_MICRO)
                .color(if danger { t.danger_text } else { t.text_soft })
                .truncate_middle()
                .grow(1.0)
                .min_w(0.0),
        )
}

fn import_preview_view(s: &AppState, t: &Palette) -> El {
    let ie = &s.ie;
    let c: ImportPreviewCounts = crate::actions::import_counts();
    let keep = ie.import_conflict_keep;
    let file = ie.import_file;

    let table = col()
        .key("import-preview")
        .w_full()
        .gap(0.0)
        .radius(R_MD)
        .border(1.0, t.hairline)
        .clip_rounded(R_MD)
        .child(preview_header(t))
        .child(preview_row(
            t,
            "import-row-hosts",
            "Hosts",
            Icon::Server,
            (c.hosts_new, c.hosts_replace, c.hosts_skip, 0),
            false,
        ))
        .child(preview_row(
            t,
            "import-row-keys",
            "SSH keys",
            Icon::Key,
            (c.keys_new, c.keys_replace, c.keys_skip, 0),
            false,
        ))
        .child(preview_row(
            t,
            "import-row-known",
            "Known hosts",
            Icon::ShieldCheck,
            (c.known_new, 0, 0, c.known_conflict),
            false,
        ))
        .child(preview_row(
            t,
            "import-row-snippets",
            "Snippets",
            Icon::Snippets,
            (c.snippets_new, c.snippets_replace, c.snippets_skip, 0),
            false,
        ))
        .child(preview_row(
            t,
            "import-row-forwards",
            "Port forwards",
            Icon::Forward,
            (c.forwards_new, 0, c.forwards_skip, 0),
            true,
        ));

    let conflict = col().key("import-conflict").w_full().gap(10.0).padding(13.0).radius(R_MD).fill(t.danger_soft).border(1.0, t.danger.alpha(0.45))
        .child(
            row().w_full().items_center().gap(8.0)
                .child(icon(Icon::Warning, t.danger_text, 16.0))
                .child(text("Host key conflict · ci-runner-03:22").font(ts::BODY_SEMI).color(t.danger_text).grow(1.0).min_w(0.0))
                .child(badge(t, "Needs a decision", Tone::Danger)),
        )
        .child(
            text("The file trusts a different host key for this server than your vault does. Importing it blindly would replace a trusted server identity.")
                .font(ts::SMALL)
                .color(t.text_soft)
                .wrap(),
        )
        .child(
            col().w_full().gap(4.0).padding(9.0).radius(R_SM).fill(t.panel).border(1.0, t.hairline_soft)
                .child(conflict_fingerprint(t, "This device", fps::CI_RUNNER, false))
                .child(conflict_fingerprint(t, "In the file", fps::CI_RUNNER_CHANGED, true)),
        )
        .child(
            switch_row(
                t,
                "import-conflict-keep",
                "Keep my trusted key and skip the imported one",
                Some("Recommended. The ci-runner-03 entry in the file is ignored; your trusted fingerprint stays in place."),
                keep,
                true,
            )
            .on_press(|s: &mut AppState| s.ie_toggle_conflict_keep()),
        );

    let mut body = col()
        .w_full()
        .gap(14.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(9.0)
                .padding(10.0)
                .radius(R_MD)
                .fill(t.raised)
                .border(1.0, t.hairline_soft)
                .child(icon(Icon::FileText, t.accent_text, 16.0))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(file.name())
                                .font(ts::MONO_MICRO)
                                .color(t.text)
                                .truncate(),
                        )
                        .child(text(file.meta()).font(ts::SMALL).color(t.muted).truncate()),
                )
                .child(
                    btn_sm(t, "import-change-file", "Change file", BtnKind::Subtle)
                        .on_press(|s: &mut AppState| s.ie_import_back()),
                ),
        )
        .child(form_section(t, "Preview"))
        .child(conflict)
        .child(table)
        .child(
            text(format!(
                "{} items in the file · {} identical items skipped · {} will be applied",
                c.total(),
                c.hosts_skip + c.keys_skip + c.snippets_skip + c.forwards_skip,
                c.apply_count()
            ))
            .font(ts::SMALL)
            .color(t.muted),
        );

    if !keep {
        body = body.child(
            text("Resolve the host key conflict above to enable importing.")
                .key("import-blocked-hint")
                .font(ts::SMALL)
                .color(t.danger_text)
                .wrap(),
        );
    }

    body = body.child(note(
        t,
        "import-local-note",
        NoteTone::Info,
        Icon::ShieldCheck,
        Some("Local-only items are kept"),
        "Anything already in this vault that isn't in the file — other hosts, keys, snippets, forward rules and every setting — stays exactly as it is.",
    ));

    col()
        .key("ie-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().px(24.0).py(18.0).child(body))
}

fn import_done_view(t: &Palette) -> El {
    let line = |ic: Icon, label: &str, detail: &str, tone: Tone| -> El {
        row()
            .w_full()
            .items_center()
            .gap(9.0)
            .py(7.0)
            .child(
                el().size(26.0, 26.0)
                    .radius(R_SM)
                    .fill(tone_colors_bg(t, tone))
                    .center()
                    .child(icon(ic, tone_colors_fg(t, tone), 13.0)),
            )
            .child(
                text(label.to_owned())
                    .font(ts::BODY_MEDIUM)
                    .color(t.text)
                    .w(126.0),
            )
            .child(
                text(detail.to_owned())
                    .font(ts::SMALL)
                    .color(t.text_soft)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
    };
    col().key("import-done").w_full().items_start().gap(14.0)
        .child(
            row().items_center().gap(11.0)
                .child(el().size(42.0, 42.0).radius(R_MD).fill(t.success_soft).border(1.0, t.success.alpha(0.4)).center().child(icon(Icon::Check, t.success_text, 21.0)))
                .child(
                    col().gap(2.0)
                        .child(text("Import complete").role("heading").level(3).font(ts::H1).color(t.text))
                        .child(text("11 items applied from rustyterm-export-2026-12-25.rustyterm").font(ts::SMALL).color(t.muted)),
                ),
        )
        .child(
            col().w_full().gap(0.0).padding(12.0).radius(R_MD).fill(t.raised).border(1.0, t.hairline_soft)
                .child(line(Icon::Server, "Hosts", "3 added · 1 replaced · kept every other host", Tone::Success))
                .child(line(Icon::Key, "SSH keys", "2 added · 1 identical skipped", Tone::Success))
                .child(line(Icon::ShieldCheck, "Known hosts", "2 added · ci-runner-03 kept this device's trusted key", Tone::Accent))
                .child(line(Icon::Snippets, "Snippets", "1 added · 1 replaced · 1 identical skipped", Tone::Success))
                .child(line(Icon::Forward, "Port forwards", "1 added · 2 identical skipped", Tone::Success)),
        )
        .child(note(
            t,
            "import-done-note",
            NoteTone::Info,
            Icon::Info,
            Some("Local-only items were kept"),
            "Settings, other hosts, keys, snippets and tunnels are unchanged. New hosts are already in your sidebar.",
        ))
        .child(btn_icon(t, "ie-done", "Done", Icon::Check, BtnKind::Primary).on_press(AppState::close_overlay))
}

fn import_pick_view(s: &AppState, t: &Palette) -> El {
    let ie = &s.ie;
    let encrypted = ie.import_file == ImportFile::Encrypted;

    let pw = text_field(t, &ie.import_pw)
        .key("import-password")
        .label("Export password")
        .placeholder("Password used when exporting", t.faint)
        .secure()
        .on_edit(|s: &mut AppState| &mut s.ie.import_pw)
        .on_input_change(|s: &mut AppState, _| s.ie.import_error = None);

    let mut body = col()
        .w_full()
        .gap(14.0)
        .child(form_section(t, "Choose a file"))
        .child(
            row()
                .w_full()
                .items_stretch()
                .gap(10.0)
                .child(
                    file_option(
                        t,
                        "import-file-encrypted",
                        ImportFile::Encrypted,
                        Tone::Success,
                        encrypted,
                    )
                    .on_press(|s: &mut AppState| s.ie_choose_import_file(ImportFile::Encrypted)),
                )
                .child(
                    file_option(
                        t,
                        "import-file-plain",
                        ImportFile::Plain,
                        Tone::Danger,
                        !encrypted,
                    )
                    .on_press(|s: &mut AppState| s.ie_choose_import_file(ImportFile::Plain)),
                ),
        );

    if encrypted {
        body = body
            .child(field(
                t,
                "import-password",
                "Export password",
                None,
                ie.import_error.as_deref(),
                pw,
            ))
            .child(
                row()
                    .items_center()
                    .gap(7.0)
                    .child(text("Demo build — use").font(ts::SMALL).color(t.muted))
                    .child(kbd(t, "demo"))
                    .child(
                        text("as the export password. Any other value fails to decrypt.")
                            .font(ts::SMALL)
                            .color(t.muted),
                    ),
            );
    } else {
        body = body.child(note(
            t,
            "import-plain-note",
            NoteTone::Warning,
            Icon::Warning,
            Some("This file isn't encrypted"),
            "Anyone who can open it can read its contents. Preview still lets you pick what to import — no password is needed.",
        ));
    }

    body = body.child(note(
        t,
        "import-source-note",
        NoteTone::Info,
        Icon::ShieldCheck,
        Some("Nothing changes until you confirm"),
        "Preview first: you'll see every new, replaced, skipped or conflicting item before anything is written to your vault.",
    ));

    col()
        .key("ie-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().px(24.0).py(18.0).child(body))
}

fn tone_colors_bg(t: &Palette, tone: Tone) -> Color {
    crate::ui::tone_colors(t, tone).0
}

fn tone_colors_fg(t: &Palette, tone: Tone) -> Color {
    crate::ui::tone_colors(t, tone).1
}

// ---------------------------------------------------------------------------------------------
// Overlay entry
// ---------------------------------------------------------------------------------------------

pub fn import_export_overlay(s: &AppState, t: &Palette) -> El {
    let ie = &s.ie;
    let body: El = match ie.tab {
        IeTab::Export => export_body(s, t),
        IeTab::Import => {
            if ie.import_done.is_some() {
                col()
                    .key("ie-body")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(col().w_full().px(24.0).py(18.0).child(import_done_view(t)))
            } else if ie.import_stage == ImportStage::Preview {
                import_preview_view(s, t)
            } else {
                import_pick_view(s, t)
            }
        }
    };

    // ---- Footer ------------------------------------------------------------------------------
    let footer: El = match ie.tab {
        IeTab::Export => {
            if ie.export_done {
                el().hidden(true)
            } else {
                let fwds = s.data.forwards.len();
                row()
                    .key("ie-footer")
                    .w_full()
                    .items_center()
                    .gap(10.0)
                    .px(24.0)
                    .py(13.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
                    .child(
                        row()
                            .items_center()
                            .gap(6.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .child(icon(
                                if ie.export_plain {
                                    Icon::Warning
                                } else {
                                    Icon::Lock
                                },
                                if ie.export_plain {
                                    t.danger_text
                                } else {
                                    t.muted
                                },
                                14.0,
                            ))
                            .child(
                                text(format!(
                                    "{} hosts · {} keys · {} snippets · {fwds} forwards · {}",
                                    s.data.hosts.len(),
                                    s.data.keys.len(),
                                    s.data.snippets.len(),
                                    if ie.export_plain {
                                        "plain text"
                                    } else {
                                        "encrypted"
                                    }
                                ))
                                .font(ts::SMALL)
                                .color(t.muted)
                                .truncate(),
                            ),
                    )
                    .child(
                        btn(t, "export-cancel", "Cancel", BtnKind::Ghost)
                            .on_press(AppState::close_overlay),
                    )
                    .child(
                        btn_icon(
                            t,
                            "export-submit",
                            if ie.export_plain {
                                "Export plain text"
                            } else {
                                "Export vault"
                            },
                            if ie.export_plain {
                                Icon::Download
                            } else {
                                Icon::Lock
                            },
                            BtnKind::Primary,
                        )
                        .on_press(|s: &mut AppState, tx: &mut Tx| s.ie_export_submit(tx)),
                    )
            }
        }
        IeTab::Import => {
            if ie.import_done.is_some() {
                el().hidden(true)
            } else if ie.import_stage == ImportStage::Pick {
                row()
                    .key("ie-footer")
                    .w_full()
                    .items_center()
                    .gap(10.0)
                    .px(24.0)
                    .py(13.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
                    .child(
                        text("The file stays on this device.")
                            .font(ts::SMALL)
                            .color(t.muted)
                            .grow(1.0),
                    )
                    .child(
                        btn(t, "import-cancel", "Cancel", BtnKind::Ghost)
                            .on_press(AppState::close_overlay),
                    )
                    .child(
                        btn_icon(
                            t,
                            "import-preview-submit",
                            "Preview import",
                            Icon::Search,
                            BtnKind::Primary,
                        )
                        .on_press(|s: &mut AppState, tx: &mut Tx| s.ie_import_preview(tx)),
                    )
            } else {
                let c = crate::actions::import_counts();
                let blocked = !ie.import_conflict_keep;
                let summary = if blocked {
                    "1 host key conflict blocks the import".to_owned()
                } else {
                    format!(
                        "{} items will be applied · 1 trusted key kept",
                        c.apply_count()
                    )
                };
                let confirm = if blocked {
                    btn_off_icon(
                        t,
                        "import-confirm",
                        &format!("Import {} items", c.apply_count()),
                        Icon::Check,
                        BtnKind::Primary,
                    )
                } else {
                    btn_icon(
                        t,
                        "import-confirm",
                        &format!("Import {} items", c.apply_count()),
                        Icon::Check,
                        BtnKind::Primary,
                    )
                    .on_press(|s: &mut AppState, tx: &mut Tx| s.ie_import_confirm(tx))
                };
                row()
                    .key("ie-footer")
                    .w_full()
                    .items_center()
                    .gap(10.0)
                    .px(24.0)
                    .py(13.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
                    .child(
                        text(summary)
                            .key("import-footer-summary")
                            .font(ts::SMALL)
                            .color(if blocked { t.danger_text } else { t.muted })
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        btn(t, "import-back", "Back", BtnKind::Ghost)
                            .on_press(|s: &mut AppState| s.ie_import_back()),
                    )
                    .child(confirm)
            }
        }
    };

    let dialog = dialog_surface(t, "ie-dialog", "ie-title", 900.0, Some(664.0))
        .modal_tx(true, AppState::close_overlay)
        .on_escape(AppState::close_overlay)
        .focus_return(s.overlay_return.clone())
        .child(
            col().w_full().px(22.0).pt(18.0).pb(14.0)
                .child(dialog_header(
                    t,
                    "Import & export",
                    Some("Move your vault between devices with a portable .rustyterm file. Nothing is uploaded anywhere."),
                    "ie-title",
                )),
        )
        .child(ie_tabs(t, ie.tab))
        .child(body)
        .child(footer);

    overlay_layer("overlay-layer-ie", t, LayerAlign::Center, dialog)
}

// =============================================================================================
// Live Import & export overlay (AppService + native file dialogs)
// =============================================================================================

fn live_entity_icon(entity: ImportEntity) -> Icon {
    match entity {
        ImportEntity::Group => Icon::Globe,
        ImportEntity::Key => Icon::Key,
        ImportEntity::Host => Icon::Server,
        ImportEntity::KnownHost => Icon::ShieldCheck,
        ImportEntity::Snippet => Icon::Snippets,
        ImportEntity::PortForward => Icon::Forward,
    }
}

fn live_entity_counts(counts: &ImportCounts, entity: ImportEntity) -> (usize, usize, usize, usize) {
    let counts = counts.for_entity(entity);
    (counts.new, counts.replace, counts.skip, counts.conflict)
}

fn live_action_badge(t: &Palette, action: ImportAction) -> El {
    let (word, tone) = match action {
        ImportAction::New => ("New", Tone::Success),
        ImportAction::Replace => ("Replace", Tone::Accent),
        ImportAction::Skip => ("Skip", Tone::Neutral),
        ImportAction::Conflict => ("Conflict", Tone::Danger),
    };
    badge(t, word, tone)
}

fn live_error_note(t: &Palette, key: &str, message: &str) -> El {
    el().key(key.to_owned()).role("alert").w_full().child(note(
        t,
        &format!("{key}-note"),
        NoteTone::Danger,
        Icon::Warning,
        None,
        message.to_owned(),
    ))
}

fn live_file_card(t: &Palette, name: &str, meta: &str, change: Option<El>) -> El {
    row()
        .key("live-ie-file-card")
        .w_full()
        .items_center()
        .gap(9.0)
        .padding(10.0)
        .radius(R_MD)
        .fill(t.raised)
        .border(1.0, t.hairline_soft)
        .child(icon(Icon::FileText, t.accent_text, 16.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(name.to_owned())
                        .font(ts::MONO_MICRO)
                        .color(t.text)
                        .truncate(),
                )
                .child(
                    text(meta.to_owned())
                        .font(ts::SMALL)
                        .color(t.muted)
                        .truncate(),
                ),
        )
        .children(change)
}

fn live_ie_tabs(t: &Palette, mode: LiveIeMode) -> El {
    let selected = match mode {
        LiveIeMode::Export => 0,
        LiveIeMode::Import => 1,
        LiveIeMode::OpenSsh => 2,
    };
    row()
        .key("ie-tabs")
        .w_full()
        .items_center()
        .gap(10.0)
        .px(24.0)
        .py(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(segmented(
            t,
            "live-ie-tab",
            "Import or export",
            404.0,
            &[
                ("export", "Export vault"),
                ("import", "Import file"),
                ("openssh", "OpenSSH config"),
            ],
            selected,
            |s, i| {
                s.live_ie_switch_mode(match i {
                    0 => LiveIeMode::Export,
                    1 => LiveIeMode::Import,
                    _ => LiveIeMode::OpenSsh,
                });
            },
        ))
        .child(
            text(match mode {
                LiveIeMode::Export => "Write an encrypted or plain .json export of this vault.",
                LiveIeMode::Import => "Preview every change before anything is written.",
                LiveIeMode::OpenSsh => "Bring in Host aliases from an OpenSSH config file.",
            })
            .font(ts::SMALL)
            .color(t.muted)
            .truncate()
            .grow(1.0)
            .min_w(0.0),
        )
}

// ----- Live export ---------------------------------------------------------------------------

fn live_export_scope(t: &Palette, s: &AppState) -> El {
    let d = &s.data;
    col()
        .w_full()
        .gap(8.0)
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
                    text("What's included")
                        .font(ts::BODY_SEMI)
                        .color(t.text)
                        .grow(1.0),
                )
                .child(badge(t, "Settings excluded", Tone::Neutral)),
        )
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap(6.0)
                .child(scope_chip(t, Icon::Server, "hosts", d.hosts.len()))
                .child(scope_chip(t, Icon::Key, "SSH keys", d.keys.len()))
                .child(scope_chip(
                    t,
                    Icon::ShieldCheck,
                    "known hosts",
                    d.known_hosts.len(),
                ))
                .child(scope_chip(t, Icon::Snippets, "snippets", d.snippets.len()))
                .child(scope_chip(t, Icon::Globe, "groups", d.groups.len()))
                .child(scope_chip(
                    t,
                    Icon::Forward,
                    "forward rules",
                    d.forwards.len(),
                )),
        )
        .child(
            text("Settings, window layout, transfer history and session scrollback are never exported.")
                .font(ts::SMALL)
                .color(t.muted)
                .wrap(),
        )
}

fn live_export_done_body(s: &AppState, t: &Palette, path: &Path, bytes: usize) -> El {
    let ie = &s.live_ui.ie;
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let protection = if ie.export_plain {
        note(
            t,
            "export-ready-plain-note",
            NoteTone::Warning,
            Icon::Warning,
            Some("This file is plain text"),
            "Anyone who opens it can read your hosts, key metadata, snippets and tunnels. Delete it as soon as the transfer is done.",
        )
    } else {
        note(
            t,
            "export-ready-encrypted-note",
            NoteTone::Success,
            Icon::ShieldCheck,
            Some("Encrypted with your export password"),
            "Same v1 envelope as the vault: Argon2id key derivation, XChaCha20-Poly1305 authenticated encryption. Keep the password somewhere separate from the file.",
        )
    };
    col()
        .key("export-done")
        .w_full()
        .items_start()
        .gap(14.0)
        .child(
            row()
                .items_center()
                .gap(11.0)
                .child(
                    el().size(42.0, 42.0)
                        .radius(R_MD)
                        .fill(t.success_soft)
                        .border(1.0, t.success.alpha(0.4))
                        .center()
                        .child(icon(Icon::Check, t.success_text, 21.0)),
                )
                .child(
                    col()
                        .gap(2.0)
                        .child(
                            text("Export saved")
                                .role("heading")
                                .level(3)
                                .font(ts::H1)
                                .color(t.text),
                        )
                        .child(
                            text(format!(
                                "{name} · {}",
                                crate::model::format_size(bytes as u64)
                            ))
                            .font(ts::SMALL)
                            .color(t.muted),
                        ),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .padding(12.0)
                .radius(R_MD)
                .fill(t.input_bg)
                .border(1.0, t.hairline)
                .child(text("Saved to").font(ts::LABEL).color(t.muted))
                .child(
                    text(path.display().to_string())
                        .font(ts::MONO)
                        .color(t.text_soft)
                        .wrap_anywhere(),
                ),
        )
        .child(protection)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .mt(2.0)
                .child(
                    btn_icon(t, "ie-done", "Done", Icon::Check, BtnKind::Primary)
                        .on_press(AppState::close_overlay),
                )
                .child(
                    btn_icon(
                        t,
                        "export-open-folder",
                        "Open folder",
                        Icon::Folder,
                        BtnKind::Secondary,
                    )
                    .on_press(|s: &mut AppState| s.live_export_open_folder()),
                )
                .child(
                    btn_sm(t, "export-copy-path", "Copy path", BtnKind::Subtle)
                        .on_press(|s: &mut AppState, tx: &mut Tx| s.live_export_copy_path(tx)),
                )
                .child(
                    btn_sm(t, "ie-export-another", "Export another", BtnKind::Ghost)
                        .on_press(|s: &mut AppState| s.live_export_another()),
                ),
        )
}

fn live_export_body(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    if let Some((path, bytes)) = &ie.export_done {
        return col()
            .key("ie-body")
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
                    .child(live_export_done_body(s, t, path, *bytes)),
            );
    }

    let encrypted_selected = !ie.export_plain;
    let modes = row()
        .w_full()
        .items_stretch()
        .gap(10.0)
        .child(
            mode_card(
                t,
                "export-mode-encrypted",
                "Encrypted",
                "Recommended",
                Tone::Accent,
                "Sealed with a password you choose. The same envelope as your vault: Argon2id + XChaCha20-Poly1305.",
                encrypted_selected,
                false,
            )
            .on_press(|s: &mut AppState| s.live_export_set_plain(false)),
        )
        .child(
            mode_card(
                t,
                "export-mode-plain",
                "Plain text",
                "Not recommended",
                Tone::Danger,
                "Anyone who opens the file can read your hosts, key metadata, snippets and tunnels.",
                !encrypted_selected,
                true,
            )
            .on_press(|s: &mut AppState| s.live_export_set_plain(true)),
        );

    let mut form = col()
        .w_full()
        .gap(11.0)
        .child(live_export_scope(t, s))
        .child(form_section(t, "Protection"))
        .child(modes);

    if ie.export_plain {
        let ack = switch_row(
            t,
            "export-plain-ack",
            "I understand secrets in this file will be readable",
            Some("Only use plain text for a temporary transfer you will delete right after."),
            ie.export_ack,
            true,
        )
        .on_press(|s: &mut AppState| s.live_export_toggle_ack());
        if let Some(err) = ie.export_errors.ack {
            form = form.child(ack.border(1.0, t.danger.alpha(0.5))).child(
                text(err)
                    .key("export-ack-error")
                    .role("alert")
                    .font(ts::SMALL)
                    .color(t.danger_text)
                    .wrap(),
            );
        } else {
            form = form.child(ack);
        }
    } else {
        let pw = text_field(t, &ie.export_pw)
            .key("export-password")
            .label("Password")
            .placeholder("At least 10 characters", t.faint)
            .secure()
            .on_edit(|s: &mut AppState| &mut s.live_ui.ie.export_pw)
            .on_input_change(|s: &mut AppState, _| {
                s.live_ui.ie.export_errors.pw = None;
                s.live_ui.ie.export_errors.confirm = None;
            });
        let pw2 = text_field(t, &ie.export_pw2)
            .key("export-password-confirm")
            .label("Confirm password")
            .placeholder("Type it again", t.faint)
            .secure()
            .on_edit(|s: &mut AppState| &mut s.live_ui.ie.export_pw2)
            .on_input_change(|s: &mut AppState, _| s.live_ui.ie.export_errors.confirm = None);
        form = form
            .child(
                row()
                    .w_full()
                    .items_start()
                    .gap(10.0)
                    .child(
                        field(
                            t,
                            "export-password",
                            "Password",
                            None,
                            ie.export_errors.pw,
                            pw,
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(
                        field(
                            t,
                            "export-password-confirm",
                            "Confirm password",
                            None,
                            ie.export_errors.confirm,
                            pw2,
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    ),
            )
            .child(
                text("You'll need this password to import the file. Fields are cleared as soon as you confirm the destination.")
                    .font(ts::SMALL)
                    .color(t.muted)
                    .wrap(),
            );
    }

    form = form
        .child(form_section(t, "Destination"))
        .child(note(
            t,
            "live-export-destination-note",
            NoteTone::Info,
            Icon::Folder,
            Some("Choose where to save it"),
            "A native Save dialog suggests rustyterm-backup-<date>.json (or .plain.json for plain text). The vault writes the file atomically.",
        ));
    if let Some(err) = &ie.export_error {
        form = form.child(live_error_note(t, "live-export-error", err));
    }

    col()
        .key("ie-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().px(24.0).py(14.0).child(form))
}

fn live_export_footer(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    if ie.export_done.is_some() {
        return el().hidden(true);
    }
    let fwds = s.data.forwards.len();
    let submit = if let Some(label) = s
        .live_export_busy()
        .then(|| s.live_ie_busy_label())
        .flatten()
    {
        btn_off_icon(t, "export-submit", label, Icon::Lock, BtnKind::Primary)
    } else {
        btn_icon(
            t,
            "export-submit",
            if ie.export_plain {
                "Export plain text"
            } else {
                "Export vault"
            },
            if ie.export_plain {
                Icon::Download
            } else {
                Icon::Lock
            },
            BtnKind::Primary,
        )
        .on_press(|s: &mut AppState, tx: &mut Tx| s.live_export_submit(tx))
    };
    row()
        .key("ie-footer")
        .w_full()
        .items_center()
        .gap(10.0)
        .px(24.0)
        .py(13.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
        .child(
            row()
                .items_center()
                .gap(6.0)
                .grow(1.0)
                .min_w(0.0)
                .child(icon(
                    if ie.export_plain {
                        Icon::Warning
                    } else {
                        Icon::Lock
                    },
                    if ie.export_plain {
                        t.danger_text
                    } else {
                        t.muted
                    },
                    14.0,
                ))
                .child(
                    text(format!(
                        "{} hosts · {} keys · {} snippets · {fwds} forwards · {}",
                        s.data.hosts.len(),
                        s.data.keys.len(),
                        s.data.snippets.len(),
                        if ie.export_plain {
                            "plain text"
                        } else {
                            "encrypted"
                        }
                    ))
                    .font(ts::SMALL)
                    .color(t.muted)
                    .truncate(),
                ),
        )
        .child(btn(t, "export-cancel", "Cancel", BtnKind::Ghost).on_press(AppState::close_overlay))
        .child(submit)
}

// ----- Live import ---------------------------------------------------------------------------

fn describe_entity_counts(counts: &EntityCounts) -> String {
    let mut parts = Vec::new();
    if counts.new > 0 {
        parts.push(format!("{} added", counts.new));
    }
    if counts.replace > 0 {
        parts.push(format!("{} replaced", counts.replace));
    }
    if counts.skip > 0 {
        parts.push(format!("{} identical skipped", counts.skip));
    }
    if counts.conflict > 0 {
        parts.push(format!("{} conflicts kept local", counts.conflict));
    }
    if parts.is_empty() {
        "No changes".to_owned()
    } else {
        parts.join(" · ")
    }
}

fn live_import_entry_row(t: &Palette, index: usize, entry: &ImportEntry) -> El {
    let mut body = col().grow(1.0).min_w(0.0).gap(1.0).child(
        text(entry.display.clone())
            .font(ts::SMALL_MEDIUM)
            .color(t.text)
            .truncate(),
    );
    if let Some(detail) = &entry.detail {
        body = body.child(
            text(detail.clone())
                .font(ts::MICRO)
                .color(t.muted)
                .truncate(),
        );
    }
    row()
        .key(format!("import-entry-{index}"))
        .w_full()
        .items_center()
        .gap(8.0)
        .px(10.0)
        .py(6.0)
        .radius(R_SM)
        .fill(t.raised)
        .border(1.0, t.hairline_soft)
        .child(icon(live_entity_icon(entry.entity), t.muted, 14.0))
        .child(body)
        .child(live_action_badge(t, entry.action))
}

fn live_import_pick_body(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    let mut body = col()
        .w_full()
        .gap(14.0)
        .child(form_section(t, "Choose a file"))
        .child(note(
            t,
            "live-import-pick-note",
            NoteTone::Info,
            Icon::FileText,
            Some("Encrypted or plain .rustyterm exports"),
            "Encrypted exports ask for their export password next. Either way you'll preview every new, replaced, skipped or conflicting item before anything is written.",
        ));
    if !ie.import_file_name.is_empty() && ie.import_error.is_none() {
        body = body.child(live_file_card(
            t,
            &ie.import_file_name,
            "Reading export…",
            None,
        ));
    }
    if let Some(err) = &ie.import_error {
        body = body.child(live_error_note(t, "live-import-error", err));
    }
    body = body.child(note(
        t,
        "import-source-note",
        NoteTone::Info,
        Icon::ShieldCheck,
        Some("Nothing changes until you confirm"),
        "The file is read on this PC only; it is never uploaded anywhere.",
    ));
    body = body.child(
        row()
            .w_full()
            .items_center()
            .gap(10.0)
            .padding(12.0)
            .radius(R_MD)
            .fill(t.raised)
            .border(1.0, t.hairline_soft)
            .child(icon(Icon::FileScript, t.accent_text, 16.0))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        text("Have an OpenSSH config?")
                            .font(ts::BODY_MEDIUM)
                            .color(t.text),
                    )
                    .child(
                        text("Bring in Host aliases with their User, HostName and Port.")
                            .font(ts::SMALL)
                            .color(t.muted)
                            .truncate(),
                    ),
            )
            .child(
                btn_sm(
                    t,
                    "import-openssh-entry",
                    "Import OpenSSH config…",
                    BtnKind::Subtle,
                )
                .on_press(|s: &mut AppState| s.live_ie_switch_mode(LiveIeMode::OpenSsh)),
            ),
    );
    col()
        .key("ie-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().px(24.0).py(18.0).child(body))
}

fn live_import_password_body(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    let meta = import_file_meta(ie.import_file_size.unwrap_or(0), true);
    let pw = text_field(t, &ie.import_pw)
        .key("import-password")
        .label("Export password")
        .placeholder("Password used when exporting", t.faint)
        .secure()
        .on_edit(|s: &mut AppState| &mut s.live_ui.ie.import_pw)
        .on_input_change(|s: &mut AppState, _| s.live_ui.ie.import_error = None)
        .on_submit(|s: &mut AppState, tx: &mut Tx| s.live_import_submit(tx));
    let mut body = col()
        .w_full()
        .gap(14.0)
        .child(live_file_card(
            t,
            &ie.import_file_name,
            &meta,
            Some(
                btn_sm(t, "import-change-file", "Change file", BtnKind::Subtle)
                    .on_press(|s: &mut AppState| s.live_import_back()),
            ),
        ))
        .child(form_section(t, "Decrypt"))
        .child(field(
            t,
            "import-password",
            "Export password",
            Some("The password chosen when this export was created."),
            None,
            pw,
        ));
    if let Some(err) = &ie.import_error {
        body = body.child(live_error_note(t, "live-import-error", err));
    }
    body = body.child(
        text("The password is used only on this PC to read the export and is cleared when you submit.")
            .font(ts::SMALL)
            .color(t.muted)
            .wrap(),
    );
    col()
        .key("ie-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().px(24.0).py(18.0).child(body))
}

fn live_import_conflict_card(
    t: &Palette,
    s: &AppState,
    plan: &crate::backend::ImportPlan,
) -> Option<El> {
    let ie = &s.live_ui.ie;
    let conflicts: Vec<&ImportEntry> = plan
        .entries
        .iter()
        .filter(|entry| entry.local_fingerprint.is_some())
        .collect();
    let first = *conflicts.first()?;
    let overwriting = ie.import_overwrite_conflicts;
    let (headline, badge_label, body_text) = if overwriting {
        (
            format!("Host keys will be replaced · {}", first.display),
            format!("Replacing {}", conflicts.len()),
            "The imported keys will replace this device's trusted keys for these hosts. Only do this if you verified the new fingerprints out of band.",
        )
    } else {
        (
            format!("Host key conflict · {}", first.display),
            format!("{} kept local", conflicts.len()),
            "The file trusts a different host key for this server than your vault does. Importing it blindly would replace a trusted server identity. Keep this device's key, or switch on the option below if you verified the change.",
        )
    };
    let mut card = col()
        .key("import-conflict")
        .w_full()
        .gap(10.0)
        .padding(13.0)
        .radius(R_MD)
        .fill(t.danger_soft)
        .border(1.0, t.danger.alpha(0.45))
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(icon(Icon::Warning, t.danger_text, 16.0))
                .child(
                    text(headline)
                        .font(ts::BODY_SEMI)
                        .color(t.danger_text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(badge(t, badge_label, Tone::Danger)),
        )
        .child(text(body_text).font(ts::SMALL).color(t.text_soft).wrap());
    if let (Some(local), Some(imported)) = (
        first.local_fingerprint.as_deref(),
        first.imported_fingerprint.as_deref(),
    ) {
        card = card.child(
            col()
                .w_full()
                .gap(4.0)
                .padding(9.0)
                .radius(R_SM)
                .fill(t.panel)
                .border(1.0, t.hairline_soft)
                .child(conflict_fingerprint(t, "This device", local, false))
                .child(conflict_fingerprint(t, "In the file", imported, true)),
        );
    }
    Some(
        card.child(
            switch_row(
                t,
                "import-conflict-overwrite",
                &format!("Replace conflicting known hosts ({})", conflicts.len()),
                Some("Off: keep this device's trusted keys (recommended). On: trust the keys in the file for these hosts."),
                overwriting,
                true,
            )
            .on_press(|s: &mut AppState, tx: &mut Tx| s.live_import_toggle_conflicts(tx)),
        ),
    )
}

fn live_import_preview_body(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    let Some(plan) = ie.import_plan.as_ref() else {
        return live_import_pick_body(s, t);
    };
    let counts = &plan.counts;
    let meta = import_file_meta(ie.import_file_size.unwrap_or(0), plan.encrypted);
    let table = col()
        .key("import-preview")
        .w_full()
        .gap(0.0)
        .radius(R_MD)
        .border(1.0, t.hairline)
        .clip_rounded(R_MD)
        .child(preview_header(t))
        .child(preview_row(
            t,
            "import-row-groups",
            "Groups",
            Icon::Globe,
            live_entity_counts(counts, ImportEntity::Group),
            false,
        ))
        .child(preview_row(
            t,
            "import-row-hosts",
            "Hosts",
            Icon::Server,
            live_entity_counts(counts, ImportEntity::Host),
            false,
        ))
        .child(preview_row(
            t,
            "import-row-keys",
            "SSH keys",
            Icon::Key,
            live_entity_counts(counts, ImportEntity::Key),
            false,
        ))
        .child(preview_row(
            t,
            "import-row-known",
            "Known hosts",
            Icon::ShieldCheck,
            live_entity_counts(counts, ImportEntity::KnownHost),
            false,
        ))
        .child(preview_row(
            t,
            "import-row-snippets",
            "Snippets",
            Icon::Snippets,
            live_entity_counts(counts, ImportEntity::Snippet),
            false,
        ))
        .child(preview_row(
            t,
            "import-row-forwards",
            "Port forwards",
            Icon::Forward,
            live_entity_counts(counts, ImportEntity::PortForward),
            true,
        ));

    let mut body = col()
        .w_full()
        .gap(14.0)
        .child(live_file_card(
            t,
            &ie.import_file_name,
            &meta,
            Some(
                btn_sm(t, "import-change-file", "Change file", BtnKind::Subtle)
                    .on_press(|s: &mut AppState| s.live_import_back()),
            ),
        ))
        .child(form_section(t, "Preview"))
        .children(live_import_conflict_card(t, s, plan))
        .child(table);

    if !plan.entries.is_empty() {
        body = body.child(form_section(
            t,
            &format!("Entries ({})", plan.entries.len()),
        ));
        let mut list = col().key("import-entries").w_full().gap(4.0);
        for (index, entry) in plan.entries.iter().take(60).enumerate() {
            list = list.child(live_import_entry_row(t, index, entry));
        }
        if plan.entries.len() > 60 {
            list = list.child(
                text(format!("… and {} more entries", plan.entries.len() - 60))
                    .font(ts::SMALL)
                    .color(t.muted),
            );
        }
        body = body.child(list);
    }

    let all = counts.total_new()
        + counts.total_replaced()
        + counts.total_skipped()
        + counts.total_conflicts();
    let applied = counts.total_new() + counts.total_replaced();
    body = body.child(
        text(format!(
            "{all} items in the file · {} identical skipped · {} conflicts · {applied} will be applied",
            counts.total_skipped(),
            counts.total_conflicts(),
        ))
        .font(ts::SMALL)
        .color(t.muted)
        .wrap(),
    );
    if let Some(err) = &ie.import_error {
        body = body.child(live_error_note(t, "live-import-error", err));
    }
    body = body.child(note(
        t,
        "import-local-note",
        NoteTone::Info,
        Icon::ShieldCheck,
        Some("Local-only items are kept"),
        "Anything already in this vault that isn't in the file — other hosts, keys, snippets, forward rules and every setting — stays exactly as it is.",
    ));
    col()
        .key("ie-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().px(24.0).py(18.0).child(body))
}

fn live_import_done_body(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    let Some(report) = ie.import_report.as_ref() else {
        return live_import_pick_body(s, t);
    };
    let counts = &report.counts;
    let applied = counts.total_new() + counts.total_replaced();
    let line = |ic: Icon, label: &str, counts: &EntityCounts, tone: Tone| -> El {
        row()
            .w_full()
            .items_center()
            .gap(9.0)
            .py(7.0)
            .child(
                el().size(26.0, 26.0)
                    .radius(R_SM)
                    .fill(tone_colors_bg(t, tone))
                    .center()
                    .child(icon(ic, tone_colors_fg(t, tone), 13.0)),
            )
            .child(
                text(label.to_owned())
                    .font(ts::BODY_MEDIUM)
                    .color(t.text)
                    .w(126.0),
            )
            .child(
                text(describe_entity_counts(counts))
                    .font(ts::SMALL)
                    .color(t.text_soft)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
    };
    let conflicts = counts.total_conflicts();
    let note_el = if conflicts > 0 {
        note(
            t,
            "import-done-conflicts-note",
            NoteTone::Info,
            Icon::ShieldCheck,
            Some("Conflicting trusted keys were kept"),
            format!(
                "{conflicts} known-host conflict{} kept this device's trusted key. Delete the entry in Known hosts first if you really want to trust the key from the file.",
                if conflicts == 1 { "" } else { "s" }
            ),
        )
    } else {
        note(
            t,
            "import-done-note",
            NoteTone::Info,
            Icon::Info,
            Some("Local-only items were kept"),
            "Settings, other hosts, keys, snippets and tunnels are unchanged. New hosts are already in your sidebar.",
        )
    };
    col()
        .key("import-done")
        .w_full()
        .items_start()
        .gap(14.0)
        .child(
            row()
                .items_center()
                .gap(11.0)
                .child(
                    el().size(42.0, 42.0)
                        .radius(R_MD)
                        .fill(t.success_soft)
                        .border(1.0, t.success.alpha(0.4))
                        .center()
                        .child(icon(Icon::Check, t.success_text, 21.0)),
                )
                .child(
                    col()
                        .gap(2.0)
                        .child(
                            text("Import complete")
                                .role("heading")
                                .level(3)
                                .font(ts::H1)
                                .color(t.text),
                        )
                        .child(
                            text(format!(
                                "{applied} items applied from {}",
                                ie.import_file_name
                            ))
                            .font(ts::SMALL)
                            .color(t.muted),
                        ),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(0.0)
                .padding(12.0)
                .radius(R_MD)
                .fill(t.raised)
                .border(1.0, t.hairline_soft)
                .child(line(Icon::Globe, "Groups", &counts.groups, Tone::Success))
                .child(line(Icon::Server, "Hosts", &counts.hosts, Tone::Success))
                .child(line(Icon::Key, "SSH keys", &counts.keys, Tone::Success))
                .child(line(
                    Icon::ShieldCheck,
                    "Known hosts",
                    &counts.known_hosts,
                    if conflicts > 0 {
                        Tone::Accent
                    } else {
                        Tone::Success
                    },
                ))
                .child(line(
                    Icon::Snippets,
                    "Snippets",
                    &counts.snippets,
                    Tone::Success,
                ))
                .child(line(
                    Icon::Forward,
                    "Port forwards",
                    &counts.port_forwards,
                    Tone::Success,
                )),
        )
        .child(note_el)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    btn_icon(t, "ie-done", "Done", Icon::Check, BtnKind::Primary)
                        .on_press(AppState::close_overlay),
                )
                .child(
                    btn_icon(
                        t,
                        "live-import-another",
                        "Import another file",
                        Icon::Refresh,
                        BtnKind::Secondary,
                    )
                    .on_press(|s: &mut AppState| s.live_import_another()),
                ),
        )
}

fn live_import_body(s: &AppState, t: &Palette) -> El {
    match s.live_ui.ie.import_stage {
        LiveImportStage::Pick => live_import_pick_body(s, t),
        LiveImportStage::Password => live_import_password_body(s, t),
        LiveImportStage::Preview => live_import_preview_body(s, t),
        LiveImportStage::Done => col()
            .key("ie-body")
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
                    .child(live_import_done_body(s, t)),
            ),
    }
}

fn live_import_footer(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    if ie.import_stage == LiveImportStage::Done {
        return el().hidden(true);
    }
    let busy = s.live_ie_busy_label();
    match ie.import_stage {
        LiveImportStage::Pick => {
            let pick = if let Some(label) = busy {
                btn_off_icon(
                    t,
                    "import-pick-file",
                    label,
                    Icon::FileText,
                    BtnKind::Primary,
                )
            } else {
                btn_icon(
                    t,
                    "import-pick-file",
                    "Choose export file…",
                    Icon::FileText,
                    BtnKind::Primary,
                )
                .on_press(|s: &mut AppState, tx: &mut Tx| s.live_import_pick_file(tx))
            };
            row()
                .key("ie-footer")
                .w_full()
                .items_center()
                .gap(10.0)
                .px(24.0)
                .py(13.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
                .child(
                    text("The file stays on this device.")
                        .font(ts::SMALL)
                        .color(t.muted)
                        .grow(1.0),
                )
                .child(
                    btn(t, "import-cancel", "Cancel", BtnKind::Ghost)
                        .on_press(AppState::close_overlay),
                )
                .child(pick)
        }
        LiveImportStage::Password => {
            let submit = if let Some(label) = busy {
                btn_off_icon(
                    t,
                    "import-preview-submit",
                    label,
                    Icon::Search,
                    BtnKind::Primary,
                )
            } else {
                btn_icon(
                    t,
                    "import-preview-submit",
                    "Decrypt & preview",
                    Icon::Search,
                    BtnKind::Primary,
                )
                .on_press(|s: &mut AppState, tx: &mut Tx| s.live_import_submit(tx))
            };
            row()
                .key("ie-footer")
                .w_full()
                .items_center()
                .gap(10.0)
                .px(24.0)
                .py(13.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
                .child(
                    text("Encrypted export · password required")
                        .font(ts::SMALL)
                        .color(t.muted)
                        .grow(1.0),
                )
                .child(
                    btn(t, "import-back", "Back", BtnKind::Ghost)
                        .on_press(|s: &mut AppState| s.live_import_back()),
                )
                .child(submit)
        }
        LiveImportStage::Preview => {
            let Some(plan) = ie.import_plan.as_ref() else {
                return el().hidden(true);
            };
            let applied = plan.counts.total_new() + plan.counts.total_replaced();
            let conflicts = plan.counts.total_conflicts();
            let summary = if conflicts > 0 {
                format!(
                    "{applied} items will be applied · {conflicts} conflicting known host{} kept local",
                    if conflicts == 1 { "" } else { "s" }
                )
            } else {
                format!("{applied} items will be applied")
            };
            let confirm = if let Some(label) = busy {
                btn_off_icon(t, "import-confirm", label, Icon::Check, BtnKind::Primary)
            } else if applied == 0 {
                btn_off_icon(
                    t,
                    "import-confirm",
                    "Nothing to import",
                    Icon::Check,
                    BtnKind::Primary,
                )
            } else {
                btn_icon(
                    t,
                    "import-confirm",
                    &format!("Import {applied} items"),
                    Icon::Check,
                    BtnKind::Primary,
                )
                .on_press(|s: &mut AppState, tx: &mut Tx| s.live_import_confirm(tx))
            };
            row()
                .key("ie-footer")
                .w_full()
                .items_center()
                .gap(10.0)
                .px(24.0)
                .py(13.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
                .child(
                    text(summary)
                        .key("import-footer-summary")
                        .font(ts::SMALL)
                        .color(t.muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    btn(t, "import-back", "Change file", BtnKind::Ghost)
                        .on_press(|s: &mut AppState| s.live_import_back()),
                )
                .child(confirm)
        }
        LiveImportStage::Done => el().hidden(true),
    }
}

// ----- Live OpenSSH config import ------------------------------------------------------------

fn openssh_plan_counts(plan: &OpenSshPlan) -> (usize, usize, usize) {
    let mut created = 0usize;
    let mut replaced = 0usize;
    let mut skipped = 0usize;
    for entry in &plan.entries {
        match entry.action {
            ImportAction::New => created += 1,
            ImportAction::Replace => replaced += 1,
            ImportAction::Skip | ImportAction::Conflict => skipped += 1,
        }
    }
    (created, replaced, skipped)
}

fn live_openssh_pick_body(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    let mut body = col()
        .w_full()
        .gap(14.0)
        .child(form_section(t, "Choose an OpenSSH config"))
        .child(note(
            t,
            "live-openssh-note",
            NoteTone::Info,
            Icon::FileScript,
            Some("Basic import: Host aliases with a User"),
            "Host, HostName, User and Port become hosts. Keys, IdentityFile, Include, Match, ProxyJump and forwarding directives are skipped and listed before you confirm. Fixed port 22 when the config has no Port line.",
        ));
    if !ie.openssh_file_name.is_empty() && ie.openssh_error.is_none() {
        body = body.child(live_file_card(
            t,
            &ie.openssh_file_name,
            "Reading config…",
            None,
        ));
    }
    if let Some(err) = &ie.openssh_error {
        body = body.child(live_error_note(t, "live-openssh-error", err));
    }
    body = body.child(
        row()
            .w_full()
            .items_center()
            .gap(10.0)
            .padding(12.0)
            .radius(R_MD)
            .fill(t.raised)
            .border(1.0, t.hairline_soft)
            .child(icon(Icon::FileText, t.accent_text, 16.0))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        text("Have a .rustyterm export instead?")
                            .font(ts::BODY_MEDIUM)
                            .color(t.text),
                    )
                    .child(
                        text("Import a full vault export with keys, snippets and forwards.")
                            .font(ts::SMALL)
                            .color(t.muted)
                            .truncate(),
                    ),
            )
            .child(
                btn_sm(
                    t,
                    "live-openssh-to-import",
                    "Import a .rustyterm file",
                    BtnKind::Subtle,
                )
                .on_press(|s: &mut AppState| s.live_ie_switch_mode(LiveIeMode::Import)),
            ),
    );
    col()
        .key("ie-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().px(24.0).py(18.0).child(body))
}

fn live_openssh_entry_row(t: &Palette, index: usize, entry: &OpenSshPlanEntry) -> El {
    let target = format!("{}@{}:{}", entry.username, entry.hostname, entry.port);
    let mut body = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(1.0)
        .child(
            row()
                .items_center()
                .gap(6.0)
                .child(
                    text(entry.label.clone())
                        .font(ts::SMALL_MEDIUM)
                        .color(t.text)
                        .truncate(),
                )
                .child(
                    text(format!("({})", entry.alias))
                        .font(ts::MONO_MICRO)
                        .color(t.muted)
                        .truncate(),
                ),
        )
        .child(
            text(target)
                .font(ts::MONO_MICRO)
                .color(t.text_soft)
                .truncate(),
        );
    if let Some(detail) = &entry.detail {
        body = body.child(
            text(detail.clone())
                .font(ts::MICRO)
                .color(t.muted)
                .truncate(),
        );
    }
    if let Some(hint) = &entry.identity_file_hint {
        body = body.child(
            text(format!("IdentityFile {hint} is not imported"))
                .font(ts::MICRO)
                .color(t.muted)
                .truncate(),
        );
    }
    row()
        .key(format!("openssh-entry-{index}"))
        .w_full()
        .items_center()
        .gap(8.0)
        .px(10.0)
        .py(6.0)
        .radius(R_SM)
        .fill(t.raised)
        .border(1.0, t.hairline_soft)
        .child(icon(Icon::Server, t.muted, 14.0))
        .child(body)
        .child(live_action_badge(t, entry.action))
}

fn live_openssh_preview_body(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    let Some(plan) = ie.openssh_plan.as_ref() else {
        return live_openssh_pick_body(s, t);
    };
    let (created, replaced, skipped) = openssh_plan_counts(plan);
    let has_changes = created + replaced > 0;
    let meta = format!(
        "{created} new · {replaced} replace · {skipped} skipped · {} skipped lines",
        plan.skipped.len()
    );
    let mut body = col()
        .w_full()
        .gap(14.0)
        .child(live_file_card(
            t,
            &ie.openssh_file_name,
            &meta,
            Some(
                btn_sm(t, "openssh-change-file", "Change file", BtnKind::Subtle)
                    .on_press(|s: &mut AppState| s.live_openssh_back()),
            ),
        ))
        .child(form_section(
            t,
            &format!("Hosts found ({})", plan.entries.len()),
        ));
    if plan.entries.is_empty() {
        body = body.child(note(
            t,
            "live-openssh-empty",
            NoteTone::Warning,
            Icon::Warning,
            Some("No importable hosts"),
            "Only concrete Host blocks with a User line become candidates. See the skipped lines below for why.",
        ));
    } else {
        let mut list = col().key("openssh-entries").w_full().gap(4.0);
        for (index, entry) in plan.entries.iter().take(80).enumerate() {
            list = list.child(live_openssh_entry_row(t, index, entry));
        }
        if plan.entries.len() > 80 {
            list = list.child(
                text(format!("… and {} more hosts", plan.entries.len() - 80))
                    .font(ts::SMALL)
                    .color(t.muted),
            );
        }
        body = body.child(list);
    }
    if !plan.skipped.is_empty() {
        body = body.child(form_section(
            t,
            &format!("Skipped lines ({})", plan.skipped.len()),
        ));
        let mut skipped_col = col().key("openssh-skipped").w_full().gap(3.0);
        for item in plan.skipped.iter().take(8) {
            skipped_col = skipped_col.child(
                row()
                    .w_full()
                    .items_center()
                    .gap(8.0)
                    .px(10.0)
                    .py(5.0)
                    .radius(R_SM)
                    .fill(t.raised)
                    .border(1.0, t.hairline_soft)
                    .child(
                        text(format!("line {}", item.line))
                            .font(ts::MONO_MICRO)
                            .color(t.muted)
                            .w(58.0),
                    )
                    .child(
                        text(item.detail.clone())
                            .font(ts::SMALL)
                            .color(t.text_soft)
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                    ),
            );
        }
        if plan.skipped.len() > 8 || plan.skipped_truncated {
            skipped_col = skipped_col.child(
                text(format!(
                    "… and {} more skipped lines are not shown",
                    plan.skipped.len().saturating_sub(8)
                ))
                .font(ts::SMALL)
                .color(t.muted),
            );
        }
        body = body.child(skipped_col);
    }
    if plan.hosts_truncated {
        body = body.child(note(
            t,
            "live-openssh-truncated",
            NoteTone::Warning,
            Icon::Warning,
            Some("The config is very long"),
            "Only the first hosts were considered. Split the config or import the rest separately.",
        ));
    }
    if let Some(err) = &ie.openssh_error {
        body = body.child(live_error_note(t, "live-openssh-error", err));
    }
    body = body.child(note(
        t,
        "live-openssh-preview-note",
        NoteTone::Info,
        Icon::ShieldCheck,
        Some("New hosts get no password or key"),
        "Imported hosts use password auth with no saved secret: open each host to add a key or password. Local-only hosts are never deleted.",
    ));
    if !has_changes {
        body = body.child(
            text("Nothing would be written — every host already matches or was skipped.")
                .key("live-openssh-nothing")
                .font(ts::SMALL)
                .color(t.muted)
                .wrap(),
        );
    }
    col()
        .key("ie-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().px(24.0).py(18.0).child(body))
}

fn live_openssh_done_body(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    let Some(report) = ie.openssh_report else {
        return live_openssh_pick_body(s, t);
    };
    let line = |label: &str, value: usize, tone: Tone, ic: Icon| -> El {
        row()
            .w_full()
            .items_center()
            .gap(9.0)
            .py(7.0)
            .child(
                el().size(26.0, 26.0)
                    .radius(R_SM)
                    .fill(tone_colors_bg(t, tone))
                    .center()
                    .child(icon(ic, tone_colors_fg(t, tone), 13.0)),
            )
            .child(
                text(label.to_owned())
                    .font(ts::BODY_MEDIUM)
                    .color(t.text)
                    .w(126.0),
            )
            .child(
                text(value.to_string())
                    .font(ts::SMALL)
                    .color(t.text_soft)
                    .grow(1.0),
            )
    };
    col()
        .key("openssh-done")
        .w_full()
        .items_start()
        .gap(14.0)
        .child(
            row()
                .items_center()
                .gap(11.0)
                .child(
                    el().size(42.0, 42.0)
                        .radius(R_MD)
                        .fill(t.success_soft)
                        .border(1.0, t.success.alpha(0.4))
                        .center()
                        .child(icon(Icon::Check, t.success_text, 21.0)),
                )
                .child(
                    col().gap(2.0)
                        .child(
                            text("OpenSSH config imported")
                                .role("heading")
                                .level(3)
                                .font(ts::H1)
                                .color(t.text),
                        )
                        .child(
                            text(format!(
                                "{} host{} added · {} replaced · {} skipped",
                                report.created,
                                if report.created == 1 { "" } else { "s" },
                                report.replaced,
                                report.skipped
                            ))
                            .font(ts::SMALL)
                            .color(t.muted),
                        ),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(0.0)
                .padding(12.0)
                .radius(R_MD)
                .fill(t.raised)
                .border(1.0, t.hairline_soft)
                .child(line("Hosts added", report.created, Tone::Success, Icon::Server))
                .child(line(
                    "Hosts replaced",
                    report.replaced,
                    Tone::Accent,
                    Icon::Refresh,
                ))
                .child(line(
                    "Skipped entries",
                    report.skipped,
                    Tone::Neutral,
                    Icon::Info,
                )),
        )
        .child(note(
            t,
            "openssh-done-note",
            NoteTone::Info,
            Icon::Info,
            Some("Add credentials before connecting"),
            "Imported hosts have no saved password or key. Open each host to add one; unknown server keys are confirmed on first connect.",
        ))
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    btn_icon(t, "ie-done", "Done", Icon::Check, BtnKind::Primary)
                        .on_press(AppState::close_overlay),
                )
                .child(
                    btn_icon(
                        t,
                        "openssh-another",
                        "Import another config",
                        Icon::Refresh,
                        BtnKind::Secondary,
                    )
                    .on_press(|s: &mut AppState| s.live_openssh_back()),
                ),
        )
}

fn live_openssh_body(s: &AppState, t: &Palette) -> El {
    match s.live_ui.ie.openssh_stage {
        LiveOpenSshStage::Pick => live_openssh_pick_body(s, t),
        LiveOpenSshStage::Preview => live_openssh_preview_body(s, t),
        LiveOpenSshStage::Done => col()
            .key("ie-body")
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
                    .child(live_openssh_done_body(s, t)),
            ),
    }
}

fn live_openssh_footer(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    let busy = s.live_ie_busy_label();
    match ie.openssh_stage {
        LiveOpenSshStage::Pick => {
            let pick = if let Some(label) = busy {
                btn_off_icon(
                    t,
                    "openssh-pick-file",
                    label,
                    Icon::FileScript,
                    BtnKind::Primary,
                )
            } else {
                btn_icon(
                    t,
                    "openssh-pick-file",
                    "Choose OpenSSH config…",
                    Icon::FileScript,
                    BtnKind::Primary,
                )
                .on_press(|s: &mut AppState, tx: &mut Tx| s.live_openssh_pick_file(tx))
            };
            row()
                .key("ie-footer")
                .w_full()
                .items_center()
                .gap(10.0)
                .px(24.0)
                .py(13.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
                .child(
                    text("The config is read on this PC only.")
                        .font(ts::SMALL)
                        .color(t.muted)
                        .grow(1.0),
                )
                .child(
                    btn(t, "openssh-cancel", "Cancel", BtnKind::Ghost)
                        .on_press(AppState::close_overlay),
                )
                .child(pick)
        }
        LiveOpenSshStage::Preview => {
            let (created, replaced) = ie.openssh_plan.as_ref().map_or((0, 0), |plan| {
                let (c, r, _) = openssh_plan_counts(plan);
                (c, r)
            });
            let applicable = created + replaced;
            let confirm = if let Some(label) = busy {
                btn_off_icon(t, "openssh-confirm", label, Icon::Check, BtnKind::Primary)
            } else if applicable == 0 {
                btn_off_icon(
                    t,
                    "openssh-confirm",
                    "Nothing to import",
                    Icon::Check,
                    BtnKind::Primary,
                )
            } else {
                btn_icon(
                    t,
                    "openssh-confirm",
                    &format!(
                        "Import {applicable} host{}",
                        if applicable == 1 { "" } else { "s" }
                    ),
                    Icon::Check,
                    BtnKind::Primary,
                )
                .on_press(|s: &mut AppState, tx: &mut Tx| s.live_openssh_confirm(tx))
            };
            let summary = format!(
                "{created} new · {replaced} replace · {} skipped lines",
                ie.openssh_plan
                    .as_ref()
                    .map_or(0, |plan| plan.skipped.len())
            );
            row()
                .key("ie-footer")
                .w_full()
                .items_center()
                .gap(10.0)
                .px(24.0)
                .py(13.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
                .child(
                    text(summary)
                        .key("openssh-footer-summary")
                        .font(ts::SMALL)
                        .color(t.muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    btn(t, "openssh-back", "Change file", BtnKind::Ghost)
                        .on_press(|s: &mut AppState| s.live_openssh_back()),
                )
                .child(confirm)
        }
        LiveOpenSshStage::Done => el().hidden(true),
    }
}

/// Live Import & export overlay: Export, Import wizard, OpenSSH config import.
pub fn live_import_export_overlay(s: &AppState, t: &Palette) -> El {
    let ie = &s.live_ui.ie;
    let body = match ie.mode {
        LiveIeMode::Export => live_export_body(s, t),
        LiveIeMode::Import => live_import_body(s, t),
        LiveIeMode::OpenSsh => live_openssh_body(s, t),
    };
    let footer = match ie.mode {
        LiveIeMode::Export => live_export_footer(s, t),
        LiveIeMode::Import => live_import_footer(s, t),
        LiveIeMode::OpenSsh => live_openssh_footer(s, t),
    };
    let dialog = dialog_surface(t, "ie-dialog", "ie-title", 900.0, Some(664.0))
        .modal_tx(true, AppState::close_overlay)
        .on_escape(AppState::close_overlay)
        .focus_return(s.overlay_return.clone())
        .child(
            col()
                .w_full()
                .px(22.0)
                .pt(18.0)
                .pb(14.0)
                .child(dialog_header(
                    t,
                    "Import & export",
                    Some("Move vault data with an encrypted .rustyterm export, or bring in hosts from an OpenSSH config. Nothing is uploaded anywhere."),
                    "ie-title",
                )),
        )
        .child(live_ie_tabs(t, ie.mode))
        .child(body)
        .child(footer);
    overlay_layer("overlay-layer-ie", t, LayerAlign::Center, dialog)
}
