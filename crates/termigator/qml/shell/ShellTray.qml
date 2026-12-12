import QtQuick
import QtQuick.Window
import Qt.labs.platform as Platform

// The system tray icon (window.tray_icon): a click toggles the window, a double click restores it.
// The only one: a second start hands over to this process (single_instance), so no duplicate.
// ShellWindow aliases the menu items and the icon itself.
Platform.SystemTrayIcon {
    id: tray

    required property var shell

    // On Windows a double click also sends the single click first: wait the double-click interval
    // so it does not hide the window just before the double click brings it back.
    property Timer clickTimer: Timer {
        interval: Application.styleHints.mouseDoubleClickInterval
        onTriggered: tray.shell.toggleVisible()
    }

    readonly property alias showItem: trayShow
    readonly property alias hideItem: trayHide
    readonly property alias quitItem: trayQuit

    visible: shell.controller.windowBool("tray_icon", true) && available
    icon.source: shell.controller.trayIconUrl
    icon.name: shell.controller.trayIconName
    tooltip: "Termigator"
    // visible: false — the KDE platform theme maps a menu's `visible` (meant for menu-bar
    // menus) to showing it, so the default true popped the context menu up at start; on
    // Wayland a popup with no parent window is refused ("Failed to create grabbing popup").
    // The tray still exports the menu (DBusMenu) and Plasma shows it on a right click.
    menu: Platform.Menu {
        visible: false

        Platform.MenuItem {
            id: trayShow

            text: qsTr("Show / Restore")
            enabled: !tray.shell.visible || tray.shell.visibility === Window.Minimized
            onTriggered: tray.shell.restoreWindow()
        }
        Platform.MenuItem {
            id: trayHide

            text: qsTr("Hide")
            enabled: tray.shell.visible
            onTriggered: tray.shell.hideWindow()
        }
        Platform.MenuSeparator {}
        // Ends everything, like File → Quit: the close question, then shuttingDown().
        Platform.MenuItem {
            id: trayQuit

            text: qsTr("Exit")
            onTriggered: tray.shell.requestQuit()
        }
    }
    onActivated: reason => {
        if (reason === Platform.SystemTrayIcon.DoubleClick) {
            clickTimer.stop();
            shell.restoreWindow();
        } else if (reason === Platform.SystemTrayIcon.Trigger) {
            if (shell.onWindows)
                clickTimer.restart();
            else
                shell.toggleVisible();
        }
    }
}
