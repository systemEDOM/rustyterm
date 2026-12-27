//! First-run onboarding and the locked-vault screen.
//!
//! Both share the same two-panel layout: a deep-navy "Noche" left page with the RustyTerm mark,
//! masthead, tagline and a sample operator log; a calm form column on the right. The left page
//! keeps the navy terminal palette in both themes so the first impression stays consistent.

use rune::{Color, El, ScrollSpec, Span, col, el, rich, row, text};

use crate::icons::{Icon, brand_azure_bright, brand_mark, icon};
use crate::state::{AppMode, AppState, LockedState, OnboardingState};
use crate::theme::{Palette, metrics::*, ts};
use crate::ui::{
    BtnKind, IconBtnKind, NoteTone, btn, btn_off, field, icon_btn, kbd, link_button, note,
    switch_row, text_field,
};

/// Render a monospace transcript line from `(text, color, bold)` parts.
fn mono_runs(parts: &[(&str, Color, bool)]) -> El {
    let mut content = String::new();
    let mut spans: Vec<Span> = Vec::new();
    for (text_part, color, bold) in parts {
        let start = content.len();
        content.push_str(text_part);
        let end = content.len();
        let mut span = Span::new(start, end).color(*color);
        if *bold {
            span = span.weight(700.0);
        }
        spans.push(span);
    }
    rich(content, spans)
        .font(ts::MONO)
        .color(parts.first().map_or(Color::WHITE, |p| p.1))
        .nowrap()
}

fn prompt_parts<'a>(t: &'a Palette, user: &'a str, host: &'a str) -> Vec<(&'a str, Color, bool)> {
    vec![
        (user, t.term_green, true),
        ("@", t.term_dim, false),
        (host, t.term_green, true),
        (":", t.term_dim, false),
        ("~", t.term_cyan, false),
        ("$ ", t.term_fg, false),
    ]
}

fn auth_left(s: &AppState, t: &Palette) -> El {
    let prompt = prompt_parts(t, "ops", "laptop");

    let mut first_line = prompt.clone();
    first_line.push(("rustyterm status", t.term_white, false));

    let kv = |key: &str, value: &str, value_color: Color| -> El {
        let padded = format!("{key:<13}");
        mono_runs(&[
            (padded.as_str(), t.term_dim, false),
            ("  ", t.term_dim, false),
            (value, value_color, false),
        ])
    };

    let cursor_line = row()
        .items_center()
        .gap(0.0)
        .child(mono_runs(&prompt))
        .child(
            el().key("log-cursor")
                .size(8.0, 15.0)
                .radius(1.5)
                .fill(t.term_blue),
        );

    let transcript = col()
        .gap(7.0)
        .a11y_hidden()
        .child(mono_runs(&first_line))
        .child(kv("vault", "encrypted on this device", t.term_green))
        .child(kv("sync", "none, by design", t.term_cyan))
        .child(kv("telemetry", "off", t.term_cyan))
        .child(kv(
            "host keys",
            "checked before every session",
            t.term_green,
        ))
        .child(kv("secrets", "never printed, never logged", t.term_fg))
        .child(el().h(3.0))
        .child(cursor_line);

    let masthead_text = "A quiet workspace\nfor the servers you run.";
    let mut masthead_spans = Vec::new();
    if let Some(start) = masthead_text.find("quiet") {
        masthead_spans.push(Span::new(start, start + 5).color(t.term_blue));
    }

    col()
        .key("auth-left")
        .w_frac(0.45)
        .min_w(396.0)
        .h_full()
        .fill(t.term_bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.term_line)
        .px(40.0)
        .pt(30.0)
        .pb(26.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(10.0)
                .child(
                    // Masthead wordmark + "by OmSoft" credit, baseline-aligned and quieter.
                    row()
                        .key("auth-brand")
                        .items_baseline()
                        .gap(6.0)
                        .child(text("RustyTerm").font(ts::BRAND).color(t.term_white))
                        .child(
                            text("by OmSoft")
                                .key("auth-by-omsoft")
                                .font(ts::LABEL)
                                .color(t.term_dim),
                        ),
                )
                .child(el().grow(1.0))
                .child(
                    text(if s.is_live() {
                        "v0.2 · local vault"
                    } else {
                        "v0.2 · demo"
                    })
                    .font(ts::MONO_MICRO)
                    .color(t.term_dim)
                    .a11y_hidden(),
                ),
        )
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .justify_center()
                .items_start()
                .gap(22.0)
                .child(
                    el().ml(-3.0)
                        .child(brand_mark(Color::WHITE, brand_azure_bright(), 54.0)),
                )
                .child(
                    col()
                        .items_start()
                        .gap(8.0)
                        .child(
                            rich(masthead_text, masthead_spans)
                                .role("heading")
                                .level(1)
                                .font(ts::HERO)
                                .color(t.term_white)
                                .max_w(460.0),
                        )
                        .child(
                            text("Your infrastructure, in your hands.")
                                .font(ts::H2)
                                .color(t.term_dim),
                        ),
                )
                .child(
                    col()
                        .w_full()
                        .max_w(470.0)
                        .gap(2.0)
                        .padding(16.0)
                        .radius(R_LG)
                        .fill(t.term_bg_soft)
                        .border(1.0, t.term_line)
                        .child(transcript),
                ),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(12.0)
                .child(
                    text("Local-first · Open source · No telemetry")
                        .font(ts::SMALL)
                        .color(t.term_dim),
                )
                .child(
                    text(env!("CARGO_PKG_VERSION"))
                        .font(ts::MONO_MICRO)
                        .color(t.term_dim),
                ),
        )
}

fn auth_right(t: &Palette, key: &'static str, content: El) -> El {
    col()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(t.bg)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .w_full()
                .min_h_frac(1.0)
                .items_center()
                .justify_center()
                .px(40.0)
                .py(28.0)
                .child(col().w_full().max_w(392.0).gap(16.0).child(content)),
        )
}

fn auth_shell(s: &AppState, t: &Palette, right: El) -> El {
    row()
        .key("auth-shell")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(t.bg)
        .child(auth_left(s, t))
        .child(right)
}

fn strength_meter(t: &Palette, score: u8, label: &str) -> El {
    let color = match score {
        0 | 1 => t.danger,
        2 => t.accent,
        _ => t.success,
    };
    let bar = |i: usize, on: bool| {
        el().key(format!("meter-{i}"))
            .grow(1.0)
            .h(3.0)
            .radius(1.5)
            .fill(if on { color } else { t.hairline_soft })
    };
    row()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(
            row()
                .grow(1.0)
                .gap(5.0)
                .child(bar(0, score >= 1))
                .child(bar(1, score >= 2))
                .child(bar(2, score >= 3)),
        )
        .child(text(label.to_owned()).font(ts::SMALL).color(if score == 0 {
            t.muted
        } else {
            color
        }))
        .a11y_hidden()
}

pub fn onboarding_view(s: &AppState, t: &Palette) -> El {
    let (score, strength_label) = s.password_strength();
    let meter_label = if s.onboarding.password.text.is_empty() {
        "Use at least 10 characters".to_owned()
    } else {
        format!("Strength: {strength_label}")
    };
    let o = &s.onboarding;

    let pw_input = text_field(t, &o.password)
        .key("onboarding-password")
        .label("Master password")
        .placeholder("At least 10 characters", t.faint)
        .secure()
        .revealed(o.show)
        .grow(1.0)
        .shrink()
        .on_edit(|s: &mut AppState| &mut s.onboarding.password)
        .on_input_change(|s: &mut AppState, _| s.onboarding_changed())
        .on_submit(|s: &mut AppState, tx: &mut rune::Tx| s.submit_onboarding(tx));
    let confirm_input = text_field(t, &o.confirm)
        .key("onboarding-confirm")
        .label("Confirm password")
        .placeholder("Type it again", t.faint)
        .secure()
        .revealed(o.show)
        .grow(1.0)
        .shrink()
        .on_edit(|s: &mut AppState| &mut s.onboarding.confirm)
        .on_input_change(|s: &mut AppState, _| s.onboarding_changed())
        .on_submit(|s: &mut AppState, tx: &mut rune::Tx| s.submit_onboarding(tx));

    let show_toggle = |key: &'static str| {
        icon_btn(
            t,
            key,
            if o.show { Icon::EyeOff } else { Icon::Eye },
            if o.show {
                "Hide passwords"
            } else {
                "Show passwords"
            },
            IconBtnKind::Subtle,
        )
        .on_press(|s: &mut AppState| s.onboarding.show = !s.onboarding.show)
    };

    let password_field = field(
        t,
        "onboarding-password",
        "Master password",
        None,
        o.pw_error.as_deref(),
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .child(pw_input)
            .child(show_toggle("onboarding-show")),
    );
    let confirm_field = field(
        t,
        "onboarding-confirm",
        "Confirm password",
        None,
        o.confirm_error.as_deref(),
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .child(confirm_input)
            .child(show_toggle("onboarding-show-2")),
    );

    let mut content = col().w_full().gap(15.0)
        .child(text("Create your local vault").role("heading").level(1).font(ts::TITLE_LG).color(t.text))
        .child(
            text("RustyTerm keeps your hosts, keys and snippets in one encrypted vault on this PC. Choose a master password to seal it.")
                .font(ts::BODY)
                .color(t.text_soft)
                .wrap(),
        )
        .child(password_field)
        .child(strength_meter(t, score, &meter_label))
        .child(confirm_field)
        .child(note(
            t,
            "onboarding-recovery-note",
            NoteTone::Warning,
            Icon::Warning,
            Some("There is no password recovery"),
            "If you forget this password the vault cannot be opened. Keep an encrypted export somewhere safe.",
        ));

    if s.is_live() {
        // Real vault: the remember-device switch enables the Windows credential via the service.
        content = content.child(
            switch_row(
                t,
                "onboarding-remember",
                "Remember this device",
                Some("Unlock with your Windows account on this PC. You can turn it off later in Settings."),
                o.remember,
                true,
            )
            .on_press(|s: &mut AppState| s.onboarding.remember = !s.onboarding.remember),
        );
    } else {
        // Demo backend: the switch keeps the same neutral copy but stays read-only.
        content = content.child(switch_row(
            t,
            "onboarding-remember",
            "Remember this device",
            Some("Optional — stores a key in Windows Credential Manager on this PC when enabled."),
            true,
            false,
        ));
    }

    content = match s.busy_label() {
        Some(label) => content.child(
            btn_off(t, "onboarding-submit", label, BtnKind::Primary)
                .w_full()
                .h(38.0),
        ),
        None => content.child(
            btn(
                t,
                "onboarding-submit",
                "Create vault and continue",
                BtnKind::Primary,
            )
            .w_full()
            .h(38.0)
            .default_button()
            .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.submit_onboarding(tx)),
        ),
    };

    if !s.is_live() {
        // Demo only: lets the locked demo screen be previewed from onboarding. A live vault
        // either does not exist yet (onboarding) or is locked (no create link).
        content = content.child(
            row()
                .w_full()
                .items_center()
                .justify_center()
                .gap(4.0)
                .child(text("Already have a vault?").font(ts::SMALL).color(t.muted))
                .child(
                    link_button(t, "onboarding-to-locked", "Unlock instead").on_press(
                        |s: &mut AppState| {
                            s.mode = AppMode::Locked;
                            s.locked = LockedState::default();
                            s.onboarding = OnboardingState::default();
                        },
                    ),
                ),
        );
    }

    auth_shell(s, t, auth_right(t, "onboarding-right", content))
}

pub fn locked_view(s: &AppState, t: &Palette) -> El {
    let l = &s.locked;
    let has_error = l.error.is_some();

    let mut pw_input = text_field(t, &l.password)
        .key("locked-password")
        .label("Master password")
        .placeholder("Enter your master password", t.faint)
        .secure()
        .revealed(l.show)
        .invalid(has_error)
        .required(true)
        .autofocus()
        .grow(1.0)
        .shrink()
        .on_edit(|s: &mut AppState| &mut s.locked.password)
        .on_input_change(|s: &mut AppState, _| s.locked.error = None)
        .on_submit(|s: &mut AppState, tx: &mut rune::Tx| s.submit_unlock(tx));
    if has_error {
        pw_input = pw_input.described_by("locked-error");
    }
    let show_toggle = icon_btn(
        t,
        "locked-show",
        if l.show { Icon::EyeOff } else { Icon::Eye },
        if l.show {
            "Hide password"
        } else {
            "Show password"
        },
        IconBtnKind::Subtle,
    )
    .on_press(|s: &mut AppState| s.locked.show = !s.locked.show);

    let mut content = col().w_full().gap(16.0)
        .child(
            el().size(46.0, 46.0)
                .radius(R_LG)
                .fill(t.raised)
                .border(1.0, t.hairline)
                .center()
                .child(icon(Icon::Lock, t.accent, 22.0)),
        )
        .child(
            col().gap(6.0).items_start()
                .child(text("Vault is locked").role("heading").level(1).font(ts::TITLE_LG).color(t.text))
                .child(
                    text("Enter your master password to open your workspace. Your hosts, keys and sessions stay on this device.")
                        .font(ts::BODY)
                        .color(t.text_soft)
                        .wrap(),
                ),
        );

    if let Some(err) = &l.error {
        content = content.child(el().key("locked-error").role("alert").w_full().child(note(
            t,
            "locked-error-note",
            NoteTone::Danger,
            Icon::Warning,
            None,
            err.clone(),
        )));
    }

    content = content
        .child(
            col()
                .key("locked-password-field")
                .w_full()
                .items_start()
                .gap(5.0)
                .child(
                    text("Master password")
                        .font(ts::LABEL)
                        .color(if has_error {
                            t.danger_text
                        } else {
                            t.text_soft
                        })
                        .a11y_hidden(),
                )
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .items_center()
                        .child(pw_input)
                        .child(show_toggle),
                ),
        )
        .child(match s.busy_label() {
            Some(label) => btn_off(t, "locked-unlock", label, BtnKind::Primary)
                .w_full()
                .h(38.0),
            None => btn(t, "locked-unlock", "Unlock", BtnKind::Primary)
                .w_full()
                .h(38.0)
                .default_button()
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.submit_unlock(tx)),
        });

    // Live mode: Windows Hello / device-credential unlock when it was enabled for this vault.
    if s.is_live() && s.can_unlock_with_device() {
        content = content.child(
            btn(
                t,
                "locked-unlock-device",
                "Unlock with Windows",
                BtnKind::Secondary,
            )
            .w_full()
            .h(36.0)
            .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.unlock_with_device(tx)),
        );
    }

    if !s.is_live() {
        // Demo-only hint and the entry point to the demo onboarding screen.
        content = content
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .gap(7.0)
                    .child(
                        text("Demo build — password:")
                            .font(ts::SMALL)
                            .color(t.muted),
                    )
                    .child(kbd(t, crate::state::DEMO_PASSWORD)),
            )
            .child(el().w_full().h(1.0).fill(t.hairline_soft))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .gap(4.0)
                    .child(text("First time here?").font(ts::SMALL).color(t.muted))
                    .child(
                        link_button(t, "locked-to-onboarding", "Create a local vault").on_press(
                            |s: &mut AppState| {
                                s.mode = AppMode::Onboarding;
                                s.onboarding = OnboardingState::default();
                                s.locked = LockedState::default();
                            },
                        ),
                    ),
            );
    }

    content = content.child(
        row()
            .w_full()
            .items_center()
            .justify_center()
            .gap(7.0)
            .child(icon(Icon::ShieldCheck, t.muted, 14.0))
            .child(
                text("Encrypted at rest · Nothing leaves this device")
                    .font(ts::SMALL)
                    .color(t.muted),
            ),
    );

    auth_shell(s, t, auth_right(t, "locked-right", content))
}
