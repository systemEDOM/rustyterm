//! Small text helpers for sanitizing remote-controlled strings.

/// Returns the longest prefix of `input` that fits in `max_bytes` without
/// splitting a UTF-8 character.
pub(crate) fn truncate_utf8(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

/// Strips control characters and truncates to `max_bytes`.
///
/// When `keep_whitespace` is true, `\n` and `\t` are preserved and `\r` is
/// dropped (so CRLF becomes LF). Otherwise all whitespace is collapsed into
/// single spaces. The result never contains control characters.
pub(crate) fn clean_text(input: &str, max_bytes: usize, keep_whitespace: bool) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in input.chars() {
        if ch == '\r' {
            continue;
        }
        if ch.is_control() {
            if keep_whitespace {
                if ch == '\n' || ch == '\t' {
                    pending_space = false;
                    push_within(&mut out, ch, max_bytes);
                }
            } else if ch.is_whitespace() {
                pending_space = true;
            }
            continue;
        }
        if !keep_whitespace && ch.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space {
            pending_space = false;
            if !out.is_empty() && !push_within(&mut out, ' ', max_bytes) {
                break;
            }
        }
        if !push_within(&mut out, ch, max_bytes) {
            break;
        }
    }
    out
}

fn push_within(out: &mut String, ch: char, max_bytes: usize) -> bool {
    if out.len() + ch.len_utf8() > max_bytes {
        return false;
    }
    out.push(ch);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_respects_char_boundaries() {
        assert_eq!(truncate_utf8("abc", 10), "abc");
        assert_eq!(truncate_utf8("héllo", 2), "h");
        assert_eq!(truncate_utf8("héllo", 3), "hé");
    }

    #[test]
    fn clean_text_strips_controls_and_caps_bytes() {
        let raw = "line1\r\nline2\u{0007}\tend";
        assert_eq!(clean_text(raw, 64, true), "line1\nline2\tend");
        let raw = "curl: \u{001b}[31mfailed\nplease retry";
        assert_eq!(clean_text(raw, 64, false), "curl: [31mfailed please retry");
        let capped = clean_text(&"é".repeat(10), 5, true);
        assert_eq!(capped, "éé");
        assert!(capped.len() <= 5);
    }
}
