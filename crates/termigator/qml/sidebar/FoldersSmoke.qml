import QtQuick

// Offscreen check of remembered folders (tests/sidebar_smoke.rs), run twice on one config:
// first (lab stored open) it opens lab/inner, closes lab and Recent and saves; then (after the
// restart) lab and Recent are shut and opening lab shows inner already open. Quits with 0 (1 on failure).
Item {
    id: check

    required property var shell
    property int step: 0
    property var panel: null

    function fail(reason) {
        console.error("termigator folders smoke: FAILED at step " + step + ": " + reason);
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
            out.push(JSON.parse(panel.hosts.rowJson(r)).label);
        return out.join(",");
    }

    function rowOf(label) {
        for (let r = 0; r < panel.list.count; ++r)
            if (JSON.parse(panel.hosts.rowJson(r)).label === label)
                return r;
        return -1;
    }

    function toggle(label) {
        panel.setCurrent(rowOf(label), true);
        panel.toggle(rowOf(label));
    }

    readonly property var steps: [
        () => {
            panel = find("hostsPanel", shell.contentItem);
            if (!expect(panel !== null, "no hosts panel"))
                return;
            if (JSON.parse(panel.hosts.rowJson(rowOf("lab"))).expanded) {
                expect(rows() === "Recent,c,lab,inner,a,c", "restored " + rows());
                toggle("inner");
                expect(rows() === "Recent,c,lab,inner,d,a,c", "inner opened " + rows());
                toggle("lab");
                toggle("Recent");
                expect(rows() === "Recent,lab,c", "lab and Recent closed " + rows());
                shell.controller.persist();
                console.info("termigator folders smoke: saved");
            } else {
                expect(rows() === "Recent,lab,c", "after restart " + rows());
                // No current row, one selected: both survive the toggle in place.
                panel.currentRow = -1;
                panel.selection = [rowOf("c")];
                panel.toggle(rowOf("lab"));
                expect(rows() === "Recent,lab,inner,d,a,c", "lab opened " + rows());
                expect(panel.currentRow === -1 && panel.selection.length === 1 && panel.selection[0] === rowOf("c"),
                       "kept " + panel.currentRow + " " + panel.selection);
                console.info("termigator folders smoke: restored");
            }
        },
        () => {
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
