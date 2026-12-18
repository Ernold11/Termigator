import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

// QMessageBox.warning / information (OK) and QMessageBox.question (Yes / No) for the vault dialogs.
// A window of its own, like the other dialogs here: the MessageDialog of QtQuick.Dialogs keeps a
// raw pointer into the window it was opened over and crashes once that window is gone. Accepted =
// OK / Yes; the caller of a question connects `accepted`.
VaultDialog {
    id: dlg

    property string text
    property bool question: false
    property string yesText: qsTr("Yes") // what Yes does
    property string noText: qsTr("Cancel")
    // A status crocodile beside the text (assets/status/croc-<name>.png, e.g. "warning"); "" = none.
    property string croc

    modality: Qt.ApplicationModal
    minWidth: 360
    standardButtons: question ? (QQC2.DialogButtonBox.Yes | QQC2.DialogButtonBox.No) : QQC2.DialogButtonBox.Ok
    onVisibleChanged: {
        if (!visible && host.messageWindow === dlg)
            host.messageWindow = null;
    }
    Component.onCompleted: {
        if (question) {
            buttons.standardButton(QQC2.DialogButtonBox.Yes).text = yesText;
            buttons.standardButton(QQC2.DialogButtonBox.No).text = noText;
        }
        buttons.forceActiveFocus();
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: 16

        Image {
            visible: dlg.croc !== ""
            source: dlg.croc === "" ? "" : "qrc:/qt/qml/Termigator/qml/assets/status/croc-" + dlg.croc + ".png"
            sourceSize: Qt.size(96, 96)
            Layout.preferredWidth: 96
            Layout.preferredHeight: 96
            Layout.alignment: Qt.AlignTop
        }
        QQC2.Label {
            Layout.fillWidth: true
            Layout.maximumWidth: 640
            text: dlg.text
            wrapMode: Text.Wrap
        }
    }
}
