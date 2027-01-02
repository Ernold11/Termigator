//! Viewing and editing files through local working copies.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::doc::Value;
use crate::config::model::value_str;
use crate::remote::listing::{display_name, remote_join};
use crate::remote::panel::{EditSession, EditUpload, Fingerprint};

use super::{FilesCtx, FilesEffect, FilesService, SideStat, TransferJob};

/// Whether opening `name` with the default program is unsafe: a case-insensitive extension this
/// computer's desktop runs or installs; `.desktop` / `.appimage` on any system.
pub fn is_executable_name(name: &[u8]) -> bool {
    is_executable_on(std::env::consts::OS, name)
}

pub(super) fn is_executable_on(os: &str, name: &[u8]) -> bool {
    let base = name
        .rsplit(|b| *b == b'/' || *b == b'\\')
        .next()
        .unwrap_or(name);
    let Some(dot) = base.iter().rposition(|b| *b == b'.') else {
        return false;
    };
    let Ok(ext) = std::str::from_utf8(&base[dot + 1..]) else {
        return false;
    };
    let list = match os {
        "windows" => {
            "exe com bat cmd ps1 psm1 vbs vbe js jse wsf wsh msi msp cpl scr hta jar lnk url scf \
             reg pif dll sys py pyw pyz pyc sh msc chm inf application appref-ms msix appx \
             appinstaller settingcontent-ms rb pl"
        }
        "macos" => "command tool terminal app pkg dmg scpt workflow jar",
        // Wine takes the Windows ones; other scripts (`.sh`, `.js`) open in the editor.
        _ => "jar exe msi lnk bat cmd url reg scr cpl",
    };
    let ext = ext.to_ascii_lowercase();
    ["desktop", "appimage"]
        .into_iter()
        .chain(list.split_ascii_whitespace())
        .any(|e| e == ext)
}

impl FilesService {
    // ---- edits ----------------------------------------------------------------------------

    /// The local paths of the open working copies (the adapter observes them for
    /// [`Self::poll_edits`]).
    pub fn edit_paths(&self) -> Vec<PathBuf> {
        self.edits.keys().cloned().collect()
    }

    /// The open working copies with something the server may not have, for the question before
    /// closing. `fingerprint` reads them now: a save may be newer than the last poll.
    pub fn edit_names(&self, fingerprint: impl Fn(&Path) -> Option<Fingerprint>) -> Vec<String> {
        let mut names: Vec<String> = self
            .edits
            .values()
            .filter(|s| s.unsent(&fingerprint))
            .map(EditSession::shown)
            .collect();
        names.sort(); // a HashMap has no order of its own
        names
    }

    /// View (read-only): `row` is downloaded into the private `local` copy and opened;
    /// nothing is tracked, polled or uploaded back.
    pub fn view_entry(&mut self, row: i32, local: PathBuf) -> Vec<FilesEffect> {
        let Some(e) = usize::try_from(row)
            .ok()
            .and_then(|r| self.entry_at(r))
            .cloned()
        else {
            return Vec::new();
        };
        let Some(conn) = self.panel.conn().cloned() else {
            return Vec::new();
        };
        if e.is_dir {
            return Vec::new();
        }
        if is_executable_name(&e.name) {
            return vec![FilesEffect::Say(
                "Not opened: executable file type".to_owned(),
            )];
        }
        let remote = remote_join(self.panel.cwd(), &e.name);
        self.next_edit += 1;
        let purpose = format!("view:{}", self.next_edit);
        self.view_pending
            .insert(purpose.clone(), (conn.clone(), remote.clone()));
        let label = format!("👁 {}", display_name(&e.name));
        vec![FilesEffect::Enqueue {
            conn: Some(conn),
            job: TransferJob {
                upload: false,
                local,
                remote,
                label: label.into_bytes(),
                recursive: false,
                purpose,
                moving: false,
            },
        }]
    }

    /// Edit (auto-upload on save): the working copy of `row` is downloaded into `local` —
    /// the adapter prepared it (the private cache directory is its I/O) — and opened.
    pub fn edit_entry(&mut self, row: i32, local: PathBuf) -> Vec<FilesEffect> {
        let Some(e) = usize::try_from(row)
            .ok()
            .and_then(|r| self.entry_at(r))
            .cloned()
        else {
            return Vec::new();
        };
        let Some(conn) = self.panel.conn().cloned() else {
            return Vec::new();
        };
        if e.is_link && self.is_container() {
            return vec![FilesEffect::Say(
                "This is a link. Open the folder of the file it points to and edit it there."
                    .to_owned(),
            )];
        }
        if e.is_dir {
            return Vec::new();
        }
        let remote = remote_join(self.panel.cwd(), &e.name);
        // Saving back `stat`s the path through the login shell, which refuses a backslash.
        if !self.panel.is_windows() && remote.contains(&b'\\') {
            return vec![FilesEffect::Say(
                crate::remote::listing::BACKSLASH_MSG.to_owned(),
            )];
        }
        // Re-download; don't upload the download.
        let was_open = self.edits.remove(&local).is_some();
        self.next_edit += 1;
        let purpose = format!("edit:{}", self.next_edit);
        self.edit_pending
            .insert(purpose.clone(), (conn.clone(), remote.clone(), was_open));
        let label = format!("✎ {}", display_name(&e.name));
        vec![FilesEffect::Enqueue {
            conn: Some(conn),
            job: TransferJob {
                upload: false,
                local,
                remote,
                label: label.into_bytes(),
                recursive: false,
                purpose,
                moving: false,
            },
        }]
    }

    /// After an edit conflict question: upload the save anyway.
    pub fn edit_overwrite(&mut self, local: PathBuf) -> Vec<FilesEffect> {
        match self.edit_conflicts.remove(&local) {
            Some(up) => self.enqueue_save(up),
            None => Vec::new(),
        }
    }

    /// A save of a working copy was not uploaded: let the next poll send it again.
    pub(super) fn edit_upload_failed(&mut self, local: &Path, now: u64) {
        if let Some(s) = self.edits.get_mut(local) {
            s.upload_failed(now);
        }
    }

    /// Looks for saves of the working copies: `observed` is the (mtime, size) the adapter
    /// read for every open copy (in [`Self::edit_paths`] order); a change restarts the
    /// debounce, a due one is fingerprinted (the injected read) and its save is stat'ed
    /// against the server copy.
    pub fn poll_edits(
        &mut self,
        ctx: &FilesCtx<'_>,
        now: u64,
        observed: &[(PathBuf, Option<(SystemTime, u64)>)],
        fingerprint: impl Fn(&Path) -> Option<Fingerprint>,
    ) -> Vec<FilesEffect> {
        let mut uploads = Vec::new();
        for (path, meta) in observed {
            let seen = self.edit_seen.get(path).copied();
            if *meta != seen
                && let Some(m) = *meta
            {
                self.edit_seen.insert(path.clone(), m);
                // The first look only records the state the download left.
                if seen.is_some()
                    && let Some(s) = self.edits.get_mut(path)
                {
                    s.changed(now);
                }
            }
            if let Some(s) = self.edits.get_mut(path)
                && let Some(up) = s.poll(now, &fingerprint)
            {
                uploads.push(up);
            }
        }
        let mut fx = Vec::new();
        for up in uploads {
            let (conn, remote) = (up.conn.clone(), up.remote.clone());
            fx.extend(self.side_stat(ctx, &conn, &remote, SideStat::Check(up)));
        }
        fx
    }

    /// The working copy `local` of `conn`'s `remote` opened for editing: the server copy
    /// is stat'ed as the base ([`FilesEffect::SideRun`]), the session is registered and
    /// the editor opened ([`FilesEffect::OpenEditor`], the adapter starts it). `fingerprint`
    /// and `metadata` are the adapter's file-system reads for the fresh download.
    #[allow(clippy::too_many_arguments)]
    pub fn open_for_edit(
        &mut self,
        ctx: &FilesCtx<'_>,
        local: PathBuf,
        conn: Value,
        remote: Vec<u8>,
        fingerprint: impl FnOnce(&Path) -> Option<Fingerprint>,
        metadata: impl FnOnce(&Path) -> Option<(SystemTime, u64)>,
    ) -> Vec<FilesEffect> {
        let fp = fingerprint(&local);
        let host = conn.get("host").map(value_str).unwrap_or_default();
        self.edit_conflicts.remove(&local);
        let mut fx = self.side_start(ctx, &conn, SideStat::Base(local.clone()), |o| {
            o.stat_argv(&remote)
        });
        self.edits.insert(
            local.clone(),
            EditSession::new(local.clone(), conn, remote.clone(), fp),
        );
        let seen = metadata(&local);
        match seen {
            Some(m) => {
                self.edit_seen.insert(local.clone(), m);
            }
            None => {
                self.edit_seen.remove(&local);
            }
        }
        fx.push(FilesEffect::SetEditing(true));
        let base = remote.rsplit(|b| *b == b'/').next().unwrap_or_default();
        let ready = format!(
            "Editing {} — every save is uploaded back to {host}:{}",
            display_name(base),
            display_name(&remote)
        );
        let _ = crate::platform::set_private_file(&local);
        fx.push(FilesEffect::OpenEditor { path: local, ready });
        fx
    }

    /// Queues the upload of a saved working copy.
    pub(super) fn enqueue_save(&mut self, up: EditUpload) -> Vec<FilesEffect> {
        let label = format!(
            "✎ {} (save)",
            display_name(up.remote.rsplit(|b| *b == b'/').next().unwrap_or_default())
        );
        let local = up.local.clone();
        if let Some(s) = self.edits.get_mut(&local) {
            s.upload_queued(up.fingerprint);
        }
        self.save_targets
            .insert(local.clone(), (up.conn.clone(), up.remote.clone()));
        vec![FilesEffect::Enqueue {
            conn: Some(up.conn.clone()),
            job: TransferJob {
                upload: true,
                local: up.local,
                remote: up.remote,
                label: label.into_bytes(),
                recursive: false,
                purpose: format!("save:{}", local.display()),
                moving: false,
            },
        }]
    }
}
