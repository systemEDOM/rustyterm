//! Public-API tests for the terminal model, modes, scrolling and input encoding.

use rustyterm_terminal::{
    CellPos, CursorStyle, Key, KeyInput, MAX_SCROLLBACK, Modifiers, MouseButton, MouseEvent,
    MouseInput, MouseMode, Selection, TermColor, Terminal, TerminalOptions,
};

fn assert_send<T: Send>() {}

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, TerminalOptions::default())
}

/// Sum of ASCII cell counts across a line's spans.
fn span_width(line: &rustyterm_terminal::TerminalLine) -> usize {
    line.spans
        .iter()
        .map(|span| span.text.chars().count())
        .sum()
}

#[test]
fn defaults_and_minimum_size() {
    let terminal = term(20, 5);
    assert_eq!(terminal.cols(), 20);
    assert_eq!(terminal.rows(), 5);

    let snap = terminal.snapshot();
    assert_eq!((snap.cols, snap.rows), (20, 5));
    assert_eq!(snap.lines.len(), 5);
    for line in &snap.lines {
        assert_eq!(line.spans.len(), 1);
        assert_eq!(line.spans[0].text, " ".repeat(20));
        let style = line.spans[0].style;
        assert_eq!(style.fg, TermColor::Default);
        assert_eq!(style.bg, TermColor::Default);
        assert!(
            !style.bold
                && !style.dim
                && !style.italic
                && !style.underline
                && !style.inverse
                && !style.strikethrough
        );
    }
    let cursor = snap.cursor.expect("default cursor is visible");
    assert_eq!((cursor.col, cursor.row), (0, 0));
    assert_eq!(cursor.style, CursorStyle::Block);
    assert!(cursor.visible);
    assert_eq!(snap.title, "");
    assert!(!snap.alt_screen);
    assert!(!snap.bracketed_paste);
    assert!(!snap.application_cursor);
    assert_eq!(snap.mouse_mode, MouseMode::None);
    assert!(!snap.mouse_sgr);
    assert_eq!(snap.display_offset, 0);
    assert_eq!(snap.scrollback_len, 0);

    // Degenerate sizes are clamped to the supported minimum.
    let tiny = term(1, 0);
    assert_eq!((tiny.cols(), tiny.rows()), (2, 1));
    let snap = tiny.snapshot();
    assert_eq!((snap.cols, snap.rows), (2, 1));
    assert_eq!(snap.lines.len(), 1);

    // Terminal can be moved across threads.
    assert_send::<Terminal>();
}

#[test]
fn groups_spans_by_style() {
    let mut terminal = term(10, 2);
    terminal.feed(b"ab\x1b[31mcd\x1b[0mef");

    let snap = terminal.snapshot();
    let spans = &snap.lines[0].spans;
    assert_eq!(spans.len(), 3, "default, red, default: {spans:?}");
    assert_eq!(spans[0].text, "ab");
    assert_eq!(spans[0].style.fg, TermColor::Default);
    assert_eq!(spans[1].text, "cd");
    assert_eq!(spans[1].style.fg, TermColor::Indexed(1));
    // Trailing default cells keep the same style and merge into the last span.
    assert_eq!(spans[2].text, "ef    ");
    assert_eq!(spans[2].style.fg, TermColor::Default);
    assert_eq!(span_width(&snap.lines[0]), 10);
    // The untouched second row is a single blank span.
    assert_eq!(snap.lines[1].spans.len(), 1);
    assert_eq!(snap.lines[1].spans[0].text, " ".repeat(10));
}

#[test]
fn ansi_256_truecolor_and_attributes() {
    let mut terminal = term(12, 2);
    terminal.feed(
        b"\x1b[31mR\
          \x1b[1;44mB\
          \x1b[7;3;2;4;9mX\
          \x1b[0;38;5;196;48;2;1;2;3mY\
          \x1b[0;91;102mZ\
          \x1b[0m.",
    );

    let snap = terminal.snapshot();
    let spans = &snap.lines[0].spans;
    // R, B, X, Y, Z and the final default run (".         ").
    assert_eq!(spans.len(), 6, "{spans:?}");

    assert_eq!(spans[0].text, "R");
    assert_eq!(spans[0].style.fg, TermColor::Indexed(1));
    assert_eq!(spans[0].style.bg, TermColor::Default);
    assert!(!spans[0].style.bold);

    assert_eq!(spans[1].text, "B");
    assert_eq!(spans[1].style.fg, TermColor::Indexed(1));
    assert_eq!(spans[1].style.bg, TermColor::Indexed(4));
    assert!(spans[1].style.bold);
    assert!(!spans[1].style.inverse);

    assert_eq!(spans[2].text, "X");
    let x = spans[2].style;
    assert_eq!(x.fg, TermColor::Indexed(1));
    assert_eq!(x.bg, TermColor::Indexed(4));
    assert!(x.bold && x.dim && x.italic && x.underline && x.inverse && x.strikethrough);

    assert_eq!(spans[3].text, "Y");
    let y = spans[3].style;
    assert_eq!(y.fg, TermColor::Indexed(196));
    assert_eq!(y.bg, TermColor::Rgb(1, 2, 3));
    assert!(!y.bold && !y.dim && !y.italic && !y.underline && !y.inverse && !y.strikethrough);

    assert_eq!(spans[4].text, "Z");
    assert_eq!(spans[4].style.fg, TermColor::Indexed(9));
    assert_eq!(spans[4].style.bg, TermColor::Indexed(10));

    assert_eq!(spans[5].text, format!(".{}", " ".repeat(6)));
    assert_eq!(spans[5].style.fg, TermColor::Default);
    assert_eq!(spans[5].style.bg, TermColor::Default);
    assert_eq!(span_width(&snap.lines[0]), 12);
}

#[test]
fn preserves_background_runs_and_blank_cells() {
    // 4-column terminal: "ab" red background, "cd" default, remaining cells are
    // blank red background because SGR 41 stays active.
    let mut terminal = term(6, 1);
    terminal.feed(b"\x1b[41mab\x1b[0mcd");

    let snap = terminal.snapshot();
    let spans = &snap.lines[0].spans;
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert_eq!(spans[0].text, "ab");
    assert_eq!(spans[0].style.bg, TermColor::Indexed(1));
    assert_eq!(spans[0].style.fg, TermColor::Default);
    assert_eq!(spans[1].text, "cd  ");
    assert_eq!(spans[1].style.bg, TermColor::Default);
    assert_eq!(span_width(&snap.lines[0]), 6);

    // Erase line with an active background preserves the color on blank cells.
    let mut terminal = term(4, 1);
    terminal.feed(b"\x1b[44m\x1b[2K");
    let snap = terminal.snapshot();
    assert_eq!(snap.lines[0].spans.len(), 1);
    assert_eq!(snap.lines[0].spans[0].text, "    ");
    assert_eq!(snap.lines[0].spans[0].style.bg, TermColor::Indexed(4));
}

#[test]
fn cursor_positioning_and_movement() {
    let mut terminal = term(10, 4);

    terminal.feed(b"\x1b[2;3HX");
    assert_eq!(terminal.line_text(1), "  X");
    let cursor = terminal.snapshot().cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (3, 1));

    terminal.feed(b"\x1b[3;5H");
    let cursor = terminal.snapshot().cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (4, 2));

    terminal.feed(b"\x1b[1A");
    assert_eq!(terminal.snapshot().cursor.expect("visible").row, 1);
    terminal.feed(b"\x1b[2D");
    assert_eq!(terminal.snapshot().cursor.expect("visible").col, 2);
    terminal.feed(b"\x1b[4C");
    assert_eq!(terminal.snapshot().cursor.expect("visible").col, 6);
    terminal.feed(b"\x1b[1B");
    assert_eq!(terminal.snapshot().cursor.expect("visible").row, 2);

    // Home and CR/LF/BS handling.
    terminal.feed(b"\x1b[H");
    let cursor = terminal.snapshot().cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (0, 0));
    terminal.feed(b"\x1b[3;1Habc\x08X");
    assert_eq!(terminal.line_text(2), "abX");
    let cursor = terminal.snapshot().cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (3, 2));

    // Default parameters of CUP are 1;1.
    terminal.feed(b"\x1b[0;0H");
    let cursor = terminal.snapshot().cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (0, 0));

    // Column/row absolute moves and erase to end of line (row 4 = index 3).
    terminal.feed(b"\x1b[4;6H\x1b[K");
    terminal.feed(b"\x1b[4;1Habcdef\x1b[3D\x1b[K");
    assert_eq!(terminal.line_text(2), "abX");
    assert_eq!(terminal.line_text(3), "abc");
    let cursor = terminal.snapshot().cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (3, 3));
}

#[test]
fn clear_screen_and_scrollback_erase() {
    let mut terminal = term(8, 3);
    terminal.feed(b"one\r\ntwo\r\nthree");
    assert_eq!(terminal.visible_text(), "one\ntwo\nthree");

    // ED 2 clears the viewport; on the normal screen the old lines move to history.
    terminal.feed(b"\x1b[2J");
    let snap = terminal.snapshot();
    assert!(
        snap.lines
            .iter()
            .all(|line| line.spans.iter().all(|s| s.text.trim().is_empty()))
    );
    assert_eq!(snap.scrollback_len, 3);
    assert!(terminal.all_text(true).starts_with("one\ntwo\nthree"));
    // Cursor does not move on ED.
    let cursor = snap.cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (5, 2));

    // Home + clear + ED 3 (erase saved lines) leaves a completely blank terminal.
    terminal.feed(b"\x1b[H\x1b[2J\x1b[3J");
    let snap = terminal.snapshot();
    assert_eq!(snap.scrollback_len, 0);
    let cursor = snap.cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (0, 0));
    assert_eq!(terminal.all_text(true), "\n\n");
    assert_eq!(terminal.visible_text(), "\n\n");
}

#[test]
fn scrollback_scroll_and_text() {
    let mut terminal = term(10, 5);
    for i in 0..10 {
        if i > 0 {
            terminal.feed(b"\r\n");
        }
        terminal.feed(format!("line{i}").as_bytes());
    }

    let snap = terminal.snapshot();
    assert_eq!(snap.scrollback_len, 5);
    assert_eq!(snap.display_offset, 0);
    assert_eq!(terminal.visible_text(), "line5\nline6\nline7\nline8\nline9");
    assert_eq!(terminal.line_text(0), "line5");
    assert_eq!(terminal.line_text(4), "line9");
    assert_eq!(terminal.line_text(5), "");
    assert_eq!(
        terminal.all_text(false),
        "line5\nline6\nline7\nline8\nline9"
    );
    assert_eq!(
        terminal.all_text(true),
        "line0\nline1\nline2\nline3\nline4\nline5\nline6\nline7\nline8\nline9"
    );
    assert_eq!(terminal.select_all_text(), terminal.all_text(true));
    assert!(snap.cursor.is_some());

    // Positive = scroll up into history.
    terminal.scroll(2);
    let snap = terminal.snapshot();
    assert_eq!(snap.display_offset, 2);
    assert_eq!(snap.scrollback_len, 5);
    assert_eq!(snap.lines.len(), 5);
    assert_eq!(terminal.visible_text(), "line3\nline4\nline5\nline6\nline7");
    assert_eq!(terminal.line_text(0), "line3");
    // The cursor is not part of the historical view.
    assert!(snap.cursor.is_none());
    // Live-screen text ignores the display offset.
    assert_eq!(
        terminal.all_text(false),
        "line5\nline6\nline7\nline8\nline9"
    );

    // Clamped to the number of scrollback lines.
    terminal.scroll(100);
    assert_eq!(terminal.snapshot().display_offset, 5);
    assert_eq!(terminal.visible_text(), "line0\nline1\nline2\nline3\nline4");

    // Negative scrolls back toward the live screen and clamps at zero.
    terminal.scroll(-3);
    assert_eq!(terminal.snapshot().display_offset, 2);
    terminal.scroll(-100);
    assert_eq!(terminal.snapshot().display_offset, 0);
    assert!(terminal.snapshot().cursor.is_some());

    // Page and edge helpers.
    terminal.scroll_page_up();
    assert_eq!(terminal.snapshot().display_offset, 5);
    terminal.scroll_page_down();
    assert_eq!(terminal.snapshot().display_offset, 0);
    terminal.scroll_to_top();
    assert_eq!(terminal.snapshot().display_offset, 5);
    terminal.scroll_to_bottom();
    assert_eq!(terminal.snapshot().display_offset, 0);
}

#[test]
fn scrollback_is_capped() {
    let mut terminal = Terminal::new(10, 2, TerminalOptions::with_scrollback(3));
    for i in 0..10 {
        if i > 0 {
            terminal.feed(b"\r\n");
        }
        terminal.feed(format!("line{i}").as_bytes());
    }

    let snap = terminal.snapshot();
    assert_eq!(snap.scrollback_len, 3);
    assert_eq!(terminal.visible_text(), "line8\nline9");
    assert_eq!(terminal.all_text(true), "line5\nline6\nline7\nline8\nline9");
    terminal.scroll(100);
    assert_eq!(terminal.snapshot().display_offset, 3);
    assert_eq!(terminal.visible_text(), "line5\nline6");

    // Zero disables scrollback entirely.
    let mut no_scrollback = Terminal::new(10, 2, TerminalOptions::with_scrollback(0));
    for i in 0..6 {
        if i > 0 {
            no_scrollback.feed(b"\r\n");
        }
        no_scrollback.feed(format!("l{i}").as_bytes());
    }
    assert_eq!(no_scrollback.snapshot().scrollback_len, 0);
    assert_eq!(no_scrollback.visible_text(), "l4\nl5");
    no_scrollback.scroll(5);
    assert_eq!(no_scrollback.snapshot().display_offset, 0);

    // Absurd limits are clamped rather than allocating unbounded memory.
    let capped = Terminal::new(4, 2, TerminalOptions::with_scrollback(usize::MAX));
    assert_eq!(capped.scrollback_limit(), MAX_SCROLLBACK);
    assert_eq!(capped.snapshot().scrollback_len, 0);
    assert_eq!(MAX_SCROLLBACK, 100_000);
    assert_eq!(
        term(4, 2).scrollback_limit(),
        rustyterm_terminal::DEFAULT_SCROLLBACK
    );
    assert_eq!(rustyterm_terminal::DEFAULT_SCROLLBACK, 10_000);
}

#[test]
fn default_scrollback_keeps_the_most_recent_ten_thousand_lines() {
    use std::fmt::Write as _;

    let mut terminal = term(8, 2);
    let mut stream = String::new();
    for i in 0..10_010 {
        if i > 0 {
            stream.push_str("\r\n");
        }
        let _ = write!(stream, "l{i}");
    }
    terminal.feed(stream.as_bytes());

    let snap = terminal.snapshot();
    assert_eq!(snap.scrollback_len, 10_000);
    assert_eq!(snap.display_offset, 0);
    assert_eq!(terminal.visible_text(), "l10008\nl10009");
    let all = terminal.select_all_text();
    let mut lines = all.lines();
    assert_eq!(lines.next(), Some("l8"));
    assert_eq!(lines.next(), Some("l9"));
    assert_eq!(all.lines().count(), 10_002);
    assert_eq!(lines.last(), Some("l10009"));

    // Extreme deltas saturate without panicking.
    terminal.scroll(5);
    terminal.scroll(i32::MAX);
    let snap = terminal.snapshot();
    assert_eq!(snap.display_offset, 10_000);
    assert_eq!(terminal.line_text(0), "l8");
    terminal.scroll(i32::MIN);
    assert_eq!(terminal.snapshot().display_offset, 0);
}

#[test]
fn alternate_screen_restores_main_content() {
    let mut terminal = term(20, 5);
    terminal.feed(b"main line 1\r\nmain line 2");
    let main_cursor = terminal.snapshot().cursor.expect("visible");
    assert_eq!((main_cursor.col, main_cursor.row), (11, 1));

    // Enter alternate screen with the common ?1049 sequence. The alternate
    // screen starts blank and inherits the primary cursor position; full-screen
    // applications position the cursor themselves.
    terminal.feed(b"\x1b[?1049h");
    let snap = terminal.snapshot();
    assert!(snap.alt_screen);
    assert_eq!(snap.scrollback_len, 0);
    assert_eq!(terminal.visible_text(), "\n\n\n\n");
    let cursor = snap.cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (11, 1));

    terminal.feed(b"\x1b[Hpager output");
    assert_eq!(terminal.visible_text(), "pager output\n\n\n\n");
    // Scrolling is a no-op while on the alternate screen.
    terminal.scroll(5);
    terminal.scroll_page_up();
    assert_eq!(terminal.snapshot().display_offset, 0);
    assert_eq!(terminal.snapshot().scrollback_len, 0);

    // Leave alternate screen: main content and cursor are restored.
    terminal.feed(b"\x1b[?1049l");
    let snap = terminal.snapshot();
    assert!(!snap.alt_screen);
    assert_eq!(terminal.visible_text(), "main line 1\nmain line 2\n\n\n");
    let cursor = snap.cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (11, 1));
}

#[test]
fn alternate_screen_does_not_disturb_scrollback_view() {
    let mut terminal = term(10, 3);
    for i in 0..8 {
        if i > 0 {
            terminal.feed(b"\r\n");
        }
        terminal.feed(format!("l{i}").as_bytes());
    }
    assert_eq!(terminal.snapshot().scrollback_len, 5);
    terminal.scroll(2);
    assert_eq!(terminal.snapshot().display_offset, 2);
    assert!(terminal.snapshot().cursor.is_none());

    terminal.feed(b"\x1b[?1049h");
    let snap = terminal.snapshot();
    assert!(snap.alt_screen);
    assert_eq!(snap.display_offset, 0);
    assert!(snap.cursor.is_some());
    terminal.feed(b"\x1b[Halt");
    terminal.scroll(3);
    assert_eq!(terminal.snapshot().display_offset, 0);
    assert_eq!(terminal.visible_text(), "alt\n\n");

    terminal.feed(b"\x1b[?1049l");
    let snap = terminal.snapshot();
    assert!(!snap.alt_screen);
    // The main screen's scrollback position is preserved across the alt screen.
    assert_eq!(snap.scrollback_len, 5);
    assert_eq!(snap.display_offset, 2);
    // Scrollback is l0..=l4 and the live screen is l5..=l7; two lines up shows
    // l3, l4, l5 (matching the pre-alt-screen view).
    assert_eq!(terminal.visible_text(), "l3\nl4\nl5");
    assert!(snap.cursor.is_none());
}

#[test]
fn resize_reflows_and_clamps() {
    // Growing the width re-joins soft-wrapped rows.
    let mut terminal = term(10, 3);
    terminal.feed(b"abcdefghijKLM");
    assert_eq!(terminal.visible_text(), "abcdefghij\nKLM\n");
    terminal.resize(20, 3);
    assert_eq!((terminal.cols(), terminal.rows()), (20, 3));
    assert_eq!(terminal.visible_text(), "abcdefghijKLM\n\n");

    // Shrinking the width re-wraps long rows into new rows. Alacritty keeps the
    // cursor line in place, so wrapped pieces above it move into scrollback
    // rather than being lost.
    terminal.resize(5, 4);
    let snap = terminal.snapshot();
    assert_eq!((snap.cols, snap.rows), (5, 4));
    assert_eq!(snap.lines.len(), 4);
    assert_eq!(snap.scrollback_len, 2);
    assert_eq!(terminal.visible_text(), "KLM\n\n\n");
    assert_eq!(terminal.all_text(true), "abcde\nfghij\nKLM\n\n\n");
    for line in &snap.lines {
        assert_eq!(span_width(line), 5);
    }

    // Shrinking the height keeps the cursor inside the new viewport.
    terminal.resize(8, 2);
    let snap = terminal.snapshot();
    assert_eq!((snap.cols, snap.rows), (8, 2));
    assert_eq!(snap.lines.len(), 2);
    for line in &snap.lines {
        assert_eq!(span_width(line), 8);
    }
    let cursor = snap.cursor.expect("visible");
    assert!(cursor.row < 2 && cursor.col < 8);
    // Reflowing never loses content: removing row breaks yields the full text.
    assert_eq!(terminal.all_text(true).replace('\n', ""), "abcdefghijKLM");

    // Growing the height pulls lines back from history and yields `rows` lines.
    terminal.resize(8, 6);
    let snap = terminal.snapshot();
    assert_eq!((snap.cols, snap.rows), (8, 6));
    assert_eq!(snap.lines.len(), 6);
    assert_eq!(snap.scrollback_len, 0);
    assert_eq!(terminal.all_text(true).replace('\n', ""), "abcdefghijKLM");
    for line in &snap.lines {
        assert_eq!(span_width(line), 8);
    }
    let cursor = snap.cursor.expect("visible");
    assert!(cursor.row < 6 && cursor.col < 8);

    // Degenerate resize sizes are clamped.
    terminal.resize(0, 0);
    assert_eq!((terminal.cols(), terminal.rows()), (2, 1));
    let snap = terminal.snapshot();
    assert_eq!(snap.lines.len(), 1);
    assert_eq!(span_width(&snap.lines[0]), 2);
}

#[test]
fn wide_chars_emoji_and_combining_marks() {
    let mut terminal = term(10, 2);
    terminal.feed("a漢b".as_bytes());
    let snap = terminal.snapshot();
    assert_eq!(snap.lines[0].spans.len(), 1);
    // a(1) + 漢(2) + b(1) leaves 6 blank columns in the same style run.
    assert_eq!(snap.lines[0].spans[0].text, "a漢b      ");
    assert_eq!(terminal.visible_text(), "a漢b\n");
    // a (1) + 漢 (2) + b (1) = cursor column 4.
    assert_eq!(snap.cursor.expect("visible").col, 4);

    // Combining mark stays attached to its base character; emoji takes 2 cells.
    terminal.feed("\r\ne\u{0301}😀x".as_bytes());
    let snap = terminal.snapshot();
    assert_eq!(snap.lines[1].spans.len(), 1);
    assert_eq!(snap.lines[1].spans[0].text, "e\u{0301}😀x      ");
    assert_eq!(terminal.line_text(1), "e\u{0301}😀x");
    // e (1) + combining (0) + 😀 (2) + x (1) = cursor column 4.
    let cursor = snap.cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (4, 1));

    // A wide glyph that does not fit in the last column wraps to the next row;
    // the placeholder left behind is not rendered as an extra character.
    let mut narrow = term(4, 2);
    narrow.feed("abc漢".as_bytes());
    assert_eq!(narrow.visible_text(), "abc\n漢");
    let snap = narrow.snapshot();
    assert_eq!(snap.lines[0].spans.len(), 1);
    assert_eq!(snap.lines[0].spans[0].text, "abc");
    assert_eq!(snap.lines[1].spans[0].text, "漢  ");
    let cursor = snap.cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (2, 1));

    // Overwriting a wide glyph clears both of its cells.
    let mut overwrite = term(6, 1);
    overwrite.feed("漢z".as_bytes());
    overwrite.feed(b"\rx");
    assert_eq!(overwrite.visible_text(), "x z");
}

#[test]
fn partial_escape_sequences_and_utf8_across_feeds() {
    let mut terminal = term(10, 1);

    // SGR split across chunks.
    terminal.feed(b"\x1b[3");
    assert_eq!(
        terminal.snapshot().lines[0].spans[0].style.fg,
        TermColor::Default
    );
    terminal.feed(b"1mR");
    let snap = terminal.snapshot();
    assert_eq!(snap.lines[0].spans[0].text, "R");
    assert_eq!(snap.lines[0].spans[0].style.fg, TermColor::Indexed(1));

    // UTF-8 code points split across chunk boundaries.
    terminal.feed(b"\x1b[0m\xC3");
    terminal.feed(b"\xA9\xE6\xBC");
    terminal.feed(b"\xA2");
    assert_eq!(terminal.visible_text(), "Ré漢");
    assert_eq!(terminal.snapshot().cursor.expect("visible").col, 4);

    // Invalid UTF-8 becomes the replacement character without poisoning later input.
    terminal.feed(&[0xff, b'x']);
    assert_eq!(terminal.visible_text(), "Ré漢\u{fffd}x");

    // A split OSC title sequence keeps its parser state.
    terminal.feed(b"\x1b]2;Ti");
    terminal.feed(b"tle\x07");
    assert_eq!(terminal.snapshot().title, "Title");
}

#[test]
fn osc_title_reset_and_osc52_ignored() {
    let mut terminal = term(10, 2);

    terminal.feed(b"\x1b]0;My Title\x07");
    assert_eq!(terminal.title(), "My Title");
    assert_eq!(terminal.snapshot().title, "My Title");

    terminal.feed(b"\x1b]2;Second\x1b\\");
    assert_eq!(terminal.title(), "Second");

    // OSC 52 clipboard writes are denied: no replies, no state change, no API.
    terminal.feed(b"\x1b]52;c;c2VjcmV0\x07");
    assert_eq!(terminal.title(), "Second");
    assert_eq!(terminal.take_replies(), Vec::<u8>::new());
    assert_eq!(terminal.visible_text(), "\n");

    // RIS (ESC c) resets the emulator and resynchronizes the cached title.
    terminal.feed(b"text\x1bc");
    let snap = terminal.snapshot();
    assert_eq!(snap.title, "");
    assert_eq!(terminal.title(), "");
    assert_eq!(terminal.visible_text(), "\n");

    // Our explicit reset clears title, screen and modes as well.
    terminal.feed(b"\x1b]2;Again\x07visible");
    assert_eq!(terminal.title(), "Again");
    terminal.reset();
    let snap = terminal.snapshot();
    assert_eq!(snap.title, "");
    assert_eq!(terminal.visible_text(), "\n");
    assert_eq!(snap.cursor.expect("visible").col, 0);
}

#[test]
fn bracketed_paste_mode_and_encoding() {
    let mut terminal = term(10, 2);
    assert!(!terminal.snapshot().bracketed_paste);

    // Without bracketed paste: raw text, newlines normalized to CR.
    assert_eq!(terminal.encode_paste("a\r\nb\nc\rd"), b"a\rb\rc\rd");
    assert_eq!(terminal.encode_paste("plain"), b"plain");

    terminal.feed(b"\x1b[?2004h");
    assert!(terminal.snapshot().bracketed_paste);
    assert_eq!(
        terminal.encode_paste("a\r\nb\nc\rd"),
        b"\x1b[200~a\rb\rc\rd\x1b[201~".to_vec()
    );
    assert_eq!(terminal.encode_paste(""), b"\x1b[200~\x1b[201~".to_vec());
    // Embedded end markers are stripped so text cannot escape the paste.
    assert_eq!(
        terminal.encode_paste("x\x1b[201~rm -rf\x1b[201~y"),
        b"\x1b[200~xrm -rfy\x1b[201~".to_vec()
    );

    terminal.feed(b"\x1b[?2004l");
    assert!(!terminal.snapshot().bracketed_paste);
    assert_eq!(
        terminal.encode_paste("x\x1b[201~y"),
        b"x\x1b[201~y".to_vec()
    );
}

#[test]
fn application_cursor_key_encoding() {
    let mut terminal = term(10, 2);
    assert!(!terminal.snapshot().application_cursor);

    let up = KeyInput::key(Key::Up);
    let down = KeyInput::key(Key::Down);
    let right = KeyInput::key(Key::Right);
    let left = KeyInput::key(Key::Left);
    let home = KeyInput::key(Key::Home);
    let end = KeyInput::key(Key::End);

    // Normal cursor mode: CSI sequences.
    assert_eq!(terminal.encode_key(&up), Some(b"\x1b[A".to_vec()));
    assert_eq!(terminal.encode_key(&down), Some(b"\x1b[B".to_vec()));
    assert_eq!(terminal.encode_key(&right), Some(b"\x1b[C".to_vec()));
    assert_eq!(terminal.encode_key(&left), Some(b"\x1b[D".to_vec()));
    assert_eq!(terminal.encode_key(&home), Some(b"\x1b[H".to_vec()));
    assert_eq!(terminal.encode_key(&end), Some(b"\x1b[F".to_vec()));

    // DECCKM application mode: SS3 sequences.
    terminal.feed(b"\x1b[?1h");
    assert!(terminal.snapshot().application_cursor);
    assert_eq!(terminal.encode_key(&up), Some(b"\x1bOA".to_vec()));
    assert_eq!(terminal.encode_key(&down), Some(b"\x1bOB".to_vec()));
    assert_eq!(terminal.encode_key(&right), Some(b"\x1bOC".to_vec()));
    assert_eq!(terminal.encode_key(&left), Some(b"\x1bOD".to_vec()));
    assert_eq!(terminal.encode_key(&home), Some(b"\x1bOH".to_vec()));
    assert_eq!(terminal.encode_key(&end), Some(b"\x1bOF".to_vec()));

    // Modified cursor keys use the xterm CSI 1;m form even in application mode.
    let ctrl_up = KeyInput::key(Key::Up).with_mods(Modifiers::CTRL);
    assert_eq!(terminal.encode_key(&ctrl_up), Some(b"\x1b[1;5A".to_vec()));
    let shift_home = KeyInput::key(Key::Home).with_mods(Modifiers::SHIFT);
    assert_eq!(
        terminal.encode_key(&shift_home),
        Some(b"\x1b[1;2H".to_vec())
    );

    // Back to normal mode.
    terminal.feed(b"\x1b[?1l");
    assert!(!terminal.snapshot().application_cursor);
    assert_eq!(terminal.encode_key(&up), Some(b"\x1b[A".to_vec()));
    assert_eq!(terminal.encode_key(&home), Some(b"\x1b[H".to_vec()));
}

#[test]
fn mouse_modes_and_encoding() {
    let mut terminal = term(10, 2);
    assert_eq!(terminal.snapshot().mouse_mode, MouseMode::None);
    assert!(!terminal.snapshot().mouse_sgr);

    let press = MouseInput::new(MouseEvent::Press(MouseButton::Left), 0, 0);
    let release = MouseInput::new(MouseEvent::Release(MouseButton::Left), 0, 0);
    let drag = MouseInput::new(MouseEvent::Drag(MouseButton::Left), 3, 1);
    let mv = MouseInput::new(MouseEvent::Move, 3, 1);
    let wheel_up = MouseInput::new(MouseEvent::WheelUp, 2, 0);

    // No mouse reporting: the UI owns the mouse.
    assert_eq!(terminal.encode_mouse(&press), None);
    assert_eq!(terminal.encode_mouse(&wheel_up), None);

    // Click mode (?1000) + SGR encoding (?1006).
    terminal.feed(b"\x1b[?1000h\x1b[?1006h");
    let snap = terminal.snapshot();
    assert_eq!(snap.mouse_mode, MouseMode::Click);
    assert!(snap.mouse_sgr);
    assert_eq!(
        terminal.encode_mouse(&press),
        Some(b"\x1b[<0;1;1M".to_vec())
    );
    assert_eq!(
        terminal.encode_mouse(&release),
        Some(b"\x1b[<0;1;1m".to_vec())
    );
    assert_eq!(terminal.encode_mouse(&drag), None);
    assert_eq!(terminal.encode_mouse(&mv), None);
    assert_eq!(
        terminal.encode_mouse(&wheel_up),
        Some(b"\x1b[<64;3;1M".to_vec())
    );

    // Modifiers add 4 (Shift), 8 (Alt), 16 (Ctrl) to the button code.
    let ctrl_right = MouseInput::new(MouseEvent::Press(MouseButton::Right), 4, 1)
        .with_mods(Modifiers::CTRL | Modifiers::SHIFT);
    assert_eq!(
        terminal.encode_mouse(&ctrl_right),
        Some(b"\x1b[<22;5;2M".to_vec())
    );
    let alt_wheel_down = MouseInput::new(MouseEvent::WheelDown, 2, 0).with_mods(Modifiers::ALT);
    assert_eq!(
        terminal.encode_mouse(&alt_wheel_down),
        Some(b"\x1b[<73;3;1M".to_vec())
    );

    // Drag mode (?1002) adds drag reports but still ignores button-less moves.
    terminal.feed(b"\x1b[?1002h");
    assert_eq!(terminal.snapshot().mouse_mode, MouseMode::Drag);
    assert_eq!(
        terminal.encode_mouse(&drag),
        Some(b"\x1b[<32;4;2M".to_vec())
    );
    assert_eq!(terminal.encode_mouse(&mv), None);

    // Motion mode (?1003) reports everything.
    terminal.feed(b"\x1b[?1003h");
    assert_eq!(terminal.snapshot().mouse_mode, MouseMode::Motion);
    assert_eq!(terminal.encode_mouse(&mv), Some(b"\x1b[<35;4;2M".to_vec()));
    let middle_drag = MouseInput::new(MouseEvent::Drag(MouseButton::Middle), 0, 0);
    assert_eq!(
        terminal.encode_mouse(&middle_drag),
        Some(b"\x1b[<33;1;1M".to_vec())
    );

    // Turning SGR off falls back to legacy X10 encoding.
    terminal.feed(b"\x1b[?1006l");
    assert!(!terminal.snapshot().mouse_sgr);
    assert_eq!(terminal.encode_mouse(&press), Some(b"\x1b[M !!".to_vec()));
    assert_eq!(terminal.encode_mouse(&release), Some(b"\x1b[M#!!".to_vec()));
    let ctrl_left =
        MouseInput::new(MouseEvent::Press(MouseButton::Left), 1, 0).with_mods(Modifiers::CTRL);
    // Code 16 + 32 = '0', column 2 + 32 = '"', row 1 + 32 = '!'.
    assert_eq!(
        terminal.encode_mouse(&ctrl_left),
        Some(b"\x1b[M0\"!".to_vec())
    );
    // X10 cannot address columns beyond 222.
    let far = MouseInput::new(MouseEvent::Press(MouseButton::Left), 223, 0);
    assert_eq!(terminal.encode_mouse(&far), None);
    let edge = MouseInput::new(MouseEvent::Press(MouseButton::Left), 222, 0);
    assert_eq!(
        terminal.encode_mouse(&edge),
        Some(vec![0x1b, b'[', b'M', 32, 255, 33])
    );

    // Disabling reporting returns to MouseMode::None.
    terminal.feed(b"\x1b[?1003l");
    let snap = terminal.snapshot();
    assert_eq!(snap.mouse_mode, MouseMode::None);
    assert_eq!(terminal.encode_mouse(&press), None);
    terminal.feed(b"\x1b[?1006l");
}

#[test]
fn cursor_visibility_style_and_wide_glyph_adjustment() {
    let mut terminal = term(10, 2);
    let cursor = terminal.snapshot().cursor.expect("visible by default");
    assert_eq!(cursor.style, CursorStyle::Block);
    assert!(cursor.visible);

    // DECTCEM hide/show.
    terminal.feed(b"\x1b[?25l");
    assert!(terminal.snapshot().cursor.is_none());
    terminal.feed(b"\x1b[?25h");
    assert!(terminal.snapshot().cursor.is_some());

    // DECSCUSR cursor shapes.
    terminal.feed(b"\x1b[5 q");
    assert_eq!(
        terminal.snapshot().cursor.expect("visible").style,
        CursorStyle::Bar
    );
    terminal.feed(b"\x1b[4 q");
    assert_eq!(
        terminal.snapshot().cursor.expect("visible").style,
        CursorStyle::Underline
    );
    terminal.feed(b"\x1b[2 q");
    assert_eq!(
        terminal.snapshot().cursor.expect("visible").style,
        CursorStyle::Block
    );

    // A cursor parked on the trailing half of a wide glyph is drawn on the glyph.
    terminal.feed("漢".as_bytes());
    terminal.feed(b"\x1b[1;2H");
    let cursor = terminal.snapshot().cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (0, 0));

    // Custom default cursor style from options.
    let mut custom = Terminal::new(
        6,
        1,
        TerminalOptions {
            scrollback: 10,
            default_cursor_style: CursorStyle::Underline,
        },
    );
    assert_eq!(
        custom.snapshot().cursor.expect("visible").style,
        CursorStyle::Underline
    );
    custom.feed(b"\x1b[2 q");
    assert_eq!(
        custom.snapshot().cursor.expect("visible").style,
        CursorStyle::Block
    );
}

#[test]
fn terminal_replies_are_captured_and_capped() {
    let mut terminal = term(10, 2);
    assert_eq!(terminal.take_replies(), Vec::<u8>::new());

    // Cursor position report (DSR 6).
    terminal.feed(b"\x1b[6n");
    assert_eq!(terminal.take_replies(), b"\x1b[1;1R");
    assert_eq!(terminal.take_replies(), Vec::<u8>::new());

    terminal.feed(b"ab\x1b[6n");
    assert_eq!(terminal.take_replies(), b"\x1b[1;3R");
    // CUP is 1-based: row 2, column 2.
    terminal.feed(b"\x1b[2;2H\x1b[6n");
    assert_eq!(terminal.take_replies(), b"\x1b[2;2R");

    // Primary device attributes (DA1).
    terminal.feed(b"\x1b[c");
    assert_eq!(terminal.take_replies(), b"\x1b[?6c");

    // Mode request for DECCKM (currently reset): CSI ? 1 ; 2 $ y.
    terminal.feed(b"\x1b[?1$p");
    assert_eq!(terminal.take_replies(), b"\x1b[?1;2$y");

    // Replies are capped at 64 KiB until drained; whole replies that no longer
    // fit are dropped rather than truncated (`\x1b[1;1R` is 6 bytes).
    for _ in 0..12_000 {
        terminal.feed(b"\x1b[6n");
    }
    let replies = terminal.take_replies();
    assert_eq!(replies.len(), (64 * 1024 / 6) * 6);
    assert!(replies.len() <= 64 * 1024);
    assert_eq!(terminal.take_replies(), Vec::<u8>::new());

    // Reset drops pending replies.
    terminal.feed(b"\x1b[6n");
    terminal.reset();
    assert_eq!(terminal.take_replies(), Vec::<u8>::new());
}

#[test]
fn selection_and_text_helpers() {
    let mut terminal = term(8, 3);
    terminal.feed(b"hello\r\nworld\r\n12345");
    assert_eq!(terminal.visible_text(), "hello\nworld\n12345");
    assert_eq!(terminal.line_text(0), "hello");
    assert_eq!(terminal.line_text(1), "world");
    assert_eq!(terminal.line_text(2), "12345");
    assert_eq!(terminal.line_text(3), "");
    assert_eq!(terminal.line_text(usize::MAX), "");
    assert_eq!(terminal.all_text(false), "hello\nworld\n12345");
    assert_eq!(terminal.select_all_text(), "hello\nworld\n12345");

    // Linear selection (inclusive) across rows.
    let linear = Selection::linear(CellPos::new(0, 1), CellPos::new(1, 2));
    assert_eq!(terminal.selection_text(linear), "ello\nwor");
    // Reversed endpoints are normalized.
    let reversed = Selection::linear(CellPos::new(1, 2), CellPos::new(0, 1));
    assert_eq!(terminal.selection_text(reversed), "ello\nwor");
    // Single cell and multi-row ranges.
    assert_eq!(
        terminal.selection_text(Selection::linear(CellPos::new(2, 2), CellPos::new(2, 2))),
        "3"
    );
    assert_eq!(
        terminal.selection_text(Selection::linear(CellPos::new(0, 3), CellPos::new(2, 1))),
        "lo\nworld\n12"
    );
    // Out-of-range coordinates are clamped to the last row/column (col 50 -> 7,
    // row 9 -> 2): the first row's trailing columns trim to an empty line.
    assert_eq!(
        terminal.selection_text(Selection::linear(CellPos::new(0, 50), CellPos::new(9, 50))),
        "\nworld\n12345"
    );
    assert_eq!(
        terminal.selection_text(Selection::rect(CellPos::new(9, 4), CellPos::new(9, 4))),
        "5"
    );

    // Rectangular selection (inclusive, normalized).
    let rect = Selection::rect(CellPos::new(0, 1), CellPos::new(1, 3));
    assert_eq!(terminal.selection_text(rect), "ell\norl");
    let rect_reversed = Selection::rect(CellPos::new(1, 3), CellPos::new(0, 1));
    assert_eq!(terminal.selection_text(rect_reversed), "ell\norl");
    let column = Selection::rect(CellPos::new(0, 0), CellPos::new(2, 0));
    assert_eq!(terminal.selection_text(column), "h\nw\n1");

    // Soft-wrapped rows are joined without a newline in linear selections.
    let mut wrapped = term(5, 3);
    wrapped.feed(b"abcdefgh");
    assert_eq!(wrapped.visible_text(), "abcde\nfgh\n");
    let joined = Selection::linear(CellPos::new(0, 2), CellPos::new(1, 1));
    assert_eq!(wrapped.selection_text(joined), "cdefg");
    // Not reaching the end of the wrapped row keeps the newline.
    let partial = Selection::linear(CellPos::new(0, 2), CellPos::new(0, 3));
    assert_eq!(wrapped.selection_text(partial), "cd");
    // Selecting the whole wrapped row plus the start of the next row joins them.
    let partial_multi = Selection::linear(CellPos::new(0, 0), CellPos::new(1, 0));
    assert_eq!(wrapped.selection_text(partial_multi), "abcdef");

    // Wide characters are never split: starting on a spacer includes the glyph.
    let mut wide = term(6, 1);
    wide.feed("a漢b".as_bytes());
    assert_eq!(
        wide.selection_text(Selection::linear(CellPos::new(0, 1), CellPos::new(0, 2))),
        "漢"
    );
    assert_eq!(
        wide.selection_text(Selection::linear(CellPos::new(0, 2), CellPos::new(0, 2))),
        "漢"
    );
    assert_eq!(
        wide.selection_text(Selection::linear(CellPos::new(0, 3), CellPos::new(0, 3))),
        "b"
    );
    assert_eq!(
        wide.selection_text(Selection::rect(CellPos::new(0, 1), CellPos::new(0, 3))),
        "漢b"
    );

    // Selection follows the viewed history.
    let mut scrolled = term(8, 2);
    for i in 0..6 {
        if i > 0 {
            scrolled.feed(b"\r\n");
        }
        scrolled.feed(format!("row{i}").as_bytes());
    }
    assert_eq!(scrolled.visible_text(), "row4\nrow5");
    scrolled.scroll(3);
    assert_eq!(scrolled.visible_text(), "row1\nrow2");
    assert_eq!(
        scrolled.selection_text(Selection::linear(CellPos::new(0, 0), CellPos::new(1, 4))),
        "row1\nrow2"
    );
}

#[test]
fn reset_clears_state_and_modes() {
    let mut terminal = term(10, 3);
    terminal.feed(b"line1\r\nline2\r\nline3\r\nline4\r\nline5");
    terminal.feed(b"\x1b]2;Title\x07\x1b[?1049h\x1b[?2004h\x1b[?1h\x1b[?1000h\x1b[?1006h");
    terminal.feed(b"alt");
    assert!(terminal.snapshot().alt_screen);
    terminal.feed(b"\x1b[6n");
    assert_ne!(terminal.take_replies(), Vec::<u8>::new());

    terminal.reset();
    let snap = terminal.snapshot();
    assert_eq!(snap.title, "");
    assert!(!snap.alt_screen);
    assert!(!snap.bracketed_paste);
    assert!(!snap.application_cursor);
    assert_eq!(snap.mouse_mode, MouseMode::None);
    assert!(!snap.mouse_sgr);
    assert_eq!(snap.display_offset, 0);
    assert_eq!(snap.scrollback_len, 0);
    assert_eq!(snap.lines.len(), 3);
    assert_eq!(terminal.visible_text(), "\n\n");
    let cursor = snap.cursor.expect("visible");
    assert_eq!((cursor.col, cursor.row), (0, 0));
    assert_eq!(cursor.style, CursorStyle::Block);
    assert_eq!(terminal.take_replies(), Vec::<u8>::new());
    assert!(
        terminal
            .encode_mouse(&MouseInput::new(MouseEvent::Press(MouseButton::Left), 0, 0))
            .is_none()
    );

    // The terminal remains usable after a reset.
    terminal.feed(b"fresh");
    assert_eq!(terminal.visible_text(), "fresh\n\n");
}

#[test]
fn feed_empty_and_debug_redaction() {
    let mut terminal = term(20, 2);
    terminal.feed(b"\x1b]2;secret-title\x07secret-output");
    terminal.feed(b"");
    assert_eq!(terminal.visible_text(), "secret-output\n");
    let debug = format!("{terminal:?}");
    assert!(debug.contains("Terminal"));
    assert!(!debug.contains("secret-output"));
    assert!(!debug.contains("secret-title"));
}

#[test]
fn synchronized_updates_are_applied_immediately() {
    let mut terminal = term(20, 2);
    // A synchronized-update frame left open must still be visible right away;
    // this crate has no timer loop to flush it later.
    terminal.feed(b"\x1b[?2026hfirst");
    assert_eq!(terminal.line_text(0), "first");
    terminal.feed(b" second\x1b[?2026l!");
    assert_eq!(terminal.line_text(0), "first second!");
    // A complete frame in a single chunk is applied normally as well.
    terminal.feed(b"\x1b[2J\x1b[H\x1b[?2026hA\x1b[?2026lB");
    assert_eq!(terminal.line_text(0), "AB");
}

#[test]
fn resize_while_viewing_scrollback_stays_in_bounds() {
    let mut terminal = term(10, 3);
    for i in 0..8 {
        if i > 0 {
            terminal.feed(b"\r\n");
        }
        terminal.feed(format!("l{i}").as_bytes());
    }
    assert_eq!(terminal.snapshot().scrollback_len, 5);
    terminal.scroll(4);
    assert_eq!(terminal.snapshot().display_offset, 4);

    // Shrinking the viewport while scrolled into history must not panic and
    // must clamp the display offset to the remaining scrollback.
    terminal.resize(10, 2);
    let snap = terminal.snapshot();
    assert_eq!(snap.lines.len(), 2);
    assert!(snap.display_offset <= snap.scrollback_len);
    for line in &snap.lines {
        assert_eq!(span_width(line), 10);
    }

    terminal.resize(16, 4);
    let snap = terminal.snapshot();
    assert_eq!(snap.lines.len(), 4);
    assert!(snap.display_offset <= snap.scrollback_len);
    for line in &snap.lines {
        assert_eq!(span_width(line), 16);
    }

    terminal.scroll_to_bottom();
    assert_eq!(terminal.snapshot().display_offset, 0);
    assert!(terminal.snapshot().cursor.is_some());
}
