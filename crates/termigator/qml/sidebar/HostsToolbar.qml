import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator.Look
import "../shell/keys.js" as KeyNames

// The host list's toolbar: the search with compact Add ▾ / local-shell buttons beside it.
// HostsPanel aliases `search` and the shell button from here.
RowLayout {
    id: toolbar

    required property var panel

    readonly property alias searchField: searchInput
    readonly property alias addButton: addTool
    readonly property alias shellButton: shellTool
    readonly property alias shellMenuButton: shellMenuTool

    spacing: 2

    Kirigami.ActionTextField {
        id: searchInput

        Layout.fillWidth: true
        placeholderText: Look.styled ? qsTr("Search hosts") : qsTr("Search…")
        placeholderTextColor: Qt.alpha(Kirigami.Theme.textColor, Look.hintAlpha)
        Accessible.name: qsTr("Filter list")
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.text: KeyNames.text(qsTr("Filter by label, host, user, tag, command or container (Ctrl+Shift+H from anywhere)"))
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        KeyNavigation.tab: toolbar.panel.list
        leftActions: Kirigami.Action {
            icon.name: "search"
        }
        rightActions: Kirigami.Action {
            icon.name: "edit-clear"
            visible: searchInput.text !== ""
            onTriggered: searchInput.clear()
        }
        onTextChanged: {
            toolbar.panel.finishFold();
            toolbar.panel.hosts.setFilter(text);
        }
        // hostlist.clear_search
        Keys.onEscapePressed: event => {
            searchInput.clear();
            event.accepted = true;
        }
    }

    QQC2.ToolButton {
        id: addTool

        objectName: "sidebarAdd"
        icon.name: "list-add"
        display: QQC2.AbstractButton.IconOnly
        Accessible.name: qsTr("Add")
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.text: qsTr("Add a connection, favorite or folder; import sessions")
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        onClicked: {
            if (toolbar.panel.addMenu)
                toolbar.panel.addMenu.destroy();
            toolbar.panel.addMenu = toolbar.panel.buildAddMenu();
            toolbar.panel.addMenu.popup(addTool, 0, addTool.height);
        }
    }

    // A split button like the toolbar's New: the button opens the default shell, the
    // arrow lists the shells (/etc/shells; Windows: cmd, PowerShell, WSL).
    QQC2.ToolButton {
        id: shellTool

        objectName: "sidebarShell"
        visible: !Look.styled // there New ▾ has it, with the choice of the shell
        icon.name: Kirigami.Settings.style === "org.kde.desktop" ? "utilities-terminal" : "utilities-terminal-symbolic" // other styles tint it into a square
        text: qsTr("Shell")
        display: QQC2.AbstractButton.TextBesideIcon
        enabled: toolbar.panel.shell.newLocalShell !== null
        Accessible.name: qsTr("New local shell")
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.text: qsTr("New local shell — arrow: choose the shell")
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        onClicked: toolbar.panel.openShell("")
    }

    QQC2.ToolButton {
        id: shellMenuTool

        objectName: "sidebarShellMenu"
        visible: shellTool.visible
        icon.name: "arrow-down"
        display: QQC2.AbstractButton.IconOnly
        enabled: shellTool.enabled
        Accessible.name: qsTr("Choose the local shell")
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.text: qsTr("Choose the local shell")
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        onClicked: toolbar.panel.popupShellMenu()
    }
}
