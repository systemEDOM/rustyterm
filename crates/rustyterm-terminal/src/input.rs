//! Keyboard, paste and mouse input encoding for the bytes sent to the remote shell.
//!
//! The encoder uses the classic xterm/VT sequences expected by typical remote
//! shells and full-screen programs. It is stateless apart from the terminal
//! modes passed in by callers (application cursor keys, bracketed paste, mouse
//! reporting); [`Terminal`](crate::Terminal) convenience methods read those
//! modes from the live emulator state.
//!
//! Application shortcuts (for example copy/paste or tab switching) are not
//! decided here: the UI should intercept those before calling the encoder.
//! Keys or combinations without a legacy encoding return `None`.

use bitflags::bitflags;

use crate::snapshot::MouseMode;

bitflags! {
    /// Keyboard modifiers held while a key was pressed.
    ///
    /// The bit values match the xterm modifier encoding, so the xterm modifier
    /// parameter for a key event is `1 + mods.bits()` (2 = Shift, 3 = Alt,
    /// 5 = Ctrl, 8 = Shift+Alt+Ctrl).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct Modifiers: u8 {
        /// Shift.
        const SHIFT = 0b001;
        /// Alt / Meta.
        const ALT = 0b010;
        /// Control.
        const CTRL = 0b100;
    }
}

/// A logical key pressed by the user.
///
/// Space is represented as [`Key::Char(' ')`](Key::Char); there is no separate
/// space variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// A character key. Printable text (after keyboard layout and Shift) is
    /// carried separately in [`KeyInput::text`].
    Char(char),
    /// Enter / Return.
    Enter,
    /// Tab. Shift+Tab encodes to `ESC [ Z`.
    Tab,
    /// Backspace. Sends DEL (`0x7f`), or BS (`0x08`) with Ctrl.
    Backspace,
    /// Escape.
    Escape,
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Right arrow.
    Right,
    /// Left arrow.
    Left,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up (`ESC [ 5 ~`).
    PageUp,
    /// Page Down (`ESC [ 6 ~`).
    PageDown,
    /// Insert (`ESC [ 2 ~`).
    Insert,
    /// Delete (`ESC [ 3 ~`).
    Delete,
    /// Function key F1–F12. Other numbers encode to `None`.
    F(u8),
}

/// One key event to encode.
///
/// Build it with [`KeyInput::char`] / [`KeyInput::key`] and the `with_*`
/// builders, or construct the fields directly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInput {
    /// Logical key that was pressed.
    pub key: Key,
    /// Modifiers held at the time of the press.
    pub mods: Modifiers,
    /// Printable text produced by the key press, if any.
    ///
    /// For [`Key::Char`] this is authoritative for plain (non-Ctrl) input: the
    /// UI should pass the text after applying keyboard layout, Shift and dead
    /// keys (e.g. `"A"` or `"é"`). An empty string is treated as absent, in
    /// which case the character inside [`Key::Char`] is encoded unchanged.
    /// For named keys this field is ignored.
    pub text: Option<String>,
}

impl KeyInput {
    /// Character key with `text` set to the character itself.
    pub fn char(c: char) -> Self {
        Self {
            key: Key::Char(c),
            mods: Modifiers::empty(),
            text: Some(c.to_string()),
        }
    }

    /// Named (non-character) key with no text.
    pub fn key(key: Key) -> Self {
        Self {
            key,
            mods: Modifiers::empty(),
            text: None,
        }
    }

    /// Replace the modifiers of this event.
    #[must_use]
    pub fn with_mods(mut self, mods: Modifiers) -> Self {
        self.mods = mods;
        self
    }

    /// Replace the text produced by this event.
    #[must_use]
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }
}

/// Encode a key event using classic xterm sequences.
///
/// `application_cursor` selects DECCKM-style cursor keys: unmodified arrows,
/// Home and End use the `ESC O` prefix instead of `ESC [`. Modified cursor keys
/// always use the `CSI 1 ; modifier` form, as xterm does.
///
/// Returns `None` for events without a legacy encoding (for example Ctrl+digit
/// or F13+); the UI should treat those as application shortcuts.
///
/// # Encoding summary
///
/// * [`Key::Char`]: `text` (UTF-8) or the character itself. Ctrl maps
///   `a–z`/`A–Z` to `0x01–0x1a`, `@`/space to NUL, `[` `\` `]` `^` `_` to
///   `0x1b–0x1f` and `?` to DEL. Alt prefixes ESC. Unmapped Ctrl combinations
///   return `None`.
/// * Enter `\r`, Tab `\t` (Shift+Tab `ESC [ Z`), Backspace `0x7f` (Ctrl
///   `0x08`), Escape `0x1b`; Alt prefixes ESC for these keys.
/// * Arrows/Home/End: `ESC [ A..D`/`H`/`F` normally, `ESC O A..D`/`H`/`F` in
///   application cursor mode; any modifier switches to `CSI 1 ; m X`.
/// * Insert/Delete/PageUp/PageDown: `ESC [ 2 ~`, `3 ~`, `5 ~`, `6 ~`, with
///   `; m` before `~` when modifiers are held.
/// * F1–F4: `ESC O P..S`; F5–F12: `ESC [ 15 ~`, `17 ~`, `18 ~`, `19 ~`,
///   `20 ~`, `21 ~`, `23 ~`, `24 ~`. Any modifier switches F1–F4 to
///   `CSI 1 ; m P..S` and adds `; m` to F5–F12.
///
/// For all key sequences `m = 1 + mods.bits()` (Shift = 1, Alt = 2, Ctrl = 4
/// added to 1). For cursor and function keys Alt is carried in `m` rather than
/// as an extra ESC prefix, matching xterm.
pub fn encode_key(input: &KeyInput, application_cursor: bool) -> Option<Vec<u8>> {
    let mods = input.mods;
    let alt = mods.contains(Modifiers::ALT);

    match input.key {
        Key::Char(c) => encode_char(c, input.text.as_deref(), mods),
        Key::Enter => Some(with_alt_prefix(b"\r".to_vec(), alt)),
        Key::Tab => {
            let base: &[u8] = if mods.contains(Modifiers::SHIFT) {
                b"\x1b[Z"
            } else {
                b"\t"
            };
            Some(with_alt_prefix(base.to_vec(), alt))
        }
        Key::Backspace => {
            let byte = if mods.contains(Modifiers::CTRL) {
                0x08
            } else {
                0x7f
            };
            Some(with_alt_prefix(vec![byte], alt))
        }
        Key::Escape => Some(with_alt_prefix(vec![0x1b], alt)),
        Key::Up => Some(cursor_key(b'A', mods, application_cursor)),
        Key::Down => Some(cursor_key(b'B', mods, application_cursor)),
        Key::Right => Some(cursor_key(b'C', mods, application_cursor)),
        Key::Left => Some(cursor_key(b'D', mods, application_cursor)),
        Key::Home => Some(cursor_key(b'H', mods, application_cursor)),
        Key::End => Some(cursor_key(b'F', mods, application_cursor)),
        Key::Insert => Some(tilde_key(2, mods)),
        Key::Delete => Some(tilde_key(3, mods)),
        Key::PageUp => Some(tilde_key(5, mods)),
        Key::PageDown => Some(tilde_key(6, mods)),
        Key::F(n) => function_key(n, mods),
    }
}

fn with_alt_prefix(mut bytes: Vec<u8>, alt: bool) -> Vec<u8> {
    if alt {
        bytes.insert(0, 0x1b);
    }
    bytes
}

fn encode_char(c: char, text: Option<&str>, mods: Modifiers) -> Option<Vec<u8>> {
    let alt = mods.contains(Modifiers::ALT);

    if mods.contains(Modifiers::CTRL) {
        let byte = control_byte(c)?;
        let mut out = Vec::with_capacity(if alt { 2 } else { 1 });
        if alt {
            out.push(0x1b);
        }
        out.push(byte);
        return Some(out);
    }

    let text = text.filter(|text| !text.is_empty());
    let mut out = Vec::with_capacity(text.map_or(4, str::len) + usize::from(alt));
    if alt {
        out.push(0x1b);
    }
    if let Some(text) = text {
        out.extend_from_slice(text.as_bytes());
    } else {
        let mut buf = [0u8; 4];
        out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    }
    Some(out)
}

/// Map a character to the C0 control byte produced with the Ctrl modifier.
fn control_byte(c: char) -> Option<u8> {
    match c {
        'a'..='z' => Some(c as u8 - b'a' + 1),
        'A'..='Z' => Some(c as u8 - b'A' + 1),
        '@' | ' ' => Some(0x00),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' => Some(0x1e),
        '_' => Some(0x1f),
        '?' => Some(0x7f),
        _ => None,
    }
}

/// Cursor-style keys: arrows, Home and End.
fn cursor_key(final_byte: u8, mods: Modifiers, application_cursor: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    if mods.is_empty() {
        if application_cursor {
            out.extend_from_slice(b"\x1bO");
        } else {
            out.extend_from_slice(b"\x1b[");
        }
        out.push(final_byte);
    } else {
        out.extend_from_slice(b"\x1b[1;");
        out.push(b'0' + mods.bits() + 1);
        out.push(final_byte);
    }
    out
}

/// Tilde-terminated keys: `Insert`, `Delete`, `PageUp`, `PageDown` and `F5`–`F12`.
fn tilde_key(code: u32, mods: Modifiers) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    out.extend_from_slice(b"\x1b[");
    push_decimal(&mut out, code);
    if !mods.is_empty() {
        out.push(b';');
        push_decimal(&mut out, u32::from(1 + mods.bits()));
    }
    out.push(b'~');
    out
}

/// F1–F12 sequences; `None` outside that range.
fn function_key(n: u8, mods: Modifiers) -> Option<Vec<u8>> {
    match n {
        1..=4 => {
            let final_byte = b'P' + (n - 1);
            let mut out = Vec::with_capacity(8);
            if mods.is_empty() {
                out.extend_from_slice(b"\x1bO");
            } else {
                out.extend_from_slice(b"\x1b[1;");
                out.push(b'0' + mods.bits() + 1);
            }
            out.push(final_byte);
            Some(out)
        }
        5..=12 => {
            const CODES: [u32; 8] = [15, 17, 18, 19, 20, 21, 23, 24];
            let code = CODES[usize::from(n - 5)];
            Some(tilde_key(code, mods))
        }
        _ => None,
    }
}

fn push_decimal(out: &mut Vec<u8>, value: u32) {
    let mut buf = [0u8; 10];
    let mut remaining = value;
    let mut index = buf.len();
    loop {
        index -= 1;
        buf[index] = b'0' + (remaining % 10) as u8;
        remaining /= 10;
        if remaining == 0 {
            break;
        }
    }
    out.extend_from_slice(&buf[index..]);
}

/// Escape sequence that starts a bracketed paste.
pub const PASTE_START: &[u8] = b"\x1b[200~";
/// Escape sequence that ends a bracketed paste.
pub const PASTE_END: &[u8] = b"\x1b[201~";

const PASTE_END_STR: &str = "\x1b[201~";

/// Encode pasted text for the remote shell.
///
/// Line endings are normalized so every newline is sent as a single carriage
/// return: `\r\n` becomes `\r`, a lone `\n` becomes `\r`, and existing `\r`
/// bytes are left alone. With `bracketed_paste` enabled the text is wrapped in
/// `ESC [ 200 ~` … `ESC [ 201 ~`; any literal `ESC [ 201 ~` inside the pasted
/// text is removed first so clipboard content cannot terminate bracketed paste
/// early and inject keystrokes.
pub fn encode_paste(text: &str, bracketed_paste: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + if bracketed_paste { 12 } else { 0 });
    if bracketed_paste {
        out.extend_from_slice(PASTE_START);
        // `split` drops every occurrence of the end marker.
        for chunk in text.split(PASTE_END_STR) {
            push_normalized_newlines(chunk, &mut out);
        }
        out.extend_from_slice(PASTE_END);
    } else {
        push_normalized_newlines(text, &mut out);
    }
    out
}

fn push_normalized_newlines(text: &str, out: &mut Vec<u8>) {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' => {
                out.push(b'\r');
                if bytes.get(index + 1) == Some(&b'\n') {
                    index += 1;
                }
            }
            b'\n' => out.push(b'\r'),
            byte => out.push(byte),
        }
        index += 1;
    }
}

/// Mouse button involved in a mouse event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    /// Left button (button code 0).
    Left,
    /// Middle button (button code 1).
    Middle,
    /// Right button (button code 2).
    Right,
}

/// The kind of pointer event to report to the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseEvent {
    /// Button pressed.
    Press(MouseButton),
    /// Button released.
    Release(MouseButton),
    /// Pointer moved while `button` is held.
    Drag(MouseButton),
    /// Pointer moved with no button held.
    Move,
    /// Wheel scrolled up (button code 64).
    WheelUp,
    /// Wheel scrolled down (button code 65).
    WheelDown,
}

/// One mouse event in viewport cell coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MouseInput {
    /// What happened.
    pub event: MouseEvent,
    /// Zero-based viewport column (0 = left edge).
    pub col: u16,
    /// Zero-based viewport row (0 = top edge).
    pub row: u16,
    /// Modifiers held during the event.
    pub mods: Modifiers,
}

impl MouseInput {
    /// Build an unmodified mouse event at a zero-based viewport cell.
    pub const fn new(event: MouseEvent, col: u16, row: u16) -> Self {
        Self {
            event,
            col,
            row,
            mods: Modifiers::empty(),
        }
    }

    /// Replace the modifiers of this event.
    #[must_use]
    pub const fn with_mods(mut self, mods: Modifiers) -> Self {
        self.mods = mods;
        self
    }
}

/// Encode a mouse event for the application's active mouse reporting mode.
///
/// Returns `None` when the event should not be reported: mouse reporting is
/// disabled ([`MouseMode::None`]) or the event is not covered by the active
/// mode:
///
/// * [`MouseMode::Click`]: presses, releases and wheel only.
/// * [`MouseMode::Drag`]: presses, releases, wheel and [`MouseEvent::Drag`].
/// * [`MouseMode::Motion`]: every event.
///
/// With `sgr == true` (DECSET `?1006`) the report is
/// `CSI < Cb ; Cx ; Cy M` for presses/motion/wheel and `... m` for releases,
/// with 1-based coordinates. Without SGR the legacy X10 form
/// `ESC [ M Cb Cx Cy` is used (release is reported as button code 3); X10
/// cannot represent zero-based columns/rows beyond 222 and returns `None` for
/// them. Button codes follow xterm: 0 left, 1 middle, 2 right, 3 release/no
/// button, +32 for motion, 64/65 wheel up/down, +4 Shift, +8 Alt, +16 Ctrl.
pub fn encode_mouse(input: &MouseInput, mode: MouseMode, sgr: bool) -> Option<Vec<u8>> {
    if !mouse_event_allowed(input.event, mode) {
        return None;
    }

    let is_release = matches!(input.event, MouseEvent::Release(_));
    let mut code: u16 = match input.event {
        MouseEvent::Press(button) | MouseEvent::Release(button) | MouseEvent::Drag(button) => {
            button_code(button)
        }
        MouseEvent::Move => 3,
        MouseEvent::WheelUp => 64,
        MouseEvent::WheelDown => 65,
    };
    // Legacy X10 has no release button code; SGR keeps the button and uses 'm'.
    if !sgr && is_release {
        code = 3;
    }
    if matches!(input.event, MouseEvent::Drag(_) | MouseEvent::Move) {
        code += 32;
    }
    if input.mods.contains(Modifiers::SHIFT) {
        code += 4;
    }
    if input.mods.contains(Modifiers::ALT) {
        code += 8;
    }
    if input.mods.contains(Modifiers::CTRL) {
        code += 16;
    }

    let col = u32::from(input.col) + 1;
    let row = u32::from(input.row) + 1;

    if sgr {
        let final_byte = if is_release { b'm' } else { b'M' };
        let mut out = Vec::with_capacity(16);
        out.extend_from_slice(b"\x1b[<");
        push_decimal(&mut out, u32::from(code));
        out.push(b';');
        push_decimal(&mut out, col);
        out.push(b';');
        push_decimal(&mut out, row);
        out.push(final_byte);
        Some(out)
    } else {
        // Legacy X10 packs each value into one byte after adding 32.
        let code_byte = u8::try_from(u32::from(code) + 32).ok()?;
        let col_byte = u8::try_from(col + 32).ok()?;
        let row_byte = u8::try_from(row + 32).ok()?;
        Some(vec![0x1b, b'[', b'M', code_byte, col_byte, row_byte])
    }
}

fn mouse_event_allowed(event: MouseEvent, mode: MouseMode) -> bool {
    match mode {
        MouseMode::None => false,
        MouseMode::Click => matches!(
            event,
            MouseEvent::Press(_)
                | MouseEvent::Release(_)
                | MouseEvent::WheelUp
                | MouseEvent::WheelDown
        ),
        MouseMode::Drag => !matches!(event, MouseEvent::Move),
        MouseMode::Motion => true,
    }
}

fn button_code(button: MouseButton) -> u16 {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(input: &KeyInput) -> Option<Vec<u8>> {
        encode_key(input, false)
    }

    fn enc_app(input: &KeyInput) -> Option<Vec<u8>> {
        encode_key(input, true)
    }

    fn bytes(input: &KeyInput) -> Option<String> {
        enc(input).map(|bytes| String::from_utf8(bytes).expect("utf-8 sequence"))
    }

    fn bytes_app(input: &KeyInput) -> Option<String> {
        enc_app(input).map(|bytes| String::from_utf8(bytes).expect("utf-8 sequence"))
    }

    #[test]
    fn plain_characters_use_text_or_char() {
        assert_eq!(bytes(&KeyInput::char('a')).as_deref(), Some("a"));
        assert_eq!(bytes(&KeyInput::char(' ')).as_deref(), Some(" "));
        assert_eq!(bytes(&KeyInput::char('é')).as_deref(), Some("é"));
        assert_eq!(bytes(&KeyInput::char('漢')).as_deref(), Some("漢"));

        // `text` is authoritative for printable input (layout, Shift, dead keys).
        let shifted = KeyInput::char('a')
            .with_mods(Modifiers::SHIFT)
            .with_text("A");
        assert_eq!(bytes(&shifted).as_deref(), Some("A"));
        let dead_key = KeyInput::char('a').with_text("á");
        assert_eq!(bytes(&dead_key).as_deref(), Some("á"));
        // Empty text falls back to the character itself.
        let empty_text = KeyInput::char('x').with_text("");
        assert_eq!(bytes(&empty_text).as_deref(), Some("x"));
        // Without text the character is encoded unchanged.
        let no_text = KeyInput {
            key: Key::Char('q'),
            mods: Modifiers::empty(),
            text: None,
        };
        assert_eq!(bytes(&no_text).as_deref(), Some("q"));
    }

    #[test]
    fn ctrl_characters_map_to_control_bytes() {
        for (c, expected) in [
            ('a', 0x01u8),
            ('c', 0x03),
            ('z', 0x1a),
            ('A', 0x01),
            ('Z', 0x1a),
        ] {
            let input = KeyInput::char(c).with_mods(Modifiers::CTRL);
            assert_eq!(enc(&input), Some(vec![expected]), "ctrl+{c}");
        }
        for (c, expected) in [
            ('@', 0x00u8),
            (' ', 0x00),
            ('[', 0x1b),
            ('\\', 0x1c),
            (']', 0x1d),
            ('^', 0x1e),
            ('_', 0x1f),
            ('?', 0x7f),
        ] {
            let input = KeyInput::char(c).with_mods(Modifiers::CTRL);
            assert_eq!(enc(&input), Some(vec![expected]), "ctrl+{c:?}");
        }
        // Ctrl+Shift+letter still yields the control byte.
        let ctrl_shift = KeyInput::char('A').with_mods(Modifiers::CTRL | Modifiers::SHIFT);
        assert_eq!(enc(&ctrl_shift), Some(vec![0x01]));
        // Unmapped Ctrl combinations are left for the UI.
        assert_eq!(enc(&KeyInput::char('1').with_mods(Modifiers::CTRL)), None);
        assert_eq!(enc(&KeyInput::char('é').with_mods(Modifiers::CTRL)), None);
    }

    #[test]
    fn alt_and_ctrl_alt_characters() {
        let alt_a = KeyInput::char('a').with_mods(Modifiers::ALT);
        assert_eq!(enc(&alt_a), Some(b"\x1ba".to_vec()));
        let alt_shift = KeyInput::char('A').with_mods(Modifiers::ALT | Modifiers::SHIFT);
        assert_eq!(enc(&alt_shift), Some(b"\x1bA".to_vec()));
        let alt_unicode = KeyInput::char('漢').with_mods(Modifiers::ALT);
        assert_eq!(enc(&alt_unicode), Some("\x1b漢".as_bytes().to_vec()));
        let ctrl_alt = KeyInput::char('c').with_mods(Modifiers::CTRL | Modifiers::ALT);
        assert_eq!(enc(&ctrl_alt), Some(vec![0x1b, 0x03]));
        let ctrl_alt_space = KeyInput::char(' ').with_mods(Modifiers::CTRL | Modifiers::ALT);
        assert_eq!(enc(&ctrl_alt_space), Some(vec![0x1b, 0x00]));
    }

    #[test]
    fn named_editing_keys() {
        let enter = KeyInput::key(Key::Enter);
        assert_eq!(enc(&enter), Some(b"\r".to_vec()));
        // Text is ignored for named keys.
        let enter_text = enter.clone().with_text("ignored");
        assert_eq!(enc(&enter_text), Some(b"\r".to_vec()));
        assert_eq!(
            enc(&enter.clone().with_mods(Modifiers::ALT)),
            Some(b"\x1b\r".to_vec())
        );
        assert_eq!(enc(&enter.with_mods(Modifiers::CTRL)), Some(b"\r".to_vec()));

        let tab = KeyInput::key(Key::Tab);
        assert_eq!(enc(&tab), Some(b"\t".to_vec()));
        let shift_tab = tab.clone().with_mods(Modifiers::SHIFT);
        assert_eq!(enc(&shift_tab), Some(b"\x1b[Z".to_vec()));
        assert_eq!(
            enc(&shift_tab.with_mods(Modifiers::SHIFT | Modifiers::ALT)),
            Some(b"\x1b\x1b[Z".to_vec())
        );
        assert_eq!(enc(&tab.with_mods(Modifiers::CTRL)), Some(b"\t".to_vec()));

        let backspace = KeyInput::key(Key::Backspace);
        assert_eq!(enc(&backspace), Some(vec![0x7f]));
        assert_eq!(
            enc(&backspace.clone().with_mods(Modifiers::CTRL)),
            Some(vec![0x08])
        );
        assert_eq!(
            enc(&backspace.clone().with_mods(Modifiers::ALT)),
            Some(vec![0x1b, 0x7f])
        );
        assert_eq!(
            enc(&backspace.with_mods(Modifiers::CTRL | Modifiers::ALT)),
            Some(vec![0x1b, 0x08])
        );

        let escape = KeyInput::key(Key::Escape);
        assert_eq!(enc(&escape), Some(vec![0x1b]));
        assert_eq!(
            enc(&escape.with_mods(Modifiers::ALT)),
            Some(vec![0x1b, 0x1b])
        );
    }

    #[test]
    fn cursor_keys_normal_and_application_mode() {
        let cases = [
            (Key::Up, "A"),
            (Key::Down, "B"),
            (Key::Right, "C"),
            (Key::Left, "D"),
            (Key::Home, "H"),
            (Key::End, "F"),
        ];
        for (key, final_char) in cases {
            let input = KeyInput::key(key);
            assert_eq!(bytes(&input), Some(format!("\x1b[{final_char}")));
            assert_eq!(bytes_app(&input), Some(format!("\x1bO{final_char}")));
        }
    }

    #[test]
    fn cursor_keys_with_xterm_modifiers() {
        let up = KeyInput::key(Key::Up);
        let expectations = [
            (Modifiers::SHIFT, "\x1b[1;2A"),
            (Modifiers::ALT, "\x1b[1;3A"),
            (Modifiers::SHIFT | Modifiers::ALT, "\x1b[1;4A"),
            (Modifiers::CTRL, "\x1b[1;5A"),
            (Modifiers::CTRL | Modifiers::SHIFT, "\x1b[1;6A"),
            (Modifiers::CTRL | Modifiers::ALT, "\x1b[1;7A"),
            (Modifiers::all(), "\x1b[1;8A"),
        ];
        for (mods, expected) in expectations {
            let input = up.clone().with_mods(mods);
            assert_eq!(bytes(&input).as_deref(), Some(expected), "{mods:?}");
            // The CSI 1;m form is used regardless of DECCKM.
            assert_eq!(bytes_app(&input).as_deref(), Some(expected), "{mods:?} app");
        }
        let left_ctrl = KeyInput::key(Key::Left).with_mods(Modifiers::CTRL);
        assert_eq!(bytes(&left_ctrl).as_deref(), Some("\x1b[1;5D"));
        let end_alt = KeyInput::key(Key::End).with_mods(Modifiers::ALT);
        assert_eq!(bytes(&end_alt).as_deref(), Some("\x1b[1;3F"));
        let home_shift = KeyInput::key(Key::Home).with_mods(Modifiers::SHIFT);
        assert_eq!(bytes(&home_shift).as_deref(), Some("\x1b[1;2H"));
    }

    #[test]
    fn tilde_keys() {
        let cases = [
            (Key::Insert, "\x1b[2~"),
            (Key::Delete, "\x1b[3~"),
            (Key::PageUp, "\x1b[5~"),
            (Key::PageDown, "\x1b[6~"),
        ];
        for (key, expected) in cases {
            let input = KeyInput::key(key);
            assert_eq!(bytes(&input).as_deref(), Some(expected));
            assert_eq!(bytes_app(&input).as_deref(), Some(expected));
        }
        let insert_ctrl = KeyInput::key(Key::Insert).with_mods(Modifiers::CTRL);
        assert_eq!(bytes(&insert_ctrl).as_deref(), Some("\x1b[2;5~"));
        let delete_shift = KeyInput::key(Key::Delete).with_mods(Modifiers::SHIFT);
        assert_eq!(bytes(&delete_shift).as_deref(), Some("\x1b[3;2~"));
        let pgup_alt = KeyInput::key(Key::PageUp).with_mods(Modifiers::ALT);
        assert_eq!(bytes(&pgup_alt).as_deref(), Some("\x1b[5;3~"));
        let pgdn_all = KeyInput::key(Key::PageDown).with_mods(Modifiers::all());
        assert_eq!(bytes(&pgdn_all).as_deref(), Some("\x1b[6;8~"));
    }

    #[test]
    fn function_keys() {
        let plain = [
            (1, "\x1bOP"),
            (2, "\x1bOQ"),
            (3, "\x1bOR"),
            (4, "\x1bOS"),
            (5, "\x1b[15~"),
            (6, "\x1b[17~"),
            (7, "\x1b[18~"),
            (8, "\x1b[19~"),
            (9, "\x1b[20~"),
            (10, "\x1b[21~"),
            (11, "\x1b[23~"),
            (12, "\x1b[24~"),
        ];
        for (n, expected) in plain {
            let input = KeyInput::key(Key::F(n));
            assert_eq!(bytes(&input).as_deref(), Some(expected), "F{n}");
            // DECCKM does not affect function keys.
            assert_eq!(bytes_app(&input).as_deref(), Some(expected), "F{n} app");
        }
        let f1_ctrl = KeyInput::key(Key::F(1)).with_mods(Modifiers::CTRL);
        assert_eq!(bytes(&f1_ctrl).as_deref(), Some("\x1b[1;5P"));
        let f4_alt = KeyInput::key(Key::F(4)).with_mods(Modifiers::ALT);
        assert_eq!(bytes(&f4_alt).as_deref(), Some("\x1b[1;3S"));
        let f5_shift = KeyInput::key(Key::F(5)).with_mods(Modifiers::SHIFT);
        assert_eq!(bytes(&f5_shift).as_deref(), Some("\x1b[15;2~"));
        let f12_all = KeyInput::key(Key::F(12)).with_mods(Modifiers::all());
        assert_eq!(bytes(&f12_all).as_deref(), Some("\x1b[24;8~"));

        assert_eq!(enc(&KeyInput::key(Key::F(0))), None);
        assert_eq!(enc(&KeyInput::key(Key::F(13))), None);
        assert_eq!(enc(&KeyInput::key(Key::F(255))), None);
    }

    #[test]
    fn paste_encoding_and_newline_normalization() {
        assert_eq!(encode_paste("hello", false), b"hello");
        assert_eq!(encode_paste("a\nb", false), b"a\rb");
        assert_eq!(encode_paste("a\r\nb", false), b"a\rb");
        assert_eq!(encode_paste("a\rb", false), b"a\rb");
        assert_eq!(encode_paste("a\r\n\n\rb", false), b"a\r\r\rb");
        assert_eq!(encode_paste("é漢\n", false), "é漢\r".as_bytes());

        assert_eq!(encode_paste("hello", true), b"\x1b[200~hello\x1b[201~");
        assert_eq!(
            encode_paste("a\nb\r\nc", true),
            b"\x1b[200~a\rb\rc\x1b[201~"
        );
        assert_eq!(encode_paste("", true), b"\x1b[200~\x1b[201~");
        // Embedded end markers are removed; start markers pass through harmlessly.
        assert_eq!(
            encode_paste("a\x1b[201~b\x1b[201~c", true),
            b"\x1b[200~abc\x1b[201~"
        );
        assert_eq!(encode_paste("\x1b[201~", true), b"\x1b[200~\x1b[201~");
        // Without bracketed paste the same text is sent verbatim (newlines normalized).
        assert_eq!(encode_paste("a\x1b[201~b", false), b"a\x1b[201~b");
    }

    #[test]
    fn mouse_sgr_encoding_and_modes() {
        let press = MouseInput::new(MouseEvent::Press(MouseButton::Left), 9, 4);
        // No mode -> not reported.
        assert_eq!(encode_mouse(&press, MouseMode::None, true), None);

        // SGR press/release keep the button code; release uses the 'm' final byte.
        assert_eq!(
            encode_mouse(&press, MouseMode::Click, true).as_deref(),
            Some(b"\x1b[<0;10;5M".as_slice())
        );
        let release = MouseInput::new(MouseEvent::Release(MouseButton::Middle), 9, 4);
        assert_eq!(
            encode_mouse(&release, MouseMode::Click, true).as_deref(),
            Some(b"\x1b[<1;10;5m".as_slice())
        );
        let right = MouseInput::new(MouseEvent::Press(MouseButton::Right), 0, 0);
        assert_eq!(
            encode_mouse(&right, MouseMode::Click, true).as_deref(),
            Some(b"\x1b[<2;1;1M".as_slice())
        );

        // Modifiers add 4/8/16.
        let modified =
            MouseInput::new(MouseEvent::Press(MouseButton::Left), 0, 0).with_mods(Modifiers::all());
        assert_eq!(
            encode_mouse(&modified, MouseMode::Click, true).as_deref(),
            Some(b"\x1b[<28;1;1M".as_slice())
        );

        // Mode filtering for drag and motion.
        let drag = MouseInput::new(MouseEvent::Drag(MouseButton::Right), 2, 3);
        let mv = MouseInput::new(MouseEvent::Move, 2, 3);
        assert_eq!(encode_mouse(&drag, MouseMode::Click, true), None);
        assert_eq!(encode_mouse(&mv, MouseMode::Click, true), None);
        assert_eq!(
            encode_mouse(&drag, MouseMode::Drag, true).as_deref(),
            Some(b"\x1b[<34;3;4M".as_slice())
        );
        assert_eq!(encode_mouse(&mv, MouseMode::Drag, true), None);
        assert_eq!(
            encode_mouse(&mv, MouseMode::Motion, true).as_deref(),
            Some(b"\x1b[<35;3;4M".as_slice())
        );

        // Wheel events.
        let wheel_up = MouseInput::new(MouseEvent::WheelUp, 0, 0);
        let wheel_down = MouseInput::new(MouseEvent::WheelDown, 0, 0);
        assert_eq!(
            encode_mouse(&wheel_up, MouseMode::Click, true).as_deref(),
            Some(b"\x1b[<64;1;1M".as_slice())
        );
        assert_eq!(
            encode_mouse(&wheel_down, MouseMode::Motion, true).as_deref(),
            Some(b"\x1b[<65;1;1M".as_slice())
        );
    }

    #[test]
    fn mouse_legacy_encoding() {
        // Press left at col 0, row 0: cb 0+32=' ', x 1+32='!', y 1+32='!'.
        let press = MouseInput::new(MouseEvent::Press(MouseButton::Left), 0, 0);
        assert_eq!(
            encode_mouse(&press, MouseMode::Click, false),
            Some(vec![0x1b, b'[', b'M', b' ', b'!', b'!'])
        );
        // Legacy release reports button code 3 (+32 = '#').
        let release = MouseInput::new(MouseEvent::Release(MouseButton::Left), 0, 0);
        assert_eq!(
            encode_mouse(&release, MouseMode::Click, false),
            Some(vec![0x1b, b'[', b'M', b'#', b'!', b'!'])
        );
        // Motion with a held middle button: 1 + 32 + 32 = 65 -> 'A'.
        let drag = MouseInput::new(MouseEvent::Drag(MouseButton::Middle), 0, 0)
            .with_mods(Modifiers::SHIFT);
        // 1 + 32 + 4 (Shift) = 37, +32 = 69 -> 'E'.
        assert_eq!(
            encode_mouse(&drag, MouseMode::Drag, false),
            Some(vec![0x1b, b'[', b'M', b'E', b'!', b'!'])
        );
        // Wheel up: 64 + 32 = 96 -> '`'.
        let wheel_up = MouseInput::new(MouseEvent::WheelUp, 1, 2);
        assert_eq!(
            encode_mouse(&wheel_up, MouseMode::Click, false),
            Some(vec![0x1b, b'[', b'M', b'`', b'"', b'#'])
        );
        // Largest representable coordinates (222 -> 223 + 32 = 255).
        let edge = MouseInput::new(MouseEvent::Press(MouseButton::Left), 222, 222);
        assert_eq!(
            encode_mouse(&edge, MouseMode::Click, false),
            Some(vec![0x1b, b'[', b'M', b' ', 255, 255])
        );
        // Coordinates beyond column/row 222 cannot be represented in X10.
        let far = MouseInput::new(MouseEvent::Press(MouseButton::Left), 223, 0);
        assert_eq!(encode_mouse(&far, MouseMode::Click, false), None);
        // SGR handles large coordinates.
        assert_eq!(
            encode_mouse(&far, MouseMode::Click, true).as_deref(),
            Some(b"\x1b[<0;224;1M".as_slice())
        );
    }
}
