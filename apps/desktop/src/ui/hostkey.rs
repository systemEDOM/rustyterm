//! Host-key verification dialogs: trust-on-first-use for unknown hosts, and a blocking,
//! deliberate flow when a server presents a different key than the one RustyTerm trusts.

use rune::{El, col, el, row, text};

use crate::icons::{Icon, icon};
use crate::state::AppState;
use crate::theme::{Palette, metrics::*, ts};
use crate::ui::{
    BtnKind, IconBtnKind, LayerAlign, NoteTone, badge, btn, btn_off, dialog_surface, icon_btn,
    note, overlay_layer, switch_row,
};

fn fp_card(
    t: &Palette,
    key: &str,
    label: &str,
    key_type: &str,
    fingerprint: &str,
    danger: bool,
    copy: Option<El>,
) -> El {
    let fill = if danger { t.danger_soft } else { t.input_bg };
    let border = if danger {
        t.danger.alpha(0.45)
    } else {
        t.hairline
    };
    let fp_color = if danger { t.danger_text } else { t.text };
    let fp_style = rune::tok::TextStyle::new(13.0, 500.0).lh(20.0).mono();
    let mut head = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(8.0)
        .child(text(label.to_owned()).font(ts::LABEL).color(if danger {
            t.danger_text
        } else {
            t.muted
        }));
    if let Some(copy) = copy {
        head = head.child(copy);
    }
    col()
        .key(key)
        .w_full()
        .gap(6.0)
        .padding(12.0)
        .radius(R_MD)
        .fill(fill)
        .border(1.0, border)
        .child(head)
        .child(row().items_center().gap(8.0).child(badge(
            t,
            key_type.to_owned(),
            if danger {
                crate::ui::Tone::Danger
            } else {
                crate::ui::Tone::Neutral
            },
        )))
        .child(
            text(fingerprint.to_owned())
                .font(fp_style)
                .color(fp_color)
                .wrap(),
        )
}

pub fn hostkey_overlay(s: &AppState, t: &Palette) -> El {
    let hk = &s.hostkey;
    let dialog = if hk.mismatch {
        let ack_on = hk.ack;

        let actions = if ack_on {
            row()
                .items_center()
                .gap(8.0)
                .child(
                    btn(t, "hostkey-cancel", "Cancel", BtnKind::Secondary)
                        .autofocus()
                        .on_press(AppState::hostkey_cancel),
                )
                .child(
                    btn(t, "hostkey-replace", "Replace trusted key", BtnKind::Danger)
                        .press_on_return()
                        .on_press(AppState::hostkey_replace),
                )
        } else {
            row()
                .items_center()
                .gap(8.0)
                .child(
                    btn(t, "hostkey-cancel", "Cancel", BtnKind::Secondary)
                        .autofocus()
                        .on_press(AppState::hostkey_cancel),
                )
                .child(btn_off(
                    t,
                    "hostkey-replace",
                    "Replace trusted key",
                    BtnKind::Danger,
                ))
        };

        let fingerprint_label = format!("{} · {}", hk.host_label, hk.target);

        dialog_surface(t, "host-key-dialog", "hostkey-title", 640.0, None)
            .border(1.0, t.danger.alpha(0.6))
            .padding(24.0)
            .gap(14.0)
            .modal_tx(true, AppState::hostkey_cancel)
            .on_escape(AppState::hostkey_cancel)
            .focus_return(s.overlay_return.clone())
            .child(
                row().w_full().items_center().gap(11.0)
                    .child(
                        el().size(40.0, 40.0).radius(R_MD).fill(t.danger_soft).border(1.0, t.danger.alpha(0.45)).center()
                            .child(icon(Icon::Warning, t.danger_text, 20.0)),
                    )
                    .child(
                        col().grow(1.0).min_w(0.0).gap(2.0)
                            .child(
                                text("Host key has changed")
                                    .key("hostkey-title")
                                    .role("heading")
                                    .level(2)
                                    .font(ts::H1)
                                    .color(t.text),
                            )
                            .child(text(fingerprint_label).font(ts::SMALL).color(t.muted).truncate()),
                    )
                    .child(badge(t, "Connection blocked", crate::ui::Tone::Danger)),
            )
            .child(
                text("The key presented by this server does not match the key RustyTerm trusted before. This can mean the server was rebuilt — or that the connection is being intercepted. The session stays blocked until you decide.")
                    .font(ts::BODY)
                    .color(t.text_soft)
                    .wrap(),
            )
            .child(fp_card(
                t,
                "hostkey-trusted-card",
                "Trusted previously",
                hk.trusted_type.as_deref().unwrap_or("unknown"),
                hk.trusted_fp.as_deref().unwrap_or("—"),
                false,
                None,
            ))
            .child(fp_card(
                t,
                "hostkey-presented-card",
                "Presented now",
                &hk.key_type,
                &hk.fingerprint,
                true,
                Some(
                    icon_btn(t, "hostkey-copy", Icon::Copy, "Copy presented fingerprint", IconBtnKind::Ghost)
                        .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.copy_fingerprint(tx)),
                ),
            ))
            .child(
                switch_row(
                    t,
                    "hostkey-ack",
                    "I verified the new fingerprint with the server administrator",
                    Some("Only replace the trusted key if you confirmed the change through a separate channel."),
                    ack_on,
                    true,
                )
                .on_press(|s: &mut AppState| s.toggle_hostkey_ack()),
            )
            .child(
                row().w_full().items_center().justify_between().gap(10.0)
                    .child(
                        text(if ack_on {
                            "Replacing will trust the new key for every future connection."
                        } else {
                            "Confirm the check above to enable replacing the trusted key."
                        })
                        .font(ts::SMALL)
                        .color(t.muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                    )
                    .child(actions),
            )
    } else {
        dialog_surface(t, "host-key-dialog", "hostkey-title", 560.0, None)
            .padding(24.0)
            .gap(14.0)
            .modal_tx(true, AppState::hostkey_cancel)
            .on_escape(AppState::hostkey_cancel)
            .focus_return(s.overlay_return.clone())
            .child(
                row().w_full().items_center().gap(11.0)
                    .child(
                        el().size(40.0, 40.0).radius(R_MD).fill(t.accent_soft).border(1.0, t.accent_line).center()
                            .child(icon(Icon::Shield, t.accent_text, 20.0)),
                    )
                    .child(
                        col().grow(1.0).min_w(0.0).gap(2.0)
                            .child(
                                text("Unknown host key")
                                    .key("hostkey-title")
                                    .role("heading")
                                    .level(2)
                                    .font(ts::H1)
                                    .color(t.text),
                            )
                            .child(text(format!("{} · {}", hk.host_label, hk.target)).font(ts::SMALL).color(t.muted).truncate()),
                    )
                    .child(badge(t, "First connection", crate::ui::Tone::Accent)),
            )
            .child(
                text("RustyTerm has not connected to this server before, so it can't confirm the key yet. Check the fingerprint before sending a password or opening a shell.")
                    .font(ts::BODY)
                    .color(t.text_soft)
                    .wrap(),
            )
            .child(fp_card(
                t,
                "hostkey-presented-card",
                "Fingerprint presented by the server",
                &hk.key_type,
                &hk.fingerprint,
                false,
                Some(
                    icon_btn(t, "hostkey-copy", Icon::Copy, "Copy fingerprint", IconBtnKind::Ghost)
                        .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.copy_fingerprint(tx)),
                ),
            ))
            .child(note(
                t,
                "hostkey-warning",
                NoteTone::Warning,
                Icon::Warning,
                Some("Trust only what you can verify"),
                "Compare this fingerprint with the server administrator or a known-good record. If it doesn't match, cancel and investigate.",
            ))
            .child(
                row().w_full().items_center().justify_end().gap(8.0)
                    .child(btn(t, "hostkey-cancel", "Cancel", BtnKind::Secondary).on_press(AppState::hostkey_cancel))
                    .child(
                        btn(t, "hostkey-trust", "Trust and connect", BtnKind::Primary)
                            .autofocus()
                            .default_button()
                            .on_press(AppState::hostkey_trust),
                    ),
            )
    };

    overlay_layer("overlay-layer-hostkey", t, LayerAlign::Center, dialog)
}
