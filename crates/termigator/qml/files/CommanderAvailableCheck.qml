import QtQuick
import Termigator.Terminal.Probe

// Offscreen check (tests/commander_smoke.rs): the toolbar button, the menus and a host's "Open in
// Commander" are there and open a tab without a question, although the config still holds
// commander_experimental: false. Quits with 0 (1 after a failed expectation).
// A step returning false is retried.
Item {
    id: check

    required property var shell
    property int step: 0
    property bool failed: false

    function fail(reason) {
        console.error("termigator commander available: FAILED at step " + step + ": " + reason);
        Qt.exit(1);
    }

    function expect(ok, what) {
        if (!ok && !failed)
            fail(what);
        return ok;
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

    function plain(text) {
        return String(text).replace(/&&/g, "\u0000").replace(/&/g, "").replace(/\u0000/g, "&");
    }

    function menuHasCommander(menu, act) {
        for (let i = 0; i < menu.count; ++i) {
            const it = menu.itemAt(i);
            if (it.action === act || (it.text !== undefined && (plain(it.text) === "New Commander Tab" || it.text === "Commander…")))
                return true;
        }
        return false;
    }

    function fileMenuHasCommander() {
        const bar = shell.menuBar;
        const act = shell.shellActions.actions["file.new_commander_tab"];
        for (let i = 0; i < bar.count; ++i) {
            if (plain(bar.menuAt(i).title) === "File")
                return menuHasCommander(bar.menuAt(i), act);
        }
        return false;
    }

    function hostMenuTexts() {
        const panel = find("hostsPanel", shell.contentItem);
        if (!panel || panel.list.count === 0)
            return null;
        const m = panel.buildContextMenu(0);
        const out = [];
        for (let i = 0; i < m.count; ++i) {
            const it = m.itemAt(i);
            if (it.text !== undefined)
                out.push(plain(it.text));
        }
        m.destroy();
        return out.join("|");
    }

    readonly property var steps: [
        () => {
            if (!shell.panesArea)
                return false;
            const button = find("tb_file.new_commander_tab", shell.header);
            expect(button !== null && button.visible && button.enabled, "no active Commander button");
            const act = shell.shellActions.actions["file.new_commander_tab"];
            expect(act !== undefined, "no Commander action");
            expect(fileMenuHasCommander(), "File menu lacks New Commander Tab");
            find("tbNewMenu", shell.header).clicked();
            const newMenu = shell.header.newMenu;
            expect(menuHasCommander(newMenu, act), "New ▾ lacks New Commander Tab");
            newMenu.close();
            expect(!/experimental|currently off/i.test(act.text + act.tip), "still called experimental: " + act.text + " / " + act.tip);
            const texts = hostMenuTexts();
            if (texts === null)
                return false;
            expect(texts.indexOf("Open in Commander") >= 0, "host menu: " + texts);
            const tabs = shell.panesArea.tabList.length;
            button.click();
            expect(shell.panesArea.tabList.length === tabs + 1, "the button opened no tab");
            expect(shell.openCommanderTab(JSON.stringify({
                "label": "web",
                "host": "h",
                "user": "u"
            })) !== null, "Open in Commander opened no tab");
            console.info("termigator commander available: done");
            Qt.exit(0);
        }
    ]

    Timer {
        interval: 150
        repeat: true
        running: true
        onTriggered: {
            if (check.step >= check.steps.length)
                return;
            let done;
            try {
                done = check.steps[check.step]();
            } catch (e) {
                check.fail(e);
                return;
            }
            if (done !== false)
                check.step += 1;
        }
    }
}
