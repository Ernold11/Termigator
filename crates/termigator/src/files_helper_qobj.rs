//! Stateless parts of the Files area.
//!
//! The one call sites that need the app config (`scp_plan`, `touch_recent`) reach it through the
//! shared [`AppStateHandle`] injected in `initialize` (borrowed only for one call).

use std::path::Path;
use std::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QUrl};
use serde_json::{Value as J, json};
use termigator_core::config::doc::Value;
use termigator_core::config::model::{
    PROTOCOL_SSH, TERMINAL_EMBEDDED, connection_protocol, strip_space, terminal_mode_for_entry,
};
use termigator_core::credentials::apply_credential;
use termigator_core::hosttree::{entry_label, touch_recent};
use termigator_core::proto::scp::build_scp_command;
use termigator_core::proto::ssh::{expand_user, ssh_password_env};
use termigator_core::remote::commander;
use termigator_core::remote::local_copy;

use crate::files_qobj::{credentials, qs, text_json};
use crate::inject::Injected;
use crate::shell_qobj::AppState;
use crate::transfers_qobj::{LOCKED_TEXT, reveal_conn};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type FilesHelper = super::FilesHelperRust;

        /// The one-shot scp of the host menu:
        /// `{cmd, title, mode, env}` for `openInner`, `{error}`, or `{locked, text}`.
        #[qinvokable]
        fn scp_plan(
            self: &FilesHelper,
            entry_json: &QString,
            local: &QString,
            remote: &QString,
            upload: bool,
        ) -> QString;

        /// The row label of an entry (JSON), as in the host list.
        #[qinvokable]
        fn entry_label(self: &FilesHelper, entry_json: &QString) -> QString;

        /// Puts the entry first in "Recent"; not saved.
        #[qinvokable]
        fn touch_recent(self: &FilesHelper, entry_json: &QString);

        /// An entry (JSON) that is an SSH connection.
        #[qinvokable]
        fn is_ssh(self: &FilesHelper, entry_json: &QString) -> bool;

        /// "Save file from" suggestion: the remote file's name, else `download`.
        #[qinvokable]
        fn suggested_name(self: &FilesHelper, remote: &QString) -> QString;

        #[qinvokable]
        fn home_dir(self: &FilesHelper) -> QString;

        /// `os.path.expanduser`.
        #[qinvokable]
        fn expand_user(self: &FilesHelper, path: &QString) -> QString;

        #[qinvokable]
        fn is_dir(self: &FilesHelper, path: &QString) -> bool;

        /// `file:` URL of a local path (Windows: `C:\\dir` -> `file:///C:/dir`), percent-encoded.
        #[qinvokable]
        fn file_url(self: &FilesHelper, path: &QString) -> QString;

        /// The local path of a `file:` URL in this system's spelling; "" for other URLs.
        #[qinvokable]
        fn local_path(self: &FilesHelper, url: &QString) -> QString;

        /// The parent of a local folder (`/` stays).
        #[qinvokable]
        fn parent_dir(self: &FilesHelper, path: &QString) -> QString;

        /// The Commander route of `op` ("copy" / "move") for `items` from `from` to `to`
        /// (JSON sides `{place, key, dir}`): `{error}` or the route JSON.
        #[qinvokable]
        fn commander_route(
            self: &FilesHelper,
            from_json: &QString,
            to_json: &QString,
            op: &QString,
            items_json: &QString,
        ) -> QString;

        /// The Shift+F5 copy-under-a-new-name plan for one item of `side` (JSON `{place,
        /// key, dir}`): `{error}`, `{route: "computer", source, folder, name}` or
        /// `{route: "host", source, target}`.
        #[qinvokable]
        fn commander_copy_as(
            self: &FilesHelper,
            side_json: &QString,
            item_json: &QString,
            new_name: &QString,
        ) -> QString;

        /// Whether a file name has an executable extension that must not open in the default program.
        #[qinvokable]
        fn is_executable_name(self: &FilesHelper, name: &QString) -> bool;

        /// The name-clash question for `names` (JSON array) in `place`; "" without names.
        #[qinvokable]
        fn clash_question(self: &FilesHelper, names_json: &QString, place: &QString) -> QString;

        /// The host entry (JSON) for "Open terminal here": `entry_json` with the folder's
        /// quoted `cd --` in `startup_commands`; "" for a non-object entry.
        #[qinvokable]
        fn terminal_entry(self: &FilesHelper, entry_json: &QString, folder: &QString) -> QString;

        /// A byte count as the Size column shows it ("6 B", "1.5 K").
        #[qinvokable]
        fn human_size(self: &FilesHelper, bytes: i64) -> QString;

        /// The Files / Commander context menu's shortcuts from the canonical action table:
        /// JSON `[{id, files, commander}]` (FileMenuCheck.qml compares FileMenu.qml with it).
        #[qinvokable]
        fn files_menu_shortcuts(self: &FilesHelper) -> QString;
    }

    impl cxx_qt::Initialize for FilesHelper {}
}

#[derive(Default)]
pub struct FilesHelperRust {
    /// The handed-over application state, shared with the shell (injected in `initialize`):
    /// exactly the config `AppController` reads and QML saves with `controller.persist()`.
    deps: Injected,
}

/// Qt hands out `C:/dir` on Windows; the rest of the app (and the user) spells it `C:\\dir`.
fn native_separators(p: &str) -> String {
    if cfg!(windows) {
        p.replace('/', "\\")
    } else {
        p.to_owned()
    }
}

/// Appended to the scp line in an external terminal, which would close before the output
/// can be read.
const PAUSE: &str = "; printf '\\n[scp finished — press Enter to close]'; read -r _";

fn parse(invokable: &str, json: &QString) -> Value {
    crate::qml_json::value(invokable, &json.to_string())
        .map(|j| Value::from_json(&j))
        .unwrap_or(Value::Null)
}

pub fn scp_plan_json(cfg: &Value, entry: &Value, local: &str, remote: &str, upload: bool) -> J {
    if !matches!(entry, Value::Map(_)) || connection_protocol(entry) != PROTOCOL_SSH {
        return json!({});
    }
    let conn = apply_credential(entry, credentials(cfg));
    let mut cmd = match build_scp_command(&conn, local, remote.trim(), upload) {
        Ok(c) => c,
        Err(e) => return json!({"error": e}),
    };
    let mode = terminal_mode_for_entry(Some(entry), cfg);
    if mode != TERMINAL_EMBEDDED {
        cmd.push_str(PAUSE);
    }
    let revealed = match reveal_conn(cfg, &conn) {
        Ok(r) => r,
        // Locked: the panel asks for the master password and tries again; else the reason.
        Err(e) if e == LOCKED_TEXT => return json!({"locked": true, "text": e}),
        Err(e) => return json!({"error": e}),
    };
    let env: serde_json::Map<String, J> = ssh_password_env(&revealed)
        .unwrap_or_default()
        .into_iter()
        // shortcut: the password leaves zeroizing memory for QML here, upgrade with panes env_json.
        .map(|(k, v)| {
            (
                k,
                J::String(String::from_utf8_lossy(v.expose()).into_owned()),
            )
        })
        .collect();
    json!({
        "cmd": cmd,
        "title": format!("scp {} {}", if upload { "→" } else { "←" }, entry_label(entry)),
        "mode": mode,
        "env": env,
    })
}

impl cxx_qt::Initialize for qobject::FilesHelper {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the helper: the same state `AppController` reads
        // and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        self.as_mut().rust_mut().deps = Injected::from_root();
    }
}

impl FilesHelperRust {
    /// Runs `f` with the injected shared state (the config `AppController` persists). The
    /// borrow is held only inside `f` — no Qt call, signal emission or reentrant invokable
    /// happens while it is held (a violation panics on the `try_borrow_mut` guard); Qt work
    /// follows after it ends.
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = self.deps.state("FilesHelper");
        f(&mut app)
    }
}

impl qobject::FilesHelper {
    fn scp_plan(
        &self,
        entry_json: &QString,
        local: &QString,
        remote: &QString,
        upload: bool,
    ) -> QString {
        let entry = parse("scp_plan", entry_json);
        // The borrow spans the vault read in `reveal_conn` (`vault::session_key()`), but that
        // touches core-global vault state, not the borrowed config, and calls no Qt or state
        // borrow back — the borrow ends before QML sees the plan.
        let plan = self.with_state(|app| {
            scp_plan_json(
                &app.cfg,
                &entry,
                &local.to_string(),
                &remote.to_string(),
                upload,
            )
        });
        text_json(&plan)
    }

    fn entry_label(&self, entry_json: &QString) -> QString {
        qs(&entry_label(&parse("entry_label", entry_json)))
    }

    fn touch_recent(&self, entry_json: &QString) {
        let entry = parse("touch_recent", entry_json);
        // An in-place mutation of the shared config; saved by the caller's `persist()`.
        self.with_state(|app| touch_recent(&mut app.cfg, &entry));
    }

    fn is_ssh(&self, entry_json: &QString) -> bool {
        let entry = parse("is_ssh", entry_json);
        matches!(entry, Value::Map(_)) && connection_protocol(&entry) == PROTOCOL_SSH
    }

    fn terminal_entry(&self, entry_json: &QString, folder: &QString) -> QString {
        let entry = parse("terminal_entry", entry_json);
        if !matches!(entry, Value::Map(_)) {
            return QString::default();
        }
        match termigator_core::hosts::terminal_entry(&entry, &folder.to_string()) {
            Ok(out) => text_json(&out.to_json()),
            Err(e) => text_json(&json!({ "error": e })),
        }
    }

    fn suggested_name(&self, remote: &QString) -> QString {
        let text = remote.to_string();
        let trimmed = strip_space(&text).trim_end_matches('/');
        let base = trimmed.rsplit('/').next().unwrap_or_default();
        qs(if base.is_empty() { "download" } else { base })
    }

    fn home_dir(&self) -> QString {
        qs(&std::env::home_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "/".to_owned()))
    }

    fn expand_user(&self, path: &QString) -> QString {
        qs(&expand_user(
            &path.to_string(),
            termigator_core::platform::home_text().as_deref(),
        ))
    }

    fn is_dir(&self, path: &QString) -> bool {
        Path::new(&path.to_string()).is_dir()
    }

    fn file_url(&self, path: &QString) -> QString {
        let url = QUrl::from_local_file(path);
        qs(&String::from_utf8_lossy(url.to_encoded().as_slice()))
    }

    fn local_path(&self, url: &QString) -> QString {
        let p = QUrl::from(url).to_local_file().map(|p| p.to_string());
        qs(&native_separators(&p.unwrap_or_default()))
    }

    fn parent_dir(&self, path: &QString) -> QString {
        let text = path.to_string();
        let trimmed = text.trim_end_matches('/');
        // A root has no parent: `/` and, on Windows, `C:\` stay where they are.
        let root = if trimmed.is_empty() { "/" } else { trimmed };
        qs(Path::new(trimmed)
            .parent()
            .and_then(Path::to_str)
            .filter(|p| !p.is_empty())
            .unwrap_or(root))
    }

    fn commander_route(
        &self,
        from_json: &QString,
        to_json: &QString,
        op: &QString,
        items_json: &QString,
    ) -> QString {
        let from_text = from_json.to_string();
        let to_text = to_json.to_string();
        let items_text = items_json.to_string();
        let result = (|| -> Result<serde_json::Value, String> {
            let from = commander_side("from", &from_text)?;
            let to = commander_side("to", &to_text)?;
            let op = match op.to_string().as_str() {
                "copy" => commander::Op::Copy,
                "move" => commander::Op::Move,
                other => return Err(format!("Unknown operation: {other}")),
            };
            let items = commander_items(&items_text)?;
            let route = commander::route(&from, &to, op, &items)?;
            commander_route_json(route)
        })();
        text_json(&match result {
            Ok(v) => v,
            Err(e) => json!({ "error": e }),
        })
    }

    fn commander_copy_as(
        &self,
        side_json: &QString,
        item_json: &QString,
        new_name: &QString,
    ) -> QString {
        let side_text = side_json.to_string();
        let item_text = item_json.to_string();
        let new_name = new_name.to_string();
        let result = (|| -> Result<serde_json::Value, String> {
            let side = commander_side("side", &side_text)?;
            let value = commander_json("commander_copy_as", "item", &item_text)?;
            let item = commander_item(&value)?;
            match commander::copy_as(&side, &item, new_name.as_bytes())? {
                commander::CopyAs::Computer {
                    source,
                    folder,
                    name,
                } => {
                    let text = |p: &Path| p.to_str().map(str::to_owned);
                    Ok(json!({
                        "route": "computer",
                        "source": text(&source).ok_or_else(|| NON_UTF8_TEXT.to_owned())?,
                        "folder": text(&folder).ok_or_else(|| NON_UTF8_TEXT.to_owned())?,
                        "name": name
                            .to_str()
                            .map(str::to_owned)
                            .ok_or_else(|| NON_UTF8_TEXT.to_owned())?,
                    }))
                }
                commander::CopyAs::Host { source, target } => Ok(json!({
                    "route": "host",
                    "source": std::str::from_utf8(&source)
                        .map_err(|_| NON_UTF8_TEXT.to_owned())?,
                    "target": std::str::from_utf8(&target)
                        .map_err(|_| NON_UTF8_TEXT.to_owned())?,
                })),
            }
        })();
        text_json(&match result {
            Ok(v) => v,
            Err(e) => json!({ "error": e }),
        })
    }

    fn is_executable_name(&self, name: &QString) -> bool {
        termigator_core::remote::files::is_executable_name(name.to_string().as_bytes())
    }

    fn files_menu_shortcuts(&self) -> QString {
        qs(&termigator_core::actions::files_menu_shortcuts())
    }

    fn human_size(&self, bytes: i64) -> QString {
        qs(&termigator_core::remote::listing::human_size(bytes))
    }

    fn clash_question(&self, names_json: &QString, place: &QString) -> QString {
        let text = names_json.to_string();
        let names: Vec<String> =
            crate::qml_json::logged("clash_question", &text, serde_json::from_str(&text))
                .unwrap_or_default();
        if names.is_empty() {
            return QString::default();
        }
        qs(&termigator_core::remote::files::clash_question(
            &names,
            &place.to_string(),
        ))
    }
}

const NON_UTF8_TEXT: &str = "This path is not valid UTF-8 and cannot be transferred.";

fn commander_json(invokable: &str, label: &str, text: &str) -> Result<serde_json::Value, String> {
    crate::qml_json::value(invokable, text).ok_or_else(|| format!("Invalid {label}."))
}

fn commander_side(label: &str, text: &str) -> Result<commander::Side, String> {
    let value = commander_json("commander_route", label, text)?;
    let place = match value.get("place").and_then(serde_json::Value::as_str) {
        Some("computer") => commander::Place::Computer,
        Some("host") => commander::Place::Host {
            key: value
                .get("key")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        Some(other) => return Err(format!("Unknown place: {other}")),
        None => return Err(format!("Invalid {label} place.")),
    };
    let dir = value
        .get("dir")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("Invalid {label} folder."))?;
    Ok(commander::Side {
        place,
        dir: dir.as_bytes().to_vec(),
    })
}

fn commander_items(text: &str) -> Result<Vec<commander::Item>, String> {
    let value = commander_json("commander_route", "items", text)?;
    let items = value
        .as_array()
        .ok_or_else(|| "Invalid items.".to_owned())?;
    items.iter().map(commander_item).collect()
}

fn commander_item(item: &serde_json::Value) -> Result<commander::Item, String> {
    if item.get("lossyName").and_then(serde_json::Value::as_bool) == Some(true) {
        return Err("This file name is not valid UTF-8.".to_owned());
    }
    let name = item
        .get("name")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "Invalid item name.".to_owned())?;
    let is_dir = item
        .get("isDir")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| "Invalid item folder flag.".to_owned())?;
    Ok(commander::Item {
        name: name.as_bytes().to_vec(),
        is_dir,
    })
}

fn commander_route_json(route: commander::Route) -> Result<serde_json::Value, String> {
    match route {
        commander::Route::OnComputer {
            operation,
            sources,
            target,
        } => {
            let sources: Vec<String> = sources
                .iter()
                .map(|p| {
                    p.to_str()
                        .map(str::to_owned)
                        .ok_or_else(|| NON_UTF8_TEXT.to_owned())
                })
                .collect::<Result<_, _>>()?;
            let target = target
                .to_str()
                .ok_or_else(|| NON_UTF8_TEXT.to_owned())?
                .to_owned();
            Ok(json!({
                "route": "computer",
                "operation": match operation {
                    local_copy::Operation::Copy => "copy",
                    local_copy::Operation::Move => "move",
                },
                "sources": sources,
                "target": target,
            }))
        }
        commander::Route::Upload { moving, steps } => commander_steps_json("upload", moving, steps),
        commander::Route::Download { moving, steps } => {
            commander_steps_json("download", moving, steps)
        }
        commander::Route::Relay { moving, steps } => commander_steps_json("relay", moving, steps),
        commander::Route::OnHost {
            moving,
            sources,
            target,
        } => {
            let mut out = Vec::with_capacity(sources.len());
            for source in sources {
                out.push(
                    std::str::from_utf8(&source)
                        .map_err(|_| NON_UTF8_TEXT.to_owned())?
                        .to_owned(),
                );
            }
            let target = std::str::from_utf8(&target)
                .map_err(|_| NON_UTF8_TEXT.to_owned())?
                .to_owned();
            Ok(json!({
                "route": "host",
                "moving": moving,
                "sources": out,
                "target": target,
            }))
        }
    }
}

fn commander_steps_json(
    route: &str,
    moving: bool,
    steps: Vec<commander::Step>,
) -> Result<serde_json::Value, String> {
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        let source = std::str::from_utf8(&step.source)
            .map_err(|_| NON_UTF8_TEXT.to_owned())?
            .to_owned();
        let target = std::str::from_utf8(&step.target)
            .map_err(|_| NON_UTF8_TEXT.to_owned())?
            .to_owned();
        out.push(json!({ "source": source, "target": target, "isDir": step.is_dir }));
    }
    Ok(json!({ "route": route, "moving": moving, "steps": out }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commander_routes_keep_windows_host_paths_and_reject_invalid_items() {
        let from = commander_side(
            "source",
            r#"{"place":"host","key":"win","dir":"C:\\source"}"#,
        )
        .expect("Windows source");
        let to = commander_side(
            "target",
            r#"{"place":"host","key":"win","dir":"C:\\target"}"#,
        )
        .expect("Windows target");
        let files = commander_items(r#"[{"name":"résumé.txt","isDir":false}]"#).expect("files");
        let route = commander::route(&from, &to, commander::Op::Move, &files).expect("move route");
        assert_eq!(
            commander_route_json(route).expect("QML route"),
            json!({"route":"host","moving":true,"sources":[r"C:\source/résumé.txt"],"target":r"C:\target"})
        );
        assert_eq!(commander_items("{}"), Err("Invalid items.".to_owned()));
        assert_eq!(
            commander_items("[{}]"),
            Err("Invalid item name.".to_owned())
        );
        assert_eq!(
            commander_items(r#"[{"name":"one","isDir":"no"}]"#),
            Err("Invalid item folder flag.".to_owned())
        );
        for (text, error) in [
            ("{", "Invalid target."),
            ("{}", "Invalid target place."),
            (r#"{"place":"other"}"#, "Unknown place: other"),
            (r#"{"place":"computer"}"#, "Invalid target folder."),
        ] {
            assert_eq!(commander_side("target", text), Err(error.to_owned()));
        }
    }

    #[test]
    fn commander_refuses_lossy_names_but_accepts_the_replacement_character() {
        let item = r#"{"name":"bad�.txt","isDir":false,"lossyName":true}"#;
        assert_eq!(
            commander_items(&format!("[{item}]")),
            Err("This file name is not valid UTF-8.".to_owned()),
        );
        let literal = item.replace("true", "false");
        assert_eq!(
            commander_items(&format!("[{literal}]")).expect("literal file name")[0].name,
            "bad�.txt".as_bytes(),
        );
    }

    #[test]
    fn commander_refuses_to_change_transfer_paths_lossily_for_qml() {
        let invalid = vec![0xff];
        for (source, target) in [
            (invalid.clone(), b"/destination".to_vec()),
            (b"/source".to_vec(), invalid),
        ] {
            let route = commander::Route::Download {
                moving: false,
                steps: vec![commander::Step {
                    source: source.clone(),
                    target: target.clone(),
                    is_dir: false,
                }],
            };
            assert_eq!(commander_route_json(route), Err(NON_UTF8_TEXT.to_owned()));
            let route = commander::Route::OnHost {
                moving: false,
                sources: vec![source],
                target,
            };
            assert_eq!(commander_route_json(route), Err(NON_UTF8_TEXT.to_owned()));
        }
    }
}
