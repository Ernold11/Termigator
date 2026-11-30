import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// "Termigator X is available": start() asks GitHub for the latest release (at most once a day,
// window.check_updates; the decisions are in termigator-core update_check) and shows this banner
// above the terminals when it is newer. Nothing is downloaded here: "Update…" opens the update
// dialog (UpdateDialog.qml) with the release. Failures stay silent.
Kirigami.InlineMessage {
    id: banner

    // UpdateController (update_qobj.rs).
    required property var updater

    // {"version", "url"} of the newer release, else empty.
    property string version
    property string url
    // The release as the update dialog shows it (UpdateController.offerJson).
    property var offer: null

    // An answer came (the status bar re-reads what it found).
    signal checked
    // "Update…": show the update dialog with `offer`.
    signal details(var offer)

    function start() {
        const target = appController.updateCheckUrl();
        if (target === "")
            return;
        const xhr = new XMLHttpRequest();
        xhr.onreadystatechange = () => {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return;
            abortTimer.stop();
            // The status is not looked at: an error body (404 while the repository is private,
            // a captive portal page) is simply not a newer release.
            const found = appController.updateCheckResult(xhr.responseText);
            banner.checked();
            if (found === "")
                return;
            const r = JSON.parse(found);
            const offer = banner.updater.offerJson(xhr.responseText);
            banner.offer = offer === "" ? null : JSON.parse(offer);
            banner.url = r.url;
            banner.version = r.version;
        };
        xhr.open("GET", target);
        xhr.setRequestHeader("Accept", "application/vnd.github+json");
        abortTimer.xhr = xhr;
        abortTimer.start();
        xhr.send();
    }

    visible: version !== ""
    type: Kirigami.MessageType.Information
    showCloseButton: true
    text: qsTr("Termigator %1 is available (you have %2).").arg(version).arg(appController.version)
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
            text: qsTr("Skip this version")
            onTriggered: {
                appController.skipUpdate(banner.version);
                banner.version = "";
            }
        }
    ]
    // The close button hides it until the next start.
    onVisibleChanged: {
        if (!visible)
            version = "";
    }

    Timer {
        id: abortTimer

        property var xhr: null

        interval: 20000
        onTriggered: {
            if (xhr)
                xhr.abort();
        }
    }
}
