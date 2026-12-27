import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Tools → Master password… set, change or remove the
// vault. Every action rewrites the config at once through controller.persist() — no OK/Cancel
// staging, the passwords on disk must never be half re-encrypted.
VaultDialog {
    id: dlg

    property bool busy: false
    readonly property alias status: statusLabel
    readonly property alias done: doneMessage
    readonly property alias setButton: setPasswordButton
    readonly property alias changeButton: changePasswordButton
    readonly property alias removeButton: removePasswordButton
    readonly property alias lockButton: lockPasswordsButton

    function refresh() {
        const s = JSON.parse(host.backend.statusJson());
        statusLabel.text = s.text;
        setPasswordButton.enabled = s.canSet && !busy;
        changePasswordButton.enabled = s.canChange && !busy;
        removePasswordButton.enabled = s.canRemove && !busy;
    }

    // The result of an action: saved, shown; or the reason it changed nothing.
    function finished(r) {
        busy = false;
        if (!r.ok) {
            host.message(qsTr("Termigator"), r.warning, dlg);
            return;
        }
        host.shell.controller.persist();
        refresh();
        doneMessage.text = r.message;
        doneMessage.visible = true;
    }

    function setMaster() {
        host.setMaster(dlg, () => {
            busy = true;
            refresh();
        }, finished);
    }

    // The current master password was not entered: locked for good, like Lock.
    function stayLocked() {
        host.lockNow();
        refresh();
    }

    function changeMaster() {
        host.backend.lock(); // always re-confirm the current master before re-keying
        host.ensureUnlocked(qsTr("Enter the current master password."), () => {
            let prompt;
            prompt = host.askPassword(qsTr("Change master password"), qsTr("New master password:"), true, dlg, master => {
                if (host.rekeyPrompt !== prompt)
                    return;
                host.rekeyPrompt = null;
                busy = true;
                refresh();
                host.start(t => host.backend.startChange(t, master), finished);
            });
            host.rekeyPrompt = prompt;
            prompt.rejected.connect(() => {
                if (host.rekeyPrompt === prompt)
                    host.rekeyPrompt = null;
            });
        }, stayLocked, dlg);
    }

    function removeMaster() {
        host.ask(qsTr("Remove master password"), qsTr("Saved passwords will be decrypted and stored in plain text in session.yaml and config.yaml again.\nContinue?"), dlg, qsTr("Remove Password"), () => {
            host.backend.lock();
            host.ensureUnlocked(qsTr("Enter the current master password."), () => {
                busy = true;
                refresh();
                host.start(t => host.backend.startRemove(t), finished);
            }, stayLocked, dlg);
        });
    }

    title: qsTr("Master password")
    modality: Qt.ApplicationModal
    minWidth: 480
    standardButtons: QQC2.DialogButtonBox.Close
    Component.onCompleted: {
        refresh();
        setPasswordButton.forceActiveFocus();
    }

    QQC2.Label {
        id: statusLabel

        // A wrapping label is as wide as its unwrapped text: that would size the window.
        Layout.preferredWidth: Kirigami.Units.gridUnit * 24
        Layout.fillWidth: true
        wrapMode: Text.Wrap
    }

    Kirigami.InlineMessage {
        id: doneMessage

        Layout.fillWidth: true
        visible: false
        type: Kirigami.MessageType.Positive
    }

    QQC2.Label {
        Layout.preferredWidth: Kirigami.Units.gridUnit * 24
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        font: Kirigami.Theme.smallFont
        color: Qt.alpha(Kirigami.Theme.textColor, 0.75)
        text: qsTr("Saved SSH/RDP passwords are encrypted with a key derived from the master password (scrypt + AES-GCM). The master password itself is not stored — if you forget it, the saved passwords are lost (the entries stay).")
    }

    RowLayout {
        Layout.fillWidth: true

        QQC2.Button {
            id: setPasswordButton

            text: qsTr("Set master password…")
            onClicked: dlg.setMaster()
        }
        QQC2.Button {
            id: changePasswordButton

            text: qsTr("Change…")
            onClicked: dlg.changeMaster()
        }
        QQC2.Button {
            id: removePasswordButton

            text: qsTr("Remove…")
            onClicked: dlg.removeMaster()
        }
        QQC2.Button {
            id: lockPasswordsButton

            text: qsTr("Lock saved passwords")
            enabled: dlg.host.backend.unlocked && !dlg.busy
            onClicked: {
                dlg.host.lockNow();
                dlg.refresh();
            }
        }
        Item {
            Layout.fillWidth: true
        }
    }
}
