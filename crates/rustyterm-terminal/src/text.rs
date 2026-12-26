//! Plain-text extraction and simple cell-range selection over the grid.
//!
//! Text helpers never include wide-character spacer cells twice: a wide glyph
//! is emitted once and combining marks stay attached to their base character.
//! Concealed (`SGR 8`) cells are extracted as spaces. Trailing ASCII spaces are
//! trimmed from every produced line.

use alacritty_terminal::grid::Row;
use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};

use crate::Terminal;
use crate::snapshot::{append_cell_text, is_spacer};

/// A cell coordinate inside the currently viewed viewport.
///
/// `row` is zero-based from the top of the visible screen (0 is the first row
/// of [`Terminal::snapshot`], which already accounts for `display_offset`), and
/// `col` is zero-based from the left edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CellPos {
    /// Zero-based row within the currently viewed viewport.
    pub row: usize,
    /// Zero-based column.
    pub col: usize,
}

impl CellPos {
    /// Create a cell position.
    pub const fn new(row: usize, col: usize) -> Self {
        Self { row, col }
    }
}

/// How the cells between two positions are selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectionKind {
    /// Reading-order selection from the first position to the second,
    /// including soft-wrapped line joins.
    Linear,
    /// Rectangular (block) selection between the two rows and columns.
    Rect,
}

/// An inclusive cell range in viewport coordinates.
///
/// Coordinates are interpreted against the viewport as it is currently
/// displayed, so the result of [`Terminal::selection_text`] follows
/// `display_offset` and `resize`. Out-of-range positions are clamped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Selection {
    /// Anchor position (one corner of the selection).
    pub start: CellPos,
    /// Moving end position (the opposite corner).
    pub end: CellPos,
    /// Selection shape.
    pub kind: SelectionKind,
}

impl Selection {
    /// Build a reading-order selection. `start` and `end` may be given in any
    /// order.
    pub const fn linear(start: CellPos, end: CellPos) -> Self {
        Self {
            start,
            end,
            kind: SelectionKind::Linear,
        }
    }

    /// Build a rectangular selection. `start` and `end` may be given in any
    /// order.
    pub const fn rect(start: CellPos, end: CellPos) -> Self {
        Self {
            start,
            end,
            kind: SelectionKind::Rect,
        }
    }
}

impl Terminal {
    /// Plain text of the currently viewed viewport (respecting
    /// `display_offset`), one output line per terminal row.
    ///
    /// Trailing spaces are trimmed, leading spaces are kept, and lines are
    /// joined with `\n` without a trailing newline. Soft-wrapped rows are
    /// returned as separate lines; use [`Self::selection_text`] when wrapped
    /// rows should be joined.
    pub fn visible_text(&self) -> String {
        let grid = self.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let offset = grid.display_offset() as i32;
        join_lines((0..rows).map(|row| row_text(grid, Line(row as i32 - offset), cols)))
    }

    /// Plain text of one visible row (0 = top of the currently viewed
    /// viewport), trimmed of trailing spaces.
    ///
    /// Returns an empty string when `row` is outside the viewport.
    pub fn line_text(&self, row: usize) -> String {
        let grid = self.term.grid();
        let rows = grid.screen_lines();
        if row >= rows {
            return String::new();
        }
        let line = Line(row as i32 - grid.display_offset() as i32);
        row_text(grid, line, grid.columns())
    }

    /// Plain text of the active screen buffer.
    ///
    /// * `include_scrollback == false`: the live viewport at the bottom of the
    ///   buffer, ignoring any `display_offset` (i.e. the current screen content
    ///   even while the user is looking at history).
    /// * `include_scrollback == true`: every retained line from the oldest
    ///   scrollback line through the bottom of the live viewport, oldest first.
    ///
    /// While the alternate screen is active the active buffer is the alternate
    /// screen, which has no scrollback, so both variants return its content.
    /// Trailing spaces are trimmed per row and rows are joined with `\n`.
    pub fn all_text(&self, include_scrollback: bool) -> String {
        let grid = self.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let first = if include_scrollback {
            -(grid.history_size() as i32)
        } else {
            0
        };
        join_lines((first..rows as i32).map(|line| row_text(grid, Line(line), cols)))
    }

    /// Entire active buffer (scrollback plus live screen) as plain text.
    ///
    /// Equivalent to [`Self::all_text(true)`](Self::all_text); intended for
    /// "Select All" / "Copy All" actions. The alternate screen has no
    /// scrollback, so only its visible content is returned.
    pub fn select_all_text(&self) -> String {
        self.all_text(true)
    }

    /// Extract the text covered by a cell-range [`Selection`].
    ///
    /// Both coordinates are inclusive and relative to the currently viewed
    /// viewport. Trailing spaces are trimmed on every output line.
    ///
    /// * [`SelectionKind::Linear`]: cells are read in row-major order and rows
    ///   are joined with `\n`, except that a soft-wrapped row selected through
    ///   its last column is joined directly with the next row (no newline),
    ///   matching the logical line the application wrote.
    /// * [`SelectionKind::Rect`]: the rectangle spanned by the two positions is
    ///   read column by column; rows are always joined with `\n`.
    ///
    /// If the range starts on the trailing half of a wide character, the whole
    /// wide character is included.
    pub fn selection_text(&self, selection: Selection) -> String {
        let grid = self.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        if cols == 0 || rows == 0 {
            return String::new();
        }
        let offset = grid.display_offset() as i32;
        let line_at = |viewport_row: usize| Line(viewport_row as i32 - offset);

        match selection.kind {
            SelectionKind::Linear => {
                linear_selection(grid, cols, rows, &line_at, selection.start, selection.end)
            }
            SelectionKind::Rect => {
                rect_selection(grid, cols, rows, &line_at, selection.start, selection.end)
            }
        }
    }
}

fn linear_selection(
    grid: &Grid<Cell>,
    cols: usize,
    rows: usize,
    line_at: &impl Fn(usize) -> Line,
    mut start: CellPos,
    mut end: CellPos,
) -> String {
    let last_col = cols - 1;
    if (start.row, start.col) > (end.row, end.col) {
        std::mem::swap(&mut start, &mut end);
    }
    let first_row = start.row.min(rows - 1);
    let last_row = end.row.min(rows - 1);

    let mut out = String::new();
    for viewport_row in first_row..=last_row {
        let row = &grid[line_at(viewport_row)];
        let mut from = if viewport_row == first_row {
            start.col.min(last_col)
        } else {
            0
        };
        let to = if viewport_row == last_row {
            end.col.min(last_col)
        } else {
            last_col
        };

        // If the selection starts on the trailing half of a wide glyph, include
        // the glyph itself so the result never begins with half a character.
        if from > 0
            && row[Column(from)].flags.contains(Flags::WIDE_CHAR_SPACER)
            && row[Column(from - 1)].flags.contains(Flags::WIDE_CHAR)
        {
            from -= 1;
        }

        let text = if from <= to {
            let mut text = segment_text(row, from, to);
            let trimmed = text.trim_end_matches(' ').len();
            text.truncate(trimmed);
            text
        } else {
            String::new()
        };
        out.push_str(&text);

        if viewport_row < last_row {
            let reaches_end = to == last_col;
            let soft_wrapped = row[Column(last_col)].flags.contains(Flags::WRAPLINE);
            if !(reaches_end && soft_wrapped) {
                out.push('\n');
            }
        }
    }
    out
}

fn rect_selection(
    grid: &Grid<Cell>,
    cols: usize,
    rows: usize,
    line_at: &impl Fn(usize) -> Line,
    start: CellPos,
    end: CellPos,
) -> String {
    let first_row = start.row.min(end.row).min(rows - 1);
    let last_row = start.row.max(end.row).min(rows - 1);
    let first_col = start.col.min(end.col).min(cols - 1);
    let last_col = start.col.max(end.col).min(cols - 1);

    let mut out = String::new();
    for viewport_row in first_row..=last_row {
        if viewport_row > first_row {
            out.push('\n');
        }
        let row = &grid[line_at(viewport_row)];
        let mut text = segment_text(row, first_col, last_col);
        let trimmed = text.trim_end_matches(' ').len();
        text.truncate(trimmed);
        out.push_str(&text);
    }
    out
}

/// Join already-trimmed row strings with `\n`.
fn join_lines(lines: impl Iterator<Item = String>) -> String {
    let mut out = String::new();
    for (index, line) in lines.enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&line);
    }
    out
}

/// Text of one grid line across its full width, trimmed of trailing spaces.
fn row_text(grid: &Grid<Cell>, line: Line, cols: usize) -> String {
    if cols == 0 {
        return String::new();
    }
    let mut text = segment_text(&grid[line], 0, cols - 1);
    let trimmed = text.trim_end_matches(' ').len();
    text.truncate(trimmed);
    text
}

/// Extract columns `start..=end` of a row without trailing-space trimming.
fn segment_text(row: &Row<Cell>, start: usize, end: usize) -> String {
    let mut out = String::new();
    if start > end {
        return out;
    }
    for col in start..=end {
        let cell = &row[Column(col)];
        if is_spacer(cell) {
            continue;
        }
        append_cell_text(cell, &mut out);
    }
    out
}
