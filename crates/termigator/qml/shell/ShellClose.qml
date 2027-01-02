import QtQuick
import QtQuick.Window
import Qt.labs.platform as Platform

// Closing, hiding to the tray and restarting. ShellWindow keeps the state and forwards its
// functions here; `appController.closeStep` decides what a close request means.
Item {
    id: host

    required property var shell

    visible: false

    function toggleVisible() {
        if (shell.visible)
            hideWindow();
        else
            restoreWindow();
    }

    // window.close_action (termigator_core::close_action): what the close button, Alt+F4 and any
    // other window-manager close do — "ask" (closeChoice), "tray" (hide) or "exit" (requestQuit).
    // Without a tray icon to bring the window back it is always "exit". The smoke checks call
    // it (and set trayReady by hand: no tray offscreen).
    function closeAction() {
        return shell.trayReady ? shell.controller.closeAction() : "exit";
    }

    function hideWindow() {
        if (!shell.visible)
            return;
        shell.hiddenMaximized = shell.visibility === Window.Maximized;
        shell.hide();
    }

    // Back from the tray (or from minimized) as it was: maximized, or at its last normal geometry.
    function restoreWindow() {
        if (!shell.visible) {
            if (shell.hiddenMaximized) {
                shell.showMaximized();
            } else {
                if (shell.normalGeometry.width > 0) {
                    shell.x = shell.normalGeometry.x;
                    shell.y = shell.normalGeometry.y;
                    shell.width = shell.normalGeometry.width;
                    shell.height = shell.normalGeometry.height;
                }
                shell.showNormal();
            }
        } else if (shell.visibility === Window.Minimized) {
            shell.showNormal();
        }
        shell.raise();
        shell.requestActivate();
        // Modal: it must not stay behind the window it blocks.
        if (shell.setupWindow && shell.setupWindow.visible)
            shell.setupWindow.open();
    }

    function runningLabels() {
        const area = shell.panesArea;
        return area ? area.runningLabels(area.tabList) : "[]";
    }

    // The one way in for a close request on the window (onClosing). A request while one of the
    // close questions is open only brings the window forward: never a second dialog. The
    // decision is `appController.closeStep` (termigator_core::close_action::close_step,
    // "ignore" / "finish" / "raise" / "tray" / "exit" / "ask"); this only carries it out.
    function requestClose() {
        const step = shell.controller.closeStep(shell.closedForGood, shell.sessionEnd.ending, shell.closeChoiceBox.visible || shell.closeBox.visible, shell.trayReady);
        if (step === "ignore")
            return;
        if (step === "finish") {
            finishClose();
            return;
        }
        if (step === "raise") {
            shell.raise();
            shell.requestActivate();
            return;
        }
        if (step === "tray") {
            hideToTray();
        } else if (step === "exit") {
            requestQuit();
        } else {
            shell.closeChoiceBox.informativeText = [shell.controller.closeChoiceDetails(shell.liveSessions, shell.activeTransfers, shell.runningTunnels, runningLabels()), shell.filesHost.quitQuestion()].filter(t => t !== "").join("\n\n");
            shell.closeChoiceBox.checked = false;
            shell.closeChoiceBox.open();
        }
    }

    // The close dialog's "Don't ask again": window.close_action, saved at once.
    function rememberCloseAction(action) {
        shell.controller.setCloseAction(action);
        shell.controller.persist();
    }

    // Hidden in the tray: sessions, transfers, tunnels and the tabs' layout stay as they are.
    function hideToTray() {
        hideWindow();
        if (!shell.trayHintShown) {
            shell.trayHintShown = true;
            if (shell.tray.visible && shell.tray.supportsMessages)
                shell.tray.showMessage("Termigator", qsTr("Termigator keeps running in the system tray. Exit from the tray menu ends it."), Platform.SystemTrayIcon.Information, 4000);
        }
    }

    function requestQuit() {
        if (shell.closedForGood || shell.closeBox.visible)
            return;
        shell.closeChoiceBox.close();
        const question = [shell.controller.closeQuestion(shell.liveSessions, shell.activeTransfers, shell.runningTunnels, runningLabels()), shell.filesHost.quitQuestion()].filter(t => t !== "").join("\n\n");
        if (question === "") {
            finishClose();
        } else {
            shell.closeBox.text = question;
            shell.closeBox.open();
        }
    }

    function noteGeometry() {
        // A screen-wide size is a maximize in progress (the size may change before visibility).
        if (shell.visible && shell.visibility === Window.Windowed && shell.width < Screen.desktopAvailableWidth)
            shell.normalGeometry = Qt.rect(shell.x, shell.y, shell.width, shell.height);
    }

    function finishClose() {
        if (shell.closedForGood)
            return;
        shell.closedForGood = true;
        shell.closeChoiceBox.close();
        if (shell.restarting)
            shell.controller.requestRestart(); // before shuttingDown(): the tab snapshot is kept
        shell.shuttingDown();
        const g = shell.visibility === Window.Windowed || shell.normalGeometry.width <= 0 ? Qt.rect(shell.x, shell.y, shell.width, shell.height) : shell.normalGeometry;
        // Quit from the tray: the window is hidden, its state is the one it had when hidden.
        const maximized = shell.visible ? shell.visibility === Window.Maximized : shell.hiddenMaximized;
        shell.controller.setWindowPlacement(g.x, g.y, shell.onWindows, maximized);
        shell.controller.saveWindowState(g.width, g.height, shell.sidebarVisible ? shell.side.width : 0);
        shell.tray.visible = false;
        Qt.callLater(Qt.quit);
    }
}
