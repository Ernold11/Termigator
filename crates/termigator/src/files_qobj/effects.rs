//! The effect loop: the service's [`FilesEffect`]s applied in order. A `Run` may answer
//! synchronously (a refused gate), so handlers may recurse into the service — no borrow is
//! held across effects.

use std::pin::Pin;

use termigator_core::remote::files::FilesEffect;

use super::helpers::qs;
use super::qobject;

impl qobject::FilesCore {
    // ---- effects

    /// Applies the service's effects in order. A `Run` may answer synchronously (a refused
    /// gate), so handlers may recurse into the service — no borrow is held across effects.
    pub(super) fn apply(self: Pin<&mut Self>, effects: Vec<FilesEffect>) {
        let mut this = self;
        for effect in effects {
            this.as_mut().apply_one(effect);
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
            FilesEffect::SideRun {
                token,
                conn,
                argv,
                what,
            } => this.as_mut().run_side_effect(token, conn, argv, what),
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
            FilesEffect::FollowChanged => this.as_mut().sync_follow(),
            FilesEffect::AsUserRetarget => this.as_mut().as_user_retarget(),
        }
    }
}
