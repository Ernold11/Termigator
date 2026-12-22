import QtQuick
import QtQuick.Dialogs
import Termigator.Terminal.Probe

// Offscreen check (tests/commander_smoke.rs): window.commander_experimental is off by default,
// hiding "Open in Commander" (the toolbar button and the menu entry ask first); turning
// it on in Preferences → Application → Experimental shows them without a restart. Quits with 0
// (1 after a failed expectation). A step returning false is retried.
Item {
    id: check

    required property var shell
    property int step: 0
    property bool failed: false

    function fail(reason) {
        console.error("termigator commander toggle: FAILED at step " + step + ": " + reason);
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

    // The ☰ layout as well (its File submenu sits under More when not among the shown actions).
    function hamburgerHasCommander() {
        const act = shell.shellActions.actions["file.new_commander_tab"];
        const top = shell.shellActions.buildHamburger(shell, shell.header.shownActions);
        let found = false;
        const visit = m => {
            for (let i = 0; i < m.count && !found; ++i) {
                const sub = m.menuAt(i);
                if (!sub)
                    continue;
                if (plain(sub.title) === "File" && menuHasCommander(sub, act))
                    found = true;
                else
                    visit(sub);
            }
        };
        visit(top);
        top.destroy();
        return found;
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
            expect(!shell.commanderOn, "Commander on by default");
            const button = find("tb_file.new_commander_tab", shell.header);
            expect(button !== null && button.visible && button.enabled, "no active Commander button while off");
            const act = shell.shellActions.actions["file.new_commander_tab"];
            expect(act !== undefined, "no Commander action");
            expect(fileMenuHasCommander(), "File menu lacks New Commander Tab while off");
            expect(hamburgerHasCommander(), "☰ File lacks New Commander Tab while off");
            find("tbNewMenu", shell.header).clicked();
            const newMenu = shell.header.newMenu;
            expect(menuHasCommander(newMenu, act), "New ▾ lacks New Commander Tab while off");
            newMenu.close();
            expect(act.text.endsWith(" (experimental)…"), "menu text while off: " + act.text);
            expect(act.tip.indexOf("currently off") > 0, "tip while off: " + act.tip);
            const texts = hostMenuTexts();
            if (texts === null)
                return false;
            expect(texts.indexOf("Open in Commander") < 0, "host menu: " + texts);
            // The hook opens nothing while off; the action asks, and No keeps it off.
            const tabs = shell.panesArea.tabList.length;
            act.trigger();
            expect(shell.openCommanderTab(JSON.stringify({
                "label": "web",
                "host": "h",
                "user": "u"
            })) === null, "openCommanderTab opened while off");
            expect(shell.panesArea.tabList.length === tabs, "a Commander tab opened while off");
            // The toolbar button asks the same question.
            shell.commanderQuestion.close();
            find("tb_file.new_commander_tab", shell.header).click();
            const ask = shell.commanderQuestion;
            expect(ask.visible, "no question while off");
            ask.buttonClicked(MessageDialog.No, MessageDialog.RejectRole);
            ask.close();
            expect(!shell.commanderOn && shell.panesArea.tabList.length === tabs, "No turned it on");
            shell.openPreferences();
        },
        () => {
            const dlg = shell.preferencesDialog;
            if (!dlg || !dlg.visible)
                return false;
            dlg.pageList.currentIndex = 6; // Application
        },
        () => {
            const dlg = shell.preferencesDialog;
            const box = find("commander_experimental", dlg.contentItem);
            expect(box !== null && !box.checked, "Experimental checkbox missing or ticked");
            box.click();
            expect(dlg.dirty, "checkbox did not dirty the draft");
            dlg.okButton.click();
        },
        () => {
            const dlg = shell.preferencesDialog;
            if (dlg && dlg.visible)
                return false;
            expect(shell.commanderOn && shell.controller.windowBool("commander_experimental", false), "setting not applied");
            const button = find("tb_file.new_commander_tab", shell.header);
            expect(button !== null && button.visible, "no Commander button after enabling");
            expect(shell.shellActions.actions["file.new_commander_tab"].tip.indexOf("currently off") < 0, "tip still says off");
            expect(fileMenuHasCommander(), "File menu has no New Commander Tab after enabling");
            const texts = hostMenuTexts();
            if (texts === null)
                return false;
            expect(texts.indexOf("Open in Commander") >= 0, "host menu after enabling: " + texts);
            // Off again, then Yes in the question turns it on and opens a tab.
            shell.controller.setWindowBool("commander_experimental", false);
            shell.commanderOn = false;
            const tabs = shell.panesArea.tabList.length;
            shell.shellActions.actions["file.new_commander_tab"].trigger();
            const ask = shell.commanderQuestion;
            expect(ask.visible, "no question the second time");
            ask.buttonClicked(MessageDialog.Yes, MessageDialog.AcceptRole);
            ask.close();
            expect(shell.commanderOn && shell.controller.windowBool("commander_experimental", false), "Yes did not turn it on");
            expect(shell.panesArea.tabList.length === tabs + 1, "Yes opened no tab");
            console.info("termigator commander toggle: done");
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
