import QtQuick
import QtQuick.Controls as QQC2
import Termigator.Terminal.Probe

// Smoke-only check (tests/theme_smoke.rs) of the Termigator style's two tool bars: the Files
// panel's fixed icon row and its menu, the MultiExec button and the two count badges.
Item {
    id: check

    required property var shell
    property int step: 0
    property int waited: 0
    property var panel: null
    property var area: null
    property var tabs: []

    function find(pred, item) {
        if (pred(item))
            return item;
        // `data` too: popups such as the toolbar's menu are not visual children.
        const kids = item.data ?? item.contentData ?? [];
        for (let i = 0; i < kids.length; i++) {
            const hit = kids[i] ? find(pred, kids[i]) : null;
            if (hit)
                return hit;
        }
        return null;
    }

    function named(name, item) {
        return find(i => i.objectName === name, item);
    }

    function expect(ok, what) {
        if (!ok) {
            console.error("toolbar smoke: FAILED at step " + step + ": " + what);
            Qt.exit(1);
        }
    }

    readonly property var steps: [
        () => {
            shell.sideTabBar.currentIndex = 1;
            panel = named("filesPanel", shell.contentItem);
            area = find(i => i.addTab !== undefined && i.tabList !== undefined, shell.contentItem);
            return panel !== null && area !== null && panel.toolbar.tools.length >= 10;
        },
        // MultiExec: nothing to type into.
        () => {
            const b = named("tb_session.multiexec", shell.header);
            expect(shell.multiexecEligible === 0 && !b.enabled && b.action.enabled, "MultiExec at 0: " + b.enabled + " " + shell.multiexecEligible);
            expect(!named("multiexecBadge", b).visible && !named("tunnelBadge", shell.header).visible, "a badge at 0");
            for (const n of ["one", "two"])
                tabs.push(area.addTab({
                    "title": n,
                    "inner": "exec cat",
                    "conn": {
                        "name": n,
                        "host": "192.0.2.1"
                    }
                }));
        },
        () => {
            const b = named("tb_session.multiexec", shell.header);
            if (shell.multiexecEligible !== 2)
                return false;
            expect(b.enabled, "MultiExec disabled with sessions");
            expect(!b.named && !named("tb_tools.tunnels", shell.header).named, "names beside the icons");
            // Without their names on the bar, ☰ lists them.
            for (const id of ["session.multiexec", "tools.tunnels", "file.new_commander_tab", "view.split_right"])
                expect(!shell.header.shownActions[id], id + " is missing from the menu");
            b.clicked();
            b.action.trigger();
        },
        () => {
            const b = named("tb_session.multiexec", shell.header);
            const badge = named("multiexecBadge", b);
            if (shell.multiexecTargets !== 2)
                return false;
            expect(badge.visible && badge.count === 2, "MultiExec badge " + badge.count);
            expect(b.named, "MultiExec is on without its name");
            shell.runningTunnels = 2;
            const t = named("tb_tools.tunnels", shell.header);
            expect(named("tunnelBadge", t).visible && t.Accessible.name.indexOf("2 running") > 0, "tunnel badge: " + t.Accessible.name);
            t.click();
            const win = shell.tools.tunnelsWindow;
            expect(win && win.visible && !shell.header.tunnelsMenu.visible, "without tunnels the button should open the window");
            win.close();
            shell.tools.backend.saveTunnel("", JSON.stringify({ name: "R&D", via: "box", forwards: "L 18081:127.0.0.1:9" }));
            t.click();
            const menu = shell.header.tunnelsMenu;
            expect(menu.visible && !win.visible && menu.itemAt(0).text === "Start R&&D", "the button should open a menu with a literal ampersand");
            menu.itemAt(2).triggered();
            expect(win.visible, "Manage tunnels should open the window");
            menu.close();
            win.close();
            console.log("toolbar: badges");
        },
        // The server's row: everything in place, the file actions waiting for a selection.
        () => {
            panel.files.setTarget(JSON.stringify({
                "label": "box",
                "host": "192.0.2.1",
                "user": "u"
            }), "box");
        },
        () => {
            const t = panel.toolbar;
            const names = ["toolUpload", "toolDownload", "toolMkdir", "toolRename", "toolDelete", "toolRefresh", "toolMore"];
            const x = names.map(n => named(n, t).x);
            expect(names.every(n => named(n, t).visible), "missing from the row");
            expect(x.every((v, i) => i === 0 || v > x[i - 1]), "order " + x);
            expect(x[6] + named("toolMore", t).width <= t.width + 0.5, "row wider than the panel: " + x + " in " + t.width);
            expect(["toolDownload", "toolRename", "toolDelete"].every(n => !named(n, t).enabled), "enabled without a selection");
            expect(named("toolUpload", t).enabled && named("toolMkdir", t).enabled, "disabled for no reason");
            named("toolMore", t).clicked();
        },
        () => {
            const menu = named("filesMenu", panel);
            if (!menu || !menu.opened)
                return false;
            const hidden = named("menuHidden", menu.contentItem);
            const follow = named("menuFollow", menu.contentItem);
            expect(hidden.visible && hidden.checkable && hidden.checked === panel.hiddenButton.checked, "Hidden files " + hidden.checked);
            expect(follow.checked === panel.followButton.checked, "Follow " + follow.checked);
            panel.hiddenButton.toggle();
            expect(hidden.checked === panel.hiddenButton.checked, "Hidden files does not follow the tool");
            expect(named("menuUploadFolder", menu.contentItem).visible && named("menuTwoPane", menu.contentItem).visible, "server entries");
            panel.localMode = true;
            expect(!named("menuUploadFolder", menu.contentItem).visible && !named("menuTwoPane", menu.contentItem).visible, "server entries in a local shell");
            expect(!named("toolUpload", panel.toolbar).visible && !named("toolDownload", panel.toolbar).visible, "Upload in a local shell");
            // A click on the entry: it toggles itself, then reports it.
            const was = panel.hiddenButton.checked;
            hidden.toggle();
            hidden.triggered();
            expect(panel.hiddenButton.checked === !was && hidden.checked === !was, "a click on Hidden files");
            // Follow works from the menu too, not only from its tool.
            const on = panel.files.followOn;
            follow.toggle();
            follow.triggered();
            expect(panel.files.followOn === !on && follow.checked === !on, "Follow from the menu: " + panel.files.followOn);
            follow.toggle();
            follow.triggered();
            expect(panel.files.followOn === on && follow.checked === on, "Follow back from the menu");
            // A row too narrow for them all: the last buttons move into the menu, greyed as they were.
            const t = panel.toolbar;
            const spacing = t.spacing;
            t.spacing = Math.floor(t.width / 3);
            menu.open(); // a triggered entry closed it, and a closed menu's items are not visible
            const del = find(i => i.text === "Delete (Del)" && i.checkable === false, menu.contentItem);
            expect(!named("toolDelete", t).visible && del !== null && del.visible && !del.enabled, "Delete not in the overflow");
            t.spacing = spacing;
            menu.close();
            tabs[0].multiexecExcluded = true;
            expect(shell.multiexecEligible === 1, "excluded: " + shell.multiexecEligible);
            tabs[1].multiexecExcluded = true;
            const b = named("tb_session.multiexec", shell.header);
            expect(shell.multiexecEligible === 0 && b.enabled, "on with nobody eligible must stay switchable");
        },
        // This computer's row: an entry under the cursor can be renamed, a selected one deleted.
        () => {
            const local = panel.local;
            let row = -1;
            for (let r = 0; local && r < local.model && row < 0; r++)
                if (local.rowInfo(r).kind === "entry")
                    row = r;
            if (row < 0)
                return false;
            const t = panel.toolbar;
            local.currentRow = row;
            local.selection = [];
            expect(named("toolRename", t).enabled && !named("toolDelete", t).enabled, "cursor on an entry");
            local.selection = [row];
            expect(named("toolDelete", t).enabled, "Delete with a selection");
            panel.localMode = false;
        },
        () => {
            shell.width = 520;
        },
        () => {
            const bar = shell.header;
            const side = named("tb_view.sidebar", bar);
            const commander = named("tb_file.new_commander_tab", bar);
            const menu = named("tbMenu", bar);
            expect(side.visible && side.x + side.width <= commander.x, "Side panel is not before Commander");
            const edge = menu.mapToItem(bar, menu.width, 0).x;
            expect(menu.visible && edge <= bar.width + 0.5, "menu ends at " + edge + " in a toolbar of width " + bar.width);
        },
        // A tooltip must not stay on top of the menu its button opened.
        () => {
            const b = named("tb_tools.tunnels", shell.header);
            const at = b.mapToItem(null, b.width / 2, b.height / 2);
            Probe.move(shell, at.x, at.y + 60, at.x, at.y, 4);
        },
        () => {
            const b = named("tb_tools.tunnels", shell.header);
            if (!b.QQC2.ToolTip.visible)
                return false;
            b.click();
        },
        () => {
            const b = named("tb_tools.tunnels", shell.header);
            const menu = shell.header.tunnelsMenu;
            expect(menu.visible && !b.QQC2.ToolTip.visible, "tb_tools.tunnels: its tooltip covers its open menu");
            menu.close();
        },
        () => {
            const b = named("tbMenu", shell.header);
            const at = b.mapToItem(null, b.width / 2, b.height / 2);
            Probe.move(shell, at.x, at.y + 60, at.x, at.y, 4);
        },
        () => {
            const b = named("tbMenu", shell.header);
            if (!b.QQC2.ToolTip.visible)
                return false;
            b.click();
        },
        () => {
            const b = named("tbMenu", shell.header);
            const menu = shell.header.mainMenu;
            expect(menu.visible && !b.QQC2.ToolTip.visible, "tbMenu: its tooltip covers its open menu");
            menu.close();
        },
        () => {
            console.log("toolbar checked");
            Qt.exit(0);
        }
    ]

    Timer {
        interval: 200
        repeat: true
        running: true
        onTriggered: {
            let result;
            try {
                result = check.steps[check.step]();
            } catch (e) {
                check.expect(false, "threw: " + e);
                return;
            }
            if (result !== false)
                check.step++;
            else
                check.expect(++check.waited < 100, "timed out");
        }
    }
}
