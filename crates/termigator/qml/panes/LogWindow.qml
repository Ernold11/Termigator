import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import Termigator
import Termigator.Look
import "../sidebar/workloads.js" as Workloads

// A container's log in a window of its own (Show Logs). Its `tab` is a PaneTab outside
// PanesArea.tabList: not saved with the session, not in MultiExec, not asked about. TabOps opens,
// restarts and closes it and makes it a tab of the main window (Open as Tab), session and all.
QQC2.ApplicationWindow {
    id: win

    required property var area
    property var tab: null
    property var view: null // a TerminalView
    readonly property var session: tab?.session ?? null
    readonly property var term: view?.term ?? null
    // The container as Hosts lists it now, null once no terminal of its host is open.
    readonly property var row: tab ? area.shell.workloadRow(tab.conn, tab.workload) : null
    readonly property string ended: {
        if (!session?.finished)
            return "";
        if (!session.logsCompleted)
            return qsTr("The connection to the host failed or was lost.");
        return row && (row.state === "stopped" || row.state === "bad" && row.status.startsWith("Exited"))
            ? qsTr("The container has stopped. Its log stays here to read.") : qsTr("The log has ended.");
    }
    readonly property alias latest: latestButton
    readonly property alias info: infoLabel.text

    function follow(next) {
        const old = view;
        tab = next;
        view = area.tabContent.createObject(holder, {
            "tab": next,
            "plain": true
        });
        view.anchors.fill = holder;
        if (old)
            old.destroy();
    }

    function message(text) {
        box.text = text;
        box.open();
    }

    function refresh() {
        if (tab)
            area.shell.refreshWorkload(tab.conn);
    }

    function keys(id) {
        return area.shell.shellActions.keyMap[id] || [];
    }

    // The detachedWindow actions that make sense for a log, and the terminal's for the mouse.
    function run(id) {
        switch (id) {
        case "detached.close_tab":
            return close();
        case "detached.attach":
            return area.logToTab(win);
        case "detached.fullscreen":
            return visibility === Window.FullScreen ? showNormal() : showFullScreen();
        }
        const call = {
            "view.zoom_in": "zoomIn",
            "view.zoom_out": "zoomOut",
            "view.zoom_reset": "resetZoom",
            "edit.copy": "copy"
        }[id];
        if (call && view)
            view[call]();
    }

    title: (tab?.title ?? "") + " — Termigator"
    transientParent: null // as DetachedWindow's
    minimumWidth: 360
    minimumHeight: 200
    color: area.shell.seeThrough ? "transparent" : palette.window

    onEndedChanged: refresh() // did the container stop?
    onClosing: close => {
        close.accepted = false;
        area.closeLog(win);
    }

    component Tool: QQC2.ToolButton {
        id: tool

        property string tip

        focusPolicy: Qt.TabFocus
        Accessible.name: text
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.text: tip
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
    }

    header: QQC2.ToolBar {
        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Rectangle {
                objectName: "logMark"
                Layout.leftMargin: Kirigami.Units.smallSpacing
                Layout.rightMargin: Kirigami.Units.smallSpacing
                implicitWidth: 8
                implicitHeight: 8
                radius: 2
                color: {
                    switch (win.row?.state ?? (win.ended === "" ? "running" : "")) {
                    case "running": return Kirigami.Theme.positiveTextColor;
                    case "busy": return Kirigami.Theme.neutralTextColor;
                    case "bad": return Kirigami.Theme.negativeTextColor;
                    default: return "transparent";
                    }
                }
                border.width: color.a === 0 ? 1 : 0
                border.color: Kirigami.Theme.disabledTextColor
            }
            QQC2.Label {
                Layout.maximumWidth: win.width / 2
                text: win.tab?.workload?.name ?? ""
                textFormat: Text.PlainText
                font.weight: Font.DemiBold
                elide: Text.ElideRight
            }
            QQC2.Label {
                id: infoLabel

                Layout.fillWidth: true
                text: [win.tab?.conn?.label || win.tab?.conn?.host || "", win.row ? Workloads.shortStatus(win.row) : ""].filter(Boolean).join(" · ")
                textFormat: Text.PlainText
                color: Look.styled ? Look.muted : Kirigami.Theme.disabledTextColor
                elide: Text.ElideRight
            }
            Tool {
                objectName: "logFind"
                icon.name: "edit-find"
                display: QQC2.AbstractButton.IconOnly
                text: qsTr("Find")
                tip: qsTr("Find in this log")
                checkable: false
                checked: win.view?.findBar.visible ?? false
                onClicked: win.view.toggleFind()
            }
            Tool {
                objectName: "logSave"
                icon.name: "document-save"
                display: QQC2.AbstractButton.IconOnly
                text: qsTr("Save to File…")
                tip: qsTr("Save what this window holds of the log to a file")
                onClicked: win.session.saveOutput()
            }
            Tool {
                objectName: "logToTab"
                icon.name: "tab-new"
                display: QQC2.AbstractButton.TextBesideIcon
                text: qsTr("Open as Tab")
                tip: qsTr("Move this log to a tab of the main window")
                onClicked: Qt.callLater(win.area.logToTab, win)
            }
        }
    }

    Item {
        id: holder

        anchors.fill: parent
        focus: true
    }

    // Scrolled up, the log stays where it is read; this goes back to the newest lines.
    QQC2.Button {
        id: latestButton

        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.rightMargin: Kirigami.Units.gridUnit * 1.5
        anchors.bottomMargin: Kirigami.Units.largeSpacing + (win.view?.findBar.visible ? win.view.findBar.height : 0)
        visible: win.term !== null && win.term.scrollbarCurrentValue < win.term.scrollbarMaximum
        highlighted: true
        focusPolicy: Qt.NoFocus
        icon.name: "go-down"
        text: qsTr("Latest")
        onClicked: {
            win.view.scrollToValue(win.term.scrollbarMaximum);
            win.view.focusTerminal();
        }
    }

    footer: Rectangle {
        objectName: "logEnded"
        visible: win.ended !== ""
        implicitHeight: endedRow.implicitHeight + 2 * Kirigami.Units.smallSpacing
        color: win.session?.logsCompleted ? Look.notice(Kirigami.Theme.neutralTextColor) : Look.notice(Kirigami.Theme.negativeTextColor)
        Accessible.role: Accessible.AlertMessage
        Accessible.name: win.ended

        RowLayout {
            id: endedRow

            anchors.fill: parent
            anchors.leftMargin: Kirigami.Units.largeSpacing
            anchors.rightMargin: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.largeSpacing

            QQC2.Label {
                Layout.fillWidth: true
                text: win.ended
                wrapMode: Text.Wrap
            }
            QQC2.Button {
                objectName: "logFollow"
                icon.name: "view-refresh"
                text: qsTr("Follow Again")
                // Later: it replaces the session this bar tells about.
                onClicked: Qt.callLater(win.area.restartTab, win.tab)
            }
        }
    }

    // Hosts asks only while its own window is in use.
    Timer {
        interval: 15000
        repeat: true
        triggeredOnStart: true
        running: win.visible && win.active
        onTriggered: win.refresh()
    }

    Shortcut {
        sequences: win.keys("detached.close_tab")
        onActivated: win.run("detached.close_tab")
    }
    Shortcut {
        sequences: win.keys("detached.attach")
        onActivated: win.run("detached.attach")
    }
    Shortcut {
        sequences: win.keys("detached.fullscreen")
        onActivated: win.run("detached.fullscreen")
    }

    InputBindings {
        window: win
        bindings: win.area.shell.shortcuts.detachedMouse
        onTriggered: id => win.run(id)
    }

    MessageBox {
        id: box

        title: "Termigator"
    }

    AppPalette {
        target: win
    }
}
