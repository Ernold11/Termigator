import QtQuick

// Smoke-only (tests/local_shell_smoke.rs): opens the default local shell on every platform (a
// login bash on Linux/macOS, cmd on Windows) and checks that text sent to it comes back in the
// session's history. The marker goes in as pty input (`sendText`), not as a key event, so the
// same check covers ConPTY; what is asserted is `echo`'s output, not the terminal's echo of the
// typed line. The tab is then detached and must keep that text. Ends with a grab and Qt.exit(0); after 20 s it exits 1 with the history's tail.
Item {
    id: check

    required property var shell
    property int step: 0
    property double deadline: 0
    property var detached: null
    property double settled: 0
    readonly property string marker: "TG_LOCAL_OK"

    function session() {
        const t = shell.panesArea ? shell.panesArea.activeTab : null;
        return t ? t.session : null;
    }

    function fail(reason) {
        const s = check.session();
        console.error("local shell check: FAILED at step " + check.step + ": " + reason + ", history tail: " + JSON.stringify(s ? s.ext.history.slice(-300) : "<no session>"));
        Qt.exit(1);
    }

    readonly property var steps: [
        // The shell hook arrives once PanesArea is complete.
        () => {
            if (!shell.newLocalShell)
                return false;
            shell.newLocalShell("");
        },
        // The tab exists and its session started the shell.
        () => session() !== null,
        // `echo` works in POSIX shells, cmd and PowerShell; `\r` is Enter on both a pty and ConPTY.
        () => {
            session().ext.sendText("echo " + check.marker + "\r");
        },
        () => session().ext.history.indexOf(check.marker) >= 0,
        // A detached tab keeps its text: its new view must not size the pty before it has a size of
        // its own (ConPTY then repaints a 1x1 screen, and the text is gone).
        () => {
            check.detached = shell.panesArea.activeTab;
            shell.panesArea.detachTab(check.detached);
            check.settled = Date.now() + 2000;
        },
        () => Date.now() > check.settled,
        () => {
            if (check.detached.session.ext.history.indexOf(check.marker) < 0)
                return fail("the detached tab lost its text: " + JSON.stringify(check.detached.session.ext.history.slice(-300)));
            shell.contentArea.grabToImage(result => {
                const ok = result.saveToFile(shell.controller.smokeTestShot);
                console.log("local shell check: " + check.marker + " seen, wrote", shell.controller.smokeTestShot, ok);
                Qt.exit(ok ? 0 : 1);
            });
        },
        () => false // waits for the grab callback above
    ]

    Component.onCompleted: check.deadline = Date.now() + 20000

    Timer {
        interval: 100
        repeat: true
        running: true
        onTriggered: {
            if (Date.now() > check.deadline)
                return check.fail("20 s elapsed");
            let result;
            try {
                result = check.steps[check.step]();
            } catch (e) {
                return check.fail("step " + check.step + " threw: " + e);
            }
            if (result !== false) {
                ++check.step;
                check.deadline = Date.now() + 20000;
            }
        }
    }
}
