import QtQuick
import Termigator.Look
import Termigator.Terminal.Probe

// Offscreen check of the animations (tests/fold_motion_smoke.rs, run with motion on): a folder and
// a host's workloads fold through intermediate heights and end right, also when clicked twice;
// refreshed workload states do not animate; a menu fades in to full opacity.
Item {
    id: check

    required property var shell
    property int step: 0
    property int waited: 0
    property var panel: null
    property real fullHeight: 0
    property var menu: null

    function fail(reason) {
        console.error("termigator fold motion check: FAILED at step " + step + ": " + reason);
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

    function item(label) {
        panel.list.forceLayout();
        return panel.list.itemAtIndex(rowOf(label));
    }

    function clickArrow(label) {
        const row = item(label);
        const p = row.mapToItem(null, row.indentation / 2 + row.arrowShift, row.bodyHeight / 2);
        Probe.click(shell, p.x, p.y, Qt.LeftButton, 1, 0);
    }

    function workloads(state, issues) {
        const rows = [1, 2, 3].map(n => ({
            id: "0123456789a" + n, name: "workload-" + n, runtime: "docker", state: state,
            status: "", available: false
        }));
        panel.workloadDiscovery.results = {k: {rows: rows, issues: issues ?? [], stale: false, defaultExpanded: true}};
    }

    readonly property var steps: [
        () => {
            panel = find("hostsPanel", shell.contentItem);
            if (!expect(panel !== null && Look.motion > 0, "no panel, or motion off " + Look.motion))
                return;
            expect(rows() === "a,big,solo", "rows " + rows());
            panel.setCurrent(rowOf("solo"), true);
            panel.list.forceActiveFocus();
        },
        () => {
            clickArrow("a");
            expect(rows() === "a,a1,a2,a3,big,solo", "expanded " + rows());
            expect(item("a1").height === 0 && panel.selection.join() === "5" && panel.currentRow === 5,
                "start of expanding " + item("a1").height + " " + panel.selection + " " + panel.currentRow);
        },
        () => {
            const h = item("a1").height;
            if (h === 0)
                return false;
            expect(h < item("a1").bodyHeight && item("a1").opacity < 1, "no intermediate height " + h);
        },
        () => {
            const row = item("a1");
            if (row.fold !== 1)
                return false;
            fullHeight = row.height;
            expect(row.height === row.bodyHeight && item("a").turn === 1, "end of expanding " + row.height);
            // Collapsing keeps the rows until the end.
            clickArrow("a");
            expect(rows() === "a,a1,a2,a3,big,solo", "rows gone at once " + rows());
        },
        () => {
            const h = item("a1").height;
            if (h === fullHeight)
                return false;
            expect(h > 0 && h < fullHeight, "no intermediate height collapsing " + h);
        },
        () => {
            if (rows() !== "a,big,solo")
                return false;
            expect(panel.selection.join() === "2" && panel.currentRow === 2, "selection " + panel.selection);
            // Twice in a row: the second ends the first, then folds back.
            clickArrow("a");
            clickArrow("a");
        },
        () => {
            if (rows() !== "a,big,solo")
                return false;
            expect(item("solo").height === item("solo").bodyHeight && panel.selection.join() === "2", "after two clicks");
            // A key during a fold ends it first.
            panel.toggle(rowOf("a"));
            Probe.key(shell, Qt.Key_Up, Qt.NoModifier, "");
            expect(item("a1").height === fullHeight && panel.currentRow === rowOf("big"), "key during fold " + panel.currentRow);
            panel.toggle(rowOf("a"));
            panel.search.text = "a2";
            expect(rows() === "a,a2" && item("a2").height === fullHeight, "search during fold " + rows());
            panel.search.text = "";
            expect(rows() === "a,big,solo", "after search " + rows());
        },
        () => {
            // Above the limit: at once.
            panel.toggle(rowOf("big"));
            expect(panel.list.count === 64 && item("b00").height === fullHeight, "long folder animated " + panel.list.count);
            panel.toggle(rowOf("big"));
            expect(panel.list.count === 3, "long folder " + panel.list.count);
        },
        () => {
            panel.setCurrent(rowOf("solo"), true);
            panel.workloadDiscovery.hostKeys = {0: "k"};
            workloads("running");
        },
        () => {
            const row = item("solo");
            const box = find("workloadBox", row);
            if (box.height === 0)
                return false;
            expect(row.workloadFold === 1, "a refresh animated");
            fullHeight = box.height;
            workloads("stopped");
            expect(row.workloadFold === 1 && box.height === fullHeight, "a state refresh animated");
            row.setWorkloadsOpen(false);
            expect(!row.workloadsExpanded && box.height === fullHeight, "closed at once " + box.height);
        },
        () => {
            const box = find("workloadBox", item("solo"));
            if (box.height === fullHeight)
                return false;
            expect(box.height > 0 && box.height < fullHeight, "no intermediate workload height " + box.height);
        },
        () => {
            const row = item("solo");
            if (row.workloadsClosing)
                return false;
            if (find("workloadBox", row).height !== 0)
                return false;
            row.setWorkloadsOpen(true);
            row.setWorkloadsOpen(false);
            row.setWorkloadsOpen(true);
        },
        () => {
            const row = item("solo");
            const box = find("workloadBox", row);
            if (row.workloadFold !== 1 || box.height !== fullHeight)
                return false;
            expect(row.workloadsExpanded && panel.selection.join() === "2", "workloads reopened");
        },
        // A key right after closing: the focus stays with the list.
        () => {
            const row = item("solo");
            panel.list.forceActiveFocus();
            row.setWorkloadsOpen(false);
            Probe.key(shell, Qt.Key_Down, Qt.NoModifier, "");
            expect(panel.list.activeFocus && !row.focusWorkload(true), "a closing list took the focus");
            row.setWorkloadsOpen(true);
            workloads("running", [{source: "podman", code: "denied"}]);
            panel.setCurrent(rowOf("solo"), true);
        },
        () => {
            const row = item("solo");
            const box = find("workloadBox", row);
            const issue = find("workloadIssues", row).parent;
            if (issue.height === 0 || box.height <= issue.height)
                return false;
            fullHeight = issue.height;
            row.setWorkloadsOpen(false);
        },
        () => {
            const row = item("solo");
            const box = find("workloadBox", row);
            expect(box.height >= fullHeight - 0.5, "the issue line folded " + box.height);
            if (row.workloadsClosing)
                return false;
            if (Math.abs(box.height - fullHeight) > 0.5)
                return false;
        },
        // The scroll position stays.
        () => {
            panel.toggle(rowOf("big"));
            panel.setCurrent(-1, true);
            panel.list.forceLayout();
            panel.list.contentY = panel.list.originY + 10;
            fullHeight = panel.list.contentY - panel.list.originY;
            panel.toggle(rowOf("a"));
        },
        () => {
            if (item("a1").fold !== 1)
                return false;
            expect(Math.abs(panel.list.contentY - panel.list.originY - fullHeight) < 1, "scrolled by expanding " + panel.list.contentY);
            panel.toggle(rowOf("a"));
        },
        () => {
            if (rowOf("a1") >= 0)
                return false;
        },
        // The list puts its place back after the reset's event.
        () => {
            panel.list.forceLayout();
            expect(Math.abs(panel.list.contentY - panel.list.originY - fullHeight) < 1, "scrolled by collapsing " + panel.list.contentY);
        },
        () => {
            menu = panel.buildContextMenu(-1);
            menu.popup();
            if (Look.styled)
                expect(menu.opacity < 1, "menu did not start faded " + menu.opacity);
        },
        () => {
            if (!menu.opened || menu.opacity !== 1)
                return false;
            menu.close();
        }
    ]

    Timer {
        interval: 20
        repeat: true
        running: true
        onTriggered: {
            if (check.step >= check.steps.length) {
                console.log("termigator fold motion check: ok");
                Qt.exit(0);
                return;
            }
            if (check.steps[check.step]() === false) {
                if (++check.waited > 500)
                    check.fail("timed out");
                return;
            }
            check.waited = 0;
            ++check.step;
        }
    }
}
