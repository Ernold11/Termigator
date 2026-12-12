import QtQuick
import QtQuick.Window
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import Termigator

// "Termigator X is available": start() asks GitHub for the latest release when it is due (every
// few hours, sooner after a failure, window.check_updates; the decisions are in termigator-core
// update_check) and shows this banner above the terminals when it is newer. The request carries the
// last answer's ETag (If-None-Match): a 304 reuses that answer. Nothing is downloaded here:
// "Update…" opens the update dialog (UpdateDialog.qml) with the release. Failures stay silent.
Kirigami.InlineMessage {
    id: banner

    // UpdateController (update_qobj.rs).
    required property var updater

    // {"version", "url"} of the newer release, else empty.
    property string version
    property string url
    // The release as the update dialog shows it (UpdateController.offer()).
    property var offer: null

    // The app controller (the shell window's `controller` alias), as EnvMark.qml reaches it.
    readonly property var hostWindow: Window.window

    // The running version (empty before the window's controller is there).
    readonly property string currentVersion: {
        const c = hostController();
        return c ? c.version : "";
    }

    function hostController() {
        const w = hostWindow;
        return w && w.controller ? w.controller : null;
    }

    // An answer came (the status bar re-reads what it found).
    signal checked
    // "Update…": show the update dialog with `offer`.
    signal details(var offer)

    function start() {
        const controller = hostController();
        if (request.running || !controller) // one request at a time
            return;
        const target = controller.updateCheckUrl();
        if (target === "")
            return;
        request.fetch(target, controller.updateCheckEtag());
    }

    // The plain GitHub request (update_native.cpp): the transfer timeout stands in for the old
    // abort timer.
    UpdateFetch {
        id: request

        onFetched: (status, headers, body) => {
            // An error body (404 while the repository is private, a rate limit, a captive portal
            // page) is not a newer release; update_check schedules the retry.
            const found = banner.hostController().updateCheckResult(status, headers, body);
            banner.checked();
            if (!found)
                return;
            const offer = banner.updater.offer(found.body);
            banner.offer = !offer ? null : offer;
            banner.url = found.url;
            banner.version = found.version;
        }
    }

    visible: version !== ""
    type: Kirigami.MessageType.Information
    showCloseButton: true
    text: qsTr("Termigator %1 is available (you have %2).").arg(version).arg(currentVersion)
    Accessible.role: Accessible.AlertMessage
    Accessible.name: text
    actions: [
        Kirigami.Action {
            text: banner.offer && banner.offer.installable ? qsTr("Update…") : qsTr("What's new…")
            icon.name: banner.offer && banner.offer.installable ? "download" : "documentinfo"
            onTriggered: {
                if (banner.offer)
                    banner.details(banner.offer);
                else
                    Qt.openUrlExternally(banner.url);
            }
        },
        Kirigami.Action {
            text: qsTr("Skip This Version")
            onTriggered: {
                const c = banner.hostController();
                if (c)
                    c.skipUpdate(banner.version);
                banner.version = "";
            }
        }
    ]
    // The close button hides it until the next start.
    onVisibleChanged: {
        if (!visible)
            version = "";
    }
}
