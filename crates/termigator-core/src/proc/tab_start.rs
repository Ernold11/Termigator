//! The pure start of a terminal tab: the QML start request (`TerminalCore.start`) and the
//! launch section turned into a [`PtySpec`] plus what the rest of the tab needs.
//!
//! Everything that reads the process environment stays in the adapter: the default shell, the
//! Windows `PROMPT`, the home directory and whether the folder-tracking start already failed
//! for this line (`needs_plain`) arrive as arguments, so the mapping is deterministic.
//!
//! The ControlMaster gate's own decisions are pure too: [`gate_argv`] says whether a start may
//! be gated, [`GateAnswer`] is the gate's answer mapped by the adapter, and [`after_gate`]
//! turns it into the next [`StartStep`] (launch, ungated launch or a parked start). The
//! session state the launch seeds comes from [`session_spec`].
//!
//! The spec is built but nothing is spawned here; the Supervisor, the gate and the launch stay
//! in `termigator/src/terminal_qobj.rs`.

use std::path::PathBuf;

use serde_json::Value as J;

use super::pty::{SessionSpec as PtySpec, ShellCommand, Size};
use crate::config::doc::Value;
use crate::config::model::{strip_space, truthy, value_str};
use crate::proto::ssh::without_tracking;
use crate::session_state::SessionSpec;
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
    if conn.is_none()
        && let Some(prompt) = osc7_prompt(prompt)
    {
        extra_env.push(("PROMPT".to_owned(), Secret::new(prompt.into_bytes())));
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
    let cwd = req
        .get("cwd")
        .and_then(J::as_str)
        .filter(|s| !s.is_empty())
        .map_or(home, PathBuf::from);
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
        cwd,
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

/// The `PROMPT` value that makes cmd.exe report its working directory (OSC 7): the user's own
/// `base` prompt (default `$P$G`) behind the report, or `None` when `base` already carries an
/// OSC 7 report. cmd.exe passes `PROMPT` on to its children, so it is often set already; other
/// shells ignore it. The env read stays in the adapter, which passes the value in.
pub fn osc7_prompt(base: Option<&str>) -> Option<String> {
    let base = base.unwrap_or("$P$G");
    if base.contains("]7;") {
        return None;
    }
    Some(format!("$E]7;file://localhost/$P$E\\{base}"))
}

/// What the ControlMaster gate answered for a gated start (Stage 2.2c).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateAnswer {
    /// Start as the gate let it through: the spec stays unchanged.
    Run,
    /// Start without claiming the master: the line's single `ControlMaster=auto` becomes `no`.
    Ungated,
    /// Not yet: park the start; the gate's notify continues it.
    Wait,
}

/// What the adapter does after the gate: spawn, or park until the gate answers.
#[derive(Clone, Debug)]
pub enum StartStep {
    /// Spawn this spec now. A start that never went through the gate is a [`GateAnswer::Run`].
    Launch(PtySpec),
    /// Hold the spec (still `Armed`, nothing spawned) for the gate's release, showing `overlay`
    /// in the meantime.
    Park { spec: PtySpec, overlay: String },
}

/// The argv of a start that goes through the gate: only a `BashLc` line the shell splitter
/// accepts can be gated. `None` = start exactly as built, without asking the gate (a login
/// shell, a Windows argv, an unsplittable line).
pub fn gate_argv(spec: &PtySpec) -> Option<Vec<String>> {
    match &spec.command {
        ShellCommand::BashLc(line) => crate::shell::split(line).ok(),
        ShellCommand::LoginShell(_) | ShellCommand::Argv(_) => None,
    }
}

/// The step after the gate answered: `Run` and an ungated start launch (the latter with the
/// single `ControlMaster=auto` rewritten), `Wait` parks the unchanged spec with the waiting
/// overlay naming the connection's destination.
pub fn after_gate(spec: PtySpec, conn: Option<&Value>, a: GateAnswer) -> StartStep {
    match a {
        GateAnswer::Run => StartStep::Launch(spec),
        GateAnswer::Ungated => StartStep::Launch(ungate(spec)),
        GateAnswer::Wait => StartStep::Park {
            spec,
            overlay: waiting_text(conn),
        },
    }
}

/// The `Ungated` rewrite of a spec (Stage 2.2c): a `BashLc` line with exactly one
/// `ControlMaster=auto` becomes `ControlMaster=no`; a login shell, an argv and a line with
/// zero or several occurrences stay as they are.
pub fn ungate(mut spec: PtySpec) -> PtySpec {
    if let ShellCommand::BashLc(line) = &spec.command
        && let Some(ungated) = ungated_line(line)
    {
        spec.command = ShellCommand::BashLc(ungated);
    }
    spec
}

/// The terminal's line for an `Ungated` gate answer (Stage 2.2c): the single
/// occurrence of the text `ControlMaster=auto` becomes `ControlMaster=no` —
/// only when the text occurs exactly once. `None` = leave the line unchanged
/// (zero occurrences: nothing to gate; two or more: the rewrite could target
/// the wrong one, so the start keeps today's semantics).
pub fn ungated_line(line: &str) -> Option<String> {
    (line.matches("ControlMaster=auto").count() == 1)
        .then(|| line.replacen("ControlMaster=auto", "ControlMaster=no", 1))
}

/// The overlay text of a tab waiting at the gate (Stage 2.2d, D3 — G5
/// generalized): the holder may be any login to the same host — another
/// terminal tab or a Files listing — so the text names the destination, not
/// the other side. `user@` only when the entry has a user; the host from
/// `conn` (a start without one waits for an unnamed login).
pub fn waiting_text(conn: Option<&Value>) -> String {
    let field = |k: &str| {
        conn.and_then(|c| c.get(k))
            .map(value_str)
            .filter(|t| !t.is_empty())
    };
    let host = field("host").unwrap_or_default();
    match field("user") {
        Some(user) => format!("Waiting for another login to {user}@{host}…"),
        None => format!("Waiting for another login to {host}…"),
    }
}

/// The [`SessionSpec`] a launched tab starts its state machine with: the title from the
/// request, the entry's startup commands (only when truthy) and `auto_reconnect` (only for a
/// literal `true`), whether the tab carries a connection, the request's reconnect attempt
/// (0 outside `u32`), and `plain_inner` unless this run already started the line plainly.
pub fn session_spec(
    req: &J,
    conn: Option<&Value>,
    plain_inner: Option<String>,
    plain_seen: bool,
) -> SessionSpec {
    let startup = conn
        .and_then(|c| c.get("startup_commands"))
        .filter(|v| truthy(v))
        .map(value_str);
    let auto_reconnect = conn
        .and_then(|c| c.get("auto_reconnect"))
        .is_some_and(|v| matches!(v, Value::Bool(true)));
    SessionSpec {
        title: req
            .get("title")
            .and_then(J::as_str)
            .unwrap_or_default()
            .to_owned(),
        startup_commands: startup,
        auto_reconnect,
        has_connection: conn.is_some(),
        reconnect_attempt: req
            .get("attempt")
            .and_then(J::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        log_path: None,
        plain_inner: plain_inner.filter(|_| !plain_seen),
        watch_login: false,
    }
}
