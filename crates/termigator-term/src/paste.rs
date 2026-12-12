//! Clipboard text for the pty: the safety check and paste encoding.

use ghostty_vt::paste;

/// Conservative check: newlines and the bracketed-paste terminator make a paste unsafe.
#[must_use]
pub fn is_safe(text: &str) -> bool {
    paste::is_safe(text)
}

/// Prepares clipboard text for the pty: normalizes Windows line ends, strips unsafe control
/// bytes and wraps the text in bracketed-paste markers when `bracketed` is on.
#[must_use]
pub fn encode(text: &str, bracketed: bool) -> Vec<u8> {
    // Windows line ends are one line end: unbracketed, each \n becomes Enter, and \r\n was
    // two (blank lines in vi or nano, an empty command in a shell).
    let text = text.replace("\r\n", "\n");
    let text = text.as_str();
    let mut data = text.as_bytes().to_vec();
    let mut out = vec![0u8; data.len().saturating_add(32).max(64)];
    match paste::encode(&mut data, bracketed, &mut out) {
        Ok(len) => {
            out.truncate(len);
            out
        }
        Err(ghostty_vt::Error::OutOfSpace { required }) => {
            let mut grown = vec![0u8; required];
            let mut data = text.as_bytes().to_vec();
            match paste::encode(&mut data, bracketed, &mut grown) {
                Ok(len) => {
                    grown.truncate(len);
                    grown
                }
                Err(_) => Vec::new(),
            }
        }
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_safe_but_newlines_and_the_paste_terminator_are_not() {
        assert!(is_safe("one two"));
        assert!(is_safe("zażółć gęślą jaźń"));
        assert!(!is_safe("one\ntwo"));
        // A bare escape is not what the conservative check rejects (encoding strips it), but the
        // bracketed-paste terminator would end the paste early.
        assert!(is_safe("a\x1bb"));
        assert!(!is_safe("a\x1b[201~b"));
    }

    #[test]
    fn bracketed_paste_wraps_and_plain_paste_normalizes_line_ends() {
        assert_eq!(encode("one\r\ntwo", true), b"\x1b[200~one\ntwo\x1b[201~");
        assert_eq!(encode("one\r\ntwo\r\n", false), b"one\rtwo\r");
    }
}
