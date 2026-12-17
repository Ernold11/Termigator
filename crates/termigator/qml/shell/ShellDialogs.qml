import QtQuick
import QtQuick.Dialogs
import Termigator
import "keys.js" as KeyNames

// The main window's message boxes and the help dialogs. ShellWindow aliases the boxes the rest of
// the app opens (closeBox, closeChoiceBox, restartBox) and forwards the few actions here.
Item {
    id: host

    required property var shell
    required property var updateController
    required property var updateTimer

    visible: false

    readonly property alias closeChoice: closeChoiceBox
    readonly property alias closeMessageBox: closeSureBox
    readonly property alias restartMessageBox: restartBox
    readonly property alias warningBox: warnBox
    readonly property alias setup: setupLoader.item
    readonly property alias tipsBox: tipsDialog
    readonly property alias shortcutsComponent: shortcutsDialog

    function warn(text) {
        warnBox.text = text;
        warnBox.open();
    }

    function openTips() {
        tipsDialog.open();
    }

    function openRestart() {
        restartBox.open();
    }

    function applyPreferences() {
        const top = host.shell.controller.windowBool("always_on_top", false);
        if (((host.shell.flags & Qt.WindowStaysOnTopHint) !== 0) !== top) {
            host.shell.flags = top ? (Qt.Window | Qt.WindowStaysOnTopHint) : Qt.Window;
            host.shell.show(); // changing the flags hides a window
        }
        host.shell.tray.visible = host.shell.controller.windowBool("tray_icon", true) && host.shell.tray.available;
        host.shell.sidebarRight = host.shell.controller.sidebarOnRight();
        host.shell.sidebarKeepTab = host.shell.controller.windowBool("sidebar_keep_tab", false);
        host.shell.controller.persist();
    }

    // Settings → Configure Termigator… — created on first use: the dialog is the heaviest QML
    // singleton in the window (six pages, ~75 ms / ~8 MB of startup) and most runs never open it.
    readonly property alias preferences: prefsLoader.item

    function openPreferences() {
        if (!prefsLoader.item)
            prefsLoader.active = true;
        if (prefsLoader.item)
            // qmllint disable missing-property
            prefsLoader.item.open();
    }

    // window.close_action "ask": Hide in Tray (the default button: Enter keeps everything running),
    // Exit, Cancel (also Esc and the dialog's own close button). "Hide", like the tray menu's item:
    // the window is hidden, not minimized to the taskbar.
    MessageBox {
        id: closeChoiceBox

        title: qsTr("Close Termigator?")
        text: qsTr("In the system tray Termigator stays ready to open again.")
        icon: "question"
        buttons: MessageDialog.Ok | MessageDialog.Close | MessageDialog.Cancel
        buttonTexts: ({
                [MessageDialog.Ok]: qsTr("Hide in Tray"),
                [MessageDialog.Close]: qsTr("Exit")
            })
        defaultButton: MessageDialog.Ok
        checkBoxText: qsTr("Don't ask again (change it in Settings)")
        onButtonClicked: (button, role) => {
            if (button === MessageDialog.Ok) {
                if (checked)
                    host.shell.rememberCloseAction("tray");
                host.shell.hideToTray();
            } else if (button === MessageDialog.Close) {
                if (checked)
                    host.shell.rememberCloseAction("exit");
                host.shell.finishClose();
            }
        }
    }

    MessageBox {
        id: closeSureBox

        title: "Termigator"
        buttons: MessageDialog.Yes | MessageDialog.No
        buttonTexts: ({
                [MessageDialog.Yes]: qsTr("Close Anyway"),
                [MessageDialog.No]: qsTr("Cancel")
            })
        onButtonClicked: (button, role) => {
            if (button === MessageDialog.Yes) {
                host.shell.finishClose();
            } else {
                host.shell.restarting = false;
                host.updateController.cancelInstall();
            }
        }
    }

    MessageBox {
        id: restartBox

        title: "Termigator"
        text: qsTr("The new interface style takes effect after a restart. Restart Termigator now?\n\nThe open tabs are reopened: local shells start afresh, remote sessions connect again.")
        buttons: MessageDialog.Yes | MessageDialog.No
        buttonTexts: ({
                [MessageDialog.Yes]: qsTr("Restart Now"),
                [MessageDialog.No]: qsTr("Later")
            })
        onButtonClicked: (button, role) => {
            if (button === MessageDialog.Yes) {
                if (host.shell.preferencesDialog)
                    host.shell.preferencesDialog.close();
                host.shell.restart();
            }
        }
    }

    MessageBox {
        id: warnBox

        title: "Termigator"
        icon: "warning"
        buttons: MessageDialog.Ok
    }

    MessageBox {
        id: tipsDialog

        title: qsTr("Hosts & favorites")
        buttons: MessageDialog.Ok
        text: KeyNames.text("• Double-click a row or press Enter — each entry uses its saved terminal mode (edit the entry to change embedded vs external).\n\n"
            + "• With focus on the list, press Enter to connect to the selected row.\n\n"
            + "• Reorder: right-click → Move up / Move down, or Alt+Up / Alt+Down. Duplicate: right-click → Duplicate entry.\n\n"
            + "• Keyboard (with focus on the list): F2 renames in place, Delete deletes (it asks first), Ctrl+C / Ctrl+X / Ctrl+V copy, cut and paste entries and folders, Ctrl+N makes a folder and Ctrl+Shift+N an SSH entry in the selected folder, Space / Left / Right open and close folders, Shift+F10 or the Menu key opens the context menu, Esc cancels a cut.\n\n"
            + "• Folders: nest them with / in the name (e.g. prod/web). Drag an entry or a folder onto a folder to move it there; drag to empty space for top level. Right-click a folder for New subfolder, Rename, Move folder to… or Delete (which asks where its contents go: the parent folder, another folder, or deleted with it); right-click empty space → New folder. A folder stays when its last entry leaves it. Set a Group when adding/editing an entry, or right-click → Move to folder… Click the arrow to collapse/expand; the state is remembered.\n\n"
            + "• Ctrl+Shift+H (anywhere) or Ctrl+L / Ctrl+F (in the list) focuses the search; Escape clears it.\n\n"
            + (Qt.platform.os !== "linux" ? "" : "• Embedded = terminal inside Termigator (PTY). External = your launch.template (e.g. Konsole).\n\n")
            + "• Filter narrows the list as you type (SSH + favorites).\n\n"
            + "• Split panes: View → Split right (Ctrl+( ) / Split down (Ctrl+) ) split the focused pane; splits nest, so 2x2 grids and beyond just work. The current tab moves into the new pane (or the pane starts empty). Close pane: Ctrl+Shift+X; a pane whose last tab closes disappears on its own.\n\n"
            + "• Double-click a terminal tab to rename it.\n\n"
            + "• SSH DevOps: edit a connection, open the \"Forwarding\" tab for a jump host (-J), -L/-R/-D tunnels, agent/X11, optional remote command and host key checking. Right-click a host or Edit → Copy connection command copies the exact line to the clipboard.\n\n"
            + "• Quick connect (File menu, Ctrl+Shift+O): connect as user@host[:port] without saving.\n\n"
            + "• Import MobaXterm sessions (File → Import or + above the list): pick an exported .ini to merge its SSH bookmarks into the host list.\n\n"
            + "• Session log / broadcast: Session menu or terminal tab bar — log embedded output to a file, broadcast one line to all embedded tabs. All keyboard shortcuts: Settings → Configure Keyboard Shortcuts…")
    }

    // Settings → Set Up Termigator…, the first start and the banner: a new window each time.
    function openSetup() {
        if (!setupLoader.item || !setupLoader.item.visible) {
            setupLoader.active = false;
            setupLoader.active = true;
        }
        setupLoader.item.open();
    }

    Component {
        id: setupComponent

        SetupDialog {
            // qmllint disable unqualified
            shell: host.shell
            onDone: {
                host.applyPreferences();
                host.shell.setupOffer = false;
                host.shell.updateStatus = host.shell.controller.updateStatus();
                // Held back on the first start until this answer; else it runs already.
                if (firstRun)
                    host.updateTimer.start();
            }
        }
    }

    Loader {
        id: setupLoader

        active: false
        sourceComponent: setupComponent
    }

    Component {
        id: preferencesComponent

        PreferencesDialog {
            // qmllint disable unqualified
            shell: host.shell
        }
    }

    Loader {
        id: prefsLoader

        active: false
        sourceComponent: preferencesComponent
        onLoaded: {
            item.shell = host.shell;
            item.applied.connect(host.applyPreferences);
        }
    }

    Component {
        id: shortcutsDialog

        ShortcutsDialog {
            onClosing: destroy()
        }
    }
}
