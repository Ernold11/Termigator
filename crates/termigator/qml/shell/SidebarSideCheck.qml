import QtQuick

// Smoke-only check (tests/sidebar_side_smoke.rs): the side dock starts on the side given by
// `--expect-side=<left|right>` (window.sidebar_side read at start), then Preferences → Appearance
// moves it to the other side. The two SplitView items must stay the same objects (no reload of the
// terminals or the dock), the dock keep its width and the terminals keep their PanesArea.
Item {
    id: check

    required property var shell
    readonly property string expected: Qt.application.arguments.filter(a => a.startsWith("--expect-side=")).map(a => a.slice(14))[0] || "left"
    property var side
    property var terms
    property var panes
    property real sideWidth

    function fail(msg) {
        console.log("termigator smoke: FAIL " + msg);
        Qt.exit(3);
    }

    function within(item, child) {
        for (let p = child; p; p = p.parent)
            if (p === item)
                return true;
        return false;
    }

    // "left" / "right": where the dock is, by item order and by geometry.
    function sideNow() {
        const split = check.shell.contentArea;
        const order = split.itemAt(0) === check.side ? "left" : "right";
        const geo = check.side.x < check.terms.x ? "left" : "right";
        return order === geo ? order : "mixed";
    }

    Timer {
        interval: 1500
        running: true
        onTriggered: {
            const split = check.shell.contentArea;
            check.panes = check.shell.panesArea;
            check.terms = check.within(split.itemAt(0), check.panes) ? split.itemAt(0) : split.itemAt(1);
            check.side = split.itemAt(0) === check.terms ? split.itemAt(1) : split.itemAt(0);
            check.sideWidth = check.side.width;
            if (check.sideNow() !== check.expected)
                return check.fail("start side " + check.sideNow() + ", expected " + check.expected);
            check.shell.openPreferences();
            const dlg = check.shell.preferencesDialog;
            const draft = Object.assign({}, dlg.draft);
            draft.sidebar_side = check.expected === "left" ? "right" : "left";
            dlg.draft = draft;
            dlg.apply();
            dlg.close();
            moved.start();
        }
    }

    Timer {
        id: moved

        interval: 500
        onTriggered: {
            const split = check.shell.contentArea;
            const want = check.expected === "left" ? "right" : "left";
            if (check.sideNow() !== want)
                return check.fail("after the switch " + check.sideNow() + ", expected " + want);
            if (split.count !== 2 || check.shell.panesArea !== check.panes || !check.within(check.terms, check.panes))
                return check.fail("the terminals were rebuilt");
            if (Math.abs(check.side.width - check.sideWidth) > 1)
                return check.fail("dock width " + check.side.width + ", was " + check.sideWidth);
            console.log("termigator smoke: sidebar " + want);
            Qt.exit(0); // Apply already persisted the choice
        }
    }

    Timer {
        interval: 30000
        running: true
        onTriggered: Qt.exit(4)
    }
}
