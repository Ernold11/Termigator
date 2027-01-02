//! The list model and the browsing rows: the role table the view reads and the invokables
//! that change the folder, the filter and the sort order. The decisions are the service's;
//! this module carries their effects out.

use std::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use termigator_core::config::doc::Value;
use termigator_core::credentials::apply_credential;
use termigator_core::remote::files::RowContent;
use termigator_core::remote::listing::login_key;
use termigator_core::vault::Secret;
use termigator_core::window::window_bool;

use super::helpers::{ROLES, USER_ROLE, credentials, int_list, qs};
use super::qobject;

impl qobject::FilesCore {
    pub(super) fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(content) = usize::try_from(index.row())
            .ok()
            .and_then(|r| self.service.row_content(r))
        else {
            return QVariant::default();
        };
        let text = |s: &str| QVariant::from(&qs(s));
        let flag = |b: bool| QVariant::from(&b);
        match content {
            RowContent::Up => match role - USER_ROLE {
                0 => text("up"),
                1 => text(".."),
                2 => flag(true),
                3 => flag(false),
                4 => text("go-up"),
                9 => text("Parent directory"),
                5..=8 => text(""),
                _ => QVariant::default(),
            },
            RowContent::Entry {
                name,
                is_dir,
                is_link,
                icon,
                size_text,
                mtime,
                mode,
                owner,
                tooltip,
            } => match role - USER_ROLE {
                0 => text("entry"),
                1 => text(&name),
                2 => flag(is_dir),
                3 => flag(is_link),
                4 => text(icon),
                5 => text(&size_text),
                6 => text(&mtime),
                7 => text(&mode),
                8 => text(&owner),
                9 => text(&tooltip),
                _ => QVariant::default(),
            },
        }
    }

    pub(super) fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (i, name) in (USER_ROLE..).zip(ROLES) {
            roles.insert(i, QByteArray::from(name));
        }
        roles
    }

    pub(super) fn row_count(&self, _parent: &QModelIndex) -> i32 {
        i32::try_from(self.service.rows().len()).unwrap_or(i32::MAX)
    }
}

impl qobject::FilesCore {
    pub(super) fn set_target(mut self: Pin<&mut Self>, entry_json: &QString, label: &QString) {
        self.as_mut().set_terminal_user(QString::default()); // another tab: probe it afresh
        self.as_mut().set_vault_locked(false);
        let text = entry_json.to_string();
        let parsed = crate::qml_json::value("set_target", &text)
            .map(|j| Value::from_json(&j))
            .filter(|v| matches!(v, Value::Map(_)));
        // sshpass needs the password's presence: the stored credential is applied here,
        // the password typed earlier for the host inside the service.
        let conn = parsed
            .map(|entry| self.with_state(|app| apply_credential(&entry, credentials(&app.cfg))));
        let label = label.to_string();
        let active = self.active;
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service_store(|svc, store, ctx| {
                svc.set_target(store, conn.as_ref(), &label, active, ctx)
            });
        self.as_mut().apply(fx);
        self.as_mut().rust_mut().publish_commander_conn();
    }

    pub(super) fn set_local_target(mut self: Pin<&mut Self>, start: &QString, label: &QString) {
        self.as_mut().set_terminal_user(QString::default());
        self.as_mut().set_vault_locked(false);
        let (start, label) = (start.to_string(), label.to_string());
        let active = self.active;
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.set_local_target(ctx, start.as_bytes(), &label, active));
        self.as_mut().apply(fx);
        self.as_mut().rust_mut().publish_commander_conn();
    }

    pub(super) fn set_up_row(mut self: Pin<&mut Self>, on: bool) {
        let fx = self.as_mut().rust_mut().service.set_up_row(on);
        self.as_mut().apply(fx);
    }

    pub(super) fn carried_rows(&self, rows_json: &QString) -> QString {
        let rows = self
            .service
            .carried_rows(&int_list("carried_rows", rows_json));
        qs(&serde_json::json!(rows).to_string())
    }

    pub(super) fn folder_changed(mut self: Pin<&mut Self>) {
        let fx = self.as_mut().rust_mut().service.folder_changed();
        self.as_mut().apply(fx);
    }

    pub(super) fn set_active(mut self: Pin<&mut Self>, on: bool) {
        self.as_mut().rust_mut().active = on;
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.set_active(ctx, on));
        self.as_mut().apply(fx);
    }

    // ---- commands

    pub(super) fn refresh(mut self: Pin<&mut Self>) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.refresh(ctx));
        self.as_mut().apply(fx);
    }

    pub(super) fn refresh_free_space(mut self: Pin<&mut Self>) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.refresh_free_space(ctx));
        self.as_mut().apply(fx);
    }

    pub(super) fn refresh_resource_stats(mut self: Pin<&mut Self>) {
        let on = self.with_state(|app| window_bool(&app.cfg, "resource_footer", true));
        self.as_mut().rust_mut().service.set_resources_enabled(on);
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.refresh_resources(ctx));
        self.as_mut().apply(fx);
    }

    pub(super) fn list_names(mut self: Pin<&mut Self>, request: i32, dir: &QString) {
        let dir = dir.to_string();
        let req = u64::try_from(request).unwrap_or(0);
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.list_names(ctx, req, dir.as_bytes()));
        self.as_mut().apply(fx);
    }

    pub(super) fn request_dir_size(mut self: Pin<&mut Self>, row: i32) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.request_dir_size(ctx, row));
        self.as_mut().apply(fx);
    }

    pub(super) fn submit_password(mut self: Pin<&mut Self>, password: &QString) {
        let password = password.to_string();
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service_store(|svc, store, ctx| svc.submit_password(store, &password, ctx));
        // Retry of a transfer that lost its password in a lock takes this one.
        let queue = self.transfers_id.to_string();
        let queue = self.with_state(|app| app.transfer_queues.get(&queue).cloned());
        if let (Some(queue), Some(conn), false) = (queue, self.service.conn(), password.is_empty())
        {
            let (machine, password) = (login_key(conn), Secret::new(password.into_bytes()));
            let _ = queue.queue(move |q| q.password_typed(machine, password));
        }
        self.as_mut().apply(fx);
        self.as_mut().rust_mut().publish_commander_conn();
    }

    pub(super) fn forget_passwords(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().service.forget_typed_passwords();
        self.publish_commander_conn();
    }

    pub(super) fn navigate(mut self: Pin<&mut Self>, path: &QString) {
        let path = path.to_string();
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.navigate(ctx, &path));
        self.as_mut().apply(fx);
    }

    pub(super) fn go_up(mut self: Pin<&mut Self>) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.go_up(ctx));
        self.as_mut().apply(fx);
    }

    pub(super) fn activate(mut self: Pin<&mut Self>, row: i32) -> QString {
        let (fx, download) = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.activate(ctx, row));
        self.as_mut().apply(fx);
        if download {
            return qs("download");
        }
        QString::default()
    }

    pub(super) fn set_hidden(mut self: Pin<&mut Self>, on: bool) {
        self.as_mut().set_show_hidden(on);
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, _| svc.set_hidden(on));
        self.as_mut().apply(fx);
    }

    pub(super) fn sort_by(mut self: Pin<&mut Self>, column: i32) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, _| svc.sort_by(column));
        let rust = self.as_mut().rust_mut();
        let (index, asc) = (rust.service.sort_column_index(), rust.service.ascending());
        self.as_mut().set_sort_column(index);
        self.as_mut().set_ascending(asc);
        self.as_mut().apply(fx);
    }

    pub(super) fn row_info(&self, row: i32) -> QString {
        qs(&self.service.row_info(row))
    }

    pub(super) fn cwd_lossy(&self) -> bool {
        std::str::from_utf8(self.service.cwd()).is_err()
    }
}
