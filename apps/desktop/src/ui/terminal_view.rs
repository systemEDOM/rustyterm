//! Terminal rendering.
//!
//! Demo tabs: one `rich` text run per terminal line (not one element per cell) inside a single
//! bottom-sticking scroll viewport; the block cursor is the character span at the input cursor.
//!
//! Live tabs: the grid comes from the service's latest `TerminalSnapshot` (`cols × rows` rows of
//! styled spans). The cursor cell is drawn as a span background (block when focused, underline
//! otherwise). Mouse wheel scrolls the remote scrollback through the service; the viewport lays
//! out once per frame and reports its size so the pane can be resized.

use rune::{
    Color, Cursor, El, KeyEvent, ScrollSpec, SelectionStyle, Span, TextStyle, Tx, WheelEvent, col,
    el, memo, rich, row, text,
};

use std::hash::{Hash, Hasher};

use crate::backend::{CursorStyle, SpanStyle, TermColor, TerminalSnapshot};
use crate::icons::{Icon, icon};
use crate::state::{AppMode, AppState, Overlay};
use crate::terminal::{ConnStatus, Line, Run, Tab, prompt_runs};
use crate::theme::{Palette, ts};
use crate::ui::{BtnKind, btn};

// ---------------------------------------------------------------------------------------------
// Selection
// ---------------------------------------------------------------------------------------------

/// Highlight and ink for selected terminal text, from the always-dark terminal token table
/// (`terminal.selection.bg` / `terminal.selection.fg` in `branding/tokens.json`).
fn terminal_selection_style(t: &Palette) -> SelectionStyle {
    SelectionStyle::new(t.term_sel_bg)
        .ink(t.term_sel_fg)
        .inactive(t.term_sel_bg, Some(t.term_sel_fg))
}

/// Makes a shaped terminal text row selectable with the brand terminal selection colours.
fn selectable_text(el: El, t: &Palette) -> El {
    el.selectable(true)
        .selection_style(terminal_selection_style(t))
}

// ---------------------------------------------------------------------------------------------
// Demo terminal
// ---------------------------------------------------------------------------------------------

fn run_span(run: &Run, start: usize, end: usize, t: &Palette) -> Span {
    let mut span = Span::new(start, end).color(run.tone.color(t));
    if run.bold {
        span = span.weight(700.0);
    }
    if run.italic {
        span = span.italic();
    }
    if run.underline {
        span = span.underline(run.tone.color(t));
    }
    span
}

/// One completed terminal line as a single shaped text element.
#[must_use]
pub fn line_el(line: &Line, t: &Palette, style: TextStyle) -> El {
    let mut content = String::new();
    let mut spans: Vec<Span> = Vec::new();
    for run in line {
        let start = content.len();
        content.push_str(&run.text);
        let end = content.len();
        if end > start {
            spans.push(run_span(run, start, end, t));
        }
    }
    if content.is_empty() {
        content.push(' ');
    }
    selectable_text(
        rich(content, spans).font(style).color(t.term_fg).nowrap(),
        t,
    )
}

/// The prompt plus editable input, with the cursor cell highlighted (block when the terminal has
/// focus, underline when it does not).
#[must_use]
pub fn input_line_el(tab: &Tab, t: &Palette, style: TextStyle, focused: bool) -> El {
    let mut content = String::new();
    let mut spans: Vec<Span> = Vec::new();

    for run in prompt_runs(&tab.profile) {
        let start = content.len();
        content.push_str(&run.text);
        let end = content.len();
        spans.push(run_span(&run, start, end, t));
    }

    let cursor = tab.cursor.min(tab.input.len());
    let before = &tab.input[..cursor];
    let after = &tab.input[cursor..];

    let before_start = content.len();
    content.push_str(before);
    let before_end = content.len();
    if before_end > before_start {
        spans.push(Span::new(before_start, before_end).color(t.term_fg));
    }

    let mut chars = after.chars();
    let cell_start = content.len();
    if let Some(c) = chars.next() {
        content.push(c);
    } else {
        content.push(' ');
    }
    let cell_end = content.len();
    let cell = if focused {
        Span::new(cell_start, cell_end)
            .bg(t.term_fg, 1.5)
            .color(t.term_bg)
    } else {
        Span::new(cell_start, cell_end)
            .color(t.term_fg)
            .underline(t.term_fg)
    };
    spans.push(cell);

    let rest = chars.as_str();
    let rest_start = content.len();
    content.push_str(rest);
    let rest_end = content.len();
    if rest_end > rest_start {
        spans.push(Span::new(rest_start, rest_end).color(t.term_fg));
    }

    selectable_text(
        rich(content, spans).font(style).color(t.term_fg).nowrap(),
        t,
    )
}

fn demo_connecting_surface(tab: &Tab) -> El {
    // Terminal surfaces always use the dark terminal palette, even in the light chrome theme.
    let td = Palette::new(true);
    let cancel_key = format!("pane-cancel-{}", tab.id);
    let tab_id = tab.id;
    let prefix = "Connecting to ";
    let target = tab.profile.target_full();
    let line = format!("{prefix}{target}");
    let target_span = Span::new(prefix.len(), line.len()).color(td.term_cyan);
    col()
        .key(format!("term-connecting-{}", tab.id))
        .w_full()
        .h_full()
        .fill(td.term_bg)
        .center()
        .gap(10.0)
        .padding(24.0)
        .child(icon(Icon::Terminal, td.term_dim, 30.0))
        .child(
            rich(line, vec![target_span])
                .font(ts::BODY_MEDIUM)
                .color(td.term_fg),
        )
        .child(
            text("Negotiating host keys and opening a remote shell…")
                .font(ts::SMALL)
                .color(td.term_dim),
        )
        .child(el().h(4.0))
        .child(
            btn(&td, &cancel_key, "Cancel", BtnKind::Subtle)
                .on_press(move |s: &mut AppState, tx: &mut Tx| s.close_tab(tab_id, tx)),
        )
}

fn demo_surface(app: &AppState, tab: &Tab, t: &Palette, focused: bool) -> El {
    let tab_id = tab.id;
    match tab.status {
        ConnStatus::Connected => {
            let style = ts::term(app.settings.term_px);
            let mut body = col()
                .key(format!("term-lines-{tab_id}"))
                .w_full()
                .items_start()
                .gap(0.0)
                .selection_group(true);
            for line in &tab.lines {
                body = body.child(line_el(line, t, style));
            }
            body = body.child(input_line_el(tab, t, style, focused));

            col().key(format!("term-{tab_id}"))
                .role("textbox")
                .label(format!("Terminal session {}@{}", tab.profile.username, tab.profile.label))
                .help("Type to run demo commands. Drag to select text; Ctrl+C copies the selection or cancels the line, Ctrl+V pastes, Ctrl+Shift+C copies the buffer, Ctrl+L clears.")
                .focusable(true)
                .cursor(Cursor::Text)
                .w_full()
                .h_full()
                .min_h(0.0)
                .scroll(ScrollSpec::stick_bottom())
                .padding(14.0)
                .pr(16.0)
                .pb(12.0)
                .fill(t.term_bg)
                .on_press(move |s: &mut AppState, tx: &mut Tx| s.pane_focus(tab_id, tx))
                .on_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
                    s.terminal_key(tab_id, ev, tx)
                })
                .on_focus_change(move |s: &mut AppState, has_focus, _| {
                    if has_focus {
                        s.note_terminal_focus(tab_id);
                    } else if s.focused_terminal == Some(tab_id) {
                        s.focused_terminal = None;
                    }
                })
                .on_mount(move |s: &mut AppState, tx: &mut Tx| {
                    if !s.focus_initialized
                        && s.mode == AppMode::Unlocked
                        && s.overlay == Overlay::None
                        && s.focused_terminal == Some(tab_id)
                    {
                        s.focus_initialized = true;
                        tx.focus(format!("term-{tab_id}"), false);
                    }
                })
                .child(body)
        }
        // Demo tabs only ever use Connecting/Connected; other statuses exist for live tabs.
        ConnStatus::Connecting => demo_connecting_surface(tab),
        ConnStatus::WaitingHostKey | ConnStatus::Disconnected | ConnStatus::Failed => {
            demo_connecting_surface(tab)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Live terminal (service-backed)
// ---------------------------------------------------------------------------------------------

/// Resolve a terminal colour against the Navy ("Noche") terminal palette.
fn term_color(color: TermColor, t: &Palette, default: Color) -> Color {
    match color {
        TermColor::Default => default,
        TermColor::Rgb(r, g, b) => Color::srgb_u8(r, g, b),
        TermColor::Indexed(index) => indexed_color(index, t),
    }
}

fn indexed_color(index: u8, t: &Palette) -> Color {
    match index {
        // ANSI black sits just above the deep-navy canvas, as intended.
        0 => t.term_bg_soft,
        1 | 9 => t.term_red,
        2 | 10 => t.term_green,
        3 | 11 => t.term_yellow,
        4 | 12 => t.term_blue,
        5 | 13 => t.term_magenta,
        6 | 14 => t.term_cyan,
        7 => t.term_fg,
        8 => t.term_dim,
        15 => t.term_white,
        16..=231 => {
            let cube = index - 16;
            let level = |v: u8| -> u8 { if v == 0 { 0 } else { 55 + v * 40 } };
            Color::srgb_u8(level(cube / 36), level((cube % 36) / 6), level(cube % 6))
        }
        gray => {
            let v = 8 + (gray - 232) * 10;
            Color::srgb_u8(v, v, v)
        }
    }
}

/// Foreground and optional cell background after resolving default, inverse and dim.
fn span_look(style: &SpanStyle, t: &Palette) -> (Color, Option<Color>) {
    let fg_raw = term_color(style.fg, t, t.term_fg);
    let bg_raw = match style.bg {
        TermColor::Default => None,
        other => Some(term_color(other, t, t.term_bg)),
    };
    let (mut fg, bg) = if style.inverse {
        (bg_raw.unwrap_or(t.term_bg), Some(fg_raw))
    } else {
        (fg_raw, bg_raw)
    };
    if style.dim {
        fg = fg.alpha(0.62);
    }
    (fg, bg)
}

fn push_styled(
    content: &mut String,
    spans: &mut Vec<Span>,
    text: &str,
    style: &SpanStyle,
    t: &Palette,
    cursor: bool,
    focused: bool,
) {
    if text.is_empty() {
        return;
    }
    let start = content.len();
    content.push_str(text);
    let end = content.len();
    if cursor {
        let span = if focused {
            Span::new(start, end).bg(t.term_fg, 1.5).color(t.term_bg)
        } else {
            Span::new(start, end).color(t.term_fg).underline(t.term_fg)
        };
        spans.push(span);
        return;
    }
    let (fg, bg) = span_look(style, t);
    let mut span = Span::new(start, end).color(fg);
    if let Some(bg) = bg {
        span = span.bg(bg, 0.0);
    }
    if style.bold {
        span = span.weight(700.0);
    }
    if style.italic {
        span = span.italic();
    }
    if style.underline {
        span = span.underline(fg);
    }
    spans.push(span);
}

/// Fast FNV-1a hasher for the live grid's memo version (row text and styles are hashed on every
/// rebuild).
#[derive(Default)]
struct GridHasher(u64);

impl Hasher for GridHasher {
    fn finish(&self) -> u64 {
        if self.0 == 0 {
            0xcbf2_9ce4_8422_2325
        } else {
            self.0
        }
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 {
            0xcbf2_9ce4_8422_2325
        } else {
            self.0
        };
        for &byte in bytes {
            h ^= u64::from(byte);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.0 = h;
    }
}

/// Renders the snapshot's visible viewport as one shaped text run per row; the cursor cell (if
/// on that row) becomes a styled span. Types come from `TerminalSnapshot::lines` directly.
///
/// The grid is memoised under its existing `term-lines-{tab}` key on every input that shapes it
/// (row text and styles, cursor, focus, font size). A rebuild caused by unrelated state (palette
/// overlay, toast, settings) reuses the shaped rows instead of re-shaping the whole screen; any
/// output, scrollback or cursor change alters the version and rebuilds it, so hidden/background
/// tabs refresh the moment they are rendered again.
fn live_grid(
    snapshot: &TerminalSnapshot,
    px: f32,
    t: &Palette,
    focused: bool,
    tab_id: usize,
) -> El {
    let style = ts::term(px);
    let version = {
        let mut h = GridHasher::default();
        px.to_bits().hash(&mut h);
        focused.hash(&mut h);
        t.dark.hash(&mut h);
        snapshot.cursor.hash(&mut h);
        snapshot.lines.len().hash(&mut h);
        for line in &snapshot.lines {
            line.spans.len().hash(&mut h);
            for part in &line.spans {
                part.text.hash(&mut h);
                part.style.hash(&mut h);
            }
        }
        h.finish()
    };
    memo(format!("term-lines-{tab_id}"), version, move || {
        let mut body = col().w_full().items_start().gap(0.0).selection_group(true);
        for (row, line) in snapshot.lines.iter().enumerate() {
            let cursor = snapshot.cursor.filter(|cur| cur.row == row).map(|cur| {
                let block = focused && cur.style == CursorStyle::Block;
                (cur.col, block)
            });
            let mut content = String::new();
            let mut spans: Vec<Span> = Vec::new();
            let mut column = 0usize;
            let mut cursor_pending = cursor.map(|(col, block)| (col, block, false));
            for part in &line.spans {
                let width = part.text.chars().count();
                let start_col = column;
                let end_col = column + width;
                let hit = match cursor_pending {
                    Some((col, block, false)) if col >= start_col && col < end_col => {
                        Some((col - start_col, block))
                    }
                    _ => None,
                };
                if let Some((local, block)) = hit {
                    let split = part
                        .text
                        .char_indices()
                        .nth(local)
                        .map(|(byte, _)| byte)
                        .unwrap_or(part.text.len());
                    let cell_len = part.text[split..].chars().next().map_or(0, char::len_utf8);
                    let (before, rest) = part.text.split_at(split);
                    let (cell, after) = rest.split_at(cell_len);
                    push_styled(
                        &mut content,
                        &mut spans,
                        before,
                        &part.style,
                        t,
                        false,
                        false,
                    );
                    push_styled(&mut content, &mut spans, cell, &part.style, t, true, block);
                    push_styled(
                        &mut content,
                        &mut spans,
                        after,
                        &part.style,
                        t,
                        false,
                        false,
                    );
                    if let Some(pending) = cursor_pending.as_mut() {
                        pending.2 = true;
                    }
                } else {
                    push_styled(
                        &mut content,
                        &mut spans,
                        &part.text,
                        &part.style,
                        t,
                        false,
                        false,
                    );
                }
                column = end_col;
            }
            // Cursor at or past the end of the written row: draw it over a trailing space.
            if let Some((_, block, false)) = cursor_pending
                && let Some(first) = line.spans.first()
            {
                push_styled(&mut content, &mut spans, " ", &first.style, t, true, block);
            }
            if content.is_empty() {
                content.push(' ');
            }
            body = body.child(selectable_text(
                rich(content, spans).font(style).color(t.term_fg).nowrap(),
                t,
            ));
        }
        body
    })
}

/// Shared frame for every live tab state: stable key/focus target, layout-driven resize and
/// wheel scrollback. The body differs by connection status.
#[allow(clippy::too_many_arguments)]
fn live_frame(
    tab: &Tab,
    t: &Palette,
    body: El,
    role: &'static str,
    label: String,
    help: &'static str,
    scrollable: bool,
) -> El {
    let tab_id = tab.id;
    let mut frame = col()
        .key(format!("term-{tab_id}"))
        .role(role)
        .label(label)
        .help(help)
        .focusable(true)
        .cursor(Cursor::Text)
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(14.0)
        .pr(16.0)
        .pb(12.0)
        .fill(t.term_bg);
    frame = if scrollable {
        frame.scroll(ScrollSpec {
            stick_bottom: false,
        })
    } else {
        frame.center().gap(10.0).padding(24.0)
    };
    frame
        .on_layout_tx(move |s: &mut AppState, rect: [f32; 4], tx: &mut Tx| {
            if !s.live_terminal_layout(tab_id, rect[2], rect[3]) {
                tx.live_only();
            }
        })
        .on_wheel(move |s: &mut AppState, ev: WheelEvent, _tx: &mut Tx| {
            s.live_terminal_wheel(tab_id, ev.dy)
        })
        .on_press(move |s: &mut AppState, tx: &mut Tx| s.pane_focus(tab_id, tx))
        .on_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| s.terminal_key(tab_id, ev, tx))
        .on_focus_change(move |s: &mut AppState, has_focus, _| {
            if has_focus {
                s.note_terminal_focus(tab_id);
            } else if s.focused_terminal == Some(tab_id) {
                s.focused_terminal = None;
            }
        })
        .on_mount(move |s: &mut AppState, tx: &mut Tx| {
            if !s.focus_initialized
                && s.mode == AppMode::Unlocked
                && s.overlay == Overlay::None
                && s.focused_terminal == Some(tab_id)
            {
                s.focus_initialized = true;
                tx.focus(format!("term-{tab_id}"), false);
            }
        })
        .child(body)
}

fn live_waiting_surface(tab: &Tab, waiting_host_key: bool) -> El {
    let td = Palette::new(true);
    let tab_id = tab.id;
    let target = tab.profile.target_full();
    let title = if waiting_host_key {
        "Waiting for host-key confirmation"
    } else {
        "Connecting"
    };
    let detail = if waiting_host_key {
        "Review the fingerprint in the host key dialog before this session continues."
    } else {
        "Negotiating host keys and opening a remote shell…"
    };
    let inner = col()
        .items_center()
        .gap(10.0)
        .child(icon(
            if waiting_host_key {
                Icon::Shield
            } else {
                Icon::Terminal
            },
            td.term_dim,
            30.0,
        ))
        .child(text(title).font(ts::BODY_MEDIUM).color(td.term_fg))
        .child(text(target).font(ts::MONO).color(td.term_cyan))
        .child(text(detail).font(ts::SMALL).color(td.term_dim).wrap())
        .child(el().h(4.0))
        .child(
            btn(
                &td,
                &format!("pane-cancel-{tab_id}"),
                "Cancel",
                BtnKind::Subtle,
            )
            .on_press(move |s: &mut AppState, tx: &mut Tx| s.close_tab(tab_id, tx)),
        );
    live_frame(
        tab,
        &td,
        inner,
        "group",
        format!("Terminal {} ({})", tab.profile.label, title),
        "Escape or Cancel closes this tab.",
        false,
    )
}

fn live_status_surface(tab: &Tab, failed: bool) -> El {
    let td = Palette::new(true);
    let tab_id = tab.id;
    let error = tab.live.as_ref().and_then(|live| live.error.clone());
    let mismatch = error
        .as_deref()
        .is_some_and(|err| err.starts_with("Host key mismatch"));
    let (title, icon_kind, detail) = if failed {
        (
            "Connection failed",
            Icon::Warning,
            error.unwrap_or_else(|| "The connection attempt failed.".into()),
        )
    } else {
        let detail = error.unwrap_or_else(|| {
            "Restored from your saved workspace. Connect to open a fresh shell.".into()
        });
        ("Session not connected", Icon::Terminal, detail)
    };
    let mut actions = row().items_center().gap(8.0);
    let reconnect_kind = if mismatch {
        BtnKind::Secondary
    } else {
        BtnKind::Primary
    };
    actions = actions.child(
        btn(
            &td,
            &format!("term-reconnect-{tab_id}"),
            if failed { "Reconnect" } else { "Connect" },
            reconnect_kind,
        )
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            s.connect_live_tab(tab_id, tx);
        }),
    );
    if mismatch {
        actions = actions.child(
            btn(
                &td,
                &format!("term-known-hosts-{tab_id}"),
                "Open Known hosts",
                BtnKind::Primary,
            )
            .on_press(move |s: &mut AppState| {
                s.open_known_hosts("known-hosts");
            }),
        );
    }
    let inner = col()
        .items_center()
        .gap(10.0)
        .child(icon(
            icon_kind,
            if failed { td.term_red } else { td.term_dim },
            30.0,
        ))
        .child(text(title).font(ts::BODY_MEDIUM).color(if failed {
            td.term_red
        } else {
            td.term_fg
        }))
        .child(
            text(format!(
                "{}  ·  {}",
                tab.profile.label,
                tab.profile.target_short()
            ))
            .font(ts::MONO_MICRO)
            .color(td.term_dim),
        )
        .child(
            col()
                .max_w(560.0)
                .child(text(detail).font(ts::SMALL).color(td.term_fg).wrap()),
        )
        .child(el().h(4.0))
        .child(actions);
    live_frame(
        tab,
        &td,
        inner,
        "group",
        format!("Terminal {} ({title})", tab.profile.label),
        "Session is not connected. Use Connect or Reconnect to open a shell.",
        false,
    )
}

fn live_surface(app: &AppState, tab: &Tab, focused: bool) -> El {
    let td = Palette::new(true);
    match tab.status {
        ConnStatus::Connecting => live_waiting_surface(tab, false),
        ConnStatus::WaitingHostKey => live_waiting_surface(tab, true),
        ConnStatus::Disconnected => live_status_surface(tab, false),
        ConnStatus::Failed => live_status_surface(tab, true),
        ConnStatus::Connected => {
            let body = match tab.live.as_ref().and_then(|live| live.snapshot.as_ref()) {
                Some(snapshot) => live_grid(snapshot, app.settings.term_px, &td, focused, tab.id),
                None => col().key(format!("term-lines-{}", tab.id)).w_full().child(
                    text("Connected — waiting for the first screen from the remote shell…")
                        .font(ts::SMALL)
                        .color(td.term_dim),
                ),
            };
            live_frame(
                tab,
                &td,
                body,
                "textbox",
                format!(
                    "Terminal session {}@{}",
                    tab.profile.username, tab.profile.label
                ),
                "Connected shell. Type to send keys, drag to select text; Ctrl+C copies the selection (with none, sends SIGINT) and Ctrl+V pastes, Ctrl+Shift+C copies the visible buffer, Page Up/Down scrolls history.",
                true,
            )
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------------------------

/// The full terminal element for one tab: focusable, scrollable, key-driven.
/// Demo tabs render from `terminal::Tab`; live tabs render from the latest service snapshot.
#[must_use]
pub fn terminal_surface(app: &AppState, tab: &Tab, t: &Palette, focused: bool) -> El {
    if tab.live.is_some() {
        live_surface(app, tab, focused)
    } else {
        demo_surface(app, tab, t, focused)
    }
}
