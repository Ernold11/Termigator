//! The environment boundary (F-e): core reads the process environment only through
//! `crate::platform` (or `paths::ProcessEnv`), so that tests, the golden checks and the app can
//! inject values instead of depending on the machine's own. This guard walks the sources and
//! fails on every `env::var`/`env::vars` use (with or without a call's parentheses) outside
//! that boundary.

use std::path::{Component, Path};

/// What a read of the environment looks like in core.
const PATTERNS: [&str; 4] = ["env::var", "env::var_os", "env::vars", "env::vars_os"];

/// The only places allowed to touch the process environment.
fn is_boundary(rel: &Path) -> bool {
    matches!(rel.components().next(), Some(Component::Normal(n)) if n == "platform")
        || rel == Path::new("paths.rs")
}

/// Test modules (and their files) may read the environment freely.
fn is_test_code(rel: &Path) -> bool {
    rel.components()
        .any(|c| matches!(c, Component::Normal(n) if n == "tests"))
        || rel.file_name().is_some_and(|n| n == "tests.rs")
}

fn collect(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn core_reads_the_environment_only_at_the_platform_boundary() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect(&src, &mut files);

    let mut hits = Vec::new();
    for path in files {
        let rel = path.strip_prefix(&src).unwrap_or(&path);
        if is_boundary(rel) || is_test_code(rel) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (n, line) in text.lines().enumerate() {
            // Everything from the first `#[cfg(test)]` on is a test module.
            if line.contains("#[cfg(test)]") {
                break;
            }
            if PATTERNS.iter().any(|p| line.contains(p)) {
                hits.push(format!("{}:{}", rel.display(), n + 1));
            }
        }
    }

    assert!(
        hits.is_empty(),
        "environment reads outside the platform boundary:\n{}",
        hits.join("\n")
    );
}
