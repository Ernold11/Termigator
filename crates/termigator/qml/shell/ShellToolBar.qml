pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator.Look
import "keys.js" as KeyNames

// One compact row — Quick connect, New ▾, Split ▾, Commander, tunnels, MultiExec, and ☰ with the menus
// while the menu bar is hidden (View → Show menubar, Ctrl+Shift+M; Alt on Windows), as in KDE applications.
// Everything on it is a menu action too, so View → Show toolbar can hide it.
QQC2.ToolBar {
    id: bar

    required property var shellActions
    required property var controller
    property var quickConnectHandler: null
    property bool menuButtonShown: false
    property bool sidebarRight: false
    property int runningTunnels: 0
    property int multiexecTargets: -1
    property int multiexecEligible: 0
    // The shells of New ▾ → Local shell: [{text, enabled, icon, fn} or "-"] (PanesArea.shellMenuEntries).
    property var shellEntries: () => []
    // Icons and their tooltips (☰ has the names), and MultiExec's name while it is on.
    // Styled: the wordmark gives way first, then the field shrinks, then Connect, then that name.
    // Worked out from the texts, not from the buttons' widths, which depend on the name.
    readonly property bool multiexecNamed: multiexecTargets >= 0 && width >= (Look.styled ? needed(false, 200) : 56 * Kirigami.Units.gridUnit)
    readonly property bool connectShown: Look.styled ? width >= needed(true, 200) : width >= 42 * Kirigami.Units.gridUnit
    readonly property int tunnelBadge: Look.styled ? runningTunnels : 0
    readonly property int multiexecBadge: Look.styled && multiexecTargets > 0 ? multiexecTargets : 0
    // Tighter buttons where the roomy ones would not fit.
    readonly property int buttonPadding: width >= needed(false, 200, 10) ? 10 : 5

    FontMetrics {
        id: metrics

        font: newButton.font
    }

    function badgeWidth(n) {
        return Math.max(18, Math.ceil(metrics.advanceWidth(String(n))) + 8);
    }

    // The width of the styled row: the logo, the field, Connect, the buttons.
    function needed(connect, field, pad) {
        const p = pad ?? 5;
        const named = text => 2 * p + 23 + Math.ceil(metrics.advanceWidth(text));
        const badge = n => n > 0 ? badgeWidth(n) + 6 - p : 0;
        return 40 + field + (connect ? connectButton.implicitWidth + 12 : 0)
            + named(qsTr("New")) + 4 * (2 * p + 18) + (multiexecTargets >= 0 ? named(qsTr("MultiExec")) : 2 * p + 18)
            + 2 * 32 + badge(tunnelBadge) + badge(multiexecBadge) + 13 + (menuButtonShown ? 13 + 32 : 0) + 24 + leftPadding + rightPadding;
    }
    // What the bar shows by name, so ☰ leaves it out (New ▾ stands for File → New tab / New connection).
    readonly property var shownActions: ({
            "file.new_tab": true,
            "file.new_connection": true,
            "file.quick_connect": true
        })

    signal quickConnectFailed(string message)
    signal tunnelsRequested(QQC2.Menu menu, Item button)

    component Badge: Rectangle {
        property int count
        property color ink

        visible: count > 0
        anchors.right: parent?.right
        anchors.rightMargin: 4
        anchors.verticalCenter: parent?.verticalCenter
        width: Math.max(height, number.implicitWidth + 8)
        height: 18
        radius: height / 2

        QQC2.Label {
            id: number

            anchors.centerIn: parent
            text: parent.count
            color: parent.ink
            font.pointSize: Kirigami.Theme.defaultFont.pointSize * 0.85
            font.bold: true
        }
    }

    component ActionButton: QQC2.ToolButton {
        required property string actionId
        property int badge: 0
        property string note // added to the name and the tooltip
        property QQC2.Menu menu: null // while it is open the tooltip would cover its first entries

        objectName: "tb_" + actionId

        // Shorter than the action's own text.
        required property string label
        required property string glyph

        readonly property var command: bar.shellActions.actions[actionId] ?? null
        action: command
        text: label
        icon.name: Look.ownIcon(glyph)
        // KDE's style gives every named button an Alt+letter, which the terminal would lose.
        Kirigami.MnemonicData.enabled: false
        property bool named: false
        display: named ? QQC2.AbstractButton.TextBesideIcon : QQC2.AbstractButton.IconOnly
        rightPadding: badge > 0 ? bar.badgeWidth(badge) + 6 + (display === QQC2.AbstractButton.IconOnly ? 4 : 0) : undefined
        Binding on horizontalPadding {
            when: Look.styled
            value: bar.buttonPadding
        }
        Accessible.name: command ? bar.shellActions.plain(command.text) + (note !== "" ? " (" + note + ")" : "") : ""
        QQC2.ToolTip.visible: (hovered || pointed) && command !== null && !menu?.visible
        QQC2.ToolTip.text: command ? (command.tip || bar.shellActions.plain(command.text)) + (note !== "" ? "\n" + note : "") : ""
        QQC2.ToolTip.delay: 700
        // A disabled button is never `hovered`.
        readonly property bool pointed: !enabled && barHover.hovered && contains(mapFromItem(barHover.parent, barHover.point.position))
    }

    RowLayout {
        anchors.fill: parent
        spacing: 2

        HoverHandler {
            id: barHover
        }

        Image {
            objectName: "tbLogo"
            visible: Look.styled && bar.width >= 45 * Kirigami.Units.gridUnit
            source: "qrc:/qt/qml/Termigator/qml/assets/termigator-croc.png"
            sourceSize: Qt.size(64, 64)
            mipmap: true
            Layout.preferredWidth: 34
            Layout.preferredHeight: 34
            Layout.rightMargin: 6
        }
        QQC2.Label {
            visible: Look.styled && bar.width >= bar.needed(true, 300, 10) + implicitWidth + Layout.rightMargin
            text: "Termigator"
            font.pointSize: Kirigami.Theme.defaultFont.pointSize * (Look.windows ? 1.1 : 1.3)
            font.weight: Look.windows ? Font.DemiBold : Font.Bold
            Layout.rightMargin: 2 * Kirigami.Units.gridUnit
        }

        QuickConnectField {
            id: quick

            controller: bar.controller
            handler: bar.quickConnectHandler
            Layout.fillWidth: true
            Layout.minimumWidth: 80
            Layout.maximumWidth: Layout.preferredWidth
            Layout.preferredWidth: Look.styled ? Math.max(200, Math.min(300, bar.width - bar.needed(bar.connectShown, 0, bar.buttonPadding))) : 300
            onFailed: message => bar.quickConnectFailed(message)
        }
        QQC2.Button {
            id: connectButton

            objectName: "tbConnect"
            Kirigami.MnemonicData.enabled: false
            visible: bar.connectShown
            enabled: quick.enabled
            text: qsTr("Connect")
            highlighted: true
            Layout.leftMargin: 4
            Layout.rightMargin: 8
            // Nothing typed: the recent targets, as a click in the field.
            onClicked: quick.text.trim() === "" ? quick.showList() : quick.connect()
        }

        QQC2.ToolButton {
            id: newButton

            objectName: "tbNew"
            Kirigami.MnemonicData.enabled: false

            readonly property var newTab: bar.shellActions.actions["file.new_tab"] ?? null

            text: qsTr("New")
            Binding on horizontalPadding {
                when: Look.styled
                value: bar.buttonPadding
            }
            icon.name: "list-add"
            display: QQC2.AbstractButton.TextBesideIcon
            enabled: newTab !== null && newTab.enabled
            onClicked: newTab.trigger()
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.text: KeyNames.text(qsTr("New local shell (Ctrl+Shift+T) — arrow: new connection"))
            QQC2.ToolTip.delay: 700
        }

        Component {
            id: newMenuSeparator

            QQC2.MenuSeparator {}
        }

        // Its own short text: under "New" the action's full name would widen the whole menu.
        Component {
            id: newMenuCommander

            QQC2.MenuItem {
                text: qsTr("Commander…")
                icon.name: "document-swap"
                onTriggered: bar.shellActions.actions["file.new_commander_tab"].trigger()
            }
        }

        Component {
            id: shellsMenu

            AppMenu {
                title: qsTr("Local shell")
                icon.name: bar.controller.themeIconName("utilities-terminal")
            }
        }
        Component {
            id: shellItem

            AppMenuItem {}
        }

        // The arrow half of the split button.
        QQC2.ToolButton {
            objectName: "tbNewMenu"
            icon.name: "arrow-down"
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: qsTr("New connection")
            onClicked: {
                if (!bar.newMenu) {
                    bar.newMenu = bar.shellActions.buildMenu("File/New connection", bar);
                    bar.newMenu.addItem(newMenuSeparator.createObject(bar.newMenu.contentItem));
                    bar.newMenu.addItem(newMenuCommander.createObject(bar.newMenu.contentItem));
                    const shells = shellsMenu.createObject(bar) as QQC2.Menu;
                    for (const e of bar.shellEntries())
                        shells.addItem(e === "-" ? newMenuSeparator.createObject(shells.contentItem) : shellItem.createObject(shells.contentItem, {
                            "text": e.text,
                            "enabled": e.enabled,
                            "icon.name": e.icon,
                            "run": e.fn
                        }));
                    bar.newMenu.addMenu(shells);
                }
                bar.newMenu.popup(newButton, 0, newButton.height);
            }
        }

        Item {
            Layout.fillWidth: true
        }

        ActionButton {
            id: sidebarButton

            readonly property string hint: checked ? qsTr("Hide side panel") : qsTr("Show side panel")

            actionId: "view.sidebar"
            label: qsTr("Side panel")
            glyph: bar.sidebarRight ? "tg-panel-right" : "tg-panel-left"
            focusPolicy: Qt.TabFocus
            QQC2.ToolTip.text: {
                const keys = bar.shellActions.keyMap[actionId] ?? [];
                return keys.length > 0 ? qsTr("%1 (%2)").arg(hint).arg(KeyNames.text(keys[0])) : hint;
            }
            Binding on icon.color {
                when: Look.styled
                value: sidebarButton.checked ? Look.readableAccent(Look.accent, Look.bar) : Look.text
            }
            // Keep the action (and the menu) checked, but use ink rather than a checked fill.
            Binding {
                target: Look.styled ? sidebarButton.background : null
                property: "color"
                value: sidebarButton.down ? Look.press : sidebarButton.hovered ? Look.hover : "transparent"
            }
        }
        ActionButton {
            actionId: "file.new_commander_tab"
            label: qsTr("Commander")
            glyph: "tg-commander"
        }
        ActionButton {
            id: splitButton

            actionId: "view.split_right"
            label: qsTr("Split")
            glyph: "tg-split"
        }
        // The arrow half: right or down.
        QQC2.ToolButton {
            objectName: "tbSplitMenu"
            icon.name: "arrow-down"
            display: QQC2.AbstractButton.IconOnly
            enabled: splitButton.enabled
            Accessible.name: qsTr("Split direction")
            onClicked: splitMenu.popup(splitButton, 0, splitButton.height)

            AppMenu {
                id: splitMenu

                objectName: "splitMenu"

                QQC2.MenuItem {
                    action: bar.shellActions.actions["view.split_right"] ?? null
                }
                QQC2.MenuItem {
                    action: bar.shellActions.actions["view.split_down"] ?? null
                }
            }
        }
        ActionButton {
            id: tunnelsButton

            actionId: "tools.tunnels"
            action: null
            label: qsTr("Tunnels")
            glyph: "tg-tunnel"
            badge: bar.tunnelBadge
            menu: tunnelsMenu
            note: Look.styled && bar.runningTunnels > 0 ? qsTr("%1 running").arg(bar.runningTunnels) : ""
            enabled: command !== null && command.enabled
            onClicked: bar.tunnelsRequested(tunnelsMenu, tunnelsButton)

            AppMenu {
                id: tunnelsMenu
            }

            Badge {
                objectName: "tunnelBadge"
                count: parent.badge
                color: Look.accent
                ink: Look.accentText
            }
        }
        ActionButton {
            id: multiexecButton

            readonly property bool on: bar.multiexecTargets >= 0

            actionId: "session.multiexec"
            label: qsTr("MultiExec")
            glyph: "tg-multiexec"
            named: bar.multiexecNamed
            // Only the button: the shortcut and the menu entry stay as they are.
            enabled: action !== null && action.enabled && (!Look.styled || on || bar.multiexecEligible > 0)
            badge: bar.multiexecBadge
            note: !Look.styled ? "" : on ? qsTr("on, %1 session(s)").arg(bar.multiexecTargets) : enabled ? "" : qsTr("no remote session to type into")

            // Behind the icon and the name, over the style's own checked tint.
            Rectangle {
                z: -0.5 // above the background
                anchors.fill: parent
                visible: Look.styled && multiexecButton.on
                radius: Look.radius
                color: Qt.tint(Look.bar, Qt.alpha(Kirigami.Theme.neutralTextColor, 0.2))
                border.color: Kirigami.Theme.neutralTextColor
                border.width: 1
            }
            Badge {
                objectName: "multiexecBadge"
                count: multiexecButton.badge
                color: Kirigami.Theme.neutralTextColor
                ink: Look.dark ? Kirigami.Theme.backgroundColor : Kirigami.Theme.textColor
            }
        }
        QQC2.ToolSeparator {
            visible: Look.styled && bar.menuButtonShown
            padding: 0
        }

        // A new copy on every click: submenus an area fills (Snippets) are current.
        QQC2.ToolButton {
            id: menuButton

            objectName: "tbMenu"
            visible: bar.menuButtonShown
            icon.name: "application-menu"
            display: QQC2.AbstractButton.IconOnly
            Accessible.name: qsTr("Menu")
            QQC2.ToolTip.visible: hovered && !bar.mainMenu?.visible
            QQC2.ToolTip.text: Qt.platform.os === "windows" ? qsTr("Menu (Alt or Ctrl+Shift+M shows the menu bar)") : KeyNames.text(qsTr("Menu (Ctrl+Shift+M shows the menu bar)"))
            QQC2.ToolTip.delay: 700
            onClicked: {
                if (bar.mainMenu)
                    bar.mainMenu.destroy();
                bar.mainMenu = bar.shellActions.buildHamburger(bar, bar.shownActions);
                // Right under the button, right edges aligned, as KHamburgerMenu does.
                const m = bar.mainMenu;
                m.popup(menuButton, menuButton.width - m.implicitWidth, menuButton.height);
            }
        }
    }

    readonly property alias splitMenu: splitMenu
    readonly property alias tunnelsMenu: tunnelsMenu
    property QQC2.Menu newMenu: null
    property QQC2.Menu mainMenu: null
}
