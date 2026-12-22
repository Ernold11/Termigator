//! The effect loop: the service's [`FilesEffect`]s applied in order. A `Run` may answer
//! synchronously (a refused gate), so handlers may recurse into the service — no borrow is
//! held across effects.

use std::pin::Pin;

use cxx_qt::CxxQtType;
use termigator_core::remote::files::FilesEffect;

use super::helpers::qs;
use super::qobject;

impl qobject::FilesCore {
    // ---- effects

    /// Applies the service's effects in order. A `Run` may answer synchronously (a refused
    /// gate), so handlers may recurse into the service — no borrow is held across effects.
    pub(super) fn apply(self: Pin<&mut Self>, effects: Vec<FilesEffect>) {
        let mut this = self;
        // QML runs what waits for "not busy" as the flag drops, so it drops last (after the new
        // folder is set), and not at all when the completion already started the next command.
        let ended = effects.contains(&FilesEffect::SetBusy(false));
        for effect in effects {
            if effect != FilesEffect::SetBusy(false) {
                this.as_mut().apply_one(effect);
            }
        }
        if ended && !this.service.is_busy() {
            this.as_mut().set_busy(false);
        }
    }

    fn apply_one(self: Pin<&mut Self>, effect: FilesEffect) {
        let mut this = self;
        match effect {
            FilesEffect::Say(text) => this.as_mut().set_status(qs(&text)),
            FilesEffect::SetBusy(on) => this.as_mut().set_busy(on),
            FilesEffect::SetAuthRequired(on) => this.as_mut().set_auth_required(on),
            FilesEffect::SetListingError(text) => this.as_mut().set_listing_error(qs(&text)),
            FilesEffect::SetCwd(text) => this.as_mut().set_cwd(qs(&text)),
            FilesEffect::SetHasTarget(on) => this.as_mut().set_has_target(on),
            FilesEffect::SetLabel(text) => this.as_mut().set_label(qs(&text)),
            // The rows are the service's; the model only resets around them.
            FilesEffect::Repopulate => {
                this.as_mut().begin_reset_model();
                this.as_mut().end_reset_model();
            }
            FilesEffect::Run {
                token,
                argv,
                purpose,
            } => this.as_mut().run_effect(token, argv, purpose),
            FilesEffect::RunLocal { token, work } => this.as_mut().run_local(token, work),
            FilesEffect::SideRun {
                token,
                conn,
                argv,
                what,
            } => this.as_mut().run_side_effect(token, conn, argv, what),
            FilesEffect::FooterRead {
                token,
                conn,
                shell,
                script,
            } => this.as_mut().run_footer_read(token, conn, shell, script),
            FilesEffect::Enqueue { conn, job } => this.as_mut().run_enqueue(conn, job),
            FilesEffect::SetEditing(on) => this.as_mut().set_editing(on),
            FilesEffect::OpenEditor { path, ready } => this.as_mut().open_editor(path, ready),
            FilesEffect::AskClash { question } => this.as_mut().upload_clashes_found(qs(&question)),
            FilesEffect::EditConflict { question, local } => {
                this.as_mut().edit_conflict(qs(&question), qs(&local))
            }
            FilesEffect::UserProbed { json } => {
                this.as_mut().set_terminal_user(qs(&json));
                this.as_mut().terminal_user_probed();
            }
            FilesEffect::NavigatedByUser => this.as_mut().navigated_by_user(),
            FilesEffect::LocalOpFailed(text) => this.as_mut().local_op_failed(qs(&text)),
            FilesEffect::FollowChanged => this.as_mut().sync_follow(),
            FilesEffect::SetFreeSpace(bytes) => {
                let value = bytes.map_or(-1, |b| i64::try_from(b).unwrap_or(i64::MAX));
                this.as_mut().set_free_space(value);
            }
            FilesEffect::LocalFreeSpace { generation, path } => {
                this.as_mut().run_local_free_space(generation, path);
            }
            FilesEffect::SetResources(stats) => {
                let json = stats.map(|s| s.json()).unwrap_or_default();
                this.as_mut().set_resource_stats(qs(&json));
            }
            FilesEffect::LocalResources { generation, path } => {
                this.as_mut().run_local_resources(generation, path);
            }
            FilesEffect::LocalDirSize {
                token,
                path,
                name,
                generation,
                cancel,
            } => this
                .as_mut()
                .run_local_dir_size(token, path, name, generation, cancel),
            FilesEffect::DirSizeChanged => {
                let next = this.dir_size_version.saturating_add(1);
                this.as_mut().set_dir_size_version(next);
            }
            FilesEffect::AsUserRetarget => {
                this.as_mut().rust_mut().footer_hold = None;
                this.as_mut().as_user_retarget();
            }
            FilesEffect::NamesListed { request, json } => this
                .as_mut()
                .names_listed(i32::try_from(request).unwrap_or(-1), qs(&json)),
        }
    }
}
