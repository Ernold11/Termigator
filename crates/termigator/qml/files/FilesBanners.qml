import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator.Look

// The Files panel's two notices above the listing: the terminal runs as another user (SFTP cannot
// switch users) and the experimental "browse as another user" session. FilesPanel places it in its
// column and forwards the panel reference here.
ColumnLayout {
    id: host

    required property var panel

    spacing: 6

    // SFTP cannot change user after login: say so when the terminal did (`sudo su func`).
    // The text takes the full width (the side dock is narrow), the buttons go below it.
    Rectangle {
        id: userSwitchMessage

        readonly property var u: host.panel.userSwitch
        readonly property bool tracked: u !== null && u.pid === host.panel.trackedShellPid
        readonly property alias text: userSwitchLabel.text
        readonly property alias deniedText: userSwitchDenied.text

        objectName: "filesUserSwitch"
        Layout.fillWidth: true
        implicitHeight: userSwitchBox.implicitHeight + 12
        visible: u !== null && !host.panel.localMode && host.panel.files.terminalUser !== host.panel.dismissedUserSwitch && !(host.panel.asUser !== null && host.panel.asUser.state === "ready" && host.panel.asUser.user === u.user)
        color: Look.notice(Kirigami.Theme.neutralTextColor)
        border.color: Kirigami.Theme.neutralTextColor
        border.width: 1
        radius: 3
        Accessible.role: Accessible.AlertMessage
        Accessible.name: userSwitchLabel.text + " " + userSwitchDenied.text

        ColumnLayout {
            id: userSwitchBox

            anchors.fill: parent
            anchors.margins: 6
            spacing: 4

            RowLayout {
                Layout.fillWidth: true
                spacing: 6

                Kirigami.Icon {
                    source: "dialog-warning"
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                    Layout.alignment: Qt.AlignTop
                }
                QQC2.Label {
                    id: userSwitchLabel

                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: {
                        const u = userSwitchMessage.u;
                        if (u === null)
                            return "";
                        const note = userSwitchMessage.tracked ? qsTr("Following its folder where %1 may go.").arg(u.login) : u.snippet ? "" : qsTr("Following its folder needs a bash or zsh prompt.");
                        return qsTr("The terminal runs as %1; Files still works as %2 (SFTP cannot switch users).").arg(u.user).arg(u.login) + (note ? " " + note : "");
                    }
                }
            }
            // A folder the terminal went to but the login user cannot open (`cd ~` as func).
            RowLayout {
                objectName: "filesUserSwitchDenied"
                Layout.fillWidth: true
                visible: userSwitchDenied.text !== ""
                spacing: 6

                Kirigami.Icon {
                    source: "folder-locked"
                    color: Kirigami.Theme.negativeTextColor
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                    Layout.alignment: Qt.AlignTop
                }
                QQC2.Label {
                    id: userSwitchDenied

                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: host.panel.files.listingError
                    textFormat: Text.PlainText
                }
            }
            // Wraps in the narrow side dock instead of pushing the frame wider.
            Flow {
                Layout.fillWidth: true
                spacing: 2

                QQC2.Button {
                    objectName: "filesUserSwitchFollow"
                    visible: userSwitchMessage.u !== null && userSwitchMessage.u.snippet && !userSwitchMessage.tracked
                    text: qsTr("Follow its folder")
                    icon.name: "folder-sync"
                    QQC2.ToolTip.text: qsTr("Types a one-line prompt hook into the terminal (clearing the line being typed), so the shell reports its folder")
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    onClicked: host.panel.shellTrackingRequested()
                }                QQC2.Button {
                    objectName: "filesUserSwitchBrowse"
                    visible: host.panel.asUser !== null && (host.panel.asUser.state === "off" || host.panel.asUser.state === "failed")
                    text: qsTr("Browse as another user")
                    icon.name: "system-switch-user"
                    QQC2.ToolTip.text: host.panel.asUser === null ? "" : qsTr("Experimental: runs %1 in a hidden terminal of its own").arg(host.panel.asUser.command)
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    onClicked: host.panel.files.startAsUser()
                }
                QQC2.Button {
                    objectName: "filesUserSwitchDismiss"
                    text: qsTr("Dismiss")
                    onClicked: host.panel.dismissedUserSwitch = host.panel.files.terminalUser
                }
            }
        }
    }

    // Files as another user (experimental): starting, the server's password question, on.
    Rectangle {
        id: asUserFrame

        readonly property var a: host.panel.asUser
        readonly property string state_: a === null ? "off" : a.state

        objectName: "filesAsUser"
        Layout.fillWidth: true
        implicitHeight: asUserBox.implicitHeight + 12
        visible: state_ !== "off" && !host.panel.localMode
        color: state_ === "failed" ? Look.notice(Kirigami.Theme.negativeTextColor) : Look.notice(Kirigami.Theme.neutralTextColor)
        border.color: state_ === "failed" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.neutralTextColor
        border.width: 1
        radius: 3
        Accessible.role: Accessible.AlertMessage
        Accessible.name: asUserText.text

        ColumnLayout {
            id: asUserBox

            anchors.fill: parent
            anchors.margins: 6
            spacing: 4

            RowLayout {
                Layout.fillWidth: true
                spacing: 6

                Kirigami.Icon {
                    source: asUserFrame.state_ === "failed" ? "dialog-error" : asUserFrame.state_ === "password" ? "dialog-password" : "system-switch-user"
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                    Layout.alignment: Qt.AlignTop
                }
                QQC2.Label {
                    id: asUserText

                    objectName: "filesAsUserText"
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: {
                        const a = asUserFrame.a;
                        if (a === null)
                            return "";
                        switch (a.state) {
                        case "starting":
                            return qsTr("Switching user (experimental): %1 …").arg(a.command);
                        case "password":
                            return qsTr("The server asks (sent once, never saved):");
                        case "ready":
                            return qsTr("Files works as %1 (experimental).").arg(a.user);
                        case "failed":
                            return qsTr("Could not browse as another user: %1").arg(a.error);
                        }
                        return "";
                    }
                }
            }
            QQC2.Label {
                objectName: "filesAsUserPrompt"
                Layout.fillWidth: true
                visible: asUserFrame.state_ === "password"
                wrapMode: Text.Wrap
                font.family: "monospace"
                text: asUserFrame.a !== null && asUserFrame.a.prompt ? asUserFrame.a.prompt : ""
            }
            QQC2.TextField {
                id: asUserPassword

                objectName: "filesAsUserPassword"
                Layout.fillWidth: true
                visible: asUserFrame.state_ === "password"
                echoMode: TextInput.Password
                Accessible.name: qsTr("Answer for the server")
                onVisibleChanged: if (visible)
                    forceActiveFocus()
                onAccepted: asUserSend.clicked()
            }
            Flow {
                Layout.fillWidth: true
                spacing: 2

                QQC2.Button {
                    id: asUserSend

                    objectName: "filesAsUserSend"
                    visible: asUserFrame.state_ === "password"
                    text: qsTr("Send")
                    onClicked: {
                        const typed = asUserPassword.text;
                        asUserPassword.text = "";
                        host.panel.files.answerAsUser(typed);
                    }
                }                QQC2.Button {
                    objectName: "filesAsUserRetry"
                    visible: asUserFrame.state_ === "failed"
                    text: qsTr("Try again")
                    onClicked: host.panel.files.startAsUser()
                }
                // The user-switch banner (and its Follow button) gives way to this frame once
                // Files works as the terminal's user; following its folder still needs the hook.
                QQC2.Button {
                    objectName: "filesAsUserFollow"
                    readonly property var u: host.panel.userSwitch
                    visible: asUserFrame.state_ === "ready" && u !== null && u.snippet && u.pid !== host.panel.trackedShellPid
                    text: qsTr("Follow its folder")
                    icon.name: "folder-sync"
                    QQC2.ToolTip.text: qsTr("Types a one-line prompt hook into the terminal (clearing the line being typed), so the shell reports its folder")
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    onClicked: host.panel.shellTrackingRequested()
                }
                QQC2.Button {
                    objectName: "filesAsUserStop"
                    text: asUserFrame.state_ === "ready" ? qsTr("Stop") : asUserFrame.state_ === "failed" ? qsTr("Close") : qsTr("Cancel")
                    onClicked: {
                        asUserPassword.text = "";
                        host.panel.files.stopAsUser();
                    }
                }
            }
        }
    }
}
