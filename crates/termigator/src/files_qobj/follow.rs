//! "Follow terminal folder": the reported folder, the per-tab book and the navigation the
//! panel's follow verdict asks for (R21). The verdict is the service's; this module applies
//! its effects.

use std::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;

use super::helpers::qs;
use super::qobject;

impl qobject::FilesCore {
    pub(super) fn follow_directory(self: Pin<&mut Self>, path: &QString, enabled: bool) {
        self.follow_bytes(path.to_string().into_bytes(), enabled);
    }

    /// The panel's follow verdict for a reported folder, and the navigation it asks for.
    /// Called by `follow_directory` (the raw report with an explicit switch), by
    /// `terminal_reported` and by `activate_tab` (the per-tab state decides `enabled`).
    pub(super) fn follow_bytes(mut self: Pin<&mut Self>, path: Vec<u8>, enabled: bool) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.follow_reported(ctx, &path, enabled));
        self.as_mut().apply(fx);
    }

    /// The Files side panel switched to terminal tab `tab_id` (R21): the panel's folder is
    /// remembered for the tab being left, and the new tab's folder is navigated to (following
    /// on: its terminal's folder; paused or off: what Files showed there).
    pub(super) fn activate_tab(mut self: Pin<&mut Self>, tab_id: i32) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.activate_tab(ctx, tab_id));
        self.as_mut().apply(fx);
    }

    /// The active tab's terminal reported `path` (every prompt reports it, changed or
    /// not): remembered, a different folder ends a pause, and following navigates there.
    pub(super) fn terminal_reported(mut self: Pin<&mut Self>, path: &QString) {
        let path = path.to_string();
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.terminal_reported(ctx, &path));
        self.as_mut().apply(fx);
    }

    /// The Follow button (or the local pane's copy of it) clicked: on goes to the terminal's
    /// folder at once, off stops following until clicked again. In local mode the button's
    /// handler tells the local pane besides (`localFollowRequested`); the navigation here is
    /// a no-op without a target.
    pub(super) fn set_follow(mut self: Pin<&mut Self>, on: bool) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.set_follow(ctx, on));
        self.as_mut().apply(fx);
    }

    /// The user went to another folder in Files: following pauses inside Rust now; the
    /// navigated_by_user signal stays for the local pane's path (`user_navigated` is also
    /// what a user navigation in the panel itself calls).
    pub(super) fn user_navigated(mut self: Pin<&mut Self>) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, _| svc.user_navigated());
        self.as_mut().apply(fx);
    }

    /// The follow properties follow the active tab's state (the `FollowChanged` effect).
    pub(super) fn sync_follow(mut self: Pin<&mut Self>) {
        let on = self.service.follow_on();
        let paused = self.service.follow_paused();
        let dir = self.service.terminal_dir().to_owned();
        self.as_mut().set_follow_on(on);
        self.as_mut().set_follow_paused(paused);
        self.as_mut().set_terminal_dir(qs(&dir));
    }
}
