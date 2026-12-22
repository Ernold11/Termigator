import QtQuick
import Termigator

// Offscreen check (tests/file_menu_smoke.rs): FileMenu.qml's shortcuts for every action equal
// the canonical tables in core actions.rs (FilesHelper.filesMenuShortcuts). Quits 0 on success,
// 1 after FAILED.
QtObject {
    id: check

    // The launcher passes the window; this check only compares tables and ignores it.
    property var shell: null
    property FileMenu table: FileMenu {}
    property FilesHelper helper: FilesHelper {}
    property bool finished: false

    function fail(reason) {
        if (check.finished)
            return;
        check.finished = true;
        console.error("file menu check: FAILED: " + reason);
        Qt.exit(1);
    }

    function compare() {
        let expected;
        try {
            expected = JSON.parse(helper.filesMenuShortcuts());
        } catch (e) {
            return fail("core shortcuts are not JSON: " + e);
        }
        if (!Array.isArray(expected))
            return fail("core shortcuts are not an array");
        const actual = {};
        for (const e of check.table.entries) {
            const pair = {
                "files": e.files === undefined ? null : e.files,
                "commander": e.commander === undefined ? null : e.commander
            };
            const seen = actual[e.id];
            if (seen && (seen.files !== pair.files || seen.commander !== pair.commander))
                return fail(e.id + " has conflicting shortcuts in FileMenu.qml");
            actual[e.id] = pair;
        }
        const problems = [];
        for (const row of expected) {
            const got = actual[row.id];
            if (!got) {
                problems.push("missing " + row.id);
                continue;
            }
            if (got.files !== row.files)
                problems.push(row.id + ".files " + got.files + " != " + row.files);
            if (got.commander !== row.commander)
                problems.push(row.id + ".commander " + got.commander + " != " + row.commander);
            delete actual[row.id];
        }
        for (const id in actual)
            problems.push("extra " + id);
        if (problems.length > 0)
            return fail(problems.join("; "));
        check.finished = true;
        console.log("file menu check: done (" + expected.length + " actions)");
        Qt.exit(0);
    }

    property Timer timer: Timer {
        interval: 50
        repeat: false
        running: true

        onTriggered: check.compare()
    }
}
