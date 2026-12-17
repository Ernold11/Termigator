//! The panel's operations that are not browsing: transfers, remote file operations, the
//! bookmarks, drag and drop, edit in place and the remembered settings (columns, two panes,
//! the terminal-user probe, the local folder), plus the window close.

use std::path::PathBuf;
use std::pin::Pin;
use std::time::SystemTime;

use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;
use serde_json::{Value as J, json};
use termigator_core::config::doc::Value;
use termigator_core::remote::listing::{
    RemoteEntry, display_name, edit_cache_path, host_key, human_size, mode_bits, remote_join,
};
use termigator_core::remote::panel::{self, Row, file_fingerprint, local_drop_paths, parse_drag};

use super::helpers::{delete_question_text, int_list, qs, set_in, slot, string_list, text_json};
use super::qobject;

impl qobject::FilesCore {
    // ---- transfers

    pub(super) fn download_entry(mut self: Pin<&mut Self>, row: i32, local: &QString) {
        let local = local.to_string();
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, _| svc.download_entry(row, &local));
        self.as_mut().apply(fx);
    }

    pub(super) fn download_clashes(&self, rows_json: &QString, target: &QString) -> QString {
        let target = target.to_string();
        let rows = int_list("download_clashes", rows_json);
        qs(&self
            .service
            .download_clashes(&rows, &target, |p| std::fs::symlink_metadata(p).is_ok()))
    }

    pub(super) fn download_into(
        mut self: Pin<&mut Self>,
        rows_json: &QString,
        target: &QString,
        skip_clashes: bool,
    ) {
        let rows = int_list("download_into", rows_json);
        let target = target.to_string();
        let fx = self.as_mut().rust_mut().with_service(|svc, _| {
            svc.download_into(&rows, &target, skip_clashes, |p| {
                std::fs::symlink_metadata(p).is_ok()
            })
        });
        self.as_mut().apply(fx);
    }

    pub(super) fn upload_clashes(&self, paths_json: &QString, target_row: i32) -> QString {
        let paths = string_list("upload_clashes", paths_json);
        qs(&self.service.upload_clashes(&paths, target_row))
    }

    pub(super) fn upload_paths(
        mut self: Pin<&mut Self>,
        paths_json: &QString,
        target_row: i32,
        skip_clashes: bool,
    ) {
        let paths = string_list("upload_paths", paths_json);
        let fx = self.as_mut().rust_mut().with_service(|svc, ctx| {
            svc.upload_paths(ctx, paths, target_row, skip_clashes, |p| p.is_dir())
        });
        self.as_mut().apply(fx);
    }

    pub(super) fn upload_checked(mut self: Pin<&mut Self>, skip_clashes: bool) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, _| svc.upload_checked(skip_clashes, |p| p.is_dir()));
        self.as_mut().apply(fx);
    }

    // ---- remote file operations

    pub(super) fn mkdir(mut self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.mkdir(ctx, &name));
        self.as_mut().apply(fx);
    }

    pub(super) fn rename(mut self: Pin<&mut Self>, row: i32, new_name: &QString) {
        let new_name = new_name.to_string();
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.rename(ctx, row, &new_name));
        self.as_mut().apply(fx);
    }

    pub(super) fn delete_question(&self, rows_json: &QString) -> QString {
        let entries = self.entries_of(&int_list("delete_question", rows_json));
        let refs: Vec<&RemoteEntry> = entries.iter().collect();
        qs(&if refs.is_empty() {
            String::new()
        } else {
            delete_question_text(&refs)
        })
    }

    pub(super) fn delete_rows(mut self: Pin<&mut Self>, rows_json: &QString) {
        let rows = int_list("delete_rows", rows_json);
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.delete_rows(ctx, &rows));
        self.as_mut().apply(fx);
    }

    pub(super) fn permissions_info(&self, rows_json: &QString) -> QString {
        let entries = self.entries_of(&int_list("permissions_info", rows_json));
        let Some(first) = entries.first() else {
            return qs("{}");
        };
        let what = if let [e] = entries.as_slice() {
            display_name(&e.name)
        } else {
            format!("{} items", entries.len())
        };
        text_json(&json!({
            "what": what,
            "mode": mode_bits(&first.mode),
            "anyDir": entries.iter().any(|e| e.is_dir),
        }))
    }

    pub(super) fn chmod(mut self: Pin<&mut Self>, rows_json: &QString, mode: i32, recursive: bool) {
        let rows = int_list("chmod", rows_json);
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.chmod(ctx, &rows, mode, recursive));
        self.as_mut().apply(fx);
    }

    pub(super) fn copy_path(&self, row: i32) -> QString {
        usize::try_from(row)
            .ok()
            .and_then(|r| self.entry_at(r))
            .map_or_else(QString::default, |e| {
                qs(&display_name(&remote_join(self.service.cwd(), &e.name)))
            })
    }

    // ---- bookmarks

    pub(super) fn bookmark_state(&self) -> QString {
        let Some(key) = self.service.host_key() else {
            return text_json(&json!({"marks": [], "canAdd": false, "canRemove": false}));
        };
        let marks = self.with_store(|s| panel::bookmarks(s, key));
        let cwd = self.service.cwd();
        text_json(&json!({
            "marks": marks.iter().map(|m| display_name(m)).collect::<Vec<_>>(),
            "canAdd": !cwd.is_empty() && !marks.iter().any(|m| m == cwd),
            "canRemove": marks.iter().any(|m| m == cwd),
        }))
    }

    pub(super) fn add_bookmark(mut self: Pin<&mut Self>) {
        let Some(key) = self.service.host_key().map(str::to_owned) else {
            return;
        };
        let cwd = self.service.cwd().to_vec();
        if self.with_store(|s| panel::add_bookmark(s, &key, &cwd)) {
            self.as_mut().persist_requested();
        }
    }

    pub(super) fn remove_bookmark(mut self: Pin<&mut Self>) {
        let Some(key) = self.service.host_key().map(str::to_owned) else {
            return;
        };
        let cwd = self.service.cwd().to_vec();
        if self.with_store(|s| panel::remove_bookmark(s, &key, &cwd)) {
            self.as_mut().persist_requested();
        }
    }

    // ---- drag and drop

    pub(super) fn drag_payload(&self, rows_json: &QString) -> QString {
        let entries = self.entries_of(&int_list("drag_payload", rows_json));
        let refs: Vec<&RemoteEntry> = entries.iter().collect();
        qs(&String::from_utf8_lossy(&self.service.encode_drag(&refs)))
    }

    pub(super) fn drop_rows(&self, payload: &QString) -> QString {
        let Some(p) = parse_drag(payload.to_string().as_bytes()) else {
            return text_json(&json!({"error": panel::DROP_STALE_MSG}));
        };
        match self.service.resolve_drop(&p) {
            Err(msg) => text_json(&json!({"error": msg})),
            Ok(entries) => {
                let rows: Vec<usize> = self
                    .service
                    .rows()
                    .iter()
                    .enumerate()
                    .filter_map(|(r, row)| match row {
                        Row::Entry(i) => self
                            .service
                            .entries()
                            .get(*i)
                            .filter(|e| entries.contains(e))
                            .map(|_| r),
                        Row::Up => None,
                    })
                    .collect();
                text_json(&json!({"rows": rows}))
            }
        }
    }

    pub(super) fn local_drop_paths(&self, urls_json: &QString) -> QString {
        let urls = string_list("local_drop_paths", urls_json);
        let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
        let paths: Vec<String> = local_drop_paths(&refs, |p| p.exists())
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        text_json(&json!(paths))
    }

    // ---- edit in place

    pub(super) fn edit_entry(mut self: Pin<&mut Self>, row: i32) {
        let Some(e) = usize::try_from(row)
            .ok()
            .and_then(|r| self.service.entry_at(r))
            .cloned()
        else {
            return;
        };
        let Some(conn) = self.service.conn().cloned() else {
            return;
        };
        if e.is_dir {
            return;
        }
        let remote = remote_join(self.service.cwd(), &e.name);
        let local = edit_cache_path(&conn, &remote, None);
        // Only when missing: on Windows each call runs icacls on the GUI thread.
        if let Some(dir) = local.parent()
            && !dir.is_dir()
            && let Err(err) = termigator_core::platform::private_dir_create(dir, true)
        // copies of server files: private to the user
        {
            self.say(&format!("Could not create {}: {err}", dir.display()));
            return;
        }
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, _| svc.edit_entry(row, local));
        self.as_mut().apply(fx);
    }

    pub(super) fn transfer_finished(mut self: Pin<&mut Self>, job_json: &QString) {
        let Some(j) = crate::qml_json::value("transfer_finished", &job_json.to_string()) else {
            return;
        };
        let now = u64::try_from(self.clock.elapsed().as_millis()).unwrap_or(u64::MAX);
        let fx = self.as_mut().rust_mut().with_service(|svc, ctx| {
            svc.transfer_finished(ctx, &j, now, file_fingerprint, |p| {
                std::fs::metadata(p)
                    .ok()
                    .and_then(|m| Some((m.modified().ok()?, m.len())))
            })
        });
        self.as_mut().apply(fx);
    }

    /// shortcut: the working copies are polled by size + mtime, not a
    /// file-system watcher; the 700 ms debounce and the fingerprint are core's.
    pub(super) fn poll_edits(mut self: Pin<&mut Self>) {
        let now = u64::try_from(self.clock.elapsed().as_millis()).unwrap_or(u64::MAX);
        // The observed (mtime, size) of every open working copy, in the service's order.
        let observed: Vec<(PathBuf, Option<(SystemTime, u64)>)> = self
            .service
            .edit_paths()
            .into_iter()
            .map(|p| {
                let meta = std::fs::metadata(&p)
                    .ok()
                    .and_then(|m| Some((m.modified().ok()?, m.len())));
                (p, meta)
            })
            .collect();
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.poll_edits(ctx, now, &observed, file_fingerprint));
        self.as_mut().apply(fx);
    }

    pub(super) fn edit_overwrite(mut self: Pin<&mut Self>, local: &QString) {
        let local = PathBuf::from(local.to_string());
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, _| svc.edit_overwrite(local));
        self.as_mut().apply(fx);
    }

    // ---- remembered settings

    pub(super) fn shown_columns(&self) -> QString {
        let launch = self.launch_section();
        let shown: Vec<String> = match launch.get("files_columns") {
            Some(Value::Seq(items)) => items
                .iter()
                .map(termigator_core::config::model::value_str)
                .collect(),
            _ => Vec::new(),
        };
        text_json(&json!(shown))
    }

    pub(super) fn set_column(self: Pin<&mut Self>, key: &QString, on: bool) {
        let key = key.to_string();
        self.with_state(|app| {
            let launch = slot(&mut app.cfg, "launch");
            let mut shown: Vec<Value> = match launch.get("files_columns") {
                Some(Value::Seq(items)) => items
                    .iter()
                    .filter(|v| !matches!(v, Value::Str(s) if *s == key))
                    .cloned()
                    .collect(),
                _ => Vec::new(),
            };
            if on {
                shown.push(Value::Str(key));
            }
            set_in(launch, "files_columns", Value::Seq(shown));
        });
    }

    pub(super) fn column_widths(&self) -> QString {
        let launch = self.launch_section();
        let widths: serde_json::Map<String, J> = match launch.get("files_column_widths") {
            Some(Value::Map(pairs)) => pairs
                .iter()
                .filter_map(|(k, v)| match (k, v) {
                    (Value::Str(k), Value::Int(w)) => Some((k.clone(), json!(w))),
                    _ => None,
                })
                .collect(),
            _ => Default::default(),
        };
        text_json(&J::Object(widths))
    }

    pub(super) fn set_column_width(mut self: Pin<&mut Self>, key: &QString, width: i32) {
        let key = key.to_string();
        self.with_state(|app| {
            let widths = slot(slot(&mut app.cfg, "launch"), "files_column_widths");
            set_in(widths, &key, Value::Int(i64::from(width)));
        });
        self.as_mut().persist_requested();
    }

    pub(super) fn column_texts(&self, column: i32) -> QString {
        let mut texts: Vec<String> = self
            .service
            .entries()
            .iter()
            .map(|e| match column {
                0 => display_name(&e.name),
                1 if e.is_dir => String::new(),
                1 => human_size(e.size),
                2 => e.mtime.clone(),
                3 => e.mode.clone(),
                4 => e.owner.clone(),
                _ => String::new(),
            })
            .collect();
        texts.sort_by_key(|t| std::cmp::Reverse(t.chars().count()));
        texts.dedup();
        texts.truncate(6);
        text_json(&json!(texts))
    }

    pub(super) fn reset_column_widths(mut self: Pin<&mut Self>) {
        self.with_state(|app| {
            set_in(
                slot(&mut app.cfg, "launch"),
                "files_column_widths",
                Value::Map(Vec::new()),
            );
        });
        self.as_mut().persist_requested();
    }

    pub(super) fn two_pane(&self, key: &QString) -> bool {
        let key = key.to_string();
        self.launch_section()
            .get(&key)
            .is_some_and(termigator_core::config::model::truthy)
    }

    pub(super) fn set_two_pane(mut self: Pin<&mut Self>, key: &QString, on: bool) {
        let key = key.to_string();
        let changed = self.with_state(|app| {
            let launch = slot(&mut app.cfg, "launch");
            let was = launch
                .get(&key)
                .is_some_and(termigator_core::config::model::truthy);
            set_in(launch, &key, Value::Bool(on));
            was != on
        });
        if changed {
            self.as_mut().persist_requested();
        }
    }

    pub(super) fn probe_terminal_user(mut self: Pin<&mut Self>, pid: i32) -> bool {
        let Ok(pid) = u32::try_from(pid) else {
            return false;
        };
        if pid == 0 || self.service.is_windows() {
            return false;
        }
        let Some(conn) = self.service.conn().cloned() else {
            return false;
        };
        let host = host_key(&conn);
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.probe_terminal_user(ctx, &conn, pid, &host));
        self.as_mut().apply(fx);
        true
    }

    pub(super) fn user_switch_mode(&self) -> QString {
        let launch = self.launch_section();
        let mode = launch
            .get("files_user_switch")
            .map(termigator_core::config::model::value_str)
            .unwrap_or_default();
        qs(match mode.as_str() {
            "always" | "off" => &mode,
            _ => "ask",
        })
    }

    pub(super) fn local_dir(&self) -> QString {
        let launch = self.launch_section();
        qs(&launch
            .get("files_local_dir")
            .map(termigator_core::config::model::value_str)
            .unwrap_or_default())
    }

    pub(super) fn set_local_dir(&self, path: &QString) {
        let path = path.to_string();
        self.with_state(|app| {
            set_in(
                slot(&mut app.cfg, "launch"),
                "files_local_dir",
                Value::Str(path),
            )
        });
    }

    pub(super) fn binding_json(&self) -> QString {
        match self.service.binding() {
            Some(b) => text_json(&json!({
                "conn": b.conn.to_json(),
                "label": self.host_label(),
                "cwd": display_name(self.service.cwd()),
            })),
            None => QString::default(),
        }
    }

    pub(super) fn shutdown(mut self: Pin<&mut Self>) {
        // Cancellation order: the Supervisor hears about the cancel first, then the process
        // group is signalled. `exited()` comes later, from the worker, once it holds the
        // real outcome — a cancel alone is never reported as an exit.
        let supervisor = self.deps.supervisor("FilesCore").clone();
        for (_, (cancel, attempt)) in self.as_mut().rust_mut().pending.drain() {
            if let Some(attempt) = attempt {
                supervisor.cancelled(attempt);
            }
            cancel.cancel();
        }
        self.as_mut().rust_mut().service.forget_all_commands();
        // Gate-held starts (Stage 2.2c) never spawned: their attempts are withdrawn, so
        // the gate lets them go (and forgets the notify with the owner entry).
        for (_, gated) in self.as_mut().rust_mut().gated.drain() {
            supervisor.withdrawn(gated.attempt);
        }
        // A shell start parked at the gate (Stage 2.1g, U4): the same — withdrawn,
        // and its env (with the secrets) wiped.
        self.abandon_gated_user_shell();
    }
}
