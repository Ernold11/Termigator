import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator.Look

// A host whose saved password is sealed: the vault asks for the master password first.
Rectangle {
    id: root

    required property string bannerName
    required property string vaultTextName
    required property string unlockButtonName
    required property var unlock

    objectName: root.bannerName
    Layout.fillWidth: true
    implicitHeight: vaultBox.implicitHeight + 12
    color: Look.notice(Kirigami.Theme.neutralTextColor)
    border.color: Kirigami.Theme.neutralTextColor
    border.width: 1
    radius: 3
    Accessible.role: Accessible.AlertMessage
    Accessible.name: vaultText.text

    ColumnLayout {
        id: vaultBox

        anchors.fill: parent
        anchors.margins: 6
        spacing: 4

        RowLayout {
            Layout.fillWidth: true
            spacing: 6

            Kirigami.Icon {
                source: "folder-locked"
                color: Kirigami.Theme.negativeTextColor
                Layout.preferredWidth: Kirigami.Units.iconSizes.small
                Layout.preferredHeight: Kirigami.Units.iconSizes.small
                Layout.alignment: Qt.AlignTop
            }
            QQC2.Label {
                id: vaultText

                objectName: root.vaultTextName
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: qsTr("The saved password is locked. Enter the master password to continue.")
            }
        }
        QQC2.Button {
            objectName: root.unlockButtonName
            Layout.alignment: Qt.AlignLeft
            text: qsTr("Unlock…")
            onClicked: root.unlock()
        }
    }
}
