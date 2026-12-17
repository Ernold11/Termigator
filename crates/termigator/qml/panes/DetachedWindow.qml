import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import Termigator
import QtQuick.Window

// Tabs in a window of their own. Its tab menu comes from PanesArea.tabMenuEntries; the main
// window's shortcuts are not live here, only the keys of the detachedWindow context. Closing it asks about
// running sessions, then closes its tabs; PanesArea destroys it once the last tab is gone.
QQC2.ApplicationWindow {
    id: win

    required property var area
    required property int windowId
    readonly property alias view: paneView
    readonly property alias closeBox: closeBox

    function keys(id) {
        return area.shell.shellActions.keyMap[id] || [];
    }

    // The detachedWindow actions, and the terminal commands for the mouse (Ctrl+wheel zoom).
    function run(id) {
        const tab = paneView.currentTab;
        const view = tab ? paneView.views[tab.tabId] : null;
        switch (id) {
        case "detached.close_tab":
            return area.closeTab(tab);
        case "detached.attach":
            return area.attachTab(tab);
        case "detached.new_tab":
            return area.newShellIn(windowId);
        case "detached.multiexec":
            return area.shell.shellActions.actions["session.multiexec"].trigger();
        case "detached.fullscreen":
            return visibility === Window.FullScreen ? showNormal() : showFullScreen();
        }
        const viewCall = {
            "view.zoom_in": "zoomIn",
            "view.zoom_out": "zoomOut",
            "view.zoom_reset": "resetZoom",
            "edit.copy": "copy",
            "edit.paste": "paste",
            "edit.paste_selection": "pasteSelection"
        }[id];
        if (viewCall && view && view[viewCall])
            view[viewCall]();
    }

    title: paneView.currentTab ? paneView.currentTab.text + " — Termigator" : "Termigator"
    // Not transient for the main window: a transient child keeps that window "active", so its
    // window shortcuts (Ctrl+Shift+T/W/M, F11) would clash with the ones below.
    transientParent: null
    minimumWidth: 280
    minimumHeight: 160
    // See-through terminals like the main window's (ShellWindow.terminalBackground).
    color: area.shell.seeThrough ? "transparent" : palette.window
    header: MultiExecBanner {
        shell: win.area.shell
    }

    PaneView {
        id: paneView

        anchors.fill: parent
        focus: true
        area: win.area
        windowId: win.windowId
    }

    // A dragged tab joins this window's list (no splits here).
    DockOverlay {
        anchors.fill: parent
        z: 10
        area: win.area
        host: paneView
    }

    DropArea {
        anchors.fill: parent
        z: 11
        keys: [win.area.tabMime]
        onEntered: drag => drag.accepted = win.area.tabDragEntered(drag, paneView)
        onPositionChanged: drag => win.area.updateTabDrag(Qt.point(drag.x, drag.y), paneView)
        onExited: win.area.tabDragExited(paneView)
        onDropped: drop => win.area.tabDropped(drop, paneView)
    }

    Shortcut {
        sequence: "Escape"
        enabled: win.area.tabDrag !== null
        onActivated: win.area.cancelTabDrag()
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
        sequences: win.keys("detached.new_tab")
        onActivated: win.run("detached.new_tab")
    }
    Shortcut {
        sequences: win.keys("detached.multiexec")
        onActivated: win.run("detached.multiexec")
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

    onClosing: close => {
        close.accepted = false;
        win.area.closeWindow(win.windowId);
    }

    MessageBox {
        id: closeBox

        title: "Termigator"
        buttons: MessageDialog.Yes | MessageDialog.No
        yesText: qsTr("Close Window")
        onButtonClicked: (button, role) => {
            if (button === MessageDialog.Yes)
                win.area.closeWindowTabs(win.windowId);
        }
    }

    AppPalette {
        target: win
    }
}
