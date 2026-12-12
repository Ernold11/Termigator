import QtQuick
import Termigator

// Updates: the banner's schedule, the update window, the "updated / failed" report. ShellWindow
// owns the UpdateController and the UpdateBanner; both arrive here as properties.
Item {
    id: host

    required property var shell
    required property var controller
    required property var banner

    visible: false

    readonly property alias updateTimer: timer

    // Help → Check for Updates and the banner's "Update…": one window, created on first use and
    // kept (a download goes on while it is hidden).
    property var updateDialogWindow: null

    function updateWindow() {
        if (!updateDialogWindow)
            updateDialogWindow = updateDialogComponent.createObject(shell, {
                "transientParent": shell,
                "controller": host.controller,
                "shell": shell
            });
        return updateDialogWindow;
    }

    function startTimer() {
        timer.start();
    }

    // The update dialog's "Skip This Version".
    function skipUpdate(version) {
        shell.controller.skipUpdate(version);
        banner.version = "";
    }

    // The update dialog's "Install and Restart" (the installer is armed): quit as for a restart,
    // so the tabs come back in the new version; the installer starts once the app is gone.
    function installUpdate() {
        shell.restarting = true;
        shell.requestQuit();
    }

    // The update check waits a little: the window and the tabs come first. Then, while the app
    // runs, a tick every few minutes asks when it is due (update_check::State::due: every few hours,
    // sooner after a failure, later on GitHub's rate limit). First, how an update started by the
    // previous run ended.
    Timer {
        id: timer

        interval: 3000
        onTriggered: {
            host.reportUpdateOutcome();
            host.banner.start();
            periodicUpdateTimer.start();
        }
    }

    Timer {
        id: periodicUpdateTimer

        interval: 5 * 60 * 1000
        repeat: true
        onTriggered: host.banner.start()
    }

    // Returns what it reported ({result, to, log}), else null.
    function reportUpdateOutcome() {
        const r = host.controller.takeOutcome();
        if (!r)
            return null;
        if (r.result === "updated") {
            host.shell.notify(qsTr("Termigator was updated to %1.").arg(r.to));
        } else {
            host.shell.warn(qsTr("The update to Termigator %1 did not complete; this version (%2) is unchanged and your settings are kept.\n\nInstaller log: %3").arg(r.to).arg(host.shell.controller.version).arg(r.log));
        }
        return r;
    }

    Component {
        id: updateDialogComponent

        UpdateDialog {}
    }
}
