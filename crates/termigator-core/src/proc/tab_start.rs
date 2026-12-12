//! The pure start of a terminal tab: the QML start request (`TerminalCore.start`) and the
//! launch section turned into a [`PtySpec`] plus what the rest of the tab needs.
//!
//! Everything that reads the process environment stays in the adapter: the default shell, the
//! Windows `PROMPT`, the home directory and whether the folder-tracking start already failed
//! for this line (`needs_plain`) arrive as arguments, so the mapping is deterministic.
//!
//! The spec is built but nothing is spawned here; the Supervisor, the gate and the launch stay
//! in `termigator/src/terminal_qobj.rs`.

use std::path::PathBuf;

use serde_json::Value as J;

use super::pty::{SessionSpec as PtySpec, ShellCommand, Size};
use crate::config::doc::Value;
use crate::config::model::{strip_space, truthy, value_str};
use crate::proto::ssh::without_tracking;
use crate::vault::Secret;

/// `TERM` when the launch section has none.
pub const DEFAULT_TERM: &str = "xterm-256color";

/// The result of one start request: the spec to spawn and the request pieces that later stages
/// need (`conn` for the gate and the session state, `inner` for the state machine).
pub struct TabStart {
    pub spec: PtySpec,
    pub conn: Option<Value>,
    pub inner: String,
    /// `inner` without the folder-tracking bootstrap, when it has one.
    pub plain_inner: Option<String>,
}

/// Builds the [`TabStart`] of one tab.
///
/// - `req`: the parsed QML start request (`conn`, `env`, `cols`, `rows`, `inner`, …).
/// - `lo`: the `launch` section of the config.
/// - `default_shell`: `$SHELL`, else the caller's fallback.
/// - `prompt`: `$PROMPT` for the Windows `OSC 7` injection (ignored elsewhere).
/// - `home`: the tab's working directory.
/// - `needs_plain`: true when this run already failed to start the folder tracking for the
///   same line, so the tab starts it without the bootstrap ([`without_tracking`]).
pub fn tab_start(
    req: &J,
    lo: &Value,
    default_shell: &str,
    prompt: Option<&str>,
    home: PathBuf,
    needs_plain: impl FnOnce(&str) -> bool,
) -> TabStart {
    let conn: Option<Value> = req
        .get("conn")
        .filter(|c| c.is_object())
        .map(Value::from_json);
    let term = lo
        .get("term")
        .filter(|v| truthy(v))
        .map(|v| strip_space(&value_str(v)).to_owned())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| DEFAULT_TERM.to_owned());
    // Only text values enter the environment; anything else in the request is ignored.
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut extra_env: Vec<(String, Secret)> = req
        .get("env")
        .and_then(J::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| {
                    v.as_str()
                        .map(|v| (k.clone(), Secret::new(v.as_bytes().to_vec())))
                })
                .collect()
        })
        .unwrap_or_default();
    // cmd.exe has no cwd hook except PROMPT: put an OSC 7 report in front of the user's own prompt
    // (cmd passes PROMPT on to its children, so it is often set already) so Files can follow the
    // shell. Other shells ignore PROMPT.
    #[cfg(windows)]
    if conn.is_none() {
        let base = prompt.unwrap_or("$P$G");
        if !base.contains("]7;") {
            let prompt = format!("$E]7;file://localhost/$P$E\\{base}");
            extra_env.push(("PROMPT".to_owned(), Secret::new(prompt.into_bytes())));
        }
    }
    #[cfg(not(windows))]
    let _ = prompt; // only the Windows PROMPT injection reads it
    let size = Size {
        cols: dim(req, "cols", 80),
        rows: dim(req, "rows", 24),
    };
    let inner = req
        .get("inner")
        .and_then(J::as_str)
        .unwrap_or_default()
        .to_owned();
    // A host the folder-tracking start already failed on in this run starts plainly.
    let plain_inner = without_tracking(&inner);
    let run = match &plain_inner {
        Some(plain) if needs_plain(&inner) => plain.as_str(),
        _ => inner.as_str(),
    };
    let spec = PtySpec {
        command: ShellCommand::from_command_line(run, default_shell),
        extra_env,
        term: Some(term),
        size,
        cwd: home,
    };
    TabStart {
        spec,
        conn,
        inner,
        plain_inner,
    }
}

/// A positive grid dimension of the request, else `default`.
fn dim(j: &J, key: &str, default: u16) -> u16 {
    j.get(key)
        .and_then(J::as_u64)
        .and_then(|n| u16::try_from(n).ok())
        .filter(|&n| n > 0)
        .unwrap_or(default)
}
