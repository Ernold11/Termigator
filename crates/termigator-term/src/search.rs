//! Search over the terminal history: literal or regex, case-sensitive or not, forward or back.

use regex::RegexBuilder;

use crate::engine::{Engine, cell_span};

/// The last match a search selected, so the next call moves on from it. `(row, column)` counts
/// screen rows from the oldest scrollback row, as [`Engine::select_screen`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Search {
    last: Option<(usize, u16)>,
}

impl Search {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The last match, if any.
    #[must_use]
    pub fn last(&self) -> Option<(usize, u16)> {
        self.last
    }

    /// Finds `needle` in the scrollback and screen, scrolls to it and selects it. Literal or
    /// regular-expression matching; `forward` and `current` follow the find bar's buttons/typing.
    pub fn next(
        &mut self,
        engine: &mut Engine,
        needle: &str,
        case_sensitive: bool,
        regex: bool,
        forward: bool,
        current: bool,
    ) -> bool {
        let text = engine.history_text(false).unwrap_or_default();
        if needle.is_empty() {
            let _ = engine.clear_selection();
            self.last = None;
            return false;
        }
        // A literal needle is an escaped pattern: matching stays on the original line, so offsets
        // never come from a lower-cased copy whose bytes differ (İ, K: a panic, then an abort).
        let pattern = if regex {
            needle.to_owned()
        } else {
            regex::escape(needle)
        };
        let Ok(re) = RegexBuilder::new(&pattern)
            .case_insensitive(!case_sensitive)
            .build()
        else {
            return false;
        };
        // (line, first column, last column), in cells: wide and combined characters count.
        let mut matches: Vec<(usize, u16, u16)> = Vec::new();
        for (line_no, line) in text.lines().enumerate() {
            for found in re.find_iter(line) {
                if found.start() == found.end() {
                    continue;
                }
                let (start, end) = cell_span(line, found.start(), found.end());
                matches.push((line_no, start, end));
            }
        }
        if matches.is_empty() {
            let _ = engine.clear_selection();
            self.last = None;
            return false;
        }

        let current_index = self
            .last
            .and_then(|(line, col)| matches.iter().position(|(l, c, _)| *l == line && *c == col));
        let index = if current && current_index.is_some() {
            current_index.unwrap_or(0)
        } else if let Some(index) = current_index {
            if forward {
                (index + 1) % matches.len()
            } else if index == 0 {
                matches.len() - 1
            } else {
                index - 1
            }
        } else if forward {
            0
        } else {
            matches.len() - 1
        };

        let (line, start, end) = matches[index];
        let rows = u32::from(engine.size().1);
        let top = line.saturating_sub((rows / 2) as usize);
        engine.scroll_to_row(top);
        let _ = engine.select_screen((start, line as u32), (end, line as u32), false);
        self.last = Some((line, start));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Engine {
        Engine::new(40, 5, Some(100), (8, 16)).expect("engine")
    }

    #[test]
    fn finds_a_match_moves_to_the_next_one_and_wraps() {
        let mut engine = engine();
        engine.feed(b"one beta\r\ntwo beta");
        let mut search = Search::new();
        assert!(search.next(&mut engine, "beta", false, false, true, false));
        assert_eq!(search.last(), Some((0, 4)));
        assert_eq!(engine.selected_text().expect("selected").trim(), "beta");
        // The next forward match is on the following row…
        assert!(search.next(&mut engine, "beta", false, false, true, false));
        assert_eq!(search.last(), Some((1, 4)));
        // …and forward from the last one wraps to the first.
        assert!(search.next(&mut engine, "beta", false, false, true, false));
        assert_eq!(search.last(), Some((0, 4)));
        // Backward from the first wraps to the last.
        assert!(search.next(&mut engine, "beta", false, false, false, false));
        assert_eq!(search.last(), Some((1, 4)));
        // `current` keeps the selected match (typing in the find bar).
        assert!(search.next(&mut engine, "beta", false, false, true, true));
        assert_eq!(search.last(), Some((1, 4)));
    }

    #[test]
    fn a_missing_needle_clears_the_selection() {
        let mut engine = engine();
        engine.feed(b"one beta");
        let mut search = Search::new();
        assert!(search.next(&mut engine, "beta", false, false, true, false));
        assert!(!search.next(&mut engine, "missing", false, false, true, false));
        assert_eq!(search.last(), None);
        assert!(engine.selected_text().expect("selected").is_empty());
        // An empty needle is no search either.
        assert!(!search.next(&mut engine, "", false, false, true, false));
    }

    #[test]
    fn literal_and_regex_matching_differ() {
        let mut engine = engine();
        engine.feed(b"a.c abc");
        let mut search = Search::new();
        assert!(search.next(&mut engine, "a.c", true, false, true, false));
        assert_eq!(engine.selected_text().expect("selected").trim(), "a.c");
        assert!(search.next(&mut engine, "a.c", true, false, true, false));
        assert_eq!(engine.selected_text().expect("selected").trim(), "a.c");
        // As a regex, `a.c` also matches `abc`.
        assert!(search.next(&mut engine, "a.c", true, true, true, true));
        assert_eq!(engine.selected_text().expect("selected").trim(), "a.c");
        assert!(search.next(&mut engine, "a.c", true, true, true, false));
        assert_eq!(engine.selected_text().expect("selected").trim(), "abc");
    }

    #[test]
    fn columns_follow_wide_and_combined_characters() {
        // Columns, not characters: 漢 takes two cells, the acute accent none; a gap skipped with
        // CSI n C is empty cells.
        for line in [
            "漢字漢字 needle\r\n",
            "e\u{301}e\u{301} needle\r\n",
            "👨\u{200d}👩\u{200d}👧 needle\r\n",
            "ab\x1b[5Cneedle\r\n",
        ] {
            let mut engine = engine();
            engine.feed(line.as_bytes());
            let mut search = Search::new();
            assert!(
                search.next(&mut engine, "needle", true, false, true, false),
                "{line:?}"
            );
            assert_eq!(
                engine.selected_text().expect("selected").trim(),
                "needle",
                "{line:?}"
            );
        }
    }

    #[test]
    fn case_insensitive_search_survives_characters_whose_lower_case_has_another_length() {
        // İ lower-cases to two characters (3 bytes from 2), the Kelvin sign to one ASCII byte:
        // offsets taken from a lower-cased copy would cut the line inside a character.
        for (line, needle, want) in [
            ("İżółw\r\n", "ŻÓŁW", "żółw"),
            ("\u{212a}\u{212a}żółw\r\n", "żółw", "żółw"),
            ("İİİ x needle\r\n", "NEEDLE", "needle"),
        ] {
            let mut engine = engine();
            engine.feed(line.as_bytes());
            let mut search = Search::new();
            assert!(
                search.next(&mut engine, needle, false, false, true, false),
                "{line:?}"
            );
            assert_eq!(
                engine.selected_text().expect("selected").trim(),
                want,
                "{line:?}"
            );
        }
    }
}
