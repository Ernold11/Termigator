//! URL-looking tokens on a terminal row.

use crate::engine::cell_span;

/// The URL-looking token on `line` that covers the cell `col`, if any. `line` is the row as the
/// terminal prints it, with a space for every empty cell a prompt skipped.
#[must_use]
pub fn url_in_line(line: &str, col: u16) -> Option<String> {
    let mut start = 0usize;
    while start < line.len() {
        let rest = &line[start..];
        let Some(scheme) = ["https://", "http://", "ftp://", "mailto:", "file://"]
            .into_iter()
            .find(|scheme| rest.starts_with(scheme))
        else {
            let step = rest.chars().next().map_or(1, char::len_utf8);
            start += step;
            continue;
        };
        let end = rest
            .find(|c: char| c.is_whitespace() || "\"'<>()[]{}".contains(c))
            .unwrap_or(rest.len());
        if end > scheme.len() {
            let (start_col, end_col) = cell_span(line, start, start + end);
            if col >= start_col && col <= end_col {
                return Some(rest[..end].to_owned());
            }
        }
        start += end.max(1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_http_and_https_in_the_middle_of_a_line() {
        assert_eq!(
            url_in_line("see https://example.com/x now", 4),
            Some("https://example.com/x".to_owned())
        );
        assert_eq!(
            url_in_line("x http://example.org/a end", 2),
            Some("http://example.org/a".to_owned())
        );
        assert_eq!(
            url_in_line("mailto:user@example.com", 0),
            Some("mailto:user@example.com".to_owned())
        );
    }

    #[test]
    fn a_column_outside_the_token_is_no_url() {
        let line = "see https://example.com/x now";
        assert_eq!(url_in_line(line, 3), None);
        assert_eq!(url_in_line(line, 26), None);
        assert_eq!(url_in_line("no links here", 5), None);
    }

    #[test]
    fn the_token_stops_at_punctuation() {
        assert_eq!(
            url_in_line("(https://example.com/x)", 1),
            Some("https://example.com/x".to_owned())
        );
    }
}
