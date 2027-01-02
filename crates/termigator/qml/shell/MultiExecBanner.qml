import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "keys.js" as KeyNames

// The MultiExec warning above the terminals, in the main window and in every
// detached one, naming the sessions that receive what is typed or pasted.
Rectangle {
    id: banner

    required property var shell

    readonly property string warning: KeyNames.text(qsTr("MultiExec — what you type or paste goes to %1 remote session(s): %2. Ctrl+Alt+M or Session → MultiExec stops it; new sessions stay out until included from the tab menu.")).arg(shell.multiexecTargets).arg(shell.multiexecNames || "—")

    objectName: "multiExecBanner"
    implicitHeight: row.implicitHeight + 8
    visible: shell.multiexecTargets >= 0
    // Tinted from our own background: the palette's neutral background stays light under a dark theme.
    color: Qt.tint(Kirigami.Theme.backgroundColor, Qt.alpha(Kirigami.Theme.neutralTextColor, 0.2))
    border.color: Kirigami.Theme.neutralTextColor
    border.width: 1
    Accessible.role: Accessible.AlertMessage
    Accessible.name: warning
    QQC2.ToolTip.visible: hover.hovered
    QQC2.ToolTip.text: "<span style='white-space:pre-wrap'>" + warning.replace(/&/g, "&amp;").replace(/</g, "&lt;") + "</span>"
    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

    HoverHandler {
        id: hover
    }

    RowLayout {
        id: row

        anchors.fill: parent
        anchors.margins: 4
        anchors.leftMargin: 8

        QQC2.Label {
            objectName: "multiExecLabel"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            elide: Text.ElideRight
            textFormat: Text.PlainText
            color: Kirigami.Theme.textColor
            font.weight: Font.DemiBold
            text: qsTr("MultiExec: typing goes to %1 session(s): %2").arg(banner.shell.multiexecTargets).arg(banner.shell.multiexecNames || "—")
        }

        QQC2.Button {
            objectName: "multiExecStop"
            text: qsTr("Stop")
            Accessible.name: qsTr("Stop MultiExec")
            Kirigami.MnemonicData.enabled: false
            focusPolicy: Qt.NoFocus
            onClicked: banner.shell.panes.terminalHost.setMultiexec(false)
        }
    }
}
