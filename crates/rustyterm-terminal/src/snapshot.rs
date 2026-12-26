//! Read-only view types produced by [`Terminal::snapshot`](crate::Terminal::snapshot).
//!
//! The snapshot is deliberately UI-agnostic: it carries colors as
//! [`TermColor`] values, text grouped into style runs, cursor metadata and
//! terminal modes. Theme resolution (turning `Default` / `Indexed` colors into
//! real RGBA values) and visual inverse video are left to the UI.

use alacritty_terminal::grid::Row;
use alacritty_terminal::index::Column;
use alacritty_terminal::term::cell::{Cell, Flags};
use vte::ansi::{Color, CursorShape, NamedColor};

/// A terminal color as reported to the UI.
///
/// `Default` resolves to the theme's default foreground or background,
/// depending on whether it is used in [`SpanStyle::fg`] or
/// [`SpanStyle::bg`]. `Indexed` refers to the standard 256-color palette:
///
/// | Index      | Meaning                          |
/// |------------|----------------------------------|
/// | `0..=7`    | Standard ANSI colors             |
/// | `8..=15`   | Bright ANSI colors               |
/// | `16..=231` | 6×6×6 color cube                 |
/// | `232..=255`| Grayscale ramp                   |
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TermColor {
    /// Theme default (foreground for `fg`, background for `bg`).
    Default,
    /// Palette index (`0..=255`).
    Indexed(u8),
    /// 24-bit truecolor.
    Rgb(u8, u8, u8),
}

/// Visual attributes of a [`TerminalSpan`].
///
/// `inverse` is reported as a flag instead of swapping `fg`/`bg` so the UI can
/// resolve it against its own theme (the default colors invert too).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SpanStyle {
    /// Foreground color.
    pub fg: TermColor,
    /// Background color.
    pub bg: TermColor,
    /// Bold (SGR 1).
    pub bold: bool,
    /// Dim/faint (SGR 2).
    pub dim: bool,
    /// Italic (SGR 3).
    pub italic: bool,
    /// Any underline style (SGR 4, 4:2–4:5).
    pub underline: bool,
    /// Inverse/reverse video (SGR 7).
    pub inverse: bool,
    /// Strikethrough (SGR 9).
    pub strikethrough: bool,
}

/// A run of consecutive cells sharing the same [`SpanStyle`].
///
/// Spans on a line are contiguous and cover the full terminal width once wide
/// characters are counted as two columns: wide-character spacer cells are not
/// emitted separately, and every non-spacer cell (including blank ones) is
/// represented. Combining characters are appended to the preceding base
/// character in the same span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSpan {
    /// Text of the run. May contain wide characters and combining marks.
    pub text: String,
    /// Style shared by every cell in this run.
    pub style: SpanStyle,
}

/// One visible row of the terminal, top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalLine {
    /// Style runs left to right. Always contains at least one span.
    pub spans: Vec<TerminalSpan>,
}

/// Cursor shape reported by the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CursorStyle {
    /// Filled block.
    Block,
    /// Vertical bar (DECSCUSR 5/6, called "beam" by alacritty).
    Bar,
    /// Underline (DECSCUSR 3/4).
    Underline,
}

/// Cursor information for the currently viewed screen.
///
/// The snapshot's `cursor` field is `None` when the cursor must not be drawn:
/// either the application hid it (DECTCEM, `CSI ? 25 l`), it selected the
/// `Hidden` shape, or the user is viewing scrollback (`display_offset > 0`).
/// When the cursor is present, `visible` is always `true`; it mirrors DECTCEM
/// state for callers that prefer checking a boolean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TerminalCursor {
    /// Zero-based column within the visible viewport.
    pub col: usize,
    /// Zero-based row within the visible viewport (0 = top).
    pub row: usize,
    /// Shape requested by the application (DECSCUSR).
    pub style: CursorStyle,
    /// Always `true` while the cursor is present; `None` means not visible.
    pub visible: bool,
}

/// Basic mouse reporting mode requested by the application.
///
/// Mouse *encoding* (SGR vs. legacy X10) is reported separately in
/// [`TerminalSnapshot::mouse_sgr`]; use
/// [`Terminal::encode_mouse`](crate::Terminal::encode_mouse) to build reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseMode {
    /// No mouse reporting (`?1000`/`?1002`/`?1003` all off): the UI owns the mouse.
    None,
    /// Report button presses and releases only (`?1000`).
    Click,
    /// Report presses, releases and motion while a button is held (`?1002`).
    Drag,
    /// Report all motion, including with no button held (`?1003`).
    Motion,
}

/// A consistent, read-only view of the visible terminal screen.
///
/// Produced by [`Terminal::snapshot`](crate::Terminal::snapshot). It only
/// covers the visible viewport (never the scrollback buffer); the amount of
/// data is `O(rows)` spans plus the text of visible cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSnapshot {
    /// Terminal width in columns.
    pub cols: u16,
    /// Terminal height in rows.
    pub rows: u16,
    /// Visible lines from top to bottom; always exactly `rows` entries.
    pub lines: Vec<TerminalLine>,
    /// Cursor to draw, or `None` when it should not be drawn.
    pub cursor: Option<TerminalCursor>,
    /// Window title set via OSC 0/2 (empty when unset).
    pub title: String,
    /// Whether the alternate screen is active (smcup/rmcup, `?1049`).
    pub alt_screen: bool,
    /// Whether bracketed paste (`?2004`) is enabled.
    pub bracketed_paste: bool,
    /// Whether the application cursor keys mode (DECCKM, `?1`) is enabled.
    pub application_cursor: bool,
    /// Mouse reporting mode.
    pub mouse_mode: MouseMode,
    /// Whether SGR mouse encoding (`?1006`) is enabled.
    pub mouse_sgr: bool,
    /// Number of lines the viewport is scrolled up into scrollback
    /// (0 = live screen at the bottom).
    pub display_offset: usize,
    /// Total number of lines currently held in scrollback history.
    pub scrollback_len: usize,
}

/// Number of pinned palette entries (ANSI + bright).
const NAMED_PALETTE_LEN: u8 = 16;

/// Convert an alacritty/vte color into our UI-facing representation.
///
/// Named ANSI colors become palette indices 0–15, indexed colors stay as-is,
/// RGB colors become [`TermColor::Rgb`], and the terminal defaults
/// (foreground, background, cursor, dim/bright variants of the default) become
/// [`TermColor::Default`].
pub(crate) fn convert_color(color: Color) -> TermColor {
    match color {
        Color::Named(named) => match named_palette_index(named) {
            Some(index) if index < NAMED_PALETTE_LEN => TermColor::Indexed(index),
            _ => TermColor::Default,
        },
        Color::Indexed(index) => TermColor::Indexed(index),
        Color::Spec(rgb) => TermColor::Rgb(rgb.r, rgb.g, rgb.b),
    }
}

fn named_palette_index(named: NamedColor) -> Option<u8> {
    let index = match named {
        NamedColor::Black | NamedColor::DimBlack => 0,
        NamedColor::Red | NamedColor::DimRed => 1,
        NamedColor::Green | NamedColor::DimGreen => 2,
        NamedColor::Yellow | NamedColor::DimYellow => 3,
        NamedColor::Blue | NamedColor::DimBlue => 4,
        NamedColor::Magenta | NamedColor::DimMagenta => 5,
        NamedColor::Cyan | NamedColor::DimCyan => 6,
        NamedColor::White | NamedColor::DimWhite => 7,
        NamedColor::BrightBlack => 8,
        NamedColor::BrightRed => 9,
        NamedColor::BrightGreen => 10,
        NamedColor::BrightYellow => 11,
        NamedColor::BrightBlue => 12,
        NamedColor::BrightMagenta => 13,
        NamedColor::BrightCyan => 14,
        NamedColor::BrightWhite => 15,
        // Foreground, Background, Cursor, BrightForeground, DimForeground.
        _ => return None,
    };
    Some(index)
}

impl SpanStyle {
    /// Build the style of a single grid cell.
    pub(crate) fn from_cell(cell: &Cell) -> Self {
        let flags = cell.flags;
        Self {
            fg: convert_color(cell.fg),
            bg: convert_color(cell.bg),
            bold: flags.contains(Flags::BOLD),
            dim: flags.contains(Flags::DIM),
            italic: flags.contains(Flags::ITALIC),
            underline: flags.intersects(Flags::ALL_UNDERLINES),
            inverse: flags.contains(Flags::INVERSE),
            strikethrough: flags.contains(Flags::STRIKEOUT),
        }
    }
}

/// Whether a cell is a placeholder for half of a wide character.
///
/// `WIDE_CHAR_SPACER` is the trailing half of a wide glyph; the glyph itself is
/// stored in the previous cell. `LEADING_WIDE_CHAR_SPACER` fills the last
/// column when a wide glyph did not fit and wrapped to the next row.
pub(crate) fn is_spacer(cell: &Cell) -> bool {
    cell.flags
        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
}

/// Append the visible text represented by one cell to `out`.
///
/// Concealed cells (`SGR 8`) contribute spaces so their glyphs are not leaked,
/// while still preserving the column layout (a hidden wide character yields two
/// spaces). Zero-width characters such as combining marks are appended right
/// after their base character.
pub(crate) fn append_cell_text(cell: &Cell, out: &mut String) {
    if cell.flags.contains(Flags::HIDDEN) {
        out.push(' ');
        if cell.flags.contains(Flags::WIDE_CHAR) {
            out.push(' ');
        }
        return;
    }

    out.push(cell.c);
    if let Some(zerowidth) = cell.zerowidth() {
        out.extend(zerowidth.iter().copied());
    }
}

/// Convert one grid row into grouped spans covering the full width.
pub(crate) fn line_from_row(row: &Row<Cell>, cols: usize) -> TerminalLine {
    let mut spans: Vec<TerminalSpan> = Vec::new();
    let mut current: Option<(SpanStyle, String)> = None;

    for col in 0..cols {
        let cell = &row[Column(col)];
        if is_spacer(cell) {
            continue;
        }

        let style = SpanStyle::from_cell(cell);
        match &mut current {
            Some((current_style, text)) if *current_style == style => append_cell_text(cell, text),
            _ => {
                if let Some((previous_style, text)) = current.take() {
                    spans.push(TerminalSpan {
                        text,
                        style: previous_style,
                    });
                }
                let mut text = String::new();
                append_cell_text(cell, &mut text);
                current = Some((style, text));
            }
        }
    }

    if let Some((style, text)) = current {
        spans.push(TerminalSpan { text, style });
    }

    TerminalLine { spans }
}

/// Map an alacritty/vte cursor shape to our cursor style.
///
/// `Hidden` (and an empty grid) yields `None`; `HollowBlock` is approximated as
/// a filled block because the public model only distinguishes block, bar and
/// underline.
pub(crate) fn convert_cursor_shape(shape: CursorShape) -> Option<CursorStyle> {
    match shape {
        CursorShape::Block | CursorShape::HollowBlock => Some(CursorStyle::Block),
        CursorShape::Beam => Some(CursorStyle::Bar),
        CursorShape::Underline => Some(CursorStyle::Underline),
        CursorShape::Hidden => None,
    }
}

/// Map our cursor style to the shape understood by alacritty's configuration.
pub(crate) fn to_alacritty_cursor_shape(style: CursorStyle) -> CursorShape {
    match style {
        CursorStyle::Block => CursorShape::Block,
        CursorStyle::Bar => CursorShape::Beam,
        CursorStyle::Underline => CursorShape::Underline,
    }
}
