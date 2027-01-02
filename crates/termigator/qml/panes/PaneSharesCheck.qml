import QtQuick
import Termigator.Terminal.Probe

// Smoke-only check (tests/panes_smoke.rs): split panes keep their proportions when the side panel
// hides or the window changes size, and after a handle was dragged.
Item {
    id: check

    required property var shell
    readonly property var area: shell.panesArea
    property int step: 0
    property int quiet: 0
    property real oldWidth: 0
    property var dragged: []

    function fail(what) {
        console.error("pane shares check: step " + step + ": " + what);
        Qt.exit(1);
    }
    function rects() {
        return Object.values(area.paneViews).map(p => area.itemRect(p)).sort((a, b) => a.x - b.x || a.y - b.y);
    }
    // The part of the width each of the two side-by-side panes has.
    function shares() {
        const [l, r] = rects();
        return l.width / (l.width + r.width);
    }
    function expectShare(want) {
        const got = shares();
        if (Math.abs(got - want) > 0.01)
            fail("share " + got.toFixed(3) + ", expected " + want.toFixed(3));
    }
    function expectWidthChanged() {
        const now = area.width;
        if (Math.abs(now - oldWidth) < 100)
            fail("the width did not change: " + oldWidth + " to " + now);
        oldWidth = now;
    }

    readonly property var steps: [
        () => area.newLocalShell(""),
        () => area.split("right"),
        () => {
            oldWidth = area.width;
            expectShare(0.5);
            shell.sidebarVisible = !shell.sidebarVisible;
        },
        () => {
            expectWidthChanged();
            expectShare(0.5);
            shell.sidebarVisible = !shell.sidebarVisible;
        },
        () => {
            expectWidthChanged();
            expectShare(0.5);
            const [l, r] = rects();
            const p = area.mapToItem(null, (l.x + l.width + r.x) / 2, l.y + l.height / 2);
            Probe.drag(shell, p.x, p.y, p.x + 90, p.y, Qt.LeftButton, 0);
        },
        () => {
            dragged = [shares()];
            if (dragged[0] < 0.55)
                fail("the handle did not move: " + dragged[0]);
            shell.sidebarVisible = !shell.sidebarVisible;
        },
        () => {
            expectWidthChanged();
            expectShare(dragged[0]);
            shell.width += 200;
        },
        () => {
            expectWidthChanged();
            expectShare(dragged[0]);
            area.split("bottom");
        },
        // Three panes: the nested pair is halved in height and stays so.
        () => {
            expectShare(dragged[0]);
            shell.height += 120;
        },
        () => {
            const [, top, bottom] = rects();
            if (Math.abs(top.height - bottom.height) > 9)
                fail("heights " + top.height + " / " + bottom.height);
            Qt.exit(0);
        }
    ]

    Timer {
        interval: 50
        repeat: true
        running: true
        onTriggered: {
            // Each step's layout settles before the next one.
            if (++check.quiet < 7)
                return;
            check.quiet = 0;
            check.steps[check.step]();
            ++check.step;
        }
    }
}
