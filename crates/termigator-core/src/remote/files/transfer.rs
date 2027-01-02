//! Downloads and uploads, and the questions about names that exist.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value as J;

use crate::config::model::value_str;
use crate::platform::os_str_from_bytes;
use crate::remote::listing::{
    RemoteEntry, display_name, machine_key, parse_ls_output, remote_join, remote_parent,
};
use crate::remote::panel::Fingerprint;

use super::{FilesCtx, FilesEffect, FilesService, RunPurpose, SideStat, TransferJob};

/// The yes / no / cancel question about names that already exist.
pub fn clash_question(names: &[String], place: &str) -> String {
    let mut shown: Vec<String> = names.iter().take(10).map(|n| format!("  • {n}")).collect();
    if names.len() > 10 {
        shown.push("  …".to_owned());
    }
    format!(
        "{} item(s) already exist in {place}:\n{}\n\nOverwrite them, or skip them?",
        names.len(),
        shown.join("\n")
    )
}

/// The bare name of a local path (`""` when it has none).
pub fn base_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Whether names differing only by case are one file on this computer's usual disks.
/// shortcut: by system, not by disk; ask the disk itself if a case-sensitive one must not ask.
pub const LOCAL_IGNORES_CASE: bool = cfg!(any(windows, target_os = "macos"));

/// The base names of `paths` that `entries` (a remote folder) already has.
pub fn upload_clash_names(
    paths: &[String],
    entries: &[RemoteEntry],
    ignore_case: bool,
) -> Vec<String> {
    let key = |name: String| {
        if ignore_case {
            name.to_lowercase()
        } else {
            name
        }
    };
    let there: HashSet<String> = entries.iter().map(|e| key(display_name(&e.name))).collect();
    paths
        .iter()
        .map(|p| base_name(Path::new(p)))
        .filter(|b| there.contains(&key(b.clone())))
        .collect()
}

/// A server's name that would leave the folder it is downloaded into, on an `os` computer: a
/// backslash or a drive letter is a plain character everywhere but on Windows.
pub(super) fn name_escapes(os: &str, name: &[u8]) -> bool {
    matches!(name, b"" | b"." | b"..")
        || name.contains(&b'/')
        || (os == "windows" && name.iter().any(|b| matches!(b, b'\\' | b':')))
}

impl FilesService {
    // ---- transfers ------------------------------------------------------------------------

    /// Single file → `local` (scp; a link may point at a folder, so it goes with `-r`).
    pub fn download_entry(&mut self, row: i32, local: &str) -> Vec<FilesEffect> {
        let Some(e) = usize::try_from(row)
            .ok()
            .and_then(|r| self.entry_at(r))
            .cloned()
        else {
            return Vec::new();
        };
        if self.panel.conn().is_none() || local.is_empty() {
            return Vec::new();
        }
        let remote = remote_join(self.panel.cwd(), &e.name);
        vec![FilesEffect::Enqueue {
            conn: None,
            job: TransferJob {
                upload: false,
                local: PathBuf::from(local),
                remote,
                label: display_name(&e.name).into_bytes(),
                recursive: e.is_link,
                purpose: String::new(),
                moving: false,
            },
        }]
    }

    /// The question about local names that exist in `target`, "" when none. `present` is
    /// the file-system check the adapter performs (the local pane's folder, not ours).
    pub fn download_clashes(
        &self,
        rows: &[usize],
        target: &str,
        present: impl Fn(&Path) -> bool,
    ) -> String {
        let names: Vec<String> = self
            .entries_of(rows)
            .iter()
            .filter(|e| present(&Path::new(target).join(os_str_from_bytes(&e.name))))
            .map(|e| display_name(&e.name))
            .collect();
        if names.is_empty() {
            String::new()
        } else {
            clash_question(&names, target)
        }
    }

    /// Rows → folder `target`; `skip_clashes` leaves out what exists there (`present` is
    /// the adapter's file-system check).
    pub fn download_into(
        &mut self,
        rows: &[usize],
        target: &str,
        skip_clashes: bool,
        present: impl Fn(&Path) -> bool,
    ) -> Vec<FilesEffect> {
        if self.panel.conn().is_none() {
            return Vec::new();
        }
        let target_dir = PathBuf::from(target);
        let mut fx = Vec::new();
        for e in self.entries_of(rows) {
            let name = display_name(&e.name);
            if name_escapes(std::env::consts::OS, &e.name) {
                fx.push(FilesEffect::Say(format!(
                    "Not downloaded: {name} is no file name on this computer."
                )));
                continue;
            }
            if skip_clashes && present(&target_dir.join(os_str_from_bytes(&e.name))) {
                continue;
            }
            let remote = remote_join(self.panel.cwd(), &e.name);
            let label = format!("{name}{}", if e.is_dir { "/" } else { "" });
            fx.push(FilesEffect::Enqueue {
                conn: None,
                job: TransferJob {
                    upload: false,
                    local: target_dir.clone(),
                    remote,
                    label: label.into_bytes(),
                    recursive: e.is_dir || e.is_link,
                    purpose: String::new(),
                    moving: false,
                },
            });
        }
        fx
    }

    /// The question about remote names that exist in the target folder, "" when none.
    pub fn upload_clashes(&self, paths: &[String], target_row: i32) -> String {
        let target = self.upload_dir(target_row);
        if target != self.panel.cwd() {
            return String::new(); // only the listed folder is known (no extra round-trip)
        }
        let names = upload_clash_names(paths, self.panel.entries(), self.ignores_case());
        if names.is_empty() {
            String::new()
        } else {
            clash_question(&names, &display_name(&target))
        }
    }

    /// Local paths → the folder of `target_row` (-1: the current one). Another folder is
    /// not listed here: it is looked at first, then the user is asked about clashes.
    /// `is_dir` is the adapter's file-system check for a local path's label.
    pub fn upload_paths(
        &mut self,
        ctx: &FilesCtx<'_>,
        paths: Vec<String>,
        target_row: i32,
        skip_clashes: bool,
        is_dir: impl Fn(&Path) -> bool,
    ) -> Vec<FilesEffect> {
        if self.panel.conn().is_none() || self.panel.cwd().is_empty() {
            return Vec::new();
        }
        let target = self.upload_dir(target_row);
        if target != self.panel.cwd() {
            return self.check_upload(ctx, target, paths);
        }
        let skip: Vec<String> = if skip_clashes {
            upload_clash_names(&paths, self.panel.entries(), self.ignores_case())
        } else {
            Vec::new()
        };
        self.enqueue_uploads(&target, &paths, &skip, is_dir)
    }

    /// After an `AskClash` question: start the checked upload, skipping the clashes or not.
    pub fn upload_checked(
        &mut self,
        skip_clashes: bool,
        is_dir: impl Fn(&Path) -> bool,
    ) -> Vec<FilesEffect> {
        let Some((ticket, dir, paths, clashes)) = self.upload_check.take() else {
            return Vec::new();
        };
        if !self.panel.accept_listing(&ticket) {
            return vec![FilesEffect::Say(
                "Nothing was uploaded: the panel shows another host now.".to_owned(),
            )];
        }
        let skip = if skip_clashes { clashes } else { Vec::new() };
        self.enqueue_uploads(&dir, &paths, &skip, is_dir)
    }

    /// Lists `dir` (not the folder shown) before uploading `paths` into it.
    pub fn check_upload(
        &mut self,
        ctx: &FilesCtx<'_>,
        dir: Vec<u8>,
        paths: Vec<String>,
    ) -> Vec<FilesEffect> {
        let Some(conn) = self.panel.conn().cloned() else {
            return Vec::new();
        };
        if self.panel.is_busy() {
            return vec![FilesEffect::Say(
                "Busy — drop the files again in a moment.".to_owned(),
            )];
        }
        match ctx.build(&conn, |o| o.list_dir_argv(&dir)) {
            Ok(argv) => self.start_command(argv, RunPurpose::UploadCheck { dir, paths }),
            Err(e) => vec![FilesEffect::Say(format!("Upload: {e}"))],
        }
    }

    /// The completion of an upload-check listing: no clash uploads at once, else the user
    /// is asked ([`FilesEffect::AskClash`]). A failed listing uploads nothing (an unknown
    /// folder could hold anything).
    pub(super) fn upload_check_done(
        &mut self,
        dir: &[u8],
        paths: Vec<String>,
        rc: i32,
        out: &[u8],
        err: &[u8],
    ) -> Vec<FilesEffect> {
        let listed = if rc == 0 {
            parse_ls_output(out)
        } else {
            Err(self.operation_error(err, rc))
        };
        let entries = match listed {
            Ok((_, entries)) => entries,
            Err(text) => {
                return vec![FilesEffect::Say(format!(
                    "Upload stopped: cannot list {}: {text}",
                    display_name(dir)
                ))];
            }
        };
        let clashes = upload_clash_names(&paths, &entries, self.ignores_case());
        if clashes.is_empty() {
            return self.enqueue_uploads(dir, &paths, &[], |_| false);
        }
        let question = clash_question(&clashes, &display_name(dir));
        self.upload_check = Some((self.ticket(), dir.to_vec(), paths, clashes));
        vec![FilesEffect::AskClash { question }]
    }

    /// Queues `paths` for upload into `dir`, leaving out the base names in `skip`
    /// (`is_dir` is the adapter's file-system check for a local path's label).
    pub fn enqueue_uploads(
        &mut self,
        dir: &[u8],
        paths: &[String],
        skip: &[String],
        is_dir: impl Fn(&Path) -> bool,
    ) -> Vec<FilesEffect> {
        let mut fx = Vec::new();
        for p in paths {
            let base = base_name(Path::new(p));
            if skip.contains(&base) {
                continue;
            }
            let mut remote = dir.to_vec();
            while remote.len() > 1 && remote.ends_with(b"/") {
                remote.pop();
            }
            if !remote.ends_with(b"/") {
                remote.push(b'/');
            }
            self.next_tag += 1;
            let tag = self.next_tag;
            let dir_flag = is_dir(Path::new(p));
            fx.push(FilesEffect::Enqueue {
                conn: None,
                job: TransferJob {
                    upload: true,
                    local: PathBuf::from(p),
                    remote,
                    label: format!("{base}{}", if dir_flag { "/" } else { "" }).into_bytes(),
                    recursive: false,
                    purpose: format!("upload:{tag}"),
                    moving: false,
                },
            });
            let ticket = self.ticket();
            self.upload_tickets.insert(tag, ticket);
        }
        fx
    }

    /// Queues the steps of a Commander transfer (upload or download). Each upload step uses
    /// the destination folder with a trailing `/` (like [`Self::enqueue_uploads`]); a download
    /// step downloads to the full local path and goes recursively for a folder. The ticket
    /// refreshes the host side when an upload ends. `is_dir` is the adapter's file-system
    /// check for a local upload path's label.
    pub fn enqueue_steps(
        &mut self,
        upload: bool,
        steps: &[crate::remote::commander::Step],
        moving: bool,
        is_dir: impl Fn(&Path) -> bool,
    ) -> Vec<FilesEffect> {
        let mut fx = Vec::new();
        for step in steps {
            self.next_tag += 1;
            let tag = self.next_tag;
            let job = if upload {
                let local = PathBuf::from(crate::platform::os_str_from_bytes(&step.source));
                let base = base_name(&local);
                let dir_flag = is_dir(&local) || step.is_dir;
                let mut remote = remote_parent(&step.target);
                while remote.len() > 1 && remote.ends_with(b"/") {
                    remote.pop();
                }
                if !remote.ends_with(b"/") {
                    remote.push(b'/');
                }
                TransferJob {
                    upload: true,
                    local,
                    remote,
                    label: format!("{base}{}", if dir_flag { "/" } else { "" }).into_bytes(),
                    recursive: false,
                    purpose: format!("upload:{tag}"),
                    moving,
                }
            } else {
                let mut local = PathBuf::from(crate::platform::os_str_from_bytes(&step.target));
                let name = step
                    .source
                    .rsplit(|b| *b == b'/')
                    .next()
                    .unwrap_or_default();
                // A folder goes into its parent: `scp -r` onto an existing folder would nest
                // it (`x/x`), into the parent it merges or creates it.
                if step.is_dir
                    && local.file_name().map(|n| n.as_encoded_bytes()) == Some(name)
                    && let Some(parent) = local.parent()
                {
                    local = parent.to_path_buf();
                }
                TransferJob {
                    upload: false,
                    local,
                    remote: step.source.clone(),
                    label: format!(
                        "{}{}",
                        display_name(name),
                        if step.is_dir { "/" } else { "" }
                    )
                    .into_bytes(),
                    recursive: step.is_dir,
                    purpose: format!("upload:{tag}"),
                    moving,
                }
            };
            fx.push(FilesEffect::Enqueue { conn: None, job });
            let ticket = self.ticket();
            self.upload_tickets.insert(tag, ticket);
        }
        fx
    }

    /// The folder an upload goes to: the folder of `row` if that is one, else the current one.
    fn upload_dir(&self, row: i32) -> Vec<u8> {
        usize::try_from(row)
            .ok()
            .and_then(|r| self.entry_at(r))
            .filter(|e| e.is_dir)
            .map_or_else(
                || self.panel.cwd().to_vec(),
                |e| remote_join(self.panel.cwd(), &e.name),
            )
    }

    /// A transfer job of this panel's queue ended (`TransfersCore.jobFinished`): an Edit
    /// download opens its working copy, a save is stat'ed against the server copy (or
    /// retried), an upload refreshes the shown folder, failures and downloads are said.
    /// `fingerprint` / `metadata` are the adapter's file-system reads for the opened copy.
    #[allow(clippy::too_many_arguments)]
    pub fn transfer_finished(
        &mut self,
        ctx: &FilesCtx<'_>,
        job: &J,
        now: u64,
        fingerprint: impl Fn(&Path) -> Option<Fingerprint>,
        metadata: impl Fn(&Path) -> Option<(SystemTime, u64)>,
    ) -> Vec<FilesEffect> {
        let text = |k: &str| {
            job.get(k)
                .and_then(J::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        if let Some(operation) = job
            .get("onComputer")
            .and_then(J::as_str)
            .or_else(|| job.get("onHost").and_then(J::as_str))
        {
            if text("state") != "failed" {
                return Vec::new();
            }
            let what = if operation == "move" { "Move" } else { "Copy" };
            return vec![FilesEffect::Say(format!(
                "{what} of {} failed: {}",
                text("plainLabel"),
                text("error")
            ))];
        }
        let upload = job.get("upload").and_then(J::as_bool).unwrap_or(false);
        let (state, label, purpose) = (text("state"), text("plainLabel"), text("purpose"));
        let mut fx = Vec::new();
        if state == "done"
            && let Some((conn, remote, _)) = self.edit_pending.remove(&purpose)
        {
            fx.extend(self.open_for_edit(
                ctx,
                PathBuf::from(text("local")),
                conn,
                remote,
                &fingerprint,
                &metadata,
            ));
        }
        if state == "done"
            && let Some((conn, remote)) = self.view_pending.remove(&purpose)
        {
            let base = remote.rsplit(|b| *b == b'/').next().unwrap_or_default();
            let host = conn.get("host").map(value_str).unwrap_or_default();
            let local = PathBuf::from(text("local"));
            let _ = crate::platform::set_private_file(&local);
            fx.push(FilesEffect::OpenEditor {
                path: local,
                ready: format!(
                    "Viewing {} — read-only; nothing is uploaded back to {host}:{}",
                    display_name(base),
                    display_name(&remote)
                ),
            });
        }
        let ticket = purpose
            .strip_prefix("upload:")
            .and_then(|t| t.parse::<u64>().ok())
            .and_then(|t| self.upload_tickets.remove(&t));
        if let Some(local) = purpose.strip_prefix("save:")
            && let Some(s) = self.edits.get_mut(Path::new(local))
        {
            s.upload_ended(state == "done");
        }
        if state == "failed"
            && let Some(local) = purpose.strip_prefix("save:")
        {
            self.edit_upload_failed(Path::new(local), now);
        }
        if state == "cancelled"
            && let Some(local) = purpose.strip_prefix("save:")
            && let Some(s) = self.edits.get_mut(Path::new(local))
        {
            s.upload_cancelled();
            fx.push(FilesEffect::Say(format!(
                "Not uploaded: {label} was cancelled. Save again to send it."
            )));
        }
        // Our own save is the server copy's new base.
        if state == "done"
            && let Some(local) = purpose.strip_prefix("save:").map(PathBuf::from)
            && let Some((conn, remote)) = self.save_targets.remove(&local)
        {
            fx.extend(self.side_stat(ctx, &conn, &remote, SideStat::Base(local)));
            // The list in view has the old size and time.
            if self.panel.conn().map(machine_key) == Some(machine_key(&conn))
                && self.panel.cwd() == remote_parent(&remote)
            {
                let shown = self.panel.ticket();
                fx.extend(self.note_upload_done(ctx, &shown));
            }
        }
        if state == "failed" {
            let what = if upload { "Upload" } else { "Download" };
            fx.push(FilesEffect::Say(format!(
                "{what} of {label} failed: {}",
                text("error")
            )));
        } else if state == "done" && !upload {
            fx.push(FilesEffect::Say(format!(
                "Downloaded {label} → {}",
                text("local")
            )));
        }
        // Refresh after an upload (or a moving download, whose source on the host is gone)
        // only if the panel still shows that host + directory.
        let moving = job.get("moving").and_then(J::as_bool).unwrap_or(false);
        if state == "done"
            && (upload || moving)
            && let Some(t) = ticket
        {
            fx.extend(self.note_upload_done(ctx, &t));
        }
        // Last, so it is the line that stays: the session went when the download was queued
        // (it must not upload a half file).
        if state != "done"
            && let Some((_, remote, true)) = self.edit_pending.get(&purpose)
        {
            fx.push(FilesEffect::Say(format!(
                "{label} {state}: saves of the open copy of {} are not uploaded. Choose Edit here again.",
                display_name(remote)
            )));
        }
        fx
    }

    /// A queued job never made it into the transfer queue: its bookkeeping goes, and a
    /// failed save is retried by the next poll.
    pub fn enqueue_failed(&mut self, purpose: &str, now: u64) -> Vec<FilesEffect> {
        if purpose.starts_with("view:") {
            self.view_pending.remove(purpose);
        } else if purpose.starts_with("edit:") {
            self.edit_pending.remove(purpose);
        } else if let Some(local) = purpose.strip_prefix("save:").map(PathBuf::from) {
            self.save_targets.remove(&local);
            if let Some(s) = self.edits.get_mut(&local) {
                s.upload_ended(false);
            }
            self.edit_upload_failed(&local, now);
        } else if let Some(tag) = purpose.strip_prefix("upload:").and_then(|t| t.parse().ok()) {
            self.upload_tickets.remove(&tag);
        }
        Vec::new()
    }
}
