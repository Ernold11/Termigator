import QtQuick
import Termigator.Terminal.Probe

// Smoke-only check (tests/sidebar_keep_tab_smoke.rs), window.sidebar_keep_tab. Default: a session
// brings Files to the front. After "Stay on the chosen tab" in the tabs' right-click menu, hosts
// opened from the tree, the picker and the toolbar field leave Hosts there, while Files (opened by
// hand) shows the active session's host. `--expect-keep`: the next start still stays on Hosts, and
// the menu turns it off again.
Item {
    id: check

    required property var shell
    readonly property bool keep: Qt.application.arguments.indexOf("--expect-keep") >= 0
    readonly property var bar: shell.sideTabBar
    readonly property var area: shell.panesArea
    property int step: 0

    function fail(msg) {
        console.error("termigator keep tab: FAILED at step " + step + ": " + msg);
        Qt.exit(3);
    }

    function expect(ok, what) {
        if (!ok)
            fail(what);
    }

    function find(name, item) {
        if (item.objectName === name)
            return item;
        for (const c of item.children) {
            const f = find(name, c);
            if (f)
                return f;
        }
        return null;
    }

    function openSaved(host) {
        shell.openConnection(JSON.stringify({
            "label": host,
            "host": host,
            "user": "u"
        }));
        expect(area.activeTab && area.activeTab.conn.host === host, "no tab for " + host);
    }

    function rightClick(index) {
        const b = bar.itemAt(index), p = b.mapToItem(null, b.width / 2, b.height / 2);
        Probe.click(shell, p.x, p.y, Qt.RightButton, 1, 0); // qmllint disable unqualified
    }

    // The tabs' menu is open: its one item, toggled.
    function toggleKeep(was) {
        const item = shell.sideTabMenu.itemAt(0);
        expect(shell.sideTabMenu.opened && item.checked === was, "menu open " + shell.sideTabMenu.opened + ", checked " + item.checked);
        item.click();
        shell.sideTabMenu.close();
        expect(shell.sidebarKeepTab === !was, "not toggled");
    }

    function filesHost() {
        const p = find("filesPanel", shell.contentItem);
        return p && p.files.hasTarget ? p.files.label : "";
    }

    readonly property var first: [() => {
            expect(bar.currentIndex === 0, "Hosts first");
            openSaved("alpha.invalid");
            expect(bar.currentIndex === 1, "default: Files to the front");
            bar.currentIndex = 0;
            shell.requestActivate();
            rightClick(0);
        }, () => {
            if (!shell.sideTabMenu.opened)
                return false;
            toggleKeep(false);
            openSaved("beta.invalid");
            expect(bar.currentIndex === 0, "host list: left Hosts");
            expect(shell.quickConnectHandler("u@gamma.invalid") === "" && area.activeTab.conn.host === "gamma.invalid", "toolbar field");
            expect(bar.currentIndex === 0, "toolbar field: left Hosts");
            shell.shellActions.actions["file.connect_to"].trigger();
            area.picker.text = "u@delta.invalid";
            area.picker.pickDefault();
            area.picker.accept();
            expect(area.activeTab.conn.host === "delta.invalid", "picker");
            expect(bar.currentIndex === 0, "picker: left Hosts");
            expect(filesHost() === area.activeTab.title, "Files behind Hosts: " + filesHost());
            bar.currentIndex = 1;
        }, () => {
            expect(bar.currentIndex === 1 && filesHost() === area.activeTab.title, "Files by hand: " + filesHost());
            while (area.activeTab)
                area.closeTab(area.activeTab, false, true);
            expect(bar.currentIndex === 1 && filesHost() === "", "no session: left Files, host " + filesHost());
        }]
    readonly property var second: [() => {
            openSaved("alpha.invalid");
            expect(bar.currentIndex === 0, "after a restart: left Hosts");
            shell.requestActivate();
            rightClick(1);
        }, () => {
            if (!shell.sideTabMenu.opened)
                return false;
            expect(bar.currentIndex === 0, "a right click switched the tab");
            toggleKeep(true);
            openSaved("beta.invalid");
            expect(bar.currentIndex === 1, "off again: Files to the front");
        }]

    Timer {
        interval: 700
        running: true
        repeat: true
        onTriggered: {
            const steps = check.keep ? check.second : check.first;
            if (check.step >= steps.length) {
                console.info("termigator keep tab: ok");
                Qt.exit(0);
                return;
            }
            // false: not ready (the menu still opening on a slow machine), tried again; the launcher
            // ends a check that never gets there.
            if (steps[check.step]() !== false)
                check.step += 1;
        }
    }
}
