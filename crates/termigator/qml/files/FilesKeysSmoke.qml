import QtQuick
import QtQuick.Dialogs
import Termigator.Terminal.Probe

// Offscreen check of the Files local pane from the keyboard (tests/files_keys_smoke.rs): next to
// a local shell, in the folder `keys/` beside the smoke-test grab (sub/, a.txt, b.txt). Arrows,
// Home / End, Enter into a folder, Backspace up, F2, Ctrl+N, Delete, Shift+F10 with the keys in
// the menu, and no reaction while the path field has the focus. Quits with 0 (1 after a failed
// expectation). A step returning false is retried.
Item {
    id: check

    required property var shell
    property int step: 0
    property int waited: 0
    property var panel: null
    property var local: null
    property string dir: ""
    property string before: ""

    function fail(reason) {
        console.error("termigator files keys smoke: FAILED at step " + step + ": " + reason);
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

    function press(key, modifiers, text) {
        Probe.key(shell, key, modifiers || Qt.NoModifier, text || "");
    }

    // Windows mixes `\\` and `/` in paths.
    function slashes(path) {
        return path.replace(/\\/g, "/");
    }

    function cwd() {
        return slashes(local.currentDir());
    }

    function names() {
        const out = [];
        for (let r = 0; r < local.model; ++r)
            out.push(local.rowInfo(r).kind === "up" ? ".." : local.rowInfo(r).name);
        return out.join(",");
    }

    function rowOf(name) {
        for (let r = 0; r < local.model; ++r)
            if (local.rowInfo(r).name === name)
                return r;
        return -1;
    }

    function currentName() {
        return local.currentRow >= 0 ? local.rowInfo(local.currentRow).name : "";
    }

    // The list has the keyboard on `name` (the window active again after a box).
    function focusOn(name) {
        local.list.forceActiveFocus();
        local.currentRow = rowOf(name);
        local.selection = [local.currentRow];
        return local.list.activeFocus;
    }

    // FileList's own functions are not aliased on LocalPane; find its object in the pane.
    function fileListOf(item) {
        if (typeof item.dragRows === "function")
            return item;
        for (const child of item.children) {
            const hit = fileListOf(child);
            if (hit)
                return hit;
        }
        return null;
    }

    function snapshot() {
        return names() + "|" + local.currentDir() + "|" + panel.prompt.visible + "|" + panel.askBox.visible;
    }

    readonly property var steps: [
        () => {
            if (!shell.newLocalShell)
                return false;
            const shot = String(shell.controller.smokeTestShot);
            dir = slashes(shot.slice(0, Math.max(shot.lastIndexOf("/"), shot.lastIndexOf("\\"))) + "/keys");
            shell.newLocalShell("");
        },
        () => {
            const t = shell.panesArea ? shell.panesArea.activeTab : null;
            if (!t || !t.session)
                return false;
            shell.sideTabBar.currentIndex = 1;
        },
        () => {
            panel = find("filesPanel", shell.contentItem);
            local = panel ? panel.local : null;
            if (!local)
                return false;
            local.goTo(dir);
        },
        () => {
            if (names() !== "..,sub,a.txt,b.txt")
                return false;
            shell.requestActivate();
            // Keys sent before the window is active go nowhere.
            if (!shell.active || !focusOn("sub"))
                return false;
            // Home / End / Down / Up, Shift extends the selection.
            press(Qt.Key_End);
            expect(currentName() === "b.txt" && local.selection.length === 1, "End " + currentName());
            press(Qt.Key_Up, Qt.ShiftModifier);
            expect(currentName() === "a.txt" && local.selection.length === 2, "Shift+Up " + local.selection);
            // Home goes to the pinned ".." row (as on the remote side).
            press(Qt.Key_Home);
            expect(local.currentRow === 0 && local.rowInfo(0).kind === "up", "Home " + local.currentRow);
            press(Qt.Key_Down);
            expect(currentName() === "sub" && local.selection.length === 1, "Down to sub " + currentName());
            press(Qt.Key_Escape);
            expect(local.selection.length === 0, "Esc " + local.selection);
            // Enter opens the folder.
            press(Qt.Key_Return);
        },
        () => {
            if (!cwd().endsWith("/keys/sub") || local.model !== 2)
                return false;
            expect(local.list.activeFocus, "the list lost the focus in the folder");
            // Enter on ".." goes up as the user's move: following the shell's folder pauses, so
            // the list does not jump back to it.
            panel.files.setFollow(true);
            press(Qt.Key_Home);
            press(Qt.Key_Return);
        },
        () => {
            if (cwd() !== dir)
                return false;
            expect(panel.files.followPaused, "Enter on .. did not pause following");
            local.goTo(dir + "/sub");
        },
        () => {
            if (!cwd().endsWith("/keys/sub") || local.model !== 2)
                return false;
            // A double click on ".." goes up too.
            const item = local.list.itemAtIndex(0);
            if (!item)
                return false;
            const p = item.mapToItem(null, 40, item.height / 2);
            Probe.click(shell, p.x, p.y, Qt.LeftButton, 2, 0);
        },
        () => {
            if (cwd() !== dir)
                return false;
            // Into sub again, then Backspace goes up.
            focusOn("sub");
            press(Qt.Key_Return);
        },
        () => {
            if (!cwd().endsWith("/keys/sub"))
                return false;
            press(Qt.Key_Backspace);
        },
        // Back in the folder with three entries (sub, a.txt, b.txt): the list takes the keyboard.
        () => {
            if (cwd() !== dir || local.model !== 4 || rowOf("a.txt") < 0)
                return false;
            shell.requestActivate();
            local.list.forceActiveFocus();
            return local.list.activeFocus;
        },
        // Toolbar Rename acts on the current row (like F2), not on the selection: with nothing
        // selected and the cursor on a.txt it opens the rename prompt for it.
        () => {
            local.selection = [];
            local.currentRow = rowOf("a.txt");
            const tool = find("toolRename", panel.toolbar);
            if (!tool) {
                fail("no toolRename");
                return true;
            }
            tool.clicked();
            expect(panel.prompt.visible && panel.prompt.title === "Rename" && panel.prompt.field.text === "a.txt", "toolbar Rename " + panel.prompt.visible + " / \"" + panel.prompt.title + "\" / \"" + panel.prompt.field.text + "\" / message \"" + panel.messageBox.text + "\"");
            panel.prompt.close();
            if (panel.messageBox.visible)
                panel.messageBox.close();
        },
        // Ctrl+A also selects the pinned ".."; it must stay out of the multi-row actions: the
        // drag rows, the Delete question and the row menu count only the three entries.
        () => {
            // The prompt closed above hands the focus back later: Ctrl+A sent before that is lost.
            if (panel.prompt.visible || panel.messageBox.visible)
                return false;
            if (!local.list.activeFocus) {
                shell.requestActivate();
                local.list.forceActiveFocus();
                return false;
            }
            local.selection = [];
            local.currentRow = -1;
            press(Qt.Key_A, Qt.ControlModifier);
            const problems = [];
            const row = rowOf("a.txt");
            const list = fileListOf(local);
            if (!list) {
                fail("no local FileList");
                return true;
            }
            const dragged = list.dragRows(row);
            const bad = dragged.filter(r => local.rowInfo(r).kind !== "entry");
            if (dragged.length !== 3 || bad.length > 0)
                problems.push("dragRows " + JSON.stringify(dragged) + " (bad " + JSON.stringify(bad) + ")");
            const del = local.menuEntries(row).find(e => e !== "-" && typeof e.text === "string" && e.text.indexOf("Delete ") === 0);
            if (!del || del.text.indexOf("Delete 3 items") !== 0)
                problems.push("menu \"" + (del ? del.text : "none") + "\"");
            panel.deleteSelected();
            if (!panel.askBox.visible || panel.askBox.text.indexOf("Delete 3 items") !== 0)
                problems.push("Delete question \"" + (panel.askBox.visible ? panel.askBox.text : "none") + "\"");
            if (panel.askBox.visible)
                panel.askBox.close();
            expect(problems.length === 0, problems.join("; ") + "; focus " + local.list.activeFocus + ", selection " + JSON.stringify(local.selection));
        },
        () => {
            if (cwd() !== dir || rowOf("a.txt") < 0)
                return false;
            // F2: the rename prompt with the name.
            focusOn("a.txt");
            press(Qt.Key_F2);
            expect(panel.prompt.visible && panel.prompt.field.text === "a.txt", "F2 prompt " + panel.prompt.field.text);
            panel.prompt.field.text = "c.txt";
            panel.prompt.accept();
        },
        () => {
            if (rowOf("c.txt") < 0 || panel.prompt.visible)
                return false;
            expect(rowOf("a.txt") < 0, "renamed " + names());
            // Ctrl+N: a new folder.
            focusOn("c.txt");
            press(Qt.Key_N, Qt.ControlModifier);
            expect(panel.prompt.visible && panel.prompt.title === "New local folder", "Ctrl+N prompt " + panel.prompt.title);
            panel.prompt.field.text = "newdir";
            panel.prompt.accept();
        },
        () => {
            if (rowOf("newdir") < 0 || panel.prompt.visible)
                return false;
            // Delete: the question names the file; Yes deletes it.
            focusOn("b.txt");
            press(Qt.Key_Delete);
            expect(panel.askBox.visible && panel.askBox.text.indexOf("\"b.txt\"") >= 0, "Delete question " + panel.askBox.text);
            panel.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            panel.askBox.close();
        },
        () => {
            shell.requestActivate();
            if (rowOf("b.txt") >= 0 || !shell.active || !focusOn("c.txt"))
                return false;
            // Shift+F10: the row's menu, with the keys beside the entries.
            press(Qt.Key_F10, Qt.ShiftModifier);
            const m = local.contextMenu;
            expect(m !== null && m.visible, "Shift+F10 menu");
            const keys = {};
            for (let i = 0; i < m.count; ++i) {
                const it = m.itemAt(i);
                if (it.shortcutText)
                    keys[it.text] = it.shortcutText;
            }
            expect(JSON.stringify(keys) === JSON.stringify({
                "Open with the default application": "Enter",
                "Rename…": "F2",
                "Delete…": "Del",
                "New folder…": "Ctrl+N",
                "Refresh": "F5"
            }), "menu keys " + JSON.stringify(keys));
            m.close();
            // Typing in the path field: the list's keys do nothing.
            local.pathField.forceActiveFocus();
            before = snapshot();
            for (const k of [[Qt.Key_Delete, 0], [Qt.Key_F2, 0], [Qt.Key_N, Qt.ControlModifier], [Qt.Key_Backspace, 0], [Qt.Key_F5, 0]])
                press(k[0], k[1]);
            expect(snapshot() === before, "keys acted in the path field:\n" + before + "\n" + snapshot());
        },
        () => {
            if (!shell.active || !focusOn("c.txt"))
                return false;
            press(Qt.Key_F10, Qt.ShiftModifier);
            const menu = local.contextMenu;
            for (let i = 0; i < menu.count; ++i) {
                const item = menu.itemAt(i);
                if (item.text === "Copy path") {
                    item.click();
                    menu.close();
                    return;
                }
            }
            fail("no Copy path in the local menu");
        },
        () => {
            if (local.contextMenu.visible || !shell.active)
                return false;
            const field = local.pathField;
            field.forceActiveFocus();
            field.selectAll();
            press(Qt.Key_V, Qt.ControlModifier, "");
            expect(field.text.replace(/\\/g, "/") === (dir + "/c.txt").replace(/\\/g, "/"), "copied local path: " + field.text);
            field.text = dir;
            const refresh = find("toolRefresh", panel.toolbar);
            if (!expect(refresh.visible && refresh.enabled, "Refresh unavailable"))
                return;
            refresh.click();
            expect(local.core.busy, "Refresh did not start a listing");
        },
        () => {
            if (local.core.busy)
                return false;
            expect(names() === "..,newdir,sub,c.txt", "refresh changed the listing: " + names());
            // A click below all rows clears the selection and focuses the list.
            local.selection = [rowOf("c.txt")];
            local.pathField.forceActiveFocus();
            const p = local.list.mapToItem(null, 30, local.list.height - 4);
            Probe.click(shell, p.x, p.y, Qt.LeftButton, 1, Qt.NoModifier);
            expect(local.selection.length === 0 && local.list.activeFocus, "empty-space click did not clear the selection and focus the list");
            console.info("termigator files keys smoke: done");
            Qt.exit(0);
        }
    ]

    Timer {
        interval: 150
        repeat: true
        running: check.step < check.steps.length
        onTriggered: {
            let done;
            try {
                done = check.steps[check.step]();
            } catch (e) {
                check.fail(e);
                return;
            }
            if (done === false && ++check.waited < 70)
                return;
            if (done === false) {
                check.fail("timed out");
                return;
            }
            check.waited = 0;
            ++check.step;
        }
    }
}
