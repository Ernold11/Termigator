pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Controls.impl as Impl
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import Termigator.Look

ColumnLayout {
    id: group

    required property string title
    required property var fields
    required property var summaries
    property list<string> problems: []

    readonly property GroupedDialog dialog: Window.window as GroupedDialog
    readonly property var keys: Object.keys(fields)
    readonly property var changes: dialog?.ready ? keys.filter(key => dialog.values[key] !== dialog.defaults[key]) : []
    readonly property int problemMask: dialog?.ready ? problems.reduce((mask, text, i) => text === "" ? mask : mask | (1 << i), 0) : 0
    property int previousProblems: 0
    property bool revealPending: false

    readonly property bool changed: changes.length !== 0
    readonly property bool invalid: !opened && problemMask !== 0
    readonly property string summary: invalid ? problems.find(text => text !== "") : changed ? changes.map(key => summaries[key] || qsTr("Changed")).join(", ") : qsTr("Default")
    property bool opened: false
    default property alias content: formLayout.data
    readonly property alias header: header
    readonly property real extraHeight: body.implicitHeight
    onProblemMaskChanged: {
        if ((problemMask & ~previousProblems) !== 0)
            opened = true;
        previousProblems = problemMask;
    }
    onOpenedChanged: revealPending = opened
    onHeightChanged: if (revealPending)
        Qt.callLater(showGroup)

    function showGroup() {
        if (revealPending) {
            revealPending = false;
            dialog.reveal(group, dialog.scrollBody.edge);
        }
    }

    Layout.fillWidth: true
    Layout.minimumWidth: implicitWidth
    spacing: 0

    QQC2.Button {
        id: header

        Layout.fillWidth: true
        Layout.minimumWidth: 0
        flat: true
        hoverEnabled: true
        leftPadding: Kirigami.Units.smallSpacing * 2
        rightPadding: leftPadding
        implicitWidth: 0
        implicitHeight: Math.max(Look.controlHeight, implicitContentHeight + 2 * Kirigami.Units.smallSpacing)
        text: group.title
        Accessible.role: Accessible.Button
        Accessible.name: group.title
        Accessible.description: group.opened ? qsTr("Expanded. %1").arg(group.summary) : qsTr("Collapsed. %1").arg(group.summary)
        QQC2.ToolTip.visible: hovered && summaryLabel.truncated
        QQC2.ToolTip.text: group.summary
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        onClicked: group.opened = !group.opened
        Keys.onReturnPressed: group.dialog.accept()
        Keys.onEnterPressed: group.dialog.accept()

        background: Rectangle {
            color: header.down ? (Look.styled ? Look.press : Qt.alpha(Kirigami.Theme.textColor, 0.14))
                : header.hovered || group.opened ? (Look.styled ? Look.hover : Qt.alpha(Kirigami.Theme.textColor, 0.08)) : "transparent"

            Rectangle {
                width: parent.width
                height: 1
                color: Look.styled ? Look.line : Qt.alpha(Kirigami.Theme.textColor, 0.2)
            }
            Rectangle {
                anchors.fill: parent
                visible: header.visualFocus
                color: "transparent"
                border.color: Kirigami.Theme.focusColor
            }
        }

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing * 2

            Impl.ColorImage {
                Layout.preferredWidth: 14
                Layout.preferredHeight: 14
                sourceSize: Qt.size(14, 14)
                source: "qrc:/qt/qml/Termigator/Style/images/" + (group.opened ? "down.svg" : "right.svg")
                mirror: !group.opened && header.mirrored
                color: Look.styled ? Look.text : Kirigami.Theme.textColor
            }
            QQC2.Label {
                text: group.title
                Accessible.ignored: true
                font.bold: true
            }
            QQC2.Label {
                id: summaryLabel

                text: group.summary
                Accessible.ignored: true
                textFormat: Text.PlainText
                maximumLineCount: 1
                elide: Text.ElideRight
                horizontalAlignment: Text.AlignRight
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                font.bold: group.changed || group.invalid
                color: group.invalid || group.changed
                    ? Look.readableAccent(group.invalid ? Kirigami.Theme.negativeTextColor : Look.styled ? Look.accent : Kirigami.Theme.highlightColor, Look.styled ? Look.side : Kirigami.Theme.backgroundColor)
                    : Look.styled ? Look.muted : Qt.alpha(Kirigami.Theme.textColor, 0.75)
            }
        }
    }

    Item {
        id: body

        // Keep the form polished and contributing its width even when it cannot be tabbed into.
        implicitWidth: formLayout.implicitWidth
        implicitHeight: group.opened ? formLayout.implicitHeight + 2 * Kirigami.Units.smallSpacing : 0
        Layout.fillWidth: true
        Layout.minimumWidth: implicitWidth
        clip: !group.opened
        opacity: group.opened ? 1 : 0
        enabled: group.opened

        ColumnLayout {
            id: formLayout

            x: 0
            y: Kirigami.Units.smallSpacing
            width: body.width
        }
    }
}
