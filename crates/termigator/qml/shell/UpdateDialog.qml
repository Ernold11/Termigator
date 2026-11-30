pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator

// "A new version of Termigator is available": the versions and the release notes, then Update Now
// / Remind Me Later / Skip This Version. Help → Check for Updates opens it with checkNow(); the
// update banner with present(). Update Now (an installation made by the Windows installer only,
// UpdateController.canInstall) downloads the signed installer with its signature, checks it, and
// Install and Restart hands over to the installer: Termigator quits like a restart (tabs kept),
// the installer replaces it and starts the new version. Elsewhere the release page is offered.
// Closing the window only hides it: a download goes on and the window shows it again.
Window {
    id: dialog

    // UpdateController (update_qobj.rs).
    required property var controller
    // The shell: skipUpdate(version), installUpdate().
    required property var shell

    // checking | current | error | available | downloading | verifying | ready | failed
    property string phase: "available"
    // offer_json of the release shown.
    property var offer: null
    property string message: ""
    property string installerPath: ""
    property string signaturePath: ""
    // What `download` fetches now: "signature" first (small), then "installer".
    property string step: ""
    readonly property bool busy: phase === "checking" || phase === "downloading" || phase === "verifying"
    readonly property bool hasOffer: offer !== null && offer.newer

    function showWindow() {
        show();
        raise();
        requestActivate();
    }

    // Help → Check for Updates: asks GitHub now (also for a skipped version).
    function checkNow() {
        showWindow();
        if (busy || phase === "ready")
            return;
        const target = controller.checkUrl();
        if (target === "") {
            phase = "error";
            message = qsTr("Checking for updates is not available in this build.");
            return;
        }
        phase = "checking";
        message = "";
        const xhr = new XMLHttpRequest();
        xhr.onreadystatechange = () => {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return;
            abortTimer.stop();
            if (dialog.phase !== "checking")
                return;
            const found = dialog.controller.offerJson(xhr.responseText);
            if (found !== "") {
                dialog.offer = JSON.parse(found);
                dialog.phase = dialog.offer.newer ? "available" : "current";
            } else if (xhr.status === 404) {
                dialog.phase = "current";
                dialog.offer = null;
            } else {
                dialog.phase = "error";
                dialog.message = xhr.status === 0 ? qsTr("No connection to GitHub. Check the network and try again.") : qsTr("GitHub answered with HTTP %1. Try again later.").arg(xhr.status);
            }
        };
        xhr.open("GET", target);
        xhr.setRequestHeader("Accept", "application/vnd.github+json");
        abortTimer.xhr = xhr;
        abortTimer.start();
        xhr.send();
    }

    // The banner's release (offer_json).
    function present(o) {
        if (!busy && phase !== "ready") {
            offer = o;
            phase = o.newer ? "available" : "current";
            message = "";
        }
        showWindow();
    }

    function startDownload() {
        if (!offer || !offer.installable)
            return;
        message = "";
        signaturePath = controller.downloadPath(offer.signature.name);
        installerPath = controller.downloadPath(offer.installer.name);
        phase = "downloading";
        step = "signature";
        download.start(offer.signature.url, signaturePath);
    }

    function install() {
        const error = controller.prepareInstall(installerPath, offer.version);
        if (error !== "") {
            phase = "failed";
            message = error;
            return;
        }
        close();
        shell.installUpdate();
    }

    function sizeText(bytes) {
        return qsTr("%1 MB").arg((bytes / 1048576).toFixed(1));
    }

    title: qsTr("Termigator Update")
    width: 600
    height: 480
    minimumWidth: 420
    minimumHeight: 320
    flags: Qt.Dialog
    color: Kirigami.Theme.backgroundColor

    UpdateDownload {
        id: download

        onFinished: error => {
            if (dialog.phase !== "downloading")
                return;
            if (error === "cancelled") {
                dialog.phase = "available";
                dialog.message = qsTr("Download cancelled.");
                return;
            }
            if (error !== "") {
                dialog.phase = "failed";
                dialog.message = qsTr("The download failed: %1").arg(error);
                return;
            }
            if (dialog.step === "signature") {
                dialog.step = "installer";
                download.start(dialog.offer.installer.url, dialog.installerPath);
                return;
            }
            dialog.phase = "verifying";
            dialog.controller.startVerify(dialog.installerPath, dialog.signaturePath, dialog.offer.installer.name, dialog.offer.installer.size);
        }
    }

    Connections {
        target: dialog.controller

        function onVerified(error) {
            if (dialog.phase !== "verifying")
                return;
            if (error !== "") {
                dialog.phase = "failed";
                dialog.message = qsTr("The download is not a genuine Termigator installer and was deleted: %1").arg(error);
            } else {
                dialog.phase = "ready";
                dialog.message = "";
            }
        }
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

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing

            Kirigami.Icon {
                source: "qrc:/qt/qml/Termigator/qml/assets/termigator-icon.svg"
                Layout.preferredWidth: Kirigami.Units.iconSizes.large
                Layout.preferredHeight: Kirigami.Units.iconSizes.large
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Heading {
                    objectName: "updateHeading"
                    Layout.fillWidth: true
                    level: 2
                    wrapMode: Text.WordWrap
                    text: dialog.phase === "checking" ? qsTr("Checking for updates…") : dialog.phase === "error" ? qsTr("Could not check for updates") : dialog.phase === "current" ? qsTr("Termigator is up to date") : qsTr("A new version of Termigator is available!")
                }

                GridLayout {
                    columns: 2
                    columnSpacing: Kirigami.Units.largeSpacing
                    rowSpacing: 0

                    QQC2.Label {
                        text: qsTr("Current version:")
                        color: Kirigami.Theme.disabledTextColor
                    }
                    QQC2.Label {
                        objectName: "currentVersion"
                        text: dialog.offer ? dialog.offer.current : ""
                    }
                    QQC2.Label {
                        visible: dialog.hasOffer
                        text: qsTr("Available version:")
                        color: Kirigami.Theme.disabledTextColor
                    }
                    QQC2.Label {
                        objectName: "availableVersion"
                        visible: dialog.hasOffer
                        text: dialog.offer ? dialog.offer.version : ""
                        font.bold: true
                    }
                }
            }
        }

        QQC2.BusyIndicator {
            Layout.alignment: Qt.AlignHCenter
            visible: dialog.phase === "checking"
            running: visible
        }

        // The release notes (the CHANGELOG section, Markdown).
        QQC2.ScrollView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: dialog.hasOffer && dialog.offer.notes !== ""

            QQC2.TextArea {
                objectName: "releaseNotes"
                readOnly: true
                wrapMode: Text.WordWrap
                textFormat: TextEdit.MarkdownText
                text: dialog.offer ? dialog.offer.notes : ""
                onLinkActivated: link => Qt.openUrlExternally(link)
                Accessible.name: qsTr("Release notes")
            }
        }

        Item {
            Layout.fillHeight: true
            visible: !(dialog.hasOffer && dialog.offer.notes !== "")
        }

        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            visible: dialog.hasOffer && !dialog.offer.installable && dialog.phase === "available"
            text: dialog.controller.canInstall ? qsTr("This release has no signed Windows installer yet: download it from the release page.") : Qt.platform.os === "windows" ? qsTr("This copy of Termigator was not set up by its installer: download the new version from the release page.") : qsTr("Install it with your package manager or from the release page.")
        }

        // Download and install progress.
        ColumnLayout {
            Layout.fillWidth: true
            visible: dialog.phase === "downloading" || dialog.phase === "verifying" || dialog.phase === "ready"
            spacing: Kirigami.Units.smallSpacing

            QQC2.ProgressBar {
                objectName: "downloadProgress"
                Layout.fillWidth: true
                from: 0
                to: 1
                indeterminate: dialog.phase === "verifying" || (dialog.phase === "downloading" && (dialog.step !== "installer" || download.total <= 0))
                value: dialog.phase === "ready" ? 1 : download.total > 0 ? download.received / download.total : 0
            }
            QQC2.Label {
                objectName: "downloadStatus"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: dialog.phase === "verifying" ? qsTr("Checking the signature…") : dialog.phase === "ready" ? qsTr("Downloaded and verified. Termigator will close, install the update and start again with your tabs (local shells start afresh, remote sessions connect again).") : dialog.step !== "installer" ? qsTr("Downloading the signature…") : download.total > 0 ? qsTr("Downloading: %1 of %2 (%3%)").arg(dialog.sizeText(download.received)).arg(dialog.sizeText(download.total)).arg(Math.floor(100 * download.received / download.total)) : qsTr("Downloading: %1").arg(dialog.sizeText(download.received))
            }
        }

        Kirigami.InlineMessage {
            objectName: "updateMessage"
            Layout.fillWidth: true
            visible: dialog.message !== ""
            type: dialog.phase === "failed" || dialog.phase === "error" ? Kirigami.MessageType.Error : Kirigami.MessageType.Information
            text: dialog.message
        }

        RowLayout {
            Layout.fillWidth: true

            QQC2.Button {
                text: qsTr("Open Release Page")
                icon.name: "internet-services"
                visible: dialog.offer !== null && dialog.offer.url !== "" && (dialog.phase === "available" || dialog.phase === "failed" || dialog.phase === "current")
                onClicked: Qt.openUrlExternally(dialog.offer.url)
            }

            Item {
                Layout.fillWidth: true
            }

            // available
            QQC2.Button {
                objectName: "updateNow"
                text: qsTr("Update Now")
                icon.name: "download"
                visible: dialog.phase === "available" && dialog.hasOffer && dialog.offer.installable
                highlighted: true
                onClicked: dialog.startDownload()
            }
            QQC2.Button {
                objectName: "remindLater"
                text: qsTr("Remind Me Later")
                visible: dialog.phase === "available" && dialog.hasOffer
                onClicked: dialog.close()
            }
            QQC2.Button {
                objectName: "skipVersion"
                text: qsTr("Skip This Version")
                visible: dialog.phase === "available" && dialog.hasOffer && !dialog.offer.skipped
                onClicked: {
                    dialog.shell.skipUpdate(dialog.offer.version);
                    dialog.offer = Object.assign({}, dialog.offer, {
                        skipped: true
                    });
                    dialog.close();
                }
            }
            // downloading
            QQC2.Button {
                objectName: "cancelDownload"
                text: qsTr("Cancel")
                icon.name: "dialog-cancel"
                visible: dialog.phase === "downloading"
                onClicked: download.cancel()
            }
            // ready
            QQC2.Button {
                objectName: "installNow"
                text: qsTr("Install and Restart")
                icon.name: "system-reboot"
                visible: dialog.phase === "ready"
                highlighted: true
                onClicked: dialog.install()
            }
            // failed / error
            QQC2.Button {
                objectName: "retry"
                text: qsTr("Retry")
                icon.name: "view-refresh"
                visible: dialog.phase === "failed" || dialog.phase === "error"
                onClicked: dialog.phase === "failed" && dialog.hasOffer && dialog.offer.installable ? dialog.startDownload() : dialog.checkNow()
            }
            QQC2.Button {
                text: qsTr("Close")
                visible: dialog.phase !== "available" || !dialog.hasOffer
                onClicked: dialog.close()
            }
        }
    }

    AppPalette {
        target: dialog
    }
}
