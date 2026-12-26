//! Keychain and Known hosts overlays.

use rune::{Align, Color, Cursor, El, ScrollSpec, Tx, col, el, row, text};

use crate::icons::{Icon, icon};
use crate::model::format_date;
use crate::state::{AppState, KeyForm};
use crate::theme::{Palette, metrics::*, ts};
use crate::ui::{
    BtnKind, IconBtnKind, LayerAlign, NoteTone, Tone, badge, btn_sm, btn_sm_icon, btn_sm_off_icon,
    dialog_header, dialog_surface, icon_btn_sz, note, overlay_layer, segmented, text_area,
    text_field,
};

fn mono_key_style() -> rune::tok::TextStyle {
    rune::tok::TextStyle::new(11.5, 400.0).lh(17.5).mono()
}

fn key_row(s: &AppState, t: &Palette, key: &rustyterm_core::SshKey, idx: usize) -> El {
    let id = key.id;
    let selected = s.keychain.selected == Some(id);
    let mut meta = row().items_center().gap(5.0).child(
        text(key.key_type.clone())
            .font(ts::MONO_MICRO)
            .color(t.muted)
            .truncate(),
    );
    if key.has_passphrase {
        meta = meta.child(icon(Icon::Lock, t.muted, 11.0));
    }
    row()
        .key(format!("key-row-{idx}"))
        .role("option")
        .label(format!("{} key, {}", key.name, key.key_type))
        .a11y_selected(selected)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(9.0)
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
        .on_press(move |s: &mut AppState| s.key_select(id))
        .child(
            el().size(30.0, 30.0)
                .radius(R_SM)
                .fill(t.panel)
                .border(1.0, t.hairline)
                .center()
                .child(icon(
                    Icon::Key,
                    if selected { t.accent_text } else { t.muted },
                    15.0,
                )),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(key.name.clone())
                        .font(ts::BODY_MEDIUM)
                        .color(t.text)
                        .truncate(),
                )
                .child(meta),
        )
}

fn key_form(t: &Palette, s: &AppState) -> El {
    let kc = &s.keychain;
    let generating = kc.form == KeyForm::Generate;
    let (title, submit_label) = if generating {
        ("Generate a new Ed25519 key", "Generate key")
    } else {
        ("Import an existing key", "Import key")
    };
    let name_input = text_field(t, &kc.name)
        .key("key-form-name")
        .label("Key name")
        .placeholder("e.g. release-signing", t.faint)
        .required(true)
        .on_edit(|s: &mut AppState| &mut s.keychain.name)
        .on_input_change(|s: &mut AppState, _| s.keychain.name_error = None);
    let pass_input = text_field(t, &kc.passphrase)
        .key("key-form-passphrase")
        .label("Passphrase")
        .placeholder("Optional", t.faint)
        .secure()
        .on_edit(|s: &mut AppState| &mut s.keychain.passphrase);

    let mut form = col()
        .key("key-form")
        .w_full()
        .gap(11.0)
        .padding(14.0)
        .radius(R_MD)
        .fill(t.raised)
        .border(1.0, t.hairline)
        .child(text(title).font(ts::SMALL_MEDIUM).color(t.text_soft));

    let live = s.is_live();
    if !generating {
        if live {
            // Live import needs real OpenSSH private key text; it is write-only (secure + cleared
            // on submit/cancel/lock).
            let key_input = text_area(t, &kc.key_text)
                .key("key-form-key-text")
                .label("Private key")
                .placeholder("-----BEGIN OPENSSH PRIVATE KEY-----", t.faint)
                .secure()
                .h(96.0)
                .return_inserts_newline(true)
                .on_edit(|s: &mut AppState| &mut s.keychain.key_text);
            let choose = if s.live_keyfile_busy() {
                btn_sm_off_icon(
                    t,
                    "key-form-choose-file",
                    "Reading key file…",
                    Icon::FileScript,
                    BtnKind::Subtle,
                )
            } else {
                btn_sm_icon(
                    t,
                    "key-form-choose-file",
                    "Choose file…",
                    Icon::FileScript,
                    BtnKind::Subtle,
                )
                .help(
                    "Pick an OpenSSH private key file (read on a worker thread, capped at 256 KiB)",
                )
                .on_press(|s: &mut AppState, tx: &mut Tx| s.live_key_choose_file(tx))
            };
            form = form
                .child(crate::ui::field(
                    t,
                    "key-form-key-text",
                    "Private key",
                    Some("OpenSSH format. Paste it here or choose a file; it is sealed into the vault on submit and cleared from the form."),
                    None,
                    key_input,
                ))
                .child(row().w_full().items_center().gap(8.0).child(choose));
        } else {
            let idx = kc.import_type.min(1);
            form = form.child(segmented(
                t,
                "key-import-type",
                "Key algorithm",
                260.0,
                &[("ed25519", "Ed25519"), ("rsa", "RSA 4096")],
                idx,
                |s, i| s.key_set_import_type(i),
            ));
        }
    }

    let hint = if generating {
        "The private half is sealed in the vault immediately. Only the public key and fingerprint are shown here."
    } else if live {
        "The private key is sealed into your local vault and never shown again. Only the public key and fingerprint stay visible."
    } else {
        "In the wired app this reads a key file from disk and seals it into the vault. The demo creates a synthetic key record and never touches your filesystem."
    };

    let submit: El = if generating {
        btn_sm_icon(
            t,
            "key-form-submit",
            submit_label,
            Icon::Plus,
            BtnKind::Primary,
        )
        .on_press(|s: &mut AppState, tx: &mut Tx| s.key_generate(tx))
    } else {
        btn_sm_icon(
            t,
            "key-form-submit",
            submit_label,
            Icon::Key,
            BtnKind::Primary,
        )
        .on_press(|s: &mut AppState, tx: &mut Tx| s.key_import(tx))
    };

    form.child(crate::ui::field(
        t,
        "key-form-name",
        "Key name",
        None,
        kc.name_error,
        name_input,
    ))
    .child(crate::ui::field(
        t,
        "key-form-passphrase",
        "Passphrase",
        if generating {
            Some("Optional. Leave blank for a key without a passphrase.")
        } else {
            Some("Required only if the imported key is protected.")
        },
        None,
        pass_input,
    ))
    .child(text(hint).font(ts::SMALL).color(t.muted).wrap())
    .child(
        row()
            .w_full()
            .items_center()
            .justify_end()
            .gap(8.0)
            .child(
                btn_sm(t, "key-form-cancel", "Cancel", BtnKind::Ghost)
                    .on_press(|s: &mut AppState| s.key_form_cancel()),
            )
            .child(submit),
    )
}

fn empty_key_detail(t: &Palette, s: &AppState) -> El {
    let kc = &s.keychain;
    let mut empty = col()
        .key("key-detail-empty")
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .justify_center()
        .gap(8.0)
        .padding(24.0)
        .child(icon(Icon::Key, t.muted, 26.0))
        .child(text("No keys yet").font(ts::BODY_MEDIUM).color(t.text_soft))
        .child(
            text("Generate an Ed25519 key or import one to get started.")
                .font(ts::SMALL)
                .color(t.muted)
                .align(Align::Center)
                .wrap(),
        );
    // A fresh (live) vault has no keys, so the Generate / Import form must be reachable here.
    if kc.form != KeyForm::None {
        empty = empty.child(
            col()
                .w_full()
                .max_w(440.0)
                .gap(10.0)
                .pt(8.0)
                .child(key_form(t, s)),
        );
        if let Some(err) = &kc.action_error {
            empty = empty.child(
                el().key("key-action-error")
                    .role("alert")
                    .w_full()
                    .max_w(440.0)
                    .child(note(
                        t,
                        "key-action-error-note",
                        NoteTone::Danger,
                        Icon::Warning,
                        None,
                        err.clone(),
                    )),
            );
        }
    }
    empty
}

fn key_detail(t: &Palette, s: &AppState) -> El {
    let Some(id) = s.keychain.selected else {
        return empty_key_detail(t, s);
    };
    let Some(key) = s.data.keys.iter().find(|k| k.id == id) else {
        return empty_key_detail(t, s);
    };
    let kc = &s.keychain;

    let mut col_body = col().key("key-detail").w_full().gap(14.0).child(
        row()
            .w_full()
            .items_start()
            .justify_between()
            .gap(10.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(6.0)
                    .child(
                        text(key.name.clone())
                            .key("key-detail-name")
                            .role("heading")
                            .level(3)
                            .font(ts::H2)
                            .color(t.text),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .gap(6.0)
                            .child(badge(t, key.key_type.clone(), Tone::Accent))
                            .child(if key.has_passphrase {
                                badge(t, "Passphrase protected", Tone::Neutral)
                            } else {
                                badge(t, "No passphrase", Tone::Neutral)
                            }),
                    ),
            ),
    );

    if kc.form != KeyForm::None {
        col_body = col_body.child(key_form(t, s));
    }

    if let Some(err) = &kc.action_error {
        col_body = col_body.child(
            el().key("key-action-error")
                .role("alert")
                .w_full()
                .child(note(
                    t,
                    "key-action-error-note",
                    NoteTone::Danger,
                    Icon::Warning,
                    None,
                    err.clone(),
                )),
        );
    }

    col_body = col_body
        .child(
            col().w_full().gap(5.0)
                .child(text("SHA256 fingerprint").font(ts::LABEL).color(t.text_soft))
                .child(
                    row().w_full().items_center().gap(8.0)
                        .child(text(key.fingerprint_sha256.clone()).font(ts::MONO).color(t.text).wrap().grow(1.0).min_w(0.0))
                        .child(
                            icon_btn_sz(t, "key-copy-fp", Icon::Copy, "Copy fingerprint", IconBtnKind::Subtle, 28.0, 14.0)
                                .on_press({
                                    let fp = key.fingerprint_sha256.clone();
                                    move |s: &mut AppState, tx: &mut Tx| s.copy_labeled(&fp, "Fingerprint copied", tx)
                                }),
                        ),
                ),
        )
        .child(
            col().w_full().gap(6.0)
                .child(text("Public key").font(ts::LABEL).color(t.text_soft))
                .child(
                    col().key("key-public").w_full().gap(10.0).padding(12.0).radius(R_MD).fill(t.input_bg).border(1.0, t.hairline)
                        .child(text(key.public_key.clone()).font(mono_key_style()).color(t.text_soft).wrap_anywhere())
                        .child(
                            row().w_full().items_center().gap(8.0)
                                .child(
                                    btn_sm_icon(t, "key-copy-public", "Copy public key", Icon::Copy, BtnKind::Subtle)
                                        .on_press(move |s: &mut AppState, tx: &mut Tx| s.copy_public_key(id, tx)),
                                )
                                .child(el().grow(1.0))
                                .child(text(format!("Added {}", format_date(key.created_at))).font(ts::SMALL).color(t.muted)),
                        ),
                ),
        )
        .child(note(
            t,
            "key-secrecy-note",
            NoteTone::Info,
            Icon::ShieldCheck,
            None,
            "Only the public half is shown here. Private material never leaves the vault and is never written to logs.",
        ));

    if kc.confirm_remove {
        col_body = col_body.child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .padding(10.0)
                .radius(R_MD)
                .fill(t.danger_soft)
                .border(1.0, t.danger.alpha(0.36))
                .child(
                    text("Remove this key from the vault?")
                        .font(ts::SMALL_MEDIUM)
                        .color(t.danger_text)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    btn_sm(t, "key-remove-cancel", "Cancel", BtnKind::Ghost)
                        .on_press(|s: &mut AppState| s.key_cancel_remove()),
                )
                .child(
                    btn_sm_icon(
                        t,
                        "key-remove-confirm",
                        "Remove",
                        Icon::Trash,
                        BtnKind::Danger,
                    )
                    .on_press(|s: &mut AppState, tx: &mut Tx| s.key_remove(tx)),
                ),
        );
    } else {
        col_body = col_body.child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    btn_sm_icon(
                        t,
                        "key-remove",
                        "Remove key",
                        Icon::Trash,
                        BtnKind::SoftDanger,
                    )
                    .on_press(|s: &mut AppState| s.key_ask_remove()),
                )
                .child(el().grow(1.0))
                .child(
                    text(format!(
                        "Used by {} host(s)",
                        s.data.hosts.iter().filter(|h| h.key_id == Some(id)).count()
                    ))
                    .font(ts::SMALL)
                    .color(t.muted),
                ),
        );
    }

    scroll_col(col_body, 20.0)
}

fn scroll_col(body: El, gap: f32) -> El {
    col()
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .fill(Color::TRANSPARENT)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(col().w_full().gap(gap).px(20.0).py(16.0).child(body))
}

pub fn keychain_overlay(s: &AppState, t: &Palette) -> El {
    let kc = &s.keychain;
    let mut key_list = col()
        .key("key-list")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .gap(2.0)
        .padding(8.0);
    if s.data.keys.is_empty() {
        key_list = key_list.child(
            col()
                .w_full()
                .items_center()
                .gap(6.0)
                .pt(24.0)
                .child(
                    text("No keys yet")
                        .font(ts::SMALL_MEDIUM)
                        .color(t.text_soft),
                )
                .child(
                    text("Generate or import a key to use it for hosts.")
                        .font(ts::SMALL)
                        .color(t.muted)
                        .align(Align::Center)
                        .wrap(),
                ),
        );
    } else {
        for (i, key) in s.data.keys.iter().enumerate() {
            key_list = key_list.child(key_row(s, t, key, i));
        }
    }

    let left = col()
        .key("keychain-left")
        .w(266.0)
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
                    btn_sm_icon(t, "key-generate", "Generate", Icon::Plus, BtnKind::Primary)
                        .on_press(|s: &mut AppState| s.key_form_start(KeyForm::Generate)),
                )
                .child(
                    btn_sm_icon(
                        t,
                        "key-import",
                        "Import key",
                        Icon::Download,
                        BtnKind::Subtle,
                    )
                    .on_press(|s: &mut AppState| s.key_form_start(KeyForm::Import)),
                ),
        )
        .child(key_list);

    let right = key_detail(t, s);

    let body = row()
        .key("keychain-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_stretch()
        .child(left)
        .child(right);

    let dialog = dialog_surface(t, "keychain-dialog", "keychain-title", 880.0, Some(600.0))
        .modal_tx(true, AppState::close_overlay)
        .on_escape(AppState::close_overlay)
        .focus_return(s.overlay_return.clone())
        .child(
            col().w_full().px(20.0).pt(18.0).pb(14.0).border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
                .child(dialog_header(t, "Keychain", Some("SSH keys sealed in your vault. Only public halves and fingerprints are shown."), "keychain-title")),
        )
        .child(body);

    let _ = kc.form;
    overlay_layer("overlay-layer-keychain", t, LayerAlign::Center, dialog)
}

// =============================================================================================
// Known hosts
// =============================================================================================

pub fn known_hosts_overlay(s: &AppState, t: &Palette) -> El {
    let deleting = s
        .known
        .delete
        .and_then(|id| s.data.known_hosts.iter().find(|k| k.id == id));
    let count = s.data.known_hosts.len();

    let col_head = row()
        .key("known-head")
        .w_full()
        .h(32.0)
        .min_h(32.0)
        .items_center()
        .gap(10.0)
        .px(20.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
        .child(
            text("Host")
                .font(ts::LABEL)
                .color(t.muted)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(text("Key type").font(ts::LABEL).color(t.muted).w(150.0))
        .child(
            text("SHA256 fingerprint")
                .font(ts::LABEL)
                .color(t.muted)
                .w(268.0),
        )
        .child(text("Added").font(ts::LABEL).color(t.muted).w(94.0))
        .child(el().w(28.0));

    let mut list = col().key("known-list").w_full().gap(0.0);
    for (i, k) in s.data.known_hosts.iter().enumerate() {
        let id = k.id;
        let label = format!("{} port {}", k.hostname, k.port);
        let del_key = format!("known-delete-{i}");
        list = list.child(
            row()
                .key(format!("known-row-{i}"))
                .w_full()
                .h(48.0)
                .min_h(48.0)
                .items_center()
                .gap(10.0)
                .px(20.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
                .hover_fill(t.hover)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(k.hostname.clone())
                                .font(ts::BODY_MEDIUM)
                                .color(t.text)
                                .truncate(),
                        )
                        .child(
                            text(format!("port {}", k.port))
                                .font(ts::MONO_MICRO)
                                .color(t.muted),
                        ),
                )
                .child(
                    text(k.key_type.clone())
                        .font(ts::MONO_MICRO)
                        .color(t.text_soft)
                        .w(150.0)
                        .truncate(),
                )
                .child(
                    text(k.fingerprint_sha256.clone())
                        .font(ts::MONO_MICRO)
                        .color(t.muted)
                        .w(268.0)
                        .truncate_middle()
                        .help(format!("Fingerprint for {label}: {}", k.fingerprint_sha256)),
                )
                .child(
                    text(format_date(k.added_at))
                        .font(ts::SMALL)
                        .color(t.muted)
                        .w(94.0),
                )
                .child(
                    icon_btn_sz(
                        t,
                        &del_key,
                        Icon::Trash,
                        &format!("Remove trusted key for {label}"),
                        IconBtnKind::DangerGhost,
                        28.0,
                        14.0,
                    )
                    .on_press(move |s: &mut AppState| s.known_ask_delete(id)),
                ),
        );
    }

    let body: El = if count == 0 {
        col().key("known-empty").w_full().grow(1.0).min_h(0.0).center().gap(8.0).px(24.0)
            .child(el().size(48.0, 48.0).radius(R_LG).fill(t.raised).border(1.0, t.hairline).center().child(icon(Icon::ShieldCheck, t.muted, 24.0)))
            .child(text("No trusted host keys yet").font(ts::BODY_MEDIUM).color(t.text_soft))
            .child(text("The next time you connect to a new server, RustyTerm asks you to verify its fingerprint first.").font(ts::SMALL).color(t.muted).align(Align::Center).wrap().max_w(420.0))
    } else {
        col().w_full().grow(1.0).min_h(0.0).child(col_head).child(
            col()
                .key("known-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
    };

    let footer: El = if let Some(k) = deleting {
        row().key("known-confirm")
            .w_full()
            .items_center()
            .gap(10.0)
            .px(20.0)
            .py(12.0)
            .fill(t.danger_soft)
            .border_sides([1.0, 0.0, 0.0, 0.0], t.danger.alpha(0.36))
            .child(
                col().grow(1.0).min_w(0.0).gap(1.0)
                    .child(text(format!("Remove the trusted key for {}:{}?", k.hostname, k.port)).font(ts::SMALL_MEDIUM).color(t.danger_text))
                    .child(text("The next connection to this server will ask you to trust its key again.").font(ts::SMALL).color(t.text_soft).wrap()),
            )
            .child(btn_sm(t, "known-cancel-delete", "Cancel", BtnKind::Ghost).on_press(|s: &mut AppState| s.known_cancel_delete()))
            .child(btn_sm_icon(t, "known-confirm-delete", "Remove key", Icon::Trash, BtnKind::Danger).on_press(|s: &mut AppState, tx: &mut Tx| s.known_confirm_delete(tx)))
    } else {
        row().key("known-footer")
            .w_full()
            .items_center()
            .gap(10.0)
            .px(20.0)
            .py(12.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], t.hairline_soft)
            .child(icon(Icon::ShieldCheck, t.muted, 15.0))
            .child(text("RustyTerm checks every host key before it sends credentials. Mismatches block the session.").font(ts::SMALL).color(t.muted).grow(1.0).min_w(0.0).wrap())
            .child(btn_sm(t, "known-done", "Done", BtnKind::Secondary).on_press(AppState::close_overlay))
    };

    let dialog = dialog_surface(t, "known-hosts-dialog", "known-hosts-title", 900.0, Some(580.0))
        .modal_tx(true, AppState::close_overlay)
        .on_escape(AppState::close_overlay)
        .focus_return(s.overlay_return.clone())
        .child(
            col().w_full().px(20.0).pt(18.0).pb(14.0).border_sides([0.0, 0.0, 1.0, 0.0], t.hairline_soft)
                .child(dialog_header(
                    t,
                    "Known hosts",
                    Some("Servers you trust. A new server is confirmed before connecting (trust on first use); a changed key blocks the session until you replace it deliberately."),
                    "known-hosts-title",
                )),
        )
        .child(body)
        .child(footer);

    overlay_layer("overlay-layer-known-hosts", t, LayerAlign::Center, dialog)
}
