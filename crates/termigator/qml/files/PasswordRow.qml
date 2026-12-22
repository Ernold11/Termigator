import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

// The password was typed in the terminal and is not saved: offer to ask for it here.
RowLayout {
    id: root

    required property string buttonName
    required property var askPassword

    Layout.fillWidth: true

    QQC2.Button {
        objectName: root.buttonName
        text: qsTr("Enter password…")
        icon.name: "dialog-password"
        onClicked: root.askPassword()
    }
}
