import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Asked before the first password is saved without a master password. Accepted = one of the two
// answers: `plain` is true only after a click on "Save as Plain Text", else a master password is
// to be set. Everything else (Cancel, Esc, closing the window) is rejected() and no consent.
VaultDialog {
    id: dlg

    property bool plain: false
    property var setButton: null
    property var plainButton: null

    title: qsTr("Save password")
    modality: Qt.ApplicationModal
    minWidth: 560 // a button gets at most a third of it
    standardButtons: QQC2.DialogButtonBox.Ok | QQC2.DialogButtonBox.Discard | QQC2.DialogButtonBox.Cancel
    Component.onCompleted: {
        // The buttons exist only now.
        setButton = buttons.standardButton(QQC2.DialogButtonBox.Ok);
        plainButton = buttons.standardButton(QQC2.DialogButtonBox.Discard);
        setButton.text = qsTr("Set Master Password…");
        plainButton.text = qsTr("Save as Plain Text");
        plainButton.icon.name = "document-save";
        setButton.forceActiveFocus();
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: 16

        // It is a question: the asking crocodile, as in MessageBoxDialog.
        Image {
            source: "qrc:/qt/qml/Termigator/qml/assets/status/croc-question.png"
            sourceSize: Qt.size(96, 96)
            Layout.preferredWidth: 96
            Layout.preferredHeight: 96
            Layout.alignment: Qt.AlignTop
        }
        QQC2.Label {
            // A wrapping label is as wide as its unwrapped text: that would size the window.
            Layout.preferredWidth: Kirigami.Units.gridUnit * 24
            Layout.fillWidth: true
            text: qsTr("Without a master password this password is saved as plain text. Anyone who gets a copy of your configuration or a backup can read it.")
            wrapMode: Text.Wrap
        }
    }

    Connections {
        target: dlg.buttons

        function onDiscarded() {
            dlg.plain = true;
            dlg.accept();
        }
    }
}
