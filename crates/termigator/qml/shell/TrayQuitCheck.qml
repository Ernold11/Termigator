import QtQuick
import QtQuick.Dialogs

// Exit from the tray menu with a real session open (tests/close_choice_smoke.rs; also run by hand
// on a desktop with --tray-hold=<ms> to see the question): a local shell tab, the window hidden
// in the tray, then the tray's Exit must ask before ending the session; Cancel keeps Termigator
// running hidden. With --tray-visible the window stays shown.
Item {
    id: check

    required property var shell
    property int step: 0
    property int waits: 0
    property bool quitting: false
    readonly property bool hideFirst: !Qt.application.arguments.includes("--tray-visible")
    readonly property int hold: {
        const a = Qt.application.arguments.find(s => s.startsWith("--tray-hold="));
        return a ? parseInt(a.slice("--tray-hold=".length)) : 0;
    }

    function fail(why) {
        console.error("termigator tray quit: FAILED at step " + step + ": " + why);
        Qt.exit(1);
    }

    readonly property var steps: [
        () => {
            shell.shuttingDown.connect(() => check.quitting = true);
            shell.shellActions.actions["file.new_tab"].trigger();
        },
        // The session counts as running (no forced count: the real tab).
        () => {
            if (shell.liveSessions < 1)
                return false;
            if (hideFirst)
                shell.hideWindow();
        },
        () => {
            if (hideFirst && shell.visible)
                return false;
            shell.trayQuitItem.triggered();
        },
        () => {
            if (!shell.closeBox.visible)
                return quitting ? fail("the tray's Exit quit without asking") : false;
            console.error("termigator tray quit: asked: " + shell.closeBox.text.split("\n")[0] + (hideFirst ? " (window hidden)" : ""));
            holdTimer.start();
        },
        () => {
            if (holdTimer.running)
                return false;
            shell.closeBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            shell.closeBox.close();
        },
        () => {
            if (quitting)
                return fail("Cancel still quit");
            if (shell.visible === hideFirst)
                return fail("the window " + (hideFirst ? "came back" : "went away") + " after Cancel");
            console.error("termigator tray quit: done");
            Qt.exit(0);
        }
    ]

    Timer {
        id: holdTimer

        interval: Math.max(1, check.hold)
    }

    Timer {
        interval: 100
        repeat: true
        running: true
        onTriggered: {
            if (check.step >= check.steps.length)
                return;
            let result;
            try {
                result = check.steps[check.step]();
            } catch (e) {
                check.fail("step " + check.step + " threw: " + e);
                return;
            }
            if (result === false) {
                if (++check.waits > 300)
                    check.fail("timed out");
                return;
            }
            check.waits = 0;
            check.step++;
        }
    }
}
