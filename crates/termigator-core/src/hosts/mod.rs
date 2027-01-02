//! The host list service over [`crate::hosttree`]: the list state (`HostListModel`'s rows,
//! tree state, filter, clipboard) and the logic of every invokable, without Qt.
//! `hosttree` stays the tree algebra on the config; `hosts` is the list service built on it.
//! The adapter (`termigator/src/sidebar_qobj.rs`) converts the Qt types, drives the model
//! protocol and keeps only what needs Qt (the role table, theme icons, the probe thread).

use std::collections::BTreeSet;
use std::time::Duration;

use crate::bulk::{ICON_CHOICES, apply_bulk};
use crate::config::doc::Value;
use crate::config::environments;
use crate::config::groups::{group_path_ancestors, normalize_group_path};
use crate::config::model::{
    PROTOCOL_RDP, PROTOCOL_SERIAL, PROTOCOL_SSH, PROTOCOL_TELNET, PROTOCOL_VNC,
    connection_protocol, section, strip_space, terminal_mode_for_entry, truthy, value_int,
    value_str,
};
use crate::connectivity::DEFAULT_TIMEOUT;
use crate::credentials::apply_credential;
use crate::hosttree::{
    self, Clip, ClipItem, DropAction, EntryKind, EntryRef, Hooks, Icon, Row, SortMode, TreeState,
    Zone, entry_label, group_of,
};

/// The adapter's role table maps the row kinds, so the service hands the enum over.
pub use crate::hosttree::RowKind;
use crate::proc::tunnel::free_local_port;
use crate::proto::ssh::{Env, quote_repr};
use crate::proto::{gateway, nettools, rdp, serial, ssh, telnet, vnc};
use serde_json::json;

pub mod editor;
mod entries;
mod icons;
mod rows;

pub use entries::*;
pub use icons::*;
pub use rows::*;

#[cfg(test)]
mod tests;

/// A built row with what the delegate shows.
#[derive(Debug, Clone, PartialEq)]
pub struct RowView {
    pub row: Row,
    pub icon: String,
    /// Badge colour, glyph and logo *path* of a distro icon (the adapter turns the path
    /// into the `file:` URL Qt wants).
    pub distro: Option<(String, String, String)>,
    pub tooltip: String,
    /// The entry's environment id, its display name and its colour.
    pub environment: String,
    pub environment_name: String,
    pub environment_color: String,
    /// The environment comes from a folder above, not from the row itself.
    pub environment_inherited: bool,
}

/// What `HostList::rebuild` tells the adapter.
#[derive(Debug)]
pub struct Rebuilt {
    /// New views to `install` under a model reset; `None` = the same rows as before
    /// (keep the delegates, the scroll position and the selection).
    pub views: Option<Vec<RowView>>,
    /// The status line.
    pub status: String,
    /// The empty-list hint (`""` = hidden).
    pub hint: String,
}

/// The list state and the logic of every `HostListModel` invokable, with plain types: the
/// config is a parameter (the app's shared state owns it), rows are `usize` / slices,
/// kinds are `&str`, results are [`Outcome`] / JSON /
/// `String` / `Vec<…>` / `i32` with today's `-1` meanings.
#[derive(Default)]
pub struct HostList {
    views: Vec<RowView>,
    state: TreeState,
    /// The remembered open folders and Recent were read from the config (first rebuild).
    folders_restored: bool,
    filter: String,
    /// Folders collapsed by hand while a search is active (not remembered).
    filter_collapsed: BTreeSet<String>,
    /// Copy / Cut of the tree (Ctrl+C / Ctrl+X), in memory only.
    clip: Clip,
    /// The launch errors a search found, with the config they came from: the next key of the
    /// same search reuses them. Dropped when the search box is emptied (a new search sees a
    /// client installed meanwhile) or the config changes.
    launch_errors: Option<(Value, rows::LaunchErrors)>,
    workload_names: rows::WorkloadNames,
}

/// The adapter's role mapping needs the row's kind name (`"connection"`, …).
pub fn kind_name(kind: RowKind) -> &'static str {
    match kind {
        RowKind::Recent => "recent",
        RowKind::Group => "group",
        RowKind::Connection => "connection",
        RowKind::Favorite => "favorite",
    }
}

/// The entry at the adapter's kind string (`"connection"` / `"favorite"`) and index.
fn entry_ref(kind: &str, index: i32) -> Option<EntryRef> {
    Some(EntryRef {
        kind: EntryKind::parse(kind)?,
        index: usize::try_from(index).ok()?,
    })
}

/// The folder a paste or a new folder at `row` goes into: a folder row itself, else the
/// folder of the entry (also for one shown under Recent).
fn row_folder(cfg: &Value, row: &Row) -> String {
    match row.kind {
        RowKind::Group => row.path.clone(),
        RowKind::Recent => String::new(),
        _ => row
            .entry()
            .and_then(|e| entries::entry_at(cfg, e))
            .map(group_of)
            .unwrap_or_default(),
    }
}

/// The status-bar line after Copy / Cut.
fn clip_notice(clip: &Clip) -> Option<String> {
    let what = match clip.items.as_slice() {
        [] => return None,
        [ClipItem::Folder(f)] => format!("the folder “{f}”"),
        [ClipItem::Entry { value, .. }] => format!("“{}”", entry_label(value)),
        many => format!("{} items", many.len()),
    };
    Some(if clip.cut {
        format!("Cut {what}: Ctrl+V moves it into the selected folder, Esc cancels.")
    } else {
        format!("Copied {what}: Ctrl+V pastes a copy into the selected folder.")
    })
}

/// [`hosttree::with_folders_kept`]: a folder the change empties stays, unless it is
/// (inside) `removed`, the folder the change renames, moves or deletes.
fn keeping_folders<R>(
    cfg: &mut Value,
    removed: Option<&str>,
    f: impl FnOnce(&mut Value) -> R,
) -> R {
    hosttree::with_folders_kept(
        cfg,
        |g| removed.is_some_and(|p| hosttree::is_within(g, p)),
        f,
    )
}

impl HostList {
    /// The view of `row` (what the adapter's `data` maps to the roles).
    pub fn view(&self, row: i32) -> Option<&RowView> {
        usize::try_from(row).ok().and_then(|r| self.views.get(r))
    }

    /// The number of rows.
    pub fn row_count(&self) -> usize {
        self.views.len()
    }

    /// Rebuilds the rows from the config. The remembered open folders and Recent are
    /// restored once, from the config; the expanded-folder set goes back into the config
    /// (in memory only: written with the next save, at the latest when the window closes).
    pub fn rebuild(&mut self, cfg: &mut Value) -> Rebuilt {
        if !self.folders_restored {
            self.folders_restored = true;
            self.state = hosttree::remembered_tree_state(cfg);
        }
        hosttree::store_tree_state(cfg, &self.state);
        let searching = !strip_space(&self.filter).is_empty();
        let kept = self
            .launch_errors
            .take()
            .filter(|(seen, _)| searching && seen == &*cfg)
            .map(|(_, errors)| errors);
        let memo = std::cell::RefCell::new(kept.unwrap_or_default());
        let (views, status, hint) = rows::build_views(
            cfg,
            &self.state,
            &self.filter,
            &self.filter_collapsed,
            searching.then_some(&memo),
            &self.workload_names,
        );
        if searching {
            self.launch_errors = Some((cfg.clone(), memo.into_inner()));
        }
        let same = self.views == views;
        Rebuilt {
            views: (!same).then_some(views),
            status,
            hint,
        }
    }

    /// Installs the views of a [`Rebuilt`] (the adapter wraps it in the model reset).
    pub fn install(&mut self, views: Vec<RowView>) {
        self.views = views;
    }

    /// The search text changed: `true` when the adapter has to rebuild.
    pub fn set_filter(&mut self, text: &str) -> bool {
        if text == self.filter {
            return false;
        }
        self.filter = text.to_owned();
        self.filter_collapsed.clear();
        true
    }

    /// The names of the containers and guests listed under each connection, which the search finds
    /// too: `true` when the adapter has to rebuild.
    pub fn set_workload_names(&mut self, names: std::collections::HashMap<usize, String>) -> bool {
        if names == self.workload_names {
            return false;
        }
        self.workload_names = names;
        !strip_space(&self.filter).is_empty()
    }

    /// Expands / collapses a folder or Recent; returns the rows as they were (for
    /// [`Self::remap_kept`] after the rebuild), `None` when `row` is not shown.
    pub fn set_expanded(&mut self, row: i32, expanded: bool) -> Option<Vec<Row>> {
        let target = self.view(row)?.row.clone();
        let old: Vec<Row> = self.views.iter().map(|v| v.row.clone()).collect();
        let filtering = !strip_space(&self.filter).is_empty();
        if filtering && target.kind == RowKind::Group {
            if expanded {
                self.filter_collapsed.remove(&target.path);
            } else {
                self.filter_collapsed.insert(target.path.clone());
            }
        }
        self.state.set_expanded(&target, expanded, filtering);
        Some(old)
    }

    /// One answer per kept row of `old` (as they were before the rebuild), -1 when the row
    /// is gone: QML reads them by position.
    pub fn remap_kept(&self, old: &[Row], keep: &[i32]) -> Vec<i32> {
        let keep: Vec<usize> = keep
            .iter()
            .map(|&i| usize::try_from(i).unwrap_or(usize::MAX))
            .collect();
        let new: Vec<Row> = self.views.iter().map(|v| v.row.clone()).collect();
        remap_rows(old, &new, &keep)
            .into_iter()
            .map(|r| r.and_then(|r| i32::try_from(r).ok()).unwrap_or(-1))
            .collect()
    }

    /// Entry identity, placement and expansion of a row in the displayed tree.
    pub fn row_json(&self, cfg: &Value, row: i32) -> Option<serde_json::Value> {
        let r = &self.view(row)?.row;
        let (protocol, group) = match r.entry().and_then(|e| entries::entry_at(cfg, e)) {
            Some(e) => (connection_protocol(e), group_of(e)),
            None => ("", String::new()),
        };
        let protocol = if r.kind == RowKind::Connection {
            protocol
        } else {
            ""
        };
        Some(json!({
            "kind": kind_name(r.kind),
            "index": r.index,
            "path": r.path,
            "inRecent": r.in_recent,
            "shortcut": r.is_shortcut(),
            "expanded": r.expanded,
            "protocol": protocol,
            "group": group,
            "label": r.label,
            "depth": r.depth,
        }))
    }

    /// The entry (`connection` / `favorite`, index) as JSON (`Value::to_json`).
    pub fn entry_json(&self, cfg: &Value, kind: &str, index: i32) -> Option<String> {
        let e = entry_ref(kind, index)?;
        entries::entry_at(cfg, e).map(|v| v.to_json().to_string())
    }

    /// "Add to Hosts…" for a tab's connection.
    pub fn tab_save_plan(&self, cfg: &Value, tab: &Value) -> serde_json::Value {
        tab_save_plan(cfg, tab)
    }

    /// Config indices of the selected connection rows, each once, in config order.
    pub fn selected_connections(&self, rows: &[usize]) -> Vec<usize> {
        let built: Vec<Row> = self.views.iter().map(|v| v.row.clone()).collect();
        hosttree::selected_connection_indices(&built, rows)
    }

    /// -1 no drop here, 0 above, 1 on, 2 below (`y_fraction` 0 = top of the row).
    pub fn drop_zone(&self, row: i32, y_fraction: f64) -> i32 {
        match self
            .view(row)
            .and_then(|v| hosttree::drop_zone(&v.row, y_fraction))
        {
            Some(Zone::Above) => 0,
            Some(Zone::On) => 1,
            Some(Zone::Below) => 2,
            None => -1,
        }
    }

    /// Drops the dragged rows (`current` plus `selected`) at `target` (-1 = empty space).
    pub fn drop_rows(
        &mut self,
        cfg: &mut Value,
        current: i32,
        selected: &[usize],
        target: i32,
        y_fraction: f64,
    ) -> Outcome {
        let rows: Vec<Row> = self.views.iter().map(|v| v.row.clone()).collect();
        let Ok(current) = usize::try_from(current) else {
            return Outcome::default();
        };
        let target = usize::try_from(target).ok().filter(|&t| t < rows.len());
        if target.is_some_and(|t| drop_blocked(&rows, current, selected, t)) {
            return Outcome::default();
        }
        let target = target.map(|t| {
            let zone = hosttree::drop_zone(&rows[t], y_fraction).unwrap_or(Zone::On);
            (t, zone)
        });
        let mode = hosttree::sort_mode(cfg);
        let action = hosttree::resolve_drop_sorted(&rows, current, selected, target, mode);
        let moved = match &action {
            DropAction::FolderMoved { path, .. } | DropAction::FolderPlaced { path, .. } => {
                Some(path.as_str())
            }
            _ => None,
        };
        let mut state = self.state.clone();
        let out = keeping_folders(cfg, moved, |cfg| {
            let before = cfg.clone();
            match hosttree::apply_drop(cfg, &mut state, &action) {
                Ok(select) => Outcome {
                    changed: *cfg != before,
                    select,
                    ..Outcome::default()
                },
                // A moved folder reports in the status bar, not a box.
                Err(e) => Outcome::notice(e),
            }
        });
        self.state = state;
        out
    }

    /// Expands what hides the entry; `None` when `kind`/`index` is not an entry. The
    /// adapter rebuilds afterwards and asks [`Self::row_of_entry`].
    /// The flag is true when something had to be expanded, so the rows must be rebuilt.
    pub fn reveal(&mut self, cfg: &Value, kind: &str, index: i32) -> Option<(EntryRef, bool)> {
        let entry = entry_ref(kind, index)?;
        let before = self.state.clone();
        reveal_entry(cfg, &mut self.state, &self.filter, entry);
        Some((entry, self.state != before))
    }

    /// The row of `entry` after a rebuild, -1 when it is not shown.
    pub fn row_of_entry(&self, entry: &EntryRef) -> i32 {
        self.views
            .iter()
            .position(|v| v.row.entry() == Some(*entry))
            .and_then(|r| i32::try_from(r).ok())
            .unwrap_or(-1)
    }

    /// Every folder path in play, sorted.
    pub fn group_names(&self, cfg: &Value) -> Vec<String> {
        hosttree::all_group_names(cfg)
    }

    /// The folders `path` can move into (not itself, not its subfolders), sorted.
    pub fn folder_move_targets(&self, cfg: &Value, path: &str) -> Vec<String> {
        hosttree::folder_move_targets(cfg, path)
    }

    /// `{entries, folders, parent, question}` for the delete-folder dialog; `question` is
    /// null for an empty folder.
    pub fn folder_contents(&self, cfg: &Value, path: &str) -> serde_json::Value {
        let path = normalize_group_path(path);
        let contents = hosttree::folder_contents(cfg, &path);
        let parent = path.rsplit_once('/').map_or("", |(p, _)| p);
        json!({
            "entries": contents.entries,
            "folders": contents.folders,
            "parent": parent,
            "question": delete_folder_question(&path, contents),
        })
    }

    /// Adds (`entry_kind` "") or replaces an entry with the editor's result (`kind`: the
    /// editor, ssh|rdp|vnc|telnet|serial|favorite).
    pub fn store_entry(
        &self,
        cfg: &mut Value,
        kind: &str,
        entry_kind: &str,
        index: i32,
        data: Value,
    ) -> Outcome {
        let target = entry_ref(entry_kind, index);
        let out = keeping_folders(cfg, None, |cfg| store_entry(cfg, kind, target, data));
        match out {
            Ok(true) => Outcome::changed(None),
            Ok(false) => Outcome::default(),
            Err(Msg::Info(t)) => Outcome::info(t),
            Err(Msg::Warning(t)) => Outcome::warning(t),
        }
    }

    pub fn duplicate(&self, cfg: &mut Value, kind: &str, index: i32) -> Outcome {
        match entry_ref(kind, index) {
            Some(e) => hosttree::duplicate_entry(cfg, e)
                .map_or_else(Outcome::default, |s| Outcome::changed(Some(s))),
            None => Outcome::default(),
        }
    }

    pub fn move_by(&self, cfg: &mut Value, kind: &str, index: i32, delta: i32) -> Outcome {
        let Some(e) = entry_ref(kind, index) else {
            return Outcome::default();
        };
        let delta = isize::try_from(delta).unwrap_or(0);
        hosttree::move_entry(cfg, e, delta)
            .map_or_else(Outcome::default, |s| Outcome::changed(Some(s)))
    }

    pub fn move_to_group(
        &mut self,
        cfg: &mut Value,
        kind: &str,
        index: i32,
        name: &str,
    ) -> Outcome {
        let Some(e) = entry_ref(kind, index) else {
            return Outcome::default();
        };
        if let Err(e) = hosttree::picked_folder(cfg, name) {
            return Outcome::warning(e);
        }
        let mut state = self.state.clone();
        let out = keeping_folders(cfg, None, |cfg| {
            hosttree::move_to_group(cfg, &mut state, e, name)
        });
        self.state = state;
        out.map_or_else(Outcome::default, |s| Outcome::changed(Some(s)))
    }

    pub fn remove_entry(&self, cfg: &mut Value, kind: &str, index: i32) -> Outcome {
        let Some(e) = entry_ref(kind, index) else {
            return Outcome::default();
        };
        keeping_folders(cfg, None, |cfg| hosttree::remove_entry(cfg, e));
        Outcome::changed(None)
    }

    /// Renames the entry in place (F2); a blank or taken name is a `warning`.
    pub fn rename_entry(&self, cfg: &mut Value, kind: &str, index: i32, name: &str) -> Outcome {
        let Some(e) = entry_ref(kind, index) else {
            return Outcome::default();
        };
        let before = cfg.clone();
        match hosttree::rename_entry(cfg, e, name) {
            Ok(e) => Outcome {
                changed: *cfg != before,
                select: Some(e),
                ..Outcome::default()
            },
            Err(w) => Outcome::warning(w),
        }
    }

    /// Copy (`cut` false) or Cut the entries and folders of `rows` onto the tree's own
    /// clipboard (never the system one); a `notice` says what is on it.
    pub fn copy_rows(&mut self, cfg: &mut Value, rows: &[usize], cut: bool) -> Outcome {
        let picked: Vec<&Row> = rows
            .iter()
            .filter_map(|r| self.views.get(*r).map(|v| &v.row))
            .collect();
        let entries: Vec<EntryRef> = picked.iter().filter_map(|r| r.entry()).collect();
        let folders: Vec<String> = picked
            .iter()
            .filter(|r| r.kind == RowKind::Group)
            .map(|r| r.path.clone())
            .collect();
        let clip = Clip::new(cfg, &entries, &folders, cut);
        let notice = clip_notice(&clip);
        self.clip = clip;
        notice.map_or_else(Outcome::default, Outcome::notice)
    }

    /// Pastes the clipboard into the folder of `row` (the folder itself, an entry's folder;
    /// -1 = top level). A cut is pasted once.
    pub fn paste_at(&mut self, cfg: &mut Value, row: i32) -> Outcome {
        if self.clip.is_empty() {
            return Outcome::default();
        }
        let dest = self
            .view(row)
            .map(|v| v.row.clone())
            .map_or_else(String::new, |r| row_folder(cfg, &r));
        let clip = self.clip.clone();
        let mut state = self.state.clone();
        let out = {
            let before = cfg.clone();
            // A moved folder goes; folders the paste empties otherwise stay.
            let moved = |g: &str| {
                clip.cut
                    && clip
                        .items
                        .iter()
                        .any(|i| matches!(i, ClipItem::Folder(f) if hosttree::is_within(g, f)))
            };
            hosttree::with_folders_kept(cfg, moved, |cfg| {
                hosttree::paste(cfg, &mut state, &clip, &dest)
            })
            .map(|p| Outcome {
                changed: *cfg != before,
                select: p.entry.filter(|_| p.folder.is_none()),
                folder: p.folder,
                ..Outcome::default()
            })
            .unwrap_or_else(Outcome::warning)
        };
        self.state = state;
        if clip.cut && out.warning.is_none() {
            self.clip = Clip::default();
        }
        out
    }

    /// Drops a pending cut (Esc); `true` when there was one. A copy stays.
    pub fn cancel_cut(&mut self) -> bool {
        let had = self.clip.cut && !self.clip.is_empty();
        if had {
            self.clip = Clip::default();
        }
        had
    }

    pub fn has_clip(&self) -> bool {
        !self.clip.is_empty()
    }

    /// `row` is an entry or folder waiting to be moved by Paste.
    pub fn is_cut(&self, cfg: &Value, row: i32) -> bool {
        let Some(v) = self.view(row).filter(|_| self.clip.cut) else {
            return false;
        };
        match v.row.entry() {
            Some(e) => self.clip.holds_entry(cfg, e),
            None => v.row.kind == RowKind::Group && self.clip.holds_folder(&v.row.path),
        }
    }

    /// The row of folder `path`, -1 when it is not shown.
    pub fn group_row(&self, path: &str) -> i32 {
        let path = normalize_group_path(path);
        self.views
            .iter()
            .position(|v| v.row.kind == RowKind::Group && v.row.path == path)
            .and_then(|r| i32::try_from(r).ok())
            .unwrap_or(-1)
    }

    /// `indices`: config indices of connections.
    pub fn bulk_delete(&self, cfg: &mut Value, indices: &[usize]) -> Outcome {
        keeping_folders(cfg, None, |cfg| hosttree::bulk_delete(cfg, indices));
        Outcome::changed(None)
    }

    /// `changes`: the `apply_bulk` changes (`{"icon": ...}`, `{"group": ...}`).
    pub fn bulk_apply(&mut self, cfg: &mut Value, indices: &[i64], changes: &Value) -> Outcome {
        let mut changes = changes.clone();
        if let Some(name) = changes.get("group").map(value_str) {
            match hosttree::picked_folder(cfg, &name) {
                Ok(group) => {
                    if let Value::Map(pairs) = &mut changes {
                        for (k, v) in pairs {
                            if matches!(k, Value::Str(k) if k == "group") {
                                *v = Value::Str(group.clone());
                            }
                        }
                    }
                }
                Err(e) => return Outcome::warning(e),
            }
        }
        let mut state = self.state.clone();
        let out = keeping_folders(cfg, None, |cfg| {
            bulk_apply(cfg, &mut state, indices, &changes)
        });
        self.state = state;
        out
    }

    pub fn add_group(&mut self, cfg: &mut Value, parent: &str, name: &str) -> Outcome {
        if name
            .split(['/', '\\'])
            .any(|s| strip_space(s) == hosttree::TOP_LEVEL)
        {
            return Outcome::warning(hosttree::TOP_LEVEL_NAME.to_owned());
        }
        let mut state = self.state.clone();
        let added = hosttree::add_group(cfg, &mut state, parent, name);
        self.state = state;
        if added {
            Outcome {
                folder: Some(normalize_group_path(&format!("{parent}/{name}"))),
                ..Outcome::changed(None)
            }
        } else {
            Outcome::default()
        }
    }

    /// Renames the folder in place (`name`: its new last segment).
    pub fn rename_folder(&mut self, cfg: &mut Value, path: &str, name: &str) -> Outcome {
        self.folder_change(cfg, path, |cfg, state, path| {
            hosttree::rename_folder(cfg, state, path, name).map(Some)
        })
    }

    /// Moves the folder with its contents into `parent` (`""` / `(top level)` = top).
    pub fn move_folder(&mut self, cfg: &mut Value, path: &str, parent: &str) -> Outcome {
        self.folder_change(cfg, path, |cfg, state, path| {
            let parent = hosttree::picked_folder(cfg, parent)?;
            hosttree::folder_moved(cfg, state, path, &parent).map(|()| None)
        })
    }

    /// Moves the folder `delta` places among its siblings (manual order).
    pub fn move_folder_by(&mut self, cfg: &mut Value, path: &str, delta: i32) -> Outcome {
        // While searching, siblings may be hidden: a swap with one would show no change.
        if !strip_space(&self.filter).is_empty() {
            return Outcome::default();
        }
        let delta = isize::try_from(delta).unwrap_or(0);
        self.folder_change(cfg, path, |cfg, _, path| {
            Ok(hosttree::move_folder_by(cfg, path, delta).then(|| path.to_owned()))
        })
    }

    /// The tree's sort mode: `manual`, `az` or `za`.
    pub fn sort_mode(&self, cfg: &Value) -> String {
        hosttree::sort_mode(cfg).name().to_owned()
    }

    /// Stores the sort mode (`manual`, `az`, `za`).
    pub fn set_sort_mode(&self, cfg: &mut Value, mode: &str) -> Outcome {
        let mode = SortMode::parse(mode);
        let changed = hosttree::set_sort_mode(cfg, mode);
        Outcome {
            changed,
            ..Outcome::default()
        }
    }

    /// Deletes the folder; its entries and subfolders go into `dest` (`""` = top level).
    pub fn delete_folder_into(&mut self, cfg: &mut Value, path: &str, dest: &str) -> Outcome {
        self.folder_change(cfg, path, |cfg, state, path| {
            let dest = hosttree::picked_folder(cfg, dest)?;
            hosttree::delete_folder_into(cfg, state, path, &dest).map(|()| None)
        })
    }

    /// A change of folder `path` (it is renamed, moved or deleted; other folders it empties
    /// stay); an error shows in a box. `f` may name the folder to select afterwards.
    fn folder_change(
        &mut self,
        cfg: &mut Value,
        path: &str,
        f: impl FnOnce(&mut Value, &mut TreeState, &str) -> Result<Option<String>, String>,
    ) -> Outcome {
        let path = normalize_group_path(path);
        if path.is_empty() {
            return Outcome::default();
        }
        let mut state = self.state.clone();
        let out = keeping_folders(cfg, Some(&path), |cfg| {
            let before = cfg.clone();
            match f(cfg, &mut state, &path) {
                Ok(folder) => Outcome {
                    changed: *cfg != before,
                    folder,
                    ..Outcome::default()
                },
                Err(e) => Outcome::warning(e),
            }
        });
        self.state = state;
        out
    }

    /// `{own, inherited, from}` — the folder's own environment, the one it shows
    /// (own or a parent's) and the folder that one comes from.
    pub fn group_environment(&self, cfg: &Value, path: &str) -> serde_json::Value {
        let path = normalize_group_path(path);
        let own = hosttree::group_environments(cfg)
            .get(&path)
            .cloned()
            .unwrap_or_default();
        let (shown, from) = hosttree::folder_environment(cfg, &path);
        json!({ "own": own, "inherited": shown, "from": from })
    }

    /// `[{id, name, color}, …]` of the configured environment categories.
    pub fn environments_value(&self, cfg: &Value) -> serde_json::Value {
        environments::to_json(&environments::list(cfg))
    }

    /// `{own, inherited, from}` for an entry (its own environment or its folder's).
    pub fn entry_environment(
        &self,
        cfg: &Value,
        kind: &str,
        index: i32,
    ) -> Option<serde_json::Value> {
        let v = entries::entry_at(cfg, entry_ref(kind, index)?)?;
        let own = hosttree::environment_of(v);
        let (inherited, from) = hosttree::folder_environment(cfg, &group_of(v));
        Some(json!({ "own": own, "inherited": inherited, "from": from }))
    }

    /// Sets the entry's own environment ("" clears it and lets the folder's apply).
    pub fn set_entry_environment(
        &self,
        cfg: &mut Value,
        kind: &str,
        index: i32,
        env: &str,
    ) -> Outcome {
        let Some(e) = entry_ref(kind, index) else {
            return Outcome::changed(None);
        };
        let id = environments::canonical_id(cfg, env);
        if let Some(entry) = entries::entry_at_mut(cfg, e) {
            match id {
                Some(id) => entries::set_key(entry, "environment", Value::Str(id)),
                None => entries::remove_key(entry, "environment"),
            }
        }
        Outcome::changed(None)
    }

    pub fn is_pinned(&self, cfg: &Value, index: i32) -> bool {
        entry_ref("connection", index)
            .and_then(|entry| entries::entry_at(cfg, entry))
            .is_some_and(hosttree::is_pinned)
    }

    pub fn set_pinned(&self, cfg: &mut Value, index: i32, pinned: bool) -> Outcome {
        let Some(reference) = entry_ref("connection", index) else {
            return Outcome::default();
        };
        let Some(entry) = entries::entry_at_mut(cfg, reference) else {
            return Outcome::default();
        };
        if pinned {
            entries::set_key(entry, "pinned", Value::Bool(true));
        } else {
            entries::remove_key(entry, "pinned");
        }
        Outcome::changed(Some(reference))
    }

    /// Marks folder `path` with an environment ("" clears it); everything inside
    /// without its own inherits it.
    pub fn set_group_environment(&self, cfg: &mut Value, path: &str, env: &str) -> Outcome {
        let path = normalize_group_path(path);
        if path.is_empty() {
            return Outcome::default();
        }
        hosttree::set_group_environment(cfg, &path, env);
        Outcome::changed(None)
    }

    /// The entry as `entry_json`, plus the environment it inherits from its folder — what a
    /// session opened from the list carries (its tab and terminal show it).
    pub fn open_json(&self, cfg: &Value, kind: &str, index: i32) -> Option<String> {
        let v = entries::entry_at(cfg, entry_ref(kind, index)?)?;
        Some(
            hosttree::with_effective_environment(cfg, v)
                .to_json()
                .to_string(),
        )
    }

    pub fn delete_group(&mut self, cfg: &mut Value, path: &str) -> Outcome {
        let path = normalize_group_path(path);
        if path.is_empty() {
            return Outcome::default();
        }
        let mut state = self.state.clone();
        keeping_folders(cfg, Some(&path), |cfg| {
            hosttree::delete_group(cfg, &mut state, &path)
        });
        self.state = state;
        Outcome::changed(None)
    }

    /// Copy SSH / RDP / … command of connection `index`: `copy` + `notice`, or `warning`.
    /// `None` when there is no such connection.
    pub fn copy_command(&self, cfg: &Value, index: i32) -> Option<Outcome> {
        let c = entries::connection_at(cfg, index)?;
        Some(match copy_command(cfg, c) {
            Ok((text, notice)) => Outcome {
                copy: Some(text),
                notice: Some(notice),
                ..Outcome::default()
            },
            Err(w) => Outcome::warning(w),
        })
    }

    /// `user@host[:port]` of a connection (the credential's user included), copied.
    pub fn copy_address(&self, cfg: &Value, index: i32) -> Option<Outcome> {
        let c = entries::connection_at(cfg, index)?;
        let c = entries::with_credential(cfg, c);
        let host = strip_space(&entries::text(&c, "host")).to_owned();
        let host = if host.is_empty() {
            strip_space(&entries::text(&c, "device")).to_owned() // serial entries have no host
        } else {
            host
        };
        if host.is_empty() {
            return Some(Outcome::warning("This entry has no host.".to_owned()));
        }
        let user = strip_space(&entries::text(&c, "user")).to_owned();
        let port = c.get("port").and_then(value_int).unwrap_or(22);
        let mut address = if user.is_empty() {
            host
        } else {
            format!("{user}@{host}")
        };
        if port != 22 {
            address.push_str(&format!(":{port}"));
        }
        Some(Outcome {
            copy: Some(address.clone()),
            notice: Some(format!("Copied the address “{address}” to the clipboard.")),
            ..Outcome::default()
        })
    }

    /// `{cmd, title}` of a network tool for connection `index`, or `{warning}`; `None`
    /// when there is no such connection (today's empty outcome).
    pub fn nettool(
        &self,
        cfg: &Value,
        index: i32,
        tool: &str,
    ) -> Option<Result<(String, String), String>> {
        entries::connection_at(cfg, index).map(|c| nettool_line(c, tool))
    }

    /// `[[key, label], …]` of the network tools.
    pub fn tools_value(&self) -> serde_json::Value {
        json!(nettools::TOOLS)
    }

    /// `[[label, icon name, resolved theme icon], …]` of the Set icon submenu; the theme
    /// lookup is Qt's, so the adapter passes it in.
    pub fn icon_choices_value(&self, theme_icon: impl Fn(&str) -> String) -> serde_json::Value {
        let rows: Vec<_> = ICON_CHOICES
            .iter()
            .map(|(label, name)| json!([label, name, theme_icon(name)]))
            .collect();
        json!(rows)
    }

    /// `{"<kind>": "<why it cannot be opened here>"}` for the New connection menus; kinds
    /// that can be opened are left out (Linux: none; Windows: serial, VNC / Telnet without a client).
    pub fn kind_support_value(&self, cfg: &Value) -> serde_json::Value {
        let launch = cfg.get("launch").cloned().unwrap_or(Value::Null);
        let which = vnc::which_in_path;
        let out: serde_json::Map<String, serde_json::Value> =
            ["ssh", "rdp", "vnc", "telnet", "serial", "favorite"]
                .into_iter()
                .filter_map(|k| {
                    crate::proto::support::kind_unavailable(k, cfg!(windows), &launch, &which)
                        .map(|why| (k.to_owned(), json!(why)))
                })
                .collect();
        serde_json::Value::Object(out)
    }
}

/// What a mutation tells QML.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub changed: bool,
    pub select: Option<EntryRef>,
    /// A folder to select afterwards (its path).
    pub folder: Option<String>,
    pub info: Option<String>,
    pub warning: Option<String>,
    pub notice: Option<String>,
    pub copy: Option<String>,
}

impl Outcome {
    pub fn changed(select: Option<EntryRef>) -> Self {
        Self {
            changed: true,
            select,
            ..Self::default()
        }
    }

    pub fn info(text: String) -> Self {
        Self {
            info: Some(text),
            ..Self::default()
        }
    }

    pub fn warning(text: String) -> Self {
        Self {
            warning: Some(text),
            ..Self::default()
        }
    }

    pub fn notice(text: String) -> Self {
        Self {
            notice: Some(text),
            ..Self::default()
        }
    }

    /// The JSON the adapter hands to QML (same keys as always).
    pub fn to_json(&self) -> serde_json::Value {
        let select = self.select.map(|e| json!([e.kind.name(), e.index]));
        json!({
            "changed": self.changed,
            "select": select,
            "folder": self.folder,
            "info": self.info,
            "warning": self.warning,
            "notice": self.notice,
            "copy": self.copy,
        })
    }
}

/// A message box: `information` or `warning`, titled "Termigator".
#[derive(Debug, PartialEq)]
pub enum Msg {
    Info(String),
    Warning(String),
}
