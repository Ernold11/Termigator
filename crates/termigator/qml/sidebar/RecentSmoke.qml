import QtQuick
import Termigator.Look

// Offscreen check of Recent (tests/sidebar_smoke.rs): once collapsed by hand it stays shut
// through drag & drop and a refresh; opened again it stays open. Quits with 0 (1 on failure).
Item {
    id: check

    required property var shell
    property int step: 0
    property var panel: null

    function fail(reason) {
        console.error("termigator recent smoke: FAILED at step " + step + ": " + reason);
        Qt.exit(1);
    }

    function expect(ok, what) {
        if (!ok)
            fail(what);
        return ok;
    }

    function find(name, item) {
        if (item.objectName === name)
            return item;
        for (const child of item.children) {
            const hit = find(name, child);
            if (hit)
                return hit;
        }
        return null;
    }

    function rows() {
        const out = [];
        for (let r = 0; r < panel.list.count; ++r)
            out.push(panel.hosts.row(r).label);
        return out.join(",");
    }

    function rowOf(label) {
        for (let r = 0; r < panel.list.count; ++r)
            if (panel.hosts.row(r).label === label)
                return r;
        return -1;
    }

    readonly property var steps: [
        () => {
            panel = find("hostsPanel", shell.contentItem);
            if (!expect(panel !== null, "no hosts panel"))
                return;
            expect(rows() === "Recent,b,lab,b,c", "rows " + rows());
            panel.setCurrent(rowOf("Recent"), true);
            panel.toggle(rowOf("Recent"));
            expect(rows() === "Recent,lab,b,c", "collapsed " + rows());
            expect(shell.recentHosts.length === 1 && shell.recentHosts[0].label === "b", "empty-pane history disappeared");
            if (Look.styled) {
                const button = find("emptyPaneRecentHost", shell.contentItem);
                if (!expect(button && button.visible, "missing recent host in the empty pane"))
                    return;
                let opened = null;
                const open = shell.openConnection;
                shell.openConnection = entry => opened = JSON.parse(entry);
                button.click();
                shell.openConnection = open;
                expect(opened && opened.host === "hb", "recent button did not open the saved host");
            }
        },
        () => {
            // Reorder: b below c; the moved host is selected outside Recent.
            panel.dropRows(rowOf("b"), [rowOf("b")], rowOf("c"), 0.95);
            expect(rows() === "Recent,lab,c,b" && panel.currentRow === rowOf("b"), "reordered " + rows() + " " + panel.currentRow);
            // Into a folder: the folder opens, Recent does not.
            panel.dropRows(rowOf("b"), [rowOf("b")], rowOf("lab"), 0.5);
            expect(rows() === "Recent,lab,a,b,c" && panel.currentRow === rowOf("b"), "into folder " + rows() + " " + panel.currentRow);
            panel.hosts.refresh();
            expect(rows() === "Recent,lab,a,b,c", "refreshed " + rows());
        },
        () => {
            panel.setCurrent(rowOf("Recent"), true);
            panel.toggle(rowOf("Recent"));
            expect(rows() === "Recent,b,lab,a,b,c", "opened " + rows());
            panel.dropRows(rowOf("c"), [rowOf("c")], rowOf("lab"), 0.1);
            panel.hosts.refresh();
            expect(rows().startsWith("Recent,b,"), "open kept " + rows());
        },
        () => {
            const b = panel.hosts.row(rowOf("b")).index;
            panel.finish(panel.hosts.setPinned(b, true));
            expect(rows().startsWith("b,Recent,b,") && rows().split(",").filter(label => label === "b").length === 3,
                "pin did not preserve the saved row and Recent: " + rows());
            expect(panel.hosts.isPinned(b), "pin was not stored on the saved entry");
            panel.finish(panel.hosts.setPinned(b, false));
            expect(rows().startsWith("Recent,b,"), "unpin did not remove the shortcut: " + rows());
        },
        () => {
            console.info("termigator recent smoke: done");
            Qt.exit(0);
        }
    ]

    Timer {
        interval: 150
        repeat: true
        running: check.step < check.steps.length
        onTriggered: {
            try {
                check.steps[check.step]();
            } catch (e) {
                check.fail(e);
                return;
            }
            ++check.step;
        }
    }
}
