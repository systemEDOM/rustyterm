//! UI-agnostic terminal emulation model and input encoding for `RustyTerm`.
//!
//! This crate wraps [`alacritty_terminal`]'s `Term` and VTE parser behind a
//! small, owned API so the rest of the workspace never depends on alacritty
//! types. It performs **no I/O**: no SSH, no PTY, no clipboard, no filesystem.
//!
//! # Model
//!
//! * [`Terminal`] owns the emulator. Feed remote bytes with
//!   [`Terminal::feed`], react to window size changes with
//!   [`Terminal::resize`], and read the visible screen through
//!   [`Terminal::snapshot`] (grouped style spans, cursor, title, modes) or the
//!   plain-text helpers ([`Terminal::visible_text`],
//!   [`Terminal::all_text`], [`Terminal::line_text`],
//!   [`Terminal::selection_text`]).
//! * Input is encoded locally: [`Terminal::encode_key`] turns a [`KeyInput`]
//!   into terminal bytes using the current DECCKM (application cursor) mode,
//!   [`Terminal::encode_paste`] wraps pasted text for bracketed paste when
//!   `?2004` is active, and [`Terminal::encode_mouse`] produces SGR (`?1006`)
//!   or legacy X10 mouse reports when the application requested mouse
//!   reporting (`?1000`/`?1002`/`?1003`).
//! * Terminal replies to queries (device attributes, cursor position reports,
//!   mode requests) are collected and returned by [`Terminal::take_replies`]
//!   so the session layer can write them back to the remote PTY.
//!
//! # Modes and security
//!
//! Supported modes include the alternate screen (`?1049`),
//! cursor visibility (`?25`), application cursor keys (`?1`), bracketed paste
//! (`?2004`), OSC 0/2 titles, mouse reporting (`?1000`/`?1002`/`?1003` plus
//! SGR `?1006`), 256-color and 24-bit SGR colors, and the bold/dim/italic/
//! underline/inverse/strikethrough attributes.
//!
//! **OSC 52 is disabled**: terminal output can never place data on the system
//! clipboard, and no clipboard API is exposed by this crate. OSC 8 hyperlinks
//! are ignored in v0.2. No terminal content is logged.
//!
//! # Scrolling
//!
//! [`Terminal::scroll`] with a positive delta moves the viewport **up into
//! history** (older lines); a negative delta moves back toward the live screen.
//! Scrollback exists only for the normal screen: while the alternate screen is
//! active, `scrollback_len` is zero and scroll operations are no-ops, so the
//! crate never fights full-screen applications. Wheel handling on the
//! alternate screen (local scrolling vs. sending cursor keys or mouse reports)
//! is a UI policy decision.
//!
//! # Memory and performance
//!
//! * [`Terminal::feed`] is `O(bytes)` and performs no per-cell heap allocation
//!   beyond the parser's own state.
//! * Scrollback is capped: [`TerminalOptions::scrollback`] defaults to
//!   [`DEFAULT_SCROLLBACK`] (10 000 lines) and is clamped to [`MAX_SCROLLBACK`]
//!   (100 000 lines). Memory is roughly
//!   `(rows + scrollback) × cols × ~24 bytes` for the normal grid plus the
//!   alternate-screen grid of `rows × cols` cells, both allocated on demand.
//!   With the defaults an 80×24 terminal uses at most about 20 MB once the
//!   scrollback is full.
//! * [`Terminal::snapshot`] never clones scrollback: it visits the visible rows
//!   only and allocates one [`TerminalLine`] per row plus one `String` per style
//!   run (a typical line produces a handful of spans).
//! * Pending terminal replies are capped at 64 KiB and dropped once full if the
//!   caller never drains them.
//!
//! # Example
//!
//! ```
//! use rustyterm_terminal::{Key, KeyInput, Terminal, TerminalOptions};
//!
//! let mut term = Terminal::new(20, 3, TerminalOptions::default());
//! term.feed(b"hello \x1b[1;31mworld\x1b[0m");
//! assert_eq!(term.line_text(0), "hello world");
//! assert_eq!(term.visible_text(), "hello world\n\n");
//!
//! let snap = term.snapshot();
//! assert_eq!(snap.lines[0].spans.len(), 3);
//! assert!(snap.lines[0].spans[1].style.bold);
//!
//! assert_eq!(
//!     term.encode_key(&KeyInput::char('a').with_mods(rustyterm_terminal::Modifiers::CTRL)),
//!     Some(vec![0x01]),
//! );
//! assert_eq!(term.encode_key(&KeyInput::key(Key::Up)), Some(b"\x1b[A".to_vec()));
//! ```

#![forbid(unsafe_code)]

pub mod input;
mod snapshot;
mod text;

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Line;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use vte::ansi::{CursorStyle as VteCursorStyle, Handler, Processor};

pub use input::{Key, KeyInput, Modifiers, MouseButton, MouseEvent, MouseInput};
pub use snapshot::{
    CursorStyle, MouseMode, SpanStyle, TermColor, TerminalCursor, TerminalLine, TerminalSnapshot,
    TerminalSpan,
};
pub use text::{CellPos, Selection, SelectionKind};

/// Default number of scrollback lines kept for the normal screen.
pub const DEFAULT_SCROLLBACK: usize = 10_000;

/// Hard upper bound for [`TerminalOptions::scrollback`] (100 000 lines).
///
/// Larger values are clamped to protect memory; at 80 columns the scrollback
/// alone is roughly 190 MB when completely full.
pub const MAX_SCROLLBACK: usize = 100_000;

/// Smallest supported number of columns (2, so a wide character always fits).
pub const MIN_COLUMNS: u16 = 2;

/// Smallest supported number of rows.
pub const MIN_ROWS: u16 = 1;

/// Upper bound on buffered terminal replies (64 KiB).
const MAX_PENDING_REPLIES: usize = 64 * 1024;

/// Configuration for [`Terminal::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalOptions {
    /// Maximum number of scrollback lines kept for the normal screen.
    ///
    /// Defaults to [`DEFAULT_SCROLLBACK`] (10 000) and is clamped to
    /// [`MAX_SCROLLBACK`] (100 000). Zero disables scrollback.
    pub scrollback: usize,
    /// Cursor shape used until the application requests another one with
    /// DECSCUSR. Defaults to [`CursorStyle::Block`].
    pub default_cursor_style: CursorStyle,
}

impl Default for TerminalOptions {
    fn default() -> Self {
        Self {
            scrollback: DEFAULT_SCROLLBACK,
            default_cursor_style: CursorStyle::Block,
        }
    }
}

impl TerminalOptions {
    /// Options with a custom scrollback limit and otherwise defaults.
    pub fn with_scrollback(scrollback: usize) -> Self {
        Self {
            scrollback,
            ..Self::default()
        }
    }
}

/// State shared between the emulator's event listener and the [`Terminal`].
#[derive(Debug, Default)]
struct SharedEvents {
    title: String,
    replies: Vec<u8>,
}

/// Event listener handed to `alacritty_terminal::Term`.
///
/// Most alacritty events are intentionally ignored: clipboard events can never
/// fire because OSC 52 is disabled, and bell, wakeups, cursor-blinking hints
/// and mouse-cursor hints have no meaning for this crate. Titles and terminal
/// replies (`PtyWrite`) are recorded in the shared state.
#[derive(Clone)]
struct Listener {
    shared: Arc<Mutex<SharedEvents>>,
}

impl Listener {
    fn with_shared<R>(&self, action: impl FnOnce(&mut SharedEvents) -> R) -> R {
        let mut guard = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        action(&mut guard)
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::Title(title) => self.with_shared(|shared| shared.title = title),
            Event::ResetTitle => self.with_shared(|shared| shared.title.clear()),
            Event::PtyWrite(text) => self.with_shared(|shared| {
                // Buffer whole replies only, so a full buffer never produces a
                // half-written escape sequence for the remote side.
                let bytes = text.as_bytes();
                if shared.replies.len() + bytes.len() <= MAX_PENDING_REPLIES {
                    shared.replies.extend_from_slice(bytes);
                }
            }),
            // ClipboardStore/ClipboardLoad/ColorRequest/TextAreaSizeRequest/Bell/
            // Wakeup/MouseCursorDirty/CursorBlinkingChange/Exit/ChildExit are ignored.
            _ => {}
        }
    }
}

/// Grid dimensions passed to alacritty.
struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// A terminal emulation model: parser, grid, scrollback and mode state.
///
/// See the [crate-level documentation](crate) for an overview. `Terminal` is
/// `Send` and can be moved to a worker thread; it performs no I/O and never
/// spawns threads.
pub struct Terminal {
    term: Term<Listener>,
    processor: Processor,
    config: Config,
    shared: Arc<Mutex<SharedEvents>>,
}

impl Terminal {
    /// Create a terminal with the given size and options.
    ///
    /// `cols` is clamped to at least [`MIN_COLUMNS`] (2) and `rows` to at least
    /// [`MIN_ROWS`] (1). The effective size is available from [`Self::cols`] and
    /// [`Self::rows`].
    pub fn new(cols: u16, rows: u16, options: TerminalOptions) -> Self {
        let cols = cols.max(MIN_COLUMNS);
        let rows = rows.max(MIN_ROWS);
        let config = Config {
            scrolling_history: options.scrollback.min(MAX_SCROLLBACK),
            default_cursor_style: VteCursorStyle {
                shape: snapshot::to_alacritty_cursor_shape(options.default_cursor_style),
                blinking: false,
            },
            // OSC 52 (clipboard read/write) must never be honored.
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let shared = Arc::new(Mutex::new(SharedEvents::default()));
        let listener = Listener {
            shared: Arc::clone(&shared),
        };
        let size = Size {
            cols: usize::from(cols),
            rows: usize::from(rows),
        };
        let term = Term::new(config.clone(), &size, listener);
        Self {
            term,
            processor: Processor::new(),
            config,
            shared,
        }
    }

    /// Effective width in columns.
    pub fn cols(&self) -> u16 {
        self.term.grid().columns() as u16
    }

    /// Effective height in rows.
    pub fn rows(&self) -> u16 {
        self.term.grid().screen_lines() as u16
    }

    /// Effective scrollback limit in lines (the requested value clamped to
    /// [`MAX_SCROLLBACK`]).
    pub fn scrollback_limit(&self) -> usize {
        self.config.scrolling_history
    }

    /// Feed raw bytes read from the remote side (PTY output).
    ///
    /// The parser keeps state across calls, so escape sequences and UTF-8
    /// code points may be split across chunk boundaries. Cost is linear in
    /// `bytes.len()`; nothing is cloned from the scrollback. Empty input is a
    /// no-op.
    pub fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.processor.advance(&mut self.term, bytes);
        // Apply any synchronized-update (?2026) buffer immediately. This crate
        // has no timer loop, so a frame left open would otherwise stay invisible
        // until more output arrives. The final screen state is identical.
        self.processor.stop_sync(&mut self.term);
        // Re-apply our (unchanged) configuration after every chunk. Besides being
        // idempotent, `set_options` re-emits alacritty's authoritative title from
        // its internal state, which resynchronizes our cached title after a hard
        // reset (RIS, `ESC c`) whose state change does not send a title event.
        self.term.set_options(self.config.clone());
    }

    /// Resize the terminal, reflowing wrapped lines and clamping to the minimum
    /// supported size (see [`Terminal::new`]).
    pub fn resize(&mut self, cols: u16, rows: u16) {
        let size = Size {
            cols: usize::from(cols.max(MIN_COLUMNS)),
            rows: usize::from(rows.max(MIN_ROWS)),
        };
        self.term.resize(size);
    }

    /// Reset the emulator to its initial state (RIS semantics).
    ///
    /// Clears both screens, all scrollback, modes, cursor style, the cached
    /// title and pending replies. The size and configured scrollback limit are
    /// kept. Any partially parsed escape sequence is discarded.
    pub fn reset(&mut self) {
        Handler::reset_state(&mut self.term);
        self.processor = Processor::new();
        let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        shared.title.clear();
        shared.replies.clear();
    }

    /// Current window title (set via OSC 0/2), or an empty string.
    pub fn title(&self) -> String {
        let shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        shared.title.clone()
    }

    /// Take the terminal replies generated since the last call.
    ///
    /// Some control sequences (device attributes `ESC [ c`, cursor position
    /// report `ESC [ 6 n`, mode requests `CSI ? ... $ p`, character size query
    /// `CSI 18 t`, ...) require the terminal to answer. This crate cannot write
    /// anywhere, so the replies are buffered here for the session layer to send
    /// back to the remote PTY. At most 64 KiB is buffered; replies that no longer
    /// fit are dropped (never truncated) until the buffer is drained.
    pub fn take_replies(&mut self) -> Vec<u8> {
        let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut shared.replies)
    }

    /// Scroll the viewport by `delta_lines` lines.
    ///
    /// Positive values move the view **up into history** (show older lines),
    /// negative values move it back down toward the live screen. The result is
    /// clamped to `0..=scrollback_len`. On the alternate screen (or when
    /// scrollback is disabled) this is a no-op.
    pub fn scroll(&mut self, delta_lines: i32) {
        // History can never exceed MAX_SCROLLBACK lines, so clamping the delta
        // preserves saturation semantics while preventing signed overflow inside
        // alacritty for extreme values.
        let limit = MAX_SCROLLBACK as i32 + 1;
        let delta = delta_lines.clamp(-limit, limit);
        self.term.scroll_display(Scroll::Delta(delta));
    }

    /// Scroll the viewport one page up into history.
    ///
    /// No-op on the alternate screen (no scrollback) or at the top.
    pub fn scroll_page_up(&mut self) {
        self.term.scroll_display(Scroll::PageUp);
    }

    /// Scroll the viewport one page down toward the live screen.
    ///
    /// No-op on the alternate screen (no scrollback) or at the bottom.
    pub fn scroll_page_down(&mut self) {
        self.term.scroll_display(Scroll::PageDown);
    }

    /// Scroll to the oldest retained scrollback line.
    ///
    /// No-op on the alternate screen (no scrollback).
    pub fn scroll_to_top(&mut self) {
        self.term.scroll_display(Scroll::Top);
    }

    /// Return to the live screen at the bottom (`display_offset == 0`).
    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    /// Build a read-only view of the currently visible screen.
    ///
    /// Only visible rows are visited and allocated; the scrollback is never
    /// cloned. Each line groups consecutive cells with identical style into
    /// [`TerminalSpan`]s, preserving blank cells (and their background colors)
    /// as spaces.
    pub fn snapshot(&self) -> TerminalSnapshot {
        let grid = self.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let display_offset = grid.display_offset();
        let scrollback_len = grid.history_size();
        let offset = display_offset as i32;

        let lines = (0..rows)
            .map(|row| snapshot::line_from_row(&grid[Line(row as i32 - offset)], cols))
            .collect();

        let mode = *self.term.mode();
        let title = self.title();

        TerminalSnapshot {
            cols: cols as u16,
            rows: rows as u16,
            lines,
            cursor: self.cursor_snapshot(mode, display_offset),
            title,
            alt_screen: mode.contains(TermMode::ALT_SCREEN),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            application_cursor: mode.contains(TermMode::APP_CURSOR),
            mouse_mode: mouse_mode_from(mode),
            mouse_sgr: mode.contains(TermMode::SGR_MOUSE),
            display_offset,
            scrollback_len,
        }
    }

    fn cursor_snapshot(&self, mode: TermMode, display_offset: usize) -> Option<TerminalCursor> {
        // DECTCEM-hidden cursors and cursors scrolled out of view are not drawn.
        if display_offset > 0 || !mode.contains(TermMode::SHOW_CURSOR) {
            return None;
        }
        let style = snapshot::convert_cursor_shape(self.term.cursor_style().shape)?;
        let grid = self.term.grid();
        let point = grid.cursor.point;
        let mut col = point.column.0;
        // A cursor parked on the trailing half of a wide glyph is drawn on the glyph.
        if col > 0 && grid[point].flags.contains(Flags::WIDE_CHAR_SPACER) {
            col -= 1;
        }
        Some(TerminalCursor {
            col,
            row: point.line.0 as usize,
            style,
            visible: true,
        })
    }

    /// Encode a key event for the remote shell using the current terminal modes.
    ///
    /// Reads DECCKM (application cursor keys) from the live emulator state and
    /// delegates to [`input::encode_key`]. Returns `None` for events the UI
    /// should handle as application shortcuts.
    pub fn encode_key(&self, input: &KeyInput) -> Option<Vec<u8>> {
        input::encode_key(input, self.term.mode().contains(TermMode::APP_CURSOR))
    }

    /// Encode pasted text using the current bracketed-paste mode (`?2004`).
    ///
    /// Delegates to [`input::encode_paste`].
    pub fn encode_paste(&self, text: &str) -> Vec<u8> {
        input::encode_paste(text, self.term.mode().contains(TermMode::BRACKETED_PASTE))
    }

    /// Encode a mouse event using the current mouse reporting mode and
    /// encoding (`?1000`/`?1002`/`?1003`, SGR `?1006`).
    ///
    /// Delegates to [`input::encode_mouse`]. Returns `None` when the event
    /// should not be reported to the application.
    pub fn encode_mouse(&self, input: &MouseInput) -> Option<Vec<u8>> {
        let mode = *self.term.mode();
        input::encode_mouse(
            input,
            mouse_mode_from(mode),
            mode.contains(TermMode::SGR_MOUSE),
        )
    }
}

impl fmt::Debug for Terminal {
    /// Formats only geometry and mode metadata; screen contents, titles and
    /// replies are never included so terminal output cannot leak into logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let grid = self.term.grid();
        f.debug_struct("Terminal")
            .field("cols", &grid.columns())
            .field("rows", &grid.screen_lines())
            .field("scrollback_len", &grid.history_size())
            .field("display_offset", &grid.display_offset())
            .field(
                "alt_screen",
                &self.term.mode().contains(TermMode::ALT_SCREEN),
            )
            .finish_non_exhaustive()
    }
}

fn mouse_mode_from(mode: TermMode) -> MouseMode {
    if mode.contains(TermMode::MOUSE_MOTION) {
        MouseMode::Motion
    } else if mode.contains(TermMode::MOUSE_DRAG) {
        MouseMode::Drag
    } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
        MouseMode::Click
    } else {
        MouseMode::None
    }
}
