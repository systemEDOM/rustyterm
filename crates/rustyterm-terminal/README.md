# rustyterm-terminal

UI-agnostic terminal emulation model and input encoding for RustyTerm.

This crate owns the terminal state for an SSH session: it parses remote output
with `alacritty_terminal` 0.26 (`Term` + `vte` 0.15 `ansi::Processor`) behind
RustyTerm's own types and encodes keyboard, paste and mouse input for the
remote shell. It performs **no I/O** (no SSH, no PTY, no filesystem, no system
clipboard) and never logs terminal contents. `#![forbid(unsafe_code)]` applies.

## Public API

```rust
use rustyterm_terminal::{
    CellPos, CursorStyle, Key, KeyInput, Modifiers, MouseButton, MouseEvent, MouseInput,
    MouseMode, Selection, SpanStyle, TermColor, Terminal, TerminalCursor, TerminalLine,
    TerminalOptions, TerminalSnapshot, TerminalSpan,
    DEFAULT_SCROLLBACK, MAX_SCROLLBACK,
};
```

### Terminal model

| Item | Purpose |
|---|---|
| `Terminal::new(cols, rows, TerminalOptions) -> Terminal` | Create an emulator. `cols` is clamped to `>= 2`, `rows` to `>= 1`. |
| `TerminalOptions { scrollback, default_cursor_style }` | `scrollback` defaults to `DEFAULT_SCROLLBACK` (10 000) and is clamped to `MAX_SCROLLBACK` (100 000); `Default` uses block cursor. |
| `Terminal::feed(&mut self, bytes: &[u8])` | Feed remote output. Sequences and UTF-8 may be split across calls. `O(bytes)`. |
| `Terminal::resize(&mut self, cols, rows)` | Resize with alacritty reflow; clamps to the minimum size. |
| `Terminal::reset(&mut self)` | Hard reset (RIS): clears both screens, scrollback, modes, title, pending replies and partial parser state. Keeps size and scrollback limit. |
| `Terminal::scroll(&mut self, delta_lines: i32)` | Positive = view moves **up into history**, negative = toward live screen. Clamped to `0..=scrollback_len`. |
| `Terminal::scroll_page_up/down`, `scroll_to_top`, `scroll_to_bottom` | Convenience scrolling. |
| `Terminal::snapshot(&self) -> TerminalSnapshot` | Visible screen for rendering (see below). |
| `Terminal::cols()/rows()` | Effective size. |
| `Terminal::scrollback_limit()` | Effective scrollback limit after clamping to `MAX_SCROLLBACK`. |
| `Terminal::title()` | Current OSC 0/2 title (cheap; no snapshot needed). |
| `Terminal::take_replies(&mut self) -> Vec<u8>` | Terminal answers to queries (DA, DSR, DECRQM, `CSI 18 t`, ...) for the session layer to write back to the remote. Capped at 64 KiB. |
| `Terminal::encode_key(&self, &KeyInput) -> Option<Vec<u8>>` | Key encoding using live DECCKM state. |
| `Terminal::encode_paste(&self, text: &str) -> Vec<u8>` | Paste encoding using live bracketed-paste state. |
| `Terminal::encode_mouse(&self, &MouseInput) -> Option<Vec<u8>>` | Mouse report encoding using live `?1000`/`?1002`/`?1003` + `?1006` state. |

`Terminal` is `Send`; its `Debug` implementation prints only geometry/modes, never
screen contents, titles or replies.

### Snapshot

```rust
pub struct TerminalSnapshot {
    pub cols: u16, pub rows: u16,
    pub lines: Vec<TerminalLine>,          // exactly `rows` lines, top to bottom
    pub cursor: Option<TerminalCursor>,
    pub title: String,
    pub alt_screen: bool,
    pub bracketed_paste: bool,
    pub application_cursor: bool,
    pub mouse_mode: MouseMode,             // None / Click / Drag / Motion
    pub mouse_sgr: bool,                   // ?1006 SGR encoding enabled
    pub display_offset: usize,             // lines scrolled up into history
    pub scrollback_len: usize,             // lines currently held in history
}
pub struct TerminalLine { pub spans: Vec<TerminalSpan> }
pub struct TerminalSpan { pub text: String, pub style: SpanStyle }
pub struct SpanStyle {
    pub fg: TermColor, pub bg: TermColor,
    pub bold: bool, pub dim: bool, pub italic: bool,
    pub underline: bool, pub inverse: bool, pub strikethrough: bool,
}
pub enum TermColor { Default, Indexed(u8), Rgb(u8, u8, u8) }
pub struct TerminalCursor { pub col: usize, pub row: usize, pub style: CursorStyle, pub visible: bool }
pub enum CursorStyle { Block, Bar, Underline }
```

* Consecutive cells with an identical style are merged into one span; every
  non-spacer cell is covered, so blank cells appear as spaces and keep their
  background color runs. A blank row is a single span.
* Wide characters (CJK, emoji) are emitted once; their spacer cells are not
  emitted separately. The UI must advance by the glyph's display width (2 for
  wide characters), as with any monospace terminal renderer. Combining marks
  are appended to the base character inside the same span.
* `SpanStyle::fg`/`bg`: ANSI named colors and SGR 30–37/40–47/90–97/100–107
  become `Indexed(0..=15)`, `38;5;n`/`48;5;n` become `Indexed(n)`, `38;2;r;g;b`
  becomes `Rgb`, defaults and resets are `Default`. Theme resolution of
  `Default`/`Indexed` and inverse video (`inverse`) is the UI's job.
* `cursor` is `None` when the cursor should not be drawn: DECTCEM hidden
  (`?25l`), a `Hidden` cursor shape, or the viewport scrolled into history
  (`display_offset > 0`). When present, `visible` is `true`.
* Hidden cells (SGR 8) are rendered as spaces so concealed text never leaks to
  the screen model.
* `snapshot()` visits only the visible rows; it never clones scrollback.
* `mouse_sgr` is an addition to the minimum snapshot contract so the UI knows
  whether to hand mouse events to `encode_mouse` for SGR or legacy X10 reporting.

### Text helpers and selection

| Item | Result |
|---|---|
| `visible_text() -> String` | Currently viewed viewport (respects `display_offset`), one line per row, trailing spaces trimmed, joined with `\n`. |
| `line_text(row) -> String` | One row of the currently viewed viewport (`0` = top); empty if out of range. |
| `all_text(include_scrollback: bool) -> String` | `false`: live viewport ignoring `display_offset`. `true`: every retained history line plus the live viewport, oldest first. On the alternate screen both return the alternate screen (no scrollback). |
| `select_all_text() -> String` | Same as `all_text(true)`. |
| `selection_text(Selection) -> String` | Text of an inclusive viewport cell range. |

`Selection { start: CellPos, end: CellPos, kind: SelectionKind }` with
`CellPos { row, col }` (zero-based, relative to the currently viewed viewport —
the same coordinate space as `snapshot().lines` and `line_text`).
`SelectionKind::Linear` reads in row-major order and joins soft-wrapped rows
without a newline; `SelectionKind::Rect` reads a rectangle column-wise and
always separates rows with `\n`. Endpoints may be given in any order and
out-of-range coordinates are clamped. Wide characters are never split: a linear
selection starting on a spacer includes its wide glyph.

## Modes

* Alternate screen (`?1049`; the `vte` 0.15 parser does not recognize the older
  `?47`/`?1047` spellings): starts blank, inherits the primary cursor position,
  has no scrollback; exiting restores the primary screen, cursor and history
  view position.
* Cursor visibility `?25`, cursor shape DECSCUSR (`CSI Ps SP q`: block, bar,
  underline; hollow block is reported as block).
* Application cursor keys DECCKM (`?1`), bracketed paste (`?2004`), mouse
  reporting `?1000` (click), `?1002` (drag), `?1003` (any motion), SGR mouse
  encoding `?1006`, and legacy X10 fallback.
* OSC 0/2 window title (BEL or ST terminated, surrounding whitespace trimmed by
  the parser). The cached title is resynchronized after RIS (`ESC c`).
* SGR colors (16, 256, 24-bit) and bold, dim, italic, underline variants,
  inverse, strikethrough, concealed.
* Synchronized updates (`?2026`) are accepted, but any buffered frame is
  applied at the end of each `feed` call: this crate has no timer loop, so
  deferring an open frame would hide output until more data arrives.

### Security

* **OSC 52 is disabled** (`Osc52::Disabled`): terminal output can never write to
  the system clipboard, OSC 52 reads get no reply, and this crate exposes no
  clipboard API. Clipboard events from the emulator are ignored.
* **OSC 8 hyperlinks** are stored/ignored by alacritty but not exposed.
* OSC 10/11 color queries and pixel-size queries (`CSI 14 t`) are not answered
  because they need theme/font metrics; `PtyWrite` replies are otherwise
  captured for `take_replies`.
* Bell and cursor-blink events are ignored.

## Scrolling and the alternate screen

Scrollback exists only for the normal screen. While `alt_screen` is `true`,
`scrollback_len == 0`, `display_offset == 0` and all scroll methods are no-ops,
so the model never fights full-screen applications. What the mouse wheel does
on the alternate screen is a UI policy: scroll locally when no mouse mode is
reported, send arrow keys (alternate scroll) or call `encode_mouse` when the
application requested mouse reporting. Likewise the UI should intercept
Shift+PageUp/PageDown for local scrollback before calling `encode_key`.

## Input encoding

`input` is a public module with pure functions (`encode_key`, `encode_paste`,
`encode_mouse`) and re-exported types (`Key`, `KeyInput`, `Modifiers`,
`MouseButton`, `MouseEvent`, `MouseInput`). The `Terminal::encode_*` methods
apply the live modes.

### Keys

```rust
pub struct KeyInput { pub key: Key, pub mods: Modifiers, pub text: Option<String> }
```

Build with `KeyInput::char('a')`, `KeyInput::key(Key::Up)`,
`.with_mods(Modifiers::CTRL | Modifiers::ALT)`, `.with_text("A")`. Space is
`Key::Char(' ')`. `text` is authoritative for printable characters (layout,
Shift, dead keys); named keys always ignore it. Unmapped combinations return
`None` so the UI can treat them as application shortcuts.

`Modifiers` is a bitflags type (`SHIFT = 1`, `ALT = 2`, `CTRL = 4`); the xterm
modifier parameter is `1 + mods.bits()`.

| Key | Modifiers | Bytes |
|---|---|---|
| `Char(c)` | none/Shift | `text` as UTF-8, or `c` if no text |
| `Char(c)` | Alt | `ESC` + text |
| `Char(c)` | Ctrl | control byte: `a–z`/`A–Z` → `0x01–0x1a`, `@`/Space → NUL, `[` `\` `]` `^` `_` → `0x1b–0x1f`, `?` → `0x7f`; other chars → `None` |
| `Char(c)` | Ctrl+Alt | `ESC` + control byte |
| `Enter` | Alt | `\r` / `ESC \r` |
| `Tab` | — / Shift | `\t` / `ESC [ Z`; Alt adds an `ESC` prefix |
| `Backspace` | — / Ctrl | `0x7f` / `0x08`; Alt adds an `ESC` prefix |
| `Escape` | Alt | `0x1b` / `ESC ESC` |
| Up/Down/Right/Left | none | `ESC [ A/B/C/D`, or `ESC O A/B/C/D` when DECCKM is set |
| Home/End | none | `ESC [ H/F`, or `ESC O H/F` when DECCKM is set |
| any cursor key | Shift/Alt/Ctrl | `ESC [ 1 ; m X` (always CSI, even under DECCKM) |
| Insert/Delete/PageUp/PageDown | none | `ESC [ 2 ~`, `3 ~`, `5 ~`, `6 ~` |
| Insert/Delete/PageUp/PageDown | any | `ESC [ code ; m ~` |
| F1–F4 | none | `ESC O P/Q/R/S` |
| F1–F4 | any | `ESC [ 1 ; m P/Q/R/S` |
| F5–F12 | none / any | `ESC [ 15 ~`, `17 ~`, `18 ~`, `19 ~`, `20 ~`, `21 ~`, `23 ~`, `24 ~` (with `; m` when modified) |
| F0, F13+ | — | `None` |

For cursor and function keys Alt is carried in `m`, not as a separate `ESC`
prefix, matching xterm.

### Paste

`encode_paste(text)` normalizes every newline to a single CR: `\r\n` → `\r`,
lone `\n` → `\r`, existing `\r` unchanged. With bracketed paste enabled
(`?2004h`) the text is wrapped in `ESC [ 200 ~` … `ESC [ 201 ~`, and any
literal `ESC [ 201 ~` inside the pasted text is removed first so clipboard
contents cannot terminate bracketed paste early and inject keystrokes. Without
bracketed paste the normalized text is returned raw.

### Mouse

`MouseInput { event: MouseEvent, col: u16, row: u16, mods: Modifiers }` uses
zero-based viewport cells. `MouseEvent` is `Press(button)`, `Release(button)`,
`Drag(button)`, `Move`, `WheelUp`, or `WheelDown`; `MouseButton` is `Left`,
`Middle`, `Right`.

* `MouseMode::Click` reports presses, releases and wheel.
* `MouseMode::Drag` also reports `Drag(button)`; `Move` is still ignored.
* `MouseMode::Motion` reports everything; `MouseMode::None` reports nothing.
* SGR (`?1006`): `ESC [ < Cb ; Cx ; Cy M` (press/motion/wheel) or `... m`
  (release, keeping the button code); 1-based coordinates.
* Legacy X10: `ESC [ M Cb Cx Cy` with each value offset by 32; release uses
  button code 3; coordinates beyond column/row 222 return `None`.
* Button codes: 0 left, 1 middle, 2 right, 3 release/none, +32 motion,
  64/65 wheel up/down, +4 Shift, +8 Alt, +16 Ctrl.

## Memory and performance

* `feed` is linear in the input size and allocates only parser state. Scrollback
  is bounded by `TerminalOptions::scrollback` (default 10 000 lines, hard cap
  100 000 lines). The normal grid holds `rows + scrollback` lines of `cols`
  cells (~24 bytes/cell); the alternate grid holds `rows × cols` cells. At
  defaults an 80×24 terminal tops out around 20 MB with full scrollback; cells
  and rows are allocated lazily as history grows.
* `snapshot()` allocates one `TerminalLine` per visible row plus one `String`
  per style run; typical lines produce a handful of spans. Scrollback is never
  cloned. An empty row is one span of `cols` spaces.
* Text helpers walk rows on demand; `all_text(true)` intentionally allocates the
  full retained buffer and is meant for copy-all/save actions, not per-frame
  rendering.
* Pending replies are capped at 64 KiB (whole replies that do not fit are
  dropped until drained).

## Limitations (v0.2)

* Classic xterm input only: no kitty keyboard protocol (`CSI u`), no
  `modifyOtherKeys`, no application keypad (DECKPAM) encoding, no Meta/Cmd or
  eight-bit meta.
* No OSC 52 clipboard, no OSC 8 hyperlink exposure, no OSC 10/11 color or pixel
  size replies, no sixel/kitty graphics, no vi mode, no search.
* Selection coordinates are viewport-relative; they are not repositioned across
  scrolling, reflow or new output. There is no alacritty-internal selection.
* A wide glyph that does not fit in the last column leaves its one-column
  placeholder unrendered; the glyph appears at the start of the next row.
* Synchronized updates are flushed at the end of every `feed` (see above).

## Tests

```powershell
. .\scripts\dev-env.ps1
$env:CARGO_TARGET_DIR='target/lane-terminal'
cargo test -p rustyterm-terminal
```

Unit tests live in `src/input.rs`; end-to-end public-API tests (colors, cursor,
clear, scrollback, alt screen, resize/reflow, wide chars, partial input, title,
modes, replies, reset, paste, mouse, selection) live in `tests/terminal.rs`.
