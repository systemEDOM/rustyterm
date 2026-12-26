//! Shared building blocks: buttons, inputs, switches, segmented pickers, badges and overlay
//! frames. All colours and type styles come from `theme`.

use rune::tok::motion;
use rune::{Align, Color, Cursor, El, TextEdit, col, el, row, text, text_input};

use crate::icons::{Icon, icon};
use crate::state::AppState;
use crate::theme::{Palette, metrics::*, ts};

pub mod auth;
pub mod host_editor;
pub mod hostkey;
pub mod ie;
pub mod keys;
pub mod overlays;
pub mod palette;
pub mod sftp;
pub mod shell;
pub mod terminal_view;
pub mod tools;

// ---------------------------------------------------------------------------------------------
// Buttons
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BtnKind {
    Primary,
    Secondary,
    Ghost,
    Subtle,
    Active,
    Danger,
    SoftDanger,
}

struct BtnPaint {
    bg: Color,
    fg: Color,
    hover: Color,
    press: Color,
    border: Color,
}

fn raise_hover(t: &Palette) -> Color {
    if t.dark {
        t.raised.brightness(1.18)
    } else {
        t.raised_2
    }
}

fn raise_press(t: &Palette) -> Color {
    if t.dark {
        t.raised.brightness(0.86)
    } else {
        t.raised.brightness(0.94)
    }
}

fn paint_of(t: &Palette, kind: BtnKind) -> BtnPaint {
    match kind {
        BtnKind::Primary => BtnPaint {
            bg: t.accent,
            fg: t.accent_ink,
            hover: t.accent.brightness(1.08),
            press: t.accent.brightness(0.9),
            border: Color::TRANSPARENT,
        },
        BtnKind::Secondary => BtnPaint {
            bg: t.raised,
            fg: t.text,
            hover: raise_hover(t),
            press: raise_press(t),
            border: t.hairline,
        },
        BtnKind::Ghost => BtnPaint {
            bg: Color::TRANSPARENT,
            fg: t.text_soft,
            hover: t.hover,
            press: t.press,
            border: Color::TRANSPARENT,
        },
        BtnKind::Subtle => BtnPaint {
            bg: Color::TRANSPARENT,
            fg: t.text,
            hover: t.hover,
            press: t.press,
            border: t.hairline,
        },
        BtnKind::Active => BtnPaint {
            bg: t.accent_soft,
            fg: t.accent_text,
            hover: t.accent.alpha(0.2),
            press: t.accent.alpha(0.26),
            border: t.accent_line,
        },
        BtnKind::Danger => BtnPaint {
            bg: t.danger,
            fg: t.danger_ink,
            hover: t.danger.brightness(1.08),
            press: t.danger.brightness(0.9),
            border: Color::TRANSPARENT,
        },
        BtnKind::SoftDanger => BtnPaint {
            bg: t.danger_soft,
            fg: t.danger_text,
            hover: t.danger.alpha(0.2),
            press: t.danger.alpha(0.28),
            border: t.danger.alpha(0.36),
        },
    }
}

fn off_paint(t: &Palette, kind: BtnKind) -> BtnPaint {
    match kind {
        BtnKind::Primary | BtnKind::Danger => BtnPaint {
            bg: t.raised,
            fg: t.disabled,
            hover: t.raised,
            press: t.raised,
            border: t.hairline_soft,
        },
        BtnKind::SoftDanger => BtnPaint {
            bg: t.danger.alpha(0.06),
            fg: t.disabled,
            hover: t.danger.alpha(0.06),
            press: t.danger.alpha(0.06),
            border: t.hairline_soft,
        },
        _ => BtnPaint {
            bg: Color::TRANSPARENT,
            fg: t.disabled,
            hover: Color::TRANSPARENT,
            press: Color::TRANSPARENT,
            border: t.hairline_soft,
        },
    }
}

fn btn_shell(key: &str, label: &str, t: &Palette, p: &BtnPaint, height: f32, px: f32) -> El {
    el().key(key)
        .role("button")
        .label(label.to_owned())
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(height)
        .px(px)
        .center()
        .gap(6.0)
        .radius(if height >= 32.0 { R_SM } else { R_XS })
        .fill(p.bg)
        .hover_fill(p.hover)
        .press_fill(p.press)
        .border(1.0, p.border)
        .focus_ring(2.0, 2.0, t.focus)
        .motion(motion::SNAPPY)
}

fn btn_off_shell(key: &str, label: &str, p: &BtnPaint, height: f32, px: f32) -> El {
    el().key(key)
        .role("button")
        .label(label.to_owned())
        .disabled(true)
        .h(height)
        .px(px)
        .center()
        .gap(6.0)
        .radius(if height >= 32.0 { R_SM } else { R_XS })
        .fill(p.bg)
        .border(1.0, p.border)
}

/// A text button. Add `.on_press(..)` at the call site.
#[must_use]
pub fn btn(t: &Palette, key: &str, label: &str, kind: BtnKind) -> El {
    let p = paint_of(t, kind);
    btn_shell(key, label, t, &p, 32.0, 12.0).child(
        text(label.to_owned())
            .font(ts::LABEL)
            .color(p.fg)
            .a11y_hidden(),
    )
}

/// A compact text button for dense toolbars (28 pt tall).
#[must_use]
pub fn btn_sm(t: &Palette, key: &str, label: &str, kind: BtnKind) -> El {
    let p = paint_of(t, kind);
    btn_shell(key, label, t, &p, 28.0, 9.0).child(
        text(label.to_owned())
            .font(ts::SMALL_MEDIUM)
            .color(p.fg)
            .a11y_hidden(),
    )
}

/// A small text button with a leading vector icon.
#[must_use]
pub fn btn_sm_icon(t: &Palette, key: &str, label: &str, ic: Icon, kind: BtnKind) -> El {
    let p = paint_of(t, kind);
    btn_shell(key, label, t, &p, 28.0, 9.0)
        .child(icon(ic, p.fg, 14.0))
        .child(
            text(label.to_owned())
                .font(ts::SMALL_MEDIUM)
                .color(p.fg)
                .a11y_hidden(),
        )
}

/// A text button with a leading vector icon.
#[must_use]
pub fn btn_icon(t: &Palette, key: &str, label: &str, ic: Icon, kind: BtnKind) -> El {
    let p = paint_of(t, kind);
    btn_shell(key, label, t, &p, 32.0, 12.0)
        .child(icon(ic, p.fg, 15.0))
        .child(
            text(label.to_owned())
                .font(ts::LABEL)
                .color(p.fg)
                .a11y_hidden(),
        )
}

/// A disabled text button (no handler, removed from the tab order).
#[must_use]
pub fn btn_off(t: &Palette, key: &str, label: &str, kind: BtnKind) -> El {
    let p = off_paint(t, kind);
    btn_off_shell(key, label, &p, 32.0, 12.0).child(
        text(label.to_owned())
            .font(ts::LABEL)
            .color(p.fg)
            .a11y_hidden(),
    )
}

#[must_use]
pub fn btn_off_icon(t: &Palette, key: &str, label: &str, ic: Icon, kind: BtnKind) -> El {
    let p = off_paint(t, kind);
    btn_off_shell(key, label, &p, 32.0, 12.0)
        .child(icon(ic, p.fg, 15.0))
        .child(
            text(label.to_owned())
                .font(ts::LABEL)
                .color(p.fg)
                .a11y_hidden(),
        )
}

#[must_use]
pub fn btn_sm_off_icon(t: &Palette, key: &str, label: &str, ic: Icon, kind: BtnKind) -> El {
    let p = off_paint(t, kind);
    btn_off_shell(key, label, &p, 28.0, 9.0)
        .child(icon(ic, p.fg, 14.0))
        .child(
            text(label.to_owned())
                .font(ts::SMALL_MEDIUM)
                .color(p.fg)
                .a11y_hidden(),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IconBtnKind {
    Ghost,
    Subtle,
    Active,
    Accent,
    DangerGhost,
}

fn icon_paint(t: &Palette, kind: IconBtnKind) -> (Color, Color, Color, Color) {
    match kind {
        IconBtnKind::Ghost => (Color::TRANSPARENT, t.hover, t.press, Color::TRANSPARENT),
        IconBtnKind::Subtle => (t.raised, t.hover, t.press, t.hairline),
        IconBtnKind::Active => (
            t.accent_soft,
            t.accent.alpha(0.18),
            t.accent.alpha(0.24),
            t.accent_line,
        ),
        IconBtnKind::Accent => (
            Color::TRANSPARENT,
            t.accent_soft,
            t.accent.alpha(0.22),
            Color::TRANSPARENT,
        ),
        IconBtnKind::DangerGhost => (
            Color::TRANSPARENT,
            t.danger_soft,
            t.danger.alpha(0.24),
            Color::TRANSPARENT,
        ),
    }
}

fn icon_fg(t: &Palette, kind: IconBtnKind) -> Color {
    match kind {
        IconBtnKind::Ghost => t.muted,
        IconBtnKind::Subtle => t.text_soft,
        IconBtnKind::Active => t.accent_text,
        IconBtnKind::Accent => t.accent_text,
        IconBtnKind::DangerGhost => t.danger_text,
    }
}

/// An icon-only button with a required accessible name and tooltip.
#[must_use]
pub fn icon_btn_sz(
    t: &Palette,
    key: &str,
    ic: Icon,
    label: &str,
    kind: IconBtnKind,
    size: f32,
    icon_size: f32,
) -> El {
    let (bg, hover, press, border) = icon_paint(t, kind);
    el().key(key)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .size(size, size)
        .center()
        .radius(if size >= 28.0 { R_SM } else { R_XS })
        .fill(bg)
        .hover_fill(hover)
        .press_fill(press)
        .border(1.0, border)
        .focus_ring(2.0, 2.0, t.focus)
        .motion(motion::SNAPPY)
        .child(icon(ic, icon_fg(t, kind), icon_size))
}

/// An inline text link (used for cross-screen actions). Add `.on_press(..)` at the call site.
#[must_use]
pub fn link_button(t: &Palette, key: &str, label: &str) -> El {
    el().key(key)
        .role("button")
        .label(label.to_owned())
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(24.0)
        .px(4.0)
        .center()
        .radius(R_XS)
        .hover_fill(t.accent_soft)
        .focus_ring(2.0, 2.0, t.focus)
        .child(
            text(label.to_owned())
                .font(ts::SMALL_MEDIUM)
                .color(t.accent_text)
                .a11y_hidden(),
        )
}

/// An inline text link (used for cross-screen actions). Add `.on_press(..)` at the call site.
#[must_use]
pub fn icon_btn(t: &Palette, key: &str, ic: Icon, label: &str, kind: IconBtnKind) -> El {
    icon_btn_sz(t, key, ic, label, kind, 30.0, 17.0)
}

// ---------------------------------------------------------------------------------------------
// Small display pieces
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Danger,
    Info,
}

pub fn tone_colors(t: &Palette, tone: Tone) -> (Color, Color) {
    match tone {
        Tone::Neutral => (t.raised_2, t.text_soft),
        Tone::Accent => (t.accent_soft, t.accent_text),
        Tone::Success => (t.success_soft, t.success_text),
        Tone::Danger => (t.danger_soft, t.danger_text),
        Tone::Info => (t.focus.alpha(0.13), t.focus),
    }
}

#[must_use]
pub fn badge(t: &Palette, label: impl Into<String>, tone: Tone) -> El {
    let (bg, fg) = tone_colors(t, tone);
    el().h(20.0)
        .px(7.0)
        .center()
        .radius(R_XS)
        .fill(bg)
        .child(text(label.into()).font(ts::MICRO).color(fg))
}

#[must_use]
pub fn kbd(t: &Palette, label: &str) -> El {
    el().h(20.0)
        .px(6.0)
        .center()
        .radius(R_XS)
        .fill(t.kbd_bg)
        .border(1.0, t.hairline)
        .child(text(label.to_owned()).font(ts::MONO_MICRO).color(t.muted))
}

#[must_use]
pub fn dot(color: Color, size: f32) -> El {
    el().size(size, size).radius(size * 0.5).fill(color)
}

/// A pressable filter chip. Add `.on_press(..)` at the call site.
#[must_use]
pub fn chip(t: &Palette, key: &str, label: &str, selected: bool) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .a11y_selected(selected)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(24.0)
        .px(9.0)
        .center()
        .radius(12.0)
        .fill(if selected {
            t.accent_soft
        } else {
            Color::TRANSPARENT
        })
        // 0.18 (not 0.20) keeps the selected sky label ≥ 4.5:1 on the brand-navy sidebar wash.
        .hover_fill(if selected {
            t.accent.alpha(0.18)
        } else {
            t.hover
        })
        .press_fill(t.press)
        .border(1.0, if selected { t.accent_line } else { t.hairline })
        .focus_ring(2.0, 2.0, t.focus)
        .motion(motion::SNAPPY)
        .child(
            text(label.to_owned())
                .font(ts::SMALL_MEDIUM)
                .color(if selected { t.accent_text } else { t.muted })
                .a11y_hidden(),
        )
}

/// The visual switch. Wrap it in a labelled pressable row for a full control.
#[must_use]
pub fn switch_visual(t: &Palette, on: bool, enabled: bool) -> El {
    let (w, h, k, inset) = (34.0, 20.0, 16.0, 2.0);
    let track = if !enabled {
        t.hairline_soft
    } else if on {
        t.accent
    } else {
        t.raised_2
    };
    let knob = if !enabled {
        t.faint
    } else if on {
        t.accent_ink
    } else {
        t.muted
    };
    el().size(w, h)
        .radius(10.0)
        .fill(track)
        .border(
            1.0,
            if on && enabled {
                Color::TRANSPARENT
            } else {
                t.hairline
            },
        )
        .motion(motion::SNAPPY)
        .child(
            el().key("knob")
                .size(k, k)
                .radius(8.0)
                .absolute(if on { w - k - inset } else { inset }, inset)
                .fill(knob)
                .motion(motion::SNAPPY),
        )
        .a11y_hidden()
}

/// A complete switch row: label + optional helper + switch, pressable as one control.
/// Add `.on_press(..)` at the call site.
#[must_use]
pub fn switch_row(
    t: &Palette,
    key: &str,
    label: &str,
    help: Option<&str>,
    on: bool,
    enabled: bool,
) -> El {
    let mut label_col = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(label.to_owned())
            .font(ts::BODY_MEDIUM)
            .color(if enabled { t.text } else { t.disabled }),
    );
    if let Some(help) = help {
        label_col = label_col.child(text(help.to_owned()).font(ts::SMALL).color(t.muted).wrap());
    }
    let base = row()
        .key(key)
        .w_full()
        .items_center()
        .justify_between()
        .gap(S3)
        .py(7.0)
        .px(10.0)
        .radius(R_SM)
        .role("switch")
        .label(label.to_owned())
        .checked(on);
    if enabled {
        base.focusable(true)
            .cursor(Cursor::Pointer)
            .hover_fill(t.hover)
            .focus_ring(2.0, 1.0, t.focus)
            .child(label_col)
            .child(switch_visual(t, on, true))
    } else {
        base.disabled(true)
            .child(label_col)
            .child(switch_visual(t, on, false))
    }
}

/// A compact switch for table rows: just the visual plus accessible name. Add `.on_press(..)`.
#[must_use]
pub fn inline_switch(t: &Palette, key: &str, label: &str, on: bool) -> El {
    el().key(key)
        .role("switch")
        .label(label.to_owned())
        .checked(on)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .size(42.0, 28.0)
        .center()
        .radius(R_XS)
        .focus_ring(2.0, 2.0, t.focus)
        .motion(motion::SNAPPY)
        .child(switch_visual(t, on, true))
}

// ---------------------------------------------------------------------------------------------
// Segmented picker
// ---------------------------------------------------------------------------------------------

/// A segmented control. `options` is `(key_suffix, label)`; `on_select` receives the index.
#[must_use]
pub fn segmented<F>(
    t: &Palette,
    key_prefix: &str,
    label: &str,
    width: f32,
    options: &[(&'static str, &'static str)],
    selected: usize,
    on_select: F,
) -> El
where
    F: Fn(&mut AppState, usize) + Copy + 'static,
{
    let (h, pad) = (30.0, 2.0);
    let n = options.len().max(1) as f32;
    let seg_w = (width - 2.0 * pad) / n;
    let idx = selected.min(options.len().saturating_sub(1));
    let mut segs = row().key("segments").w_full().h_full();
    for (i, (suffix, name)) in options.iter().enumerate() {
        let is_selected = i == idx;
        segs = segs.child(
            el().key(format!("seg-{}", *suffix))
                .role("segment")
                .label((*name).to_owned())
                .checked(is_selected)
                .focusable(true)
                .size(seg_w, h - 2.0 * pad)
                .center()
                .radius(R_XS)
                .hover_fill(if is_selected {
                    Color::TRANSPARENT
                } else {
                    t.hover
                })
                .focus_ring(2.0, 1.0, t.focus)
                .on_press(move |s: &mut AppState| on_select(s, i))
                .child(
                    text((*name).to_owned())
                        .font(if is_selected {
                            ts::SMALL_MEDIUM
                        } else {
                            ts::SMALL
                        })
                        .color(if is_selected { t.text } else { t.muted })
                        .a11y_hidden(),
                ),
        );
    }
    let indicator_bg = if t.dark { t.raised_2 } else { t.panel };
    el().key(format!("{key_prefix}-segmented"))
        .role("segmented")
        .label(label.to_owned())
        .size(width, h)
        .padding(pad)
        .radius(R_SM)
        .fill(if t.dark { t.input_bg } else { t.raised_2 })
        .border(1.0, t.hairline)
        .motion(motion::SNAPPY)
        .child(
            el().key("indicator")
                .size(seg_w, h - 2.0 * pad)
                .absolute(pad + idx as f32 * seg_w, pad)
                .radius(R_XS)
                .fill(indicator_bg)
                .border(1.0, t.hairline)
                .shadow(0.0, 1.0, t.shadow_soft)
                .motion(motion::SNAPPY)
                .a11y_hidden(),
        )
        .child(segs)
}

// ---------------------------------------------------------------------------------------------
// Text fields
// ---------------------------------------------------------------------------------------------

/// Base single-line input styling. Caller adds `.key`, `.label`, `.on_edit`, validation, etc.
#[must_use]
pub fn text_field(t: &Palette, edit: &TextEdit) -> El {
    text_input(edit, ts::BODY)
        .single_line()
        .align_y(Align::Center)
        .w_full()
        .h(INPUT_H)
        .px(10.0)
        .radius(R_SM)
        .fill(t.input_bg)
        .border(1.0, t.hairline)
        .focus_border(t.focus)
        .color(t.text)
}

/// Base multi-line input styling (notes, snippet commands).
#[must_use]
pub fn text_area(t: &Palette, edit: &TextEdit) -> El {
    text_input(edit, ts::BODY)
        .w_full()
        .h(88.0)
        .px(10.0)
        .py(8.0)
        .radius(R_SM)
        .fill(t.input_bg)
        .border(1.0, t.hairline)
        .focus_border(t.focus)
        .color(t.text)
}

/// Monospace variant for command / path fields.
#[must_use]
pub fn mono_field(t: &Palette, edit: &TextEdit) -> El {
    text_input(edit, ts::MONO)
        .single_line()
        .align_y(Align::Center)
        .w_full()
        .h(INPUT_H)
        .px(10.0)
        .radius(R_SM)
        .fill(t.input_bg)
        .border(1.0, t.hairline)
        .focus_border(t.focus)
        .color(t.text)
}

/// Field wrapper: label, control, helper or error text. When `error` is present the control
/// is marked invalid and described by the error element, which is an assertive alert.
#[must_use]
pub fn field(
    t: &Palette,
    key: &str,
    label: &str,
    hint: Option<&str>,
    error: Option<&str>,
    control: El,
) -> El {
    let has_error = error.is_some();
    let mut control = control.invalid(has_error);
    if has_error {
        control = control.described_by(format!("{key}-error"));
    }
    col()
        .key(format!("{key}-field"))
        .w_full()
        .items_start()
        .gap(5.0)
        .child(
            text(label.to_owned())
                .font(ts::LABEL)
                .color(if has_error {
                    t.danger_text
                } else {
                    t.text_soft
                })
                .a11y_hidden(),
        )
        .child(control)
        .children(error.map(|e| {
            text(e.to_owned())
                .key(format!("{key}-error"))
                .role("alert")
                .font(ts::SMALL)
                .color(t.danger_text)
                .wrap()
        }))
        .children(if let (false, Some(h)) = (has_error, hint) {
            Some(
                text(h.to_owned())
                    .key(format!("{key}-hint"))
                    .font(ts::SMALL)
                    .color(t.muted)
                    .wrap(),
            )
        } else {
            None
        })
}

// ---------------------------------------------------------------------------------------------
// Notes, sections, frames
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NoteTone {
    Info,
    Warning,
    Danger,
    Success,
}

/// A callout box with a leading icon.
#[must_use]
pub fn note(
    t: &Palette,
    key: &str,
    tone: NoteTone,
    ic: Icon,
    title: Option<&str>,
    body: impl Into<String>,
) -> El {
    let (bg, border, fg) = match tone {
        NoteTone::Info => (t.raised, t.hairline, t.text_soft),
        NoteTone::Warning => (t.warning_soft, t.warning.alpha(0.42), t.warning_text),
        NoteTone::Danger => (t.danger_soft, t.danger.alpha(0.36), t.danger_text),
        NoteTone::Success => (t.success_soft, t.success.alpha(0.34), t.success_text),
    };
    let body_text: String = body.into();
    let body_col = if let Some(title) = title {
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(text(title.to_owned()).font(ts::SMALL_MEDIUM).color(fg))
            .child(text(body_text).font(ts::SMALL).color(t.text_soft).wrap())
    } else {
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(text(body_text).font(ts::SMALL).color(t.text_soft).wrap())
    };
    row()
        .key(key)
        .w_full()
        .items_start()
        .gap(9.0)
        .padding(10.0)
        .radius(R_MD)
        .fill(bg)
        .border(1.0, border)
        .child(el().mt(1.0).child(icon(ic, fg, 16.0)))
        .child(body_col)
}

/// Section marker inside forms: a small azure tick and a medium label.
#[must_use]
pub fn form_section(t: &Palette, title: &str) -> El {
    row()
        .w_full()
        .items_center()
        .gap(7.0)
        .child(el().size(3.0, 12.0).radius(1.5).fill(t.accent))
        .child(
            text(title.to_owned())
                .font(ts::SMALL_MEDIUM)
                .color(t.text_soft),
        )
}

/// How an overlay layer arranges its dialog inside the scrim.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LayerAlign {
    Center,
    Top,
    Right,
}

/// The dimmed scrim with the overlay dialog positioned inside it.
#[must_use]
pub fn overlay_layer(key: &str, t: &Palette, align: LayerAlign, dialog: El) -> El {
    let base = el()
        .key(key)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(t.scrim)
        .padding(20.0);
    match align {
        LayerAlign::Center => base.center().child(dialog),
        LayerAlign::Top => base.items_start().justify_center().pt(76.0).child(dialog),
        LayerAlign::Right => base.justify_end().items_stretch().child(dialog),
    }
}

/// Standard dialog surface. Pass `height: None` for content-sized dialogs; fixed heights bound
/// the column so body scroll areas can grow inside it.
#[must_use]
pub fn dialog_surface(
    t: &Palette,
    key: &str,
    title_key: &str,
    width: f32,
    height: Option<f32>,
) -> El {
    let base = col()
        .key(key)
        .role("dialog")
        .labelled_by(title_key)
        .w(width)
        .max_h_full()
        .min_h(0.0)
        .fill(t.panel)
        .radius(R_XL)
        .border(1.0, t.overlay_border)
        .shadow(22.0, 56.0, t.shadow)
        .shadow(2.0, 8.0, t.shadow_soft);
    match height {
        Some(h) => base.h(h),
        None => base,
    }
}

/// Title row shared by modal dialogs: title + optional subtitle, close button on the right.
#[must_use]
pub fn dialog_header(t: &Palette, title: &str, subtitle: Option<&str>, title_key: &str) -> El {
    let mut titles = col().grow(1.0).min_w(0.0).gap(3.0).child(
        text(title.to_owned())
            .key(title_key)
            .role("heading")
            .level(2)
            .font(ts::H1)
            .color(t.text),
    );
    if let Some(sub) = subtitle {
        titles = titles.child(text(sub.to_owned()).font(ts::SMALL).color(t.muted).wrap());
    }
    row()
        .key("dialog-header")
        .w_full()
        .items_start()
        .gap(S3)
        .child(titles)
        .child(
            icon_btn(
                t,
                "overlay-close",
                Icon::X,
                "Close dialog",
                IconBtnKind::Ghost,
            )
            .on_press(AppState::close_overlay),
        )
}

/// A thin, rounded progress bar.
#[must_use]
pub fn progress_bar(t: &Palette, key: &str, frac: f32, color: Color) -> El {
    let f = if frac.is_finite() {
        frac.clamp(0.0, 1.0)
    } else {
        0.0
    };
    el().key(key)
        .w_full()
        .h(5.0)
        .radius(3.0)
        .fill(if t.dark { t.raised } else { t.raised_2 })
        .child(
            el().h_full()
                .w_frac(f)
                .radius(3.0)
                .fill(color)
                .motion(motion::SNAPPY),
        )
}
