//! The terminal host's MultiExec / broadcast decisions (`TerminalHostController`, exposed to
//! QML as `Termigator.TerminalHostController`): which tabs receive input, the broadcast's
//! confirmation question and listing, and the payload of one line — `termigator_core::multiexec`
//! behind a thin QObject, so `TerminalHost.qml` only builds the tab descriptions and the views.
//!
//! QML passes one entry per tab of `panes.tabList`: `{title, embedded, alive, conn, excluded}`;
//! a target's index in the answer is its position in that list. `conn` is the tab's connection
//! object (`null` for a local shell — only tabs with one are targets).

use cxx_qt_lib::{QString, QVariant};
use serde_json::{Value as J, json};
use termigator_core::multiexec;
use termigator_core::panes::TabId;
use termigator_core::text::snippets::SnippetConn;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type TerminalHostController = super::TerminalHostControllerRust;

        /// The MultiExec targets of `tabs`: `{targets: [index], names: "a, b"}` — `names` are
        /// the banner's labels (`title (user@host)`), in tab order.
        #[qinvokable]
        fn multiexec_plan(self: &TerminalHostController, tabs: &QVariant) -> QVariant;

        /// The broadcast's confirmation of `text` over `tabs`:
        /// `{question, error, targets: [index]}` — blank text is all empty (the send is
        /// silently dropped), no target carries `error` ([`multiexec::NO_LIVE_SESSIONS`]),
        /// else the question (the listing inside) and the target indices.
        #[qinvokable]
        fn broadcast_question(
            self: &TerminalHostController,
            text: &QString,
            tabs: &QVariant,
        ) -> QVariant;

        /// Up to 12 "  • title (user@host)" lines of `tabs` (as given, no filtering — the
        /// caller has already chosen them), "…" after that.
        #[qinvokable]
        fn target_listing(self: &TerminalHostController, tabs: &QVariant) -> QString;

        /// The line each target receives: the text with trailing newlines collapsed to one.
        #[qinvokable]
        fn broadcast_payload(self: &TerminalHostController, text: &QString) -> QString;
    }
}

#[derive(Default)]
pub struct TerminalHostControllerRust;

/// The `tabs` argument as [`TabInfo`]s; the id is the entry's position (the index a target
/// answer refers to). An entry that is not a tab description is skipped.
fn parse_tabs(tabs: &QVariant) -> Vec<multiexec::TabInfo> {
    let J::Array(list) = crate::qml_variant::to_json(tabs) else {
        return Vec::new();
    };
    list.iter()
        .enumerate()
        .filter_map(|(i, tab)| {
            let text = |k: &str| tab.get(k).and_then(J::as_str).unwrap_or("").to_owned();
            let flag = |k: &str| tab.get(k).and_then(J::as_bool).unwrap_or(false);
            Some(multiexec::TabInfo {
                id: TabId::try_from(i).ok()?,
                title: text("title"),
                embedded: flag("embedded"),
                alive: flag("alive"),
                conn: tab
                    .get("conn")
                    .filter(|c| c.is_object())
                    .map(|c| SnippetConn {
                        host: c.get("host").and_then(J::as_str).unwrap_or("").to_owned(),
                        user: c.get("user").and_then(J::as_str).unwrap_or("").to_owned(),
                        ..Default::default()
                    }),
                excluded: flag("excluded"),
                ..Default::default()
            })
        })
        .collect()
}

impl qobject::TerminalHostController {
    fn multiexec_plan(&self, tabs: &QVariant) -> QVariant {
        let infos = parse_tabs(tabs);
        let (targets, names) = multiexec::multiexec_plan(&infos);
        crate::qml_variant::from_json(&json!({"targets": targets, "names": names}))
    }

    fn broadcast_question(&self, text: &QString, tabs: &QVariant) -> QVariant {
        let infos = parse_tabs(tabs);
        let out = match multiexec::broadcast_question(&text.to_string(), &infos) {
            Ok((question, targets)) => {
                json!({"question": question, "error": "", "targets": targets})
            }
            Err(error) => json!({"question": "", "error": error, "targets": []}),
        };
        crate::qml_variant::from_json(&out)
    }

    fn target_listing(&self, tabs: &QVariant) -> QString {
        QString::from(multiexec::target_listing(&parse_tabs(tabs)).as_str())
    }

    fn broadcast_payload(&self, text: &QString) -> QString {
        QString::from(multiexec::broadcast_payload(&text.to_string()).as_str())
    }
}
