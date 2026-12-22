import QtQuick
import QtQuick.Dialogs
import Termigator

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
    property var tipsWindow: null
    readonly property alias shortcutsComponent: shortcutsDialog

    function warn(text) {
        warnBox.text = text;
        warnBox.open();
    }

    function openTips() {
        if (!tipsWindow)
            tipsWindow = tipsComponent.createObject(shell, {
                "transientParent": shell
            });
        tipsWindow.show();
        tipsWindow.raise();
        tipsWindow.requestActivate();
        return tipsWindow;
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
        host.shell.commanderOn = host.shell.controller.windowBool("commander_experimental", false);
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

    Component {
        id: tipsComponent

        HostTipsDialog {
            onClosing: destroy()
        }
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
