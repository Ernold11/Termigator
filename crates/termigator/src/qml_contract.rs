//! Test helpers for the field-level Rust↔QML contract (audit 2 D-4).
//!
//! QML reads the JSON handed to it by name (`e.v`, `p.inner`, …); a renamed key on either
//! side is an `undefined` at run time, which no compiler sees. The helpers below cut the
//! body of a QML function (or of one `case` of a switch, or of an `if (…) { … }` guard) out of
//! the source and collect the fields a variable is read from, so a test can compare them with
//! the keys Rust sends.
//!
//! Only test code: registered as `#[cfg(test)] mod qml_contract;` in `lib.rs`.

use std::collections::BTreeSet;

/// The QML file `file` (`terminal/TabSession.qml`) of this crate.
pub fn qml(file: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("qml")
        .join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The body of the function whose header is `signature` (`function apply(e)`), between the
/// outermost braces. Braces in string literals are not accounted for; the QML files using
/// these helpers have none in the bodies they extract.
pub fn function_body<'a>(source: &'a str, signature: &str) -> &'a str {
    let at = source
        .find(signature)
        .unwrap_or_else(|| panic!("no `{signature}` in the QML"));
    let open = at
        + source[at..]
            .find('{')
            .unwrap_or_else(|| panic!("no `{{` after `{signature}`"));
    braced(source, open)
}

/// The body of the `if (<condition>) { … }` block of `body` (braces counted like
/// [`function_body`]), selected by the condition's text. A one-statement guard
/// (`if (p.error) return p.error;`) is not a block: it panics instead of taking a `{` further
/// down.
pub fn if_block<'a>(body: &'a str, condition: &str) -> &'a str {
    let marker = format!("if ({condition})");
    let at = body
        .find(&marker)
        .unwrap_or_else(|| panic!("no `{marker}` in the QML"));
    let after = at + marker.len();
    let open = after
        + body[after..]
            .find('{')
            .unwrap_or_else(|| panic!("no `{{` after `{marker}`"));
    assert!(
        body[after..open].trim().is_empty(),
        "`{marker}` is not followed by a braced block"
    );
    braced(body, open)
}

/// What runs when none of the guards of `body` returned: the text after the last `if (…) { … }`
/// (or one-statement `if (…) return …;`) that returns — the open path of a QML opener. Like
/// [`function_body`], braces in string literals and `if (` in comments are not accounted for.
pub fn after_guards(body: &str) -> &str {
    let bytes = body.as_bytes();
    let mut from = 0;
    let mut end = 0;
    while let Some(pos) = body[from..].find("if (") {
        let at = from + pos;
        let Some((stop, returns)) = if_statement(body, at) else {
            break;
        };
        // Not the tail of a longer word (`notif (`).
        let word = at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
        if returns && !word {
            end = end.max(stop);
        }
        from = stop;
    }
    &body[end..]
}

/// The end of the `if` statement at `at` (the byte after its block or after its `;`) and whether
/// the guarded statement contains a `return`.
fn if_statement(body: &str, at: usize) -> Option<(usize, bool)> {
    let bytes = body.as_bytes();
    // The closing `)` of the condition, counting the parentheses inside it.
    let mut i = at + "if (".len();
    let mut depth = 1usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if depth != 0 {
        return None;
    }
    let mut statement = i + 1;
    while statement < bytes.len() && bytes[statement].is_ascii_whitespace() {
        statement += 1;
    }
    if statement < bytes.len() && bytes[statement] == b'{' {
        let mut depth = 0usize;
        let mut k = statement;
        while k < bytes.len() {
            match bytes[k] {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some((k + 1, body[at..=k].contains("return")));
                    }
                }
                _ => {}
            }
            k += 1;
        }
        return None;
    }
    // One statement, up to its `;` (parentheses of a call inside it do not end it).
    let mut depth = 0isize;
    let mut k = statement;
    while k < bytes.len() {
        match bytes[k] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b';' if depth == 0 => return Some((k + 1, body[at..=k].contains("return"))),
            _ => {}
        }
        k += 1;
    }
    None
}

/// The text of `case "name":` up to the next `case` (or the end of the switch), for an
/// `apply`-like body.
pub fn case_body<'a>(switch: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!("case \"{name}\":");
    let at = switch.find(&marker)? + marker.len();
    let rest = &switch[at..];
    let end = rest.find("case \"").unwrap_or(rest.len());
    Some(&rest[..end])
}

/// `&source[open..=matching brace]`, without the braces.
fn braced(source: &str, open: usize) -> &str {
    let mut depth = 0usize;
    for (i, c) in source[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &source[open + 1..open + i];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced braces in the QML")
}

/// The fields read as `<var>.<field>` in `body`, like the regex `\b{var}\.([A-Za-z_]\w*)`:
/// method calls (`p.foo(`) and the array property `length` are not fields.
pub fn fields_read(body: &str, var: &str) -> BTreeSet<String> {
    let needle = format!("{var}.");
    let bytes = body.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut out = BTreeSet::new();
    let mut from = 0;
    while let Some(pos) = body[from..].find(&needle) {
        let at = from + pos;
        let mut i = at + needle.len();
        from = i;
        // A word boundary before the variable (`entryJson.p` must not match `p`).
        if at > 0 && word(bytes[at - 1]) {
            continue;
        }
        if i >= bytes.len() || !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
            continue;
        }
        while i < bytes.len() && word(bytes[i]) {
            i += 1;
        }
        let field = &body[at + needle.len()..i];
        if field != "length" && !(i < bytes.len() && bytes[i] == b'(') {
            out.insert(field.to_owned());
        }
    }
    out
}

/// The keys of a JSON object (nothing for anything else).
pub fn object_keys(value: &serde_json::Value) -> BTreeSet<String> {
    value
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default()
}

/// The keys of the `json!({…})` literals in `body`: quoted strings directly followed by `:`
/// and standing where a member can start (the previous non-space character is `{` or `,`).
/// Lets a contract test read the keys of a builder written inline (`fn warn`).
pub fn literal_keys(body: &str) -> BTreeSet<String> {
    let bytes = body.as_bytes();
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let start = i + 1;
        let mut end = start;
        while end < bytes.len() && bytes[end] != b'"' {
            end += 1;
        }
        let mut after = end + 1;
        while after < bytes.len() && bytes[after].is_ascii_whitespace() {
            after += 1;
        }
        // Only a member start counts: in `c ? "y" : "x"` the `"y"` is followed by `:` too.
        let member_start = body[..i]
            .trim_end()
            .as_bytes()
            .last()
            .is_some_and(|b| *b == b'{' || *b == b',');
        if member_start && after < bytes.len() && bytes[after] == b':' && end > start {
            let key = &body[start..end];
            if key
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                out.insert(key.to_owned());
            }
        }
        i = end + 1;
    }
    out
}

/// The string literals `"k"` that stand right after one of `needles` in `src`, e.g. the keys of
/// `fs(form, "label")` and `form.get("inTab")` with `&["(form, \"", "form.get(\""]`.
/// A needle may end with the opening quote (the literal starts right after it) or not (then
/// whitespace and the opening quote may follow). An unterminated literal is skipped.
pub fn quoted_after(src: &str, needles: &[&str]) -> BTreeSet<String> {
    let bytes = src.as_bytes();
    let mut out = BTreeSet::new();
    for needle in needles.iter().filter(|n| !n.is_empty()) {
        let mut from = 0;
        while let Some(pos) = src[from..].find(needle) {
            let mut i = from + pos + needle.len();
            if !needle.ends_with('"') {
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if bytes.get(i) != Some(&b'"') {
                    from = i.max(from + pos + 1);
                    continue;
                }
                i += 1;
            }
            let start = i;
            let Some(len) = src[start..].find('"') else {
                from = start;
                continue;
            };
            if len > 0 {
                out.insert(src[start..start + len].to_owned());
            }
            from = start + len + 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{after_guards, if_block, literal_keys, quoted_after};

    const BODY: &str = r#"
    if (p.files) {
        area.openFiles(p, {"files": true});
        return;
    }
    if (p.stop !== undefined) { area.message(p.stop); return; }
    if (p.inner === undefined)
        return; // not an entry
    if (p.recent)
        persist();
    openTab(p.inner);
"#;

    #[test]
    fn a_block_is_found_by_its_condition_and_its_braces_are_counted() {
        assert_eq!(
            if_block(BODY, "p.files"),
            "\n        area.openFiles(p, {\"files\": true});\n        return;\n    "
        );
        assert_eq!(
            if_block(BODY, "p.stop !== undefined"),
            " area.message(p.stop); return; "
        );
    }

    #[test]
    #[should_panic(expected = "is not followed by a braced block")]
    fn a_one_statement_guard_is_not_a_block() {
        // Not the `{` of the call further down (`openTab(…, {...})`).
        if_block(
            "    if (p.error) return p.error;\n    openTab(p.inner, {\"conn\": p.conn});",
            "p.error",
        );
    }

    #[test]
    fn the_tail_starts_after_the_last_guard_that_returns() {
        // `if (p.inner === undefined) return;` is the last guard; `if (p.recent)` does not
        // return, so it is part of what runs when no guard did.
        let tail = after_guards(BODY);
        assert!(tail.contains("if (p.recent)"), "{tail:?}");
        assert!(tail.contains("openTab(p.inner);"), "{tail:?}");
        assert!(
            !tail.contains("p.files") && !tail.contains("p.stop"),
            "{tail:?}"
        );
        assert_eq!(
            after_guards("    openTab(p.inner);\n"),
            "    openTab(p.inner);\n"
        );
    }

    #[test]
    fn a_conditional_value_is_not_a_key() {
        // `"y"` is followed by `:` inside the ternary; only the member starts count.
        let keys = literal_keys(r#"{ "a": c ? "y" : "x", "b": {"c": 1}, "d": 2 }"#);
        assert_eq!(
            keys.iter().map(String::as_str).collect::<Vec<_>>(),
            ["a", "b", "c", "d"]
        );
    }

    #[test]
    fn a_literal_after_a_needle_is_collected() {
        let src = r#"fs(form, "label"); fb(form, "sound"); form.get("inTab"); other("label")"#;
        let keys = quoted_after(src, &["(form, \"", "form.get(\""]);
        assert_eq!(
            keys.iter().map(String::as_str).collect::<Vec<_>>(),
            ["inTab", "label", "sound"]
        );
        // A needle without a literal behind it, and whitespace behind a needle.
        assert!(quoted_after("fs(form, field)", &["(form, \""]).is_empty());
        assert_eq!(
            quoted_after("get(\n  \"x\")", &["get("])
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["x"]
        );
    }
}
