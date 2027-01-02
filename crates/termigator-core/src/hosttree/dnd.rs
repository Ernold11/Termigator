//! Drag & drop: drop zones, resolving a drop to a [`DropAction`], applying it.

use super::*;

/// Where in a row the pointer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// The top edge: the drop goes before the row.
    Above,
    /// The middle: the drop goes into the row (a folder, an entry's folder).
    On,
    /// The bottom edge: the drop goes after the row.
    Below,
}

/// Drop zone from the y position inside the row (`0.0` top, `1.0` bottom); `None` for rows
/// that accept no drops (Recent and the pinned shortcuts).
pub fn drop_zone(row: &Row, y_fraction: f64) -> Option<Zone> {
    if row.is_shortcut() {
        return None;
    }
    Some(if y_fraction < DROP_EDGE {
        Zone::Above
    } else if y_fraction > 1.0 - DROP_EDGE {
        Zone::Below
    } else {
        Zone::On
    })
}

/// What a drop asks for, before [`apply_drop`] changes the config; `HostListModel.dropRows`
/// (QML `qml/sidebar/HostsPanel.qml`) hands the result to [`apply_drop`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropAction {
    /// Rejected or nothing to do.
    Ignore,
    /// Put folder `path` into `parent` (a plain reparenting move).
    FolderMoved {
        /// The folder being moved.
        path: String,
        /// Destination folder (`""` = top level).
        parent: String,
    },
    /// Manual order: folder `path` goes before / after folder `anchor` (in its parent).
    FolderPlaced {
        /// The folder being placed.
        path: String,
        /// The folder it is placed next to.
        anchor: String,
        /// Place after the anchor instead of before it.
        after: bool,
    },
    /// Entries go to `group` and take the place next to `anchor` (a manual order).
    EntriesPlaced {
        /// The dragged entries, in the order they were shown.
        moving: Vec<EntryRef>,
        /// Destination folder (`""` = top level).
        group: String,
        /// The entry they are placed next to.
        anchor: EntryRef,
        /// Place after the anchor instead of before it.
        after: bool,
    },
    /// Entries only change their folder; their order stays as it is.
    EntryMoves {
        /// The dragged entries, in the order they were shown.
        moving: Vec<EntryRef>,
        /// Destination folder (`""` = top level).
        group: String,
    },
}

/// A drop as the sidebar row resolves it: `current` is the dragged (current) row, `selected` the
/// selected rows in tree order, `target` the row under the pointer and the zone (`None` = empty
/// space).
pub fn resolve_drop(
    rows: &[Row],
    current: usize,
    selected: &[usize],
    target: Option<(usize, Zone)>,
) -> DropAction {
    let Some(cur) = rows.get(current) else {
        return DropAction::Ignore;
    };
    let tgt = target.and_then(|(i, z)| rows.get(i).map(|r| (r, z)));
    if cur.is_shortcut() || tgt.is_some_and(|(r, _)| r.is_shortcut()) {
        return DropAction::Ignore;
    }
    let between = tgt.is_some_and(|(_, z)| z != Zone::On);
    let folder_at = tgt.map_or("", |(r, _)| {
        if r.kind == RowKind::Group {
            r.path.as_str()
        } else {
            r.folder.as_str()
        }
    });
    let parent_of = |p: &str| p.rsplit_once('/').map_or("", |(a, _)| a).to_owned();
    let tgt_group = tgt.filter(|(r, _)| r.kind == RowKind::Group);
    if cur.kind == RowKind::Group {
        let parent = match tgt_group {
            Some((r, _)) if between => parent_of(&r.path),
            _ => folder_at.to_owned(),
        };
        return DropAction::FolderMoved {
            path: cur.path.clone(),
            parent,
        };
    }
    let Some(first) = cur.entry() else {
        return DropAction::Ignore;
    };
    let group = match tgt_group {
        Some((r, _)) if between => parent_of(&r.path),
        _ => folder_at.to_owned(),
    };
    let mut moving = vec![first];
    for &i in selected {
        if let Some(q) = rows
            .get(i)
            .filter(|r| !r.is_shortcut())
            .and_then(Row::entry)
            && !moving.contains(&q)
        {
            moving.push(q);
        }
    }
    if let Some((r, zone)) = tgt
        && let Some(anchor) = r.entry().filter(|a| between && !moving.contains(a))
    {
        return DropAction::EntriesPlaced {
            moving,
            group,
            anchor,
            after: zone == Zone::Below,
        };
    }
    DropAction::EntryMoves { moving, group }
}

/// [`resolve_drop`] for the tree's sort mode: in `Manual` a folder dropped on the edge of a
/// folder takes its place; in a sorted mode a drop between entries only changes their folder.
pub fn resolve_drop_sorted(
    rows: &[Row],
    current: usize,
    selected: &[usize],
    target: Option<(usize, Zone)>,
    mode: SortMode,
) -> DropAction {
    let action = resolve_drop(rows, current, selected, target);
    match action {
        DropAction::FolderMoved { path, .. }
            if mode == SortMode::Manual
                && let Some((r, zone)) = target.and_then(|(i, z)| rows.get(i).map(|r| (r, z)))
                && r.kind == RowKind::Group
                && zone != Zone::On =>
        {
            DropAction::FolderPlaced {
                path,
                anchor: r.path.clone(),
                after: zone == Zone::Below,
            }
        }
        DropAction::EntriesPlaced { moving, group, .. } if mode != SortMode::Manual => {
            DropAction::EntryMoves { moving, group }
        }
        a => a,
    }
}

/// Execute a [`DropAction`] on the config. `Ok(Some(entry))` is the entry to select afterwards;
/// `Err` is the message to show (a move the config refuses, e.g. a folder into itself).
pub fn apply_drop(
    cfg: &mut Value,
    state: &mut TreeState,
    action: &DropAction,
) -> Result<Option<EntryRef>, String> {
    match action {
        DropAction::Ignore => Ok(None),
        DropAction::FolderMoved { path, parent } => {
            folder_moved(cfg, state, path, parent)?;
            Ok(None)
        }
        DropAction::FolderPlaced {
            path,
            anchor,
            after,
        } => {
            folder_placed(cfg, state, path, anchor, *after)?;
            Ok(None)
        }
        DropAction::EntriesPlaced {
            moving,
            group,
            anchor,
            after,
        } => Ok(entries_placed(cfg, state, moving, group, *anchor, *after)),
        DropAction::EntryMoves { moving, group } => {
            let mut select = None;
            for m in moving {
                select = entry_moved(cfg, state, *m, group).or(select);
            }
            Ok(select)
        }
    }
}
