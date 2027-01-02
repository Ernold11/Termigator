import QtQuick

// Smoke-only check (tests/panes_smoke.rs): a running terminal is recorded while its window is split,
// detached and attached; the test reads the sizes the pty got from the recording.
Item {
    id: check

    required property var shell
    readonly property var area: shell.panesArea
    property var tab: null
    property int step: 0
    property int quiet: 0

    readonly property var steps: [
        () => tab = area.addTab({
                "title": "sized",
                "inner": Qt.platform.os === "windows" ? 'cmd /d /c "pause>nul"' : "cat"
            }, {
                "pane": area.activePane
            }),
        () => {
            const err = tab.session.startRecording(shell.controller.smokeTestShot.replace(/shot\.png$/, "") + "sizes.cast", "sized");
            if (err !== "") {
                console.error("pane resize check: " + err);
                Qt.exit(1);
            }
        },
        () => area.split("right"),
        () => area.setActive(area.tabLoc[tab.tabId].pane),
        () => area.split("bottom"),
        () => area.split("right"),
        () => area.detachTab(tab),
        () => area.attachTab(tab),
        () => tab.session.stopRecording(),
        () => Qt.exit(0)
    ]

    Timer {
        interval: 50
        repeat: true
        running: true
        onTriggered: {
            // Each step's layout settles before the next one.
            if (++check.quiet < 5)
                return;
            check.quiet = 0;
            check.steps[check.step++]();
        }
    }
}
