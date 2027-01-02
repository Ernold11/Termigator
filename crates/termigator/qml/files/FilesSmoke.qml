import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import Termigator
import Termigator.Look
import Termigator.Terminal.Probe

// Offscreen check (tests/files_smoke.rs): the Files panel against a "remote host" that is this
// machine — the test puts a stand-in `ssh` first in PATH (it runs the remote command, or
// sftp-server for scp's `-s`), so the real ssh / scp / sftp argv run end to end. The test also
// made <stem>remote and <stem>local with their files; this side drives the panel through the
// same functions its buttons, menus and drops call, and the test then looks at the disk.
//
// Every step runs every 100 ms until it returns something other than false (a step that waits for
// the host returns false until the condition holds; 10 s at most).
Item {
    id: check

    required property var shell
    property var panel: null
    property var files: null
    property var tr: null
    property var area: null
    property int step: 0
    property int waited: 0
    property bool failed: false
    property var held: ({})
    readonly property bool windows: Qt.platform.os === "windows"
    readonly property string stem: shell.controller.smokeTestShot.replace(/\\/g, "/").replace(/shot\.png$/, "")
    // The same folder as the stand-in host's shell names it (Git Bash on Windows: /c/...).
    readonly property string remoteStem: windows ? stem.replace(/^(\w):/, (m, d) => "/" + d.toLowerCase()) : stem
    readonly property string remote: remoteStem + "remote"
    readonly property string local: stem + "local"
    // Folders of the local shell's follow check (made by tests/files_smoke.rs).
    readonly property string followFirst: stem + "local/lfolder"
    readonly property string followSecond: stem + "local/many"
    readonly property string followLast: stem + "local/lfolder/deep"
    readonly property var entry: ({
            "label": "box",
            "host": "h",
            "user": "u"
        })
    readonly property string entryJson: JSON.stringify(entry)
    readonly property string staleText: "The remote folder changed while dragging — drag again."
    readonly property string lineBreakText: "Cannot resume: the path contains a line break or NUL character."

    function fail(reason) {
        failed = true;
        console.error("termigator u9: FAILED at step " + step + " (" + steps[step].name + "): " + reason);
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
        for (const list of [item.children || item.data || [], item.resources || [], item.contentData || []]) {
            for (const c of Array.from(list)) {
                const f = find(name, c);
                if (f)
                    return f;
            }
        }
        return null;
    }

    // The window's root item: popups (the overlay) are not under contentItem.
    function windowRoot() {
        let item = shell.contentItem;
        while (item.parent)
            item = item.parent;
        return item;
    }

    // Windows gives a local path with either slash.
    function norm(path) {
        return String(path).replace(/\\/g, "/");
    }

    // A terminal command written for a POSIX shell (on Windows tabs start in cmd).
    function sh(command) {
        return windows ? 'bash -c "' + command + '"' : command;
    }

    function choose(menu, matches) {
        for (let i = 0; menu && i < menu.count; ++i) {
            const item = menu.itemAt(i);
            if (item.visible && item.enabled && matches(item)) {
                item.click();
                menu.close();
                return;
            }
        }
        fail("no matching entry in " + menu);
    }

    function tool(name) {
        const button = find(name, panel.toolbar);
        if (button.visible) {
            click(button);
            return;
        }
        click(find("toolMore", panel));
        const menu = find(Look.styled ? "filesMenu" : "filesOverflowMenu", panel);
        choose(menu, item => item.modelData === button || item.text === "Synchronize…" && name === "toolSync");
    }

    function headerMenu() {
        const header = find("grip0", panel.list).parent;
        const p = header.mapToItem(null, 20, header.height / 2);
        Probe.click(shell, p.x, p.y, Qt.RightButton, 1, Qt.NoModifier);
        return find("fileHeaderMenu", panel.list);
    }

    function acceptPicker(picker, path, folder) {
        if (!picker.visible)
            return false;
        if (folder)
            picker.selectedFolder = localHelper.fileUrl(path);
        else
            picker.selectedFile = localHelper.fileUrl(path);
        picker.accepted();
        picker.close();
        return true;
    }

    function click(item, modifiers) {
        const p = item.mapToItem(null, item.width / 2, item.height / 2);
        Probe.click(shell, p.x, p.y, Qt.LeftButton, 1, modifiers || Qt.NoModifier);
    }

    function names() {
        const out = [];
        for (let i = 0; i < panel.list.list.count; ++i) {
            const r = JSON.parse(files.rowInfo(i));
            out.push(r.kind === "up" ? ".." : r.name);
        }
        return out;
    }

    function rowOf(name) {
        return names().indexOf(name);
    }

    function rows(...list) {
        return JSON.stringify(list.map(rowOf));
    }

    function jobs() {
        return JSON.parse(tr.jobsJson());
    }

    function settled() {
        const j = jobs();
        // A finished upload restarts the listing (busy): wait for it before the next step
        // navigates or activates a row, or the panel would silently drop that action.
        return j.length > 0 && j.every(x => x.state === "done" || x.state === "failed" || x.state === "cancelled") && !files.busy;
    }

    function job(part) {
        return jobs().find(j => j.plainLabel.indexOf(part) >= 0) || null;
    }

    function localNames(p) {
        const out = [];
        for (let i = 0; i < p.model; ++i)
            out.push(p.rowInfo(i).name);
        return out;
    }

    function localRowOf(p, name) {
        for (let i = 0; i < p.model; ++i)
            if (p.rowInfo(i).name === name)
                return i;
        return -1;
    }

    function inDir(path) {
        return files.cwd === path && !files.busy;
    }

    // A local shell's `cd`: the pty takes the bare directory quoted for POSIX shells.
    function shellCd(t, dir) {
        t.session.ext.sendText("cd '" + String(dir).replace(/'/g, "'\\''") + "'\r");
    }

    // The shell's own folder (Linux reads /proc/<pid>/cwd). Called in a bounded synchronous
    // wait only when the event loop must not deliver a listing that is still being read.
    function shellCwdIs(t, dir) {
        const until = Date.now() + 5000;
        while (t.session.localCwd() !== dir && Date.now() < until)
            ;
        return t.session.localCwd() === dir;
    }

    function localListing(p) {
        return p.status.startsWith("Listing ");
    }

    function itemAt(name) {
        return panel.list.list.itemAtIndex(rowOf(name));
    }

    readonly property var steps: [
        // The side panel without a session: the hint, no menu, the shell's hooks are live.
        {
            "name": "panel",
            "fn": () => {
                shell.controller.setWindowBool("resource_footer_per_pane", true);
                shell.controller.persist();
                // The Files panel is created lazily on the first Files tab / SSH session;
                // touch the tab to create it, then come back so the test starts on Hosts.
                shell.sideTabBar.currentIndex = 1;
                shell.sideTabBar.currentIndex = 0;
                panel = find("filesPanel", shell.contentItem);
                if (!expect(panel !== null, "no Files panel"))
                    return;
                files = panel.files;
                tr = panel.transfers;
                area = shell.panesArea;
                expect(area !== null, "no panes area");
                expect(!files.hasTarget && files.status === "Open an SSH session — its files will show up here.", "idle status " + files.status);
                expect(panel.list.menuTexts(-1) === "", "menu without a session " + panel.list.menuTexts(-1));
                expect(shell.openFilesTab !== null && shell.openCommanderTab !== null && shell.scpTransfer !== null, "hooks not set");
                expect(shell.sideTabBar.currentIndex === 0, "Hosts tab first");
                // The Hosts and Files tabs share the dock's width equally.
                const tb = shell.sideTabBar, a = tb.itemAt(0), b = tb.itemAt(1);
                const room = Look.styled ? tb.availableWidth - tb.spacing : tb.width;
                expect(tb.count === 2 && a.width > 0 && Math.abs(a.width - b.width) <= 1 && Math.abs(a.width + b.width - room) <= 1, "side tabs " + a.width + " + " + b.width + " of " + room);
                shell.sideTabBar.currentIndex = 1;
                shell.requestActivate();
            }
        },
        {
            "name": "panel width",
            "fn": () => {
                if (panel.toolbar.tools.length < 10)
                    return false;
                // The side dock may narrow far; the window still leaves the panes their minimum.
                expect(panel.minimumPanelWidth <= 160 && panel.width + 0.5 >= panel.minimumPanelWidth, "panel " + panel.width + " min " + panel.minimumPanelWidth);
                expect(shell.minimumWidth >= shell.sideMinimumWidth + shell.contentMinimumWidth, "window minimum " + shell.minimumWidth);
                const t = panel.toolbar;
                const rows = {};
                for (const c of t.children)
                    if (c.visible)
                        rows[c.y] = true;
                expect(Object.keys(rows).length === 1, "toolbar wrapped into " + Object.keys(rows).length + " rows");
                expect(t.shown >= 1 && find("toolMore", panel).visible === (t.shown < t.activeTools.length), "overflow button vs " + t.shown);
                // Increase the gaps to leave less room for buttons without resizing the window.
                held.fitting = t.shown;
                held.toolbarSpacing = t.spacing;
                t.spacing = Math.floor(t.width / 3);
            }
        },
        {
            "name": "toolbar overflow",
            "fn": () => {
                const t = panel.toolbar;
                const more = find("toolMore", panel);
                const hidden = t.tools.filter(x => !x.visible).length;
                expect(t.shown >= 1 && t.shown < held.fitting, "shown " + t.shown + " was " + held.fitting);
                expect(more.visible && hidden === t.tools.length - t.shown, "overflow button " + more.visible + " hidden " + hidden);
                expect(t.primaryTools[0].visible, "first tool hidden");
                t.spacing = held.toolbarSpacing;
            }
        },
        {
            "name": "toolbar overflow gone",
            "fn": () => {
                const t = panel.toolbar;
                expect(t.shown === held.fitting, "tools did not come back: " + t.shown);
            }
        },
        {
            "name": "target",
            "fn": () => {
                expect(panel.visible, "panel not shown in the Files tab");
                expect(find("remoteEmpty", panel).visible, "no hint without a session");
                files.setTarget(entryJson, "box");
                expect(files.hasTarget && files.label === "box", "target " + files.label);
            }
        },
        {
            "name": "home listed",
            "fn": () => {
                if (files.busy || files.status.indexOf(" shown (") < 0)
                    return false;
                files.navigate(remote);
            }
        },
        // Listing: ".." first, folders before files, hidden shown, 5 columns' data.
        {
            "name": "listing",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                const n = names().join(",");
                expect(n === "..,ro,sub,.hidden,a.txt,big.bin,link", "rows " + n);
                expect(files.status === "box · " + remote + " — 6 shown (6 total, 2 dir(s))", "status " + files.status);
                // In the side dock the window's status bar carries the line, not the panel.
                expect(shell.sideTabBar.currentIndex === 1 && shell.sideStatus === files.status && panel.statusText === files.status && !find("filesStatus", panel).visible, "status bar " + shell.sideStatus);
                expect(panel.pathField.text === remote, "path bar " + panel.pathField.text);
                expect(find("filesBanners", panel).height < 1, "banners take " + find("filesBanners", panel).height + " px with none shown");
                const a = itemAt("a.txt");
                expect(a.sizeText === "6 B" && a.mode.startsWith("-rw") && a.mtime !== "" && a.owner.indexOf(":") > 0, "a.txt " + a.sizeText + " " + a.mode + " " + a.owner);
                expect(itemAt("sub").iconName === "folder" && itemAt("link").iconName === (windows ? "text-x-generic" : "emblem-symbolic-link") && itemAt("a.txt").iconName === "text-x-generic", "icons");
                expect(windows || itemAt("link").tooltip.endsWith(" -> a.txt"), "link tooltip " + itemAt("link").tooltip);
                expect(itemAt("..").iconName === "go-up", "up icon");
                panel.hiddenButton.toggle();
            }
        },
        {
            "name": "copy remote path and navigate with Return",
            "fn": () => {
                const action = panel.menuEntries(rowOf("sub")).find(e => e.text === "Copy remote path");
                if (!expect(action !== undefined, "folder menu has no Copy remote path"))
                    return;
                action.fn();
                const field = panel.pathField;
                field.forceActiveFocus();
                field.selectAll();
                Probe.key(shell, Qt.Key_V, Qt.ControlModifier, "");
                expect(field.text === remote + "/sub", "copied path: " + field.text);
                Probe.key(shell, Qt.Key_Return, Qt.NoModifier, "\r");
            }
        },
        {
            "name": "return from pasted path with Parent folder",
            "fn": () => {
                if (!inDir(remote + "/sub"))
                    return false;
                expect(rowOf("in.txt") >= 0, "pasted path did not list sub");
                find("navUp", panel).click();
            }
        },
        // Hidden files: the toggle drops dotfiles but keeps "..".
        {
            "name": "hidden off",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                expect(panel.pathField.text === remote, "Parent folder did not update the path field");
                expect(names().join(",") === "..,ro,sub,a.txt,big.bin,link", "hidden off " + names().join(","));
                expect(files.status.indexOf("5 shown (6 total") > 0, "hidden status " + files.status);
                panel.hiddenButton.toggle();
                expect(names().length === 7 && names()[0] === "..", "hidden back");
                files.sortBy(1);
            }
        },
        // Sort like a file manager: size numerically, ".." pinned, folders first either way.
        {
            "name": "sort size",
            "fn": () => {
                let n = names();
                expect(n[0] === ".." && n[1] === "ro" && n[2] === "sub" && n[n.length - 1] === "big.bin", "size asc " + n.join(","));
                files.sortBy(1);
                n = names();
                expect(n[0] === ".." && n.indexOf("big.bin") === 3 && n.indexOf("sub") < n.indexOf("big.bin") && !files.ascending, "size desc " + n.join(","));
                files.sortBy(0);
                n = names();
                expect(n.join(",") === "..,ro,sub,.hidden,a.txt,big.bin,link" && files.ascending && files.sortColumn === 0, "name asc " + n.join(","));
                // Optional columns: off by default, chosen in the header menu, remembered.
                expect(!panel.list.showPermissions && !panel.list.showOwner, "columns off");
                choose(headerMenu(), item => item.objectName === "colPermissions");
                choose(headerMenu(), item => item.objectName === "colOwner");
                expect(panel.list.showPermissions && panel.list.showOwner && files.shownColumns() === '["permissions","owner"]', "columns " + files.shownColumns());
            }
        },
        // Column widths: a real mouse drag on the grip on a column's right edge sets that column's
        // minimum width and Name takes the difference; the width is remembered in
        // launch.files_column_widths.
        {
            "name": "column widths",
            "fn": () => {
                const g = find("grip1", panel);
                if (!expect(g !== null && g.visible, "no Size grip"))
                    return;
                const l = panel.list;
                const initial = l.defaultWidths.size;
                const narrowed = Math.max(40, initial - 30);
                expect(l.widthFor("size") === initial, "default size width " + l.widthFor("size"));
                const nameBefore = l.nameWidth;
                const p = g.mapToItem(null, g.width / 2, g.height / 2);
                Probe.drag(shell, p.x, p.y, p.x - 30, p.y, Qt.LeftButton, Qt.NoModifier);
                expect(l.widthFor("size") === narrowed, "drag narrowed to " + l.widthFor("size"));
                const saved = JSON.parse(files.columnWidths());
                expect(saved.size === narrowed && saved.name === undefined, "not saved (or more than the dragged column): " + files.columnWidths());
                expect(l.widthFor("modified") === l.defaultWidths.modified && l.widthFor("owner") === 112 && l.widthFor("permissions") === 92, "another column changed");
                // Name takes what Size gave up (or stays at its minimum when the panel is too narrow).
                expect(l.nameWidth === Math.max(l.nameMin, Math.floor(l.columnsRoom - l.fixedWidth())) && l.nameWidth >= nameBefore, "Name " + l.nameWidth + " (was " + nameBefore + ")");
                // Every column has a grip, the last one (Owner now) too.
                expect(["grip0", "grip1", "grip2", "grip3", "grip4"].every(n => find(n, panel) !== null && find(n, panel).visible), "grips");
            }
        },
        // Dragging left below the minimum stops at it; the columns to the right do not move.
        {
            "name": "column minimum",
            "fn": () => {
                const g = find("grip1", panel);
                if (!expect(g !== null && g.visible, "no Size grip"))
                    return;
                const p = g.mapToItem(null, g.width / 2, g.height / 2);
                Probe.drag(shell, p.x, p.y, p.x - 400, p.y, Qt.LeftButton, Qt.NoModifier);
                expect(panel.list.widthFor("size") === 40, "size " + panel.list.widthFor("size"));
                expect(panel.list.widthFor("permissions") === 92 && panel.list.widthFor("owner") === 112 && panel.list.widthFor("modified") === panel.list.defaultWidths.modified, "others moved");
                const saved = JSON.parse(files.columnWidths());
                expect(saved.size === 40, "minimum not saved: " + files.columnWidths());
            }
        },
        // The columns the next steps work with: all at their minimum.
        {
            "name": "narrow columns",
            "fn": () => {
                files.resetColumnWidths();
                panel.list.widths = {
                    "size": 40,
                    "modified": 40,
                    "permissions": 40,
                    "owner": 40
                };
            }
        },
        // (The header lays out on the next frame: the grips are measured from there on.)
        {
            "name": "name takes the room",
            "fn": () => {
                const l = panel.list;
                const header = find("listHeader0", panel).parent;
                const owner = find("listHeader4", panel);
                const atFrame = () => Math.abs(owner.x + owner.width - header.width) < 0.5;
                // Laid out with the next frame, later on a busy machine.
                if (!atFrame())
                    return false;
                expect(l.nameWidth + l.fixedWidth() === l.columnsRoom && l.rowWidth === l.viewWidth, "not fitted: " + l.nameWidth + " + " + l.fixedWidth() + " / " + l.columnsRoom);
                expect(atFrame(), "owner ends at " + (owner.x + owner.width) + ", header " + header.width);
                const drag = (name, dx) => {
                    const g = find(name, panel);
                    const p = g.mapToItem(null, g.width / 2, g.height / 2);
                    Probe.drag(shell, p.x, p.y, p.x + dx, p.y, Qt.LeftButton, Qt.NoModifier);
                };
                // Name narrower: only its minimum drops; while the panel is wide it keeps filling it.
                const name = l.nameWidth;
                drag("grip0", -(name - l.nameMinimumWidth));
                expect(l.nameMin === l.nameMinimumWidth && l.nameWidth === name, "name " + l.nameWidth + ", min " + l.nameMin);
                expect(JSON.parse(files.columnWidths()).name === l.nameMinimumWidth, "name minimum not saved: " + files.columnWidths());
                // A wider Permissions, and a wider last column: Name gives the room (the panel is
                // narrow here, Name is at its minimum, so the list outgrows it).
                const room = () => Math.max(l.nameMin, Math.floor(l.columnsRoom - l.fixedWidth()));
                drag("grip3", 20);
                expect(l.widthFor("permissions") === 60 && l.nameWidth === room(), "permissions " + l.widthFor("permissions") + ", name " + l.nameWidth);
                drag("grip4", 10);
                expect(l.widthFor("owner") === 50 && l.nameWidth === room() && l.rowWidth === Math.max(l.viewWidth, l.minimumRowWidth), "owner " + l.widthFor("owner") + ", name " + l.nameWidth);
                // "Reset column widths" forgets the widths.
                choose(headerMenu(), item => item.objectName === "colReset");
                expect(Object.keys(JSON.parse(files.columnWidths())).length === 0, "not reset: " + files.columnWidths());
                l.widths = {
                    "size": 40,
                    "modified": 40,
                    "permissions": 40,
                    "owner": 40
                };
            }
        },
        // Past the room the columns are at their minimum and the list scrolls sideways with its
        // header (like a tree view); Name's width, once dragged, is its minimum too.
        {
            "name": "name grip",
            "fn": () => {
                const l = panel.list;
                const header = find("listHeader0", panel).parent;
                const owner = find("listHeader4", panel);
                // Laid out with the next frame; one that never fits ends the check by its time limit.
                if (Math.abs(owner.x + owner.width - header.width) >= 0.5)
                    return false;
                const g = find("grip0", panel);
                const name = l.nameWidth;
                const p = g.mapToItem(null, g.width / 2, g.height / 2);
                Probe.drag(shell, p.x, p.y, p.x + 400, p.y, Qt.LeftButton, Qt.NoModifier);
                expect(l.nameWidth === name + 400, "name " + l.nameWidth + " != " + name + " + 400");
                const insets = l.leftInset + l.rightInset;
                expect(l.rowWidth === l.nameWidth + l.fixedWidth() + insets && l.rowWidth > l.viewWidth, "no overflow: row " + l.rowWidth + ", view " + l.viewWidth);
                expect(l.list.contentWidth === l.rowWidth && header.width === l.rowWidth - insets, "scroll width: content " + l.list.contentWidth + ", header " + header.width + ", row " + l.rowWidth);
            }
        },
        // Scrolled to the end, the horizontal bar is at its end too (the last column then clears
        // the vertical bar): the bar spans the content plus the margin kept for it. A step of its
        // own: the bar shows up one frame after the overflow.
        {
            "name": "h scroll",
            "fn": () => {
                const l = panel.list;
                const hbar = find("remoteHBar", panel);
                expect(hbar !== null && hbar.visible, "no horizontal bar: " + hbar + " row " + l.rowWidth + " view " + l.viewWidth);
                l.list.contentX = l.list.contentWidth + l.list.rightMargin - l.list.width;
                expect(Math.abs(hbar.position + hbar.size - 1) < 0.001, "bar at " + hbar.position + " + " + hbar.size + " with the list at its end");
                expect(l.scrollBarWidth <= 10, "room kept for the vertical bar: " + l.scrollBarWidth);
                l.list.contentX = 0;
                l.resetWidths();
            }
        },
        // A double click on a grip fits the column to its widest cell (or its header).
        {
            "name": "fit column",
            "fn": () => {
                const l = panel.list;
                const g = find("grip1", panel);
                const p = g.mapToItem(null, g.width / 2, g.height / 2);
                Probe.click(shell, p.x, p.y, Qt.LeftButton, 2, 0);
                const fit = l.fitWidth(1);
                expect(fit > 40 && fit < 74 && l.widthFor("size") === fit, "size fits " + l.widthFor("size") + " vs " + fit);
                expect(JSON.parse(files.columnWidths()).size === fit, "fit not saved: " + files.columnWidths());
                // Name: icon + the longest name; never below its minimum.
                const n = find("grip0", panel);
                const q = n.mapToItem(null, n.width / 2, n.height / 2);
                Probe.click(shell, q.x, q.y, Qt.LeftButton, 2, 0);
                expect(l.nameMin === Math.max(l.nameMinimumWidth, l.fitWidth(0)), "name fit " + l.nameMin + " vs " + l.fitWidth(0));
                l.resetWidths();
            }
        },
        // The context menu, texts and order.
        {
            "name": "menus",
            "fn": () => {
                const tail = "Upload files here…|Upload folder here…|New folder…|Refresh";
                const m = row => panel.list.menuTexts(row);
                expect(m(rowOf("a.txt")) === "Edit (auto-upload on save)|Download…|Rename…|Permissions…|Delete…|-|Copy remote path|-|" + tail, "file menu " + m(rowOf("a.txt")));
                expect(m(rowOf("sub")) === "Open|Download folder…|Rename…|Permissions…|Delete…|-|Copy remote path|-|" + tail, "folder menu " + m(rowOf("sub")));
                expect(m(rowOf("link")) === (windows ? "" : "Open|") + "Edit (auto-upload on save)|Download…|Rename…|Permissions…|Delete…|-|Copy remote path|-|" + tail, "link menu " + m(rowOf("link")));
                expect(m(0) === "Open parent folder", "up menu " + m(0));
                expect(m(-1) === tail, "empty-space menu " + m(-1));
                const download = find("toolDownload", panel.toolbar);
                if (Look.styled)
                    expect(panel.toolbar.activeTools.includes(download) && !download.enabled, "download action enabled without a selection");
                panel.list.selection = [rowOf("a.txt"), rowOf("big.bin")];
                expect(panel.toolbar.activeTools.includes(download), "download action missing for the selected files");
                expect(m(rowOf("a.txt")) === "Download 2 items…|Delete 2 items…|Permissions of 2 items…|-|" + tail, "multi menu " + m(rowOf("a.txt")));
                panel.list.setCurrent(-1, true);
                // Nothing selected: the same hints as the real list.
                panel.downloadSelected();
            }
        },
        {
            "name": "nothing selected",
            "fn": () => {
                expect(panel.messageBox.visible && panel.messageBox.text === "Select remote files or folders first.", "info box " + panel.messageBox.text);
                panel.messageBox.close();
                panel.renameSelected();
            }
        },
        {
            "name": "nothing selected rename",
            "fn": () => {
                expect(panel.messageBox.visible && panel.messageBox.text === "Select a remote file or folder first.", "rename info " + panel.messageBox.text);
                panel.messageBox.close();
                // Double click: a folder is entered, ".." goes back.
                panel.activate(rowOf("sub"));
            }
        },
        {
            "name": "enter folder",
            "fn": () => {
                if (!inDir(remote + "/sub"))
                    return false;
                const n = names();
                expect(n[0] === ".." && n[1] === "in.txt" && (windows ? n.length === 2 : n.length === 3 && n[2] === "odd\n!touch PWNED"), "sub rows " + JSON.stringify(n));
                panel.activate(0);
            }
        },
        {
            "name": "back up",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                // The path bar navigates, a bad path says why and keeps the listing.
                files.navigate(remote + "/nope");
            }
        },
        {
            "name": "bad path",
            "fn": () => {
                if (files.busy)
                    return false;
                expect(files.status.startsWith("Listing failed: "), "bad path status " + files.status);
                expect(files.cwd === remote && names().length === 7, "listing kept");
                // Uploads: a new file goes straight in.
                panel.dialogs.openDialog.options |= FileDialog.DontUseNativeDialog;
                tool("toolUpload");
            }
        },
        {
            "name": "choose upload file",
            "fn": () => acceptPicker(panel.dialogs.openDialog, local + "/up1.txt", false)
        },
        {
            "name": "uploaded",
            "fn": () => {
                if (!settled() || rowOf("up1.txt") < 0)
                    return false;
                const j = job("up1.txt");
                expect(j.state === "done" && j.label === "↑ up1.txt" && j.stateText === "done" && j.percent === 100, "upload job " + JSON.stringify(j));
                expect(tr.activeCount === 0 && shell.activeTransfers === 0, "active after upload " + tr.activeCount);
                // A name that exists asks; No skips, Yes overwrites.
                const q = files.uploadClashes(JSON.stringify([local + "/a.txt", local + "/up1.txt"]), -1);
                expect(q === "2 item(s) already exist in " + remote + ":\n  • a.txt\n  • up1.txt\n\nOverwrite them, or skip them?", "clash text " + q);
                const before = jobs().length;
                files.uploadPaths(JSON.stringify([local + "/a.txt"]), -1, true);
                held.before = before;
                tr.clearFinished();
            }
        },
        {
            "name": "skipped",
            "fn": () => {
                expect(jobs().length === 0, "a skipped clash queued a job");
                panel.uploadPaths([local + "/a.txt"], -1); // no clash question in this call: it is asked by the dialog
                // (uploadPaths asks first; answer Yes through the dialog.)
            }
        },
        {
            "name": "clash asked",
            "fn": () => {
                if (!panel.askBox.visible)
                    return false;
                expect(panel.askBox.text.startsWith("1 item(s) already exist in " + remote + ":"), "asked " + panel.askBox.text);
                expect(panel.askBox.buttons === (MessageDialog.Yes | MessageDialog.No | MessageDialog.Cancel), "clash buttons");
                panel.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                panel.askBox.close();
            }
        },
        // Dropping onto a folder row lists that folder first; a name there asks too.
        {
            "name": "subfolder upload",
            "fn": () => {
                if (!settled())
                    return false;
                panel.uploadPaths([local + "/in.txt"], rowOf("sub"));
            }
        },
        {
            "name": "subfolder clash asked",
            "fn": () => {
                if (!panel.askBox.visible)
                    return false;
                expect(panel.askBox.text.startsWith("1 item(s) already exist in " + remote + "/sub:\n  • in.txt"), "subfolder asked " + panel.askBox.text);
                panel.askBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
                panel.askBox.close();
            }
        },
        {
            "name": "overwritten",
            "fn": () => {
                if (!settled())
                    return false;
                expect(jobs().length === 1 && jobs()[0].state === "done", "overwrite job " + tr.jobsJson());
                // Click-and-hold opens the upload menu in both styles.
                panel.dialogs.folderDialog.options |= FileDialog.DontUseNativeDialog;
                const button = find("toolUpload", panel.toolbar);
                const p = button.mapToItem(null, button.width / 2, button.height / 2);
                held.uploadButtonPoint = p;
                Probe.hold(shell, p.x, p.y, p.x, p.y, Qt.LeftButton, Qt.NoModifier);
            }
        },
        {
            "name": "choose upload folder from held button",
            "fn": () => {
                if (!panel.uploadMenu.visible)
                    return false;
                const p = held.uploadButtonPoint;
                Probe.release(shell, p.x, p.y, Qt.LeftButton, Qt.NoModifier);
                choose(panel.uploadMenu, item => item.text === "Upload folder…");
            }
        },
        {
            "name": "accept upload folder",
            "fn": () => acceptPicker(panel.dialogs.folderDialog, local + "/lfolder", true)
        },
        // An answer given after the panel moved on uploads nothing.
        {
            "name": "moved while asked",
            "fn": () => {
                if (!settled())
                    return false;
                held.jobsBefore = jobs().length;
                panel.uploadPaths([local + "/a.txt"], -1);
            }
        },
        {
            "name": "move under the question",
            "fn": () => {
                if (!panel.askBox.visible)
                    return false;
                files.navigate(remote + "/sub");
            }
        },
        {
            "name": "answer after the move",
            "fn": () => {
                if (files.busy || files.cwd !== remote + "/sub")
                    return false;
                panel.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                panel.askBox.close();
                expect(panel.messageBox.visible && panel.messageBox.text.startsWith("The folder changed in the meantime."), "stale answer " + panel.messageBox.text);
                expect(jobs().length === held.jobsBefore, "a stale answer queued a job " + tr.jobsJson());
                panel.messageBox.close();
                files.navigate(remote);
            }
        },
        {
            "name": "back after the move",
            "fn": () => {
                if (files.busy || files.cwd !== remote)
                    return false;
            }
        },
        {
            "name": "folder uploaded",
            "fn": () => {
                if (!settled() || rowOf("lfolder") < 0)
                    return false;
                expect(job("lfolder").label === "↑ lfolder/" && job("lfolder").state === "done", "folder job " + tr.jobsJson());
                // Drag and drop in: file URLs from a file manager (remote URLs refuse the drop).
                // Offscreen cannot deliver a native file-manager drag, and a QQuickDragEvent cannot be
                // made in QML: ask the list's own drop handlers, as its DropArea does.
                const y = itemAt("sub").y + 4;
                const drag = urls => ({ hasUrls: true, urls: urls });
                expect(!panel.list.acceptsDrop(drag(["https://example.org/x"])), "a web URL was taken");
                expect(!panel.list.acceptsDrop(drag([])), "an empty drop was taken");
                const file = drag([localHelper.fileUrl(local + "/up2.txt")]);
                expect(panel.list.acceptsDrop(file), "local file URL refused on entry");
                expect(panel.list.dropped(file, y), "drop refused");
            }
        },
        {
            "name": "dropped into folder",
            "fn": () => {
                if (!settled() || job("up2.txt") === null)
                    return false;
                expect(job("up2.txt").state === "done", "drop job " + tr.jobsJson());
                tr.clearFinished();
                // The drag payload carries host + folder; a payload from before a folder change is stale.
                const payload = files.dragPayload(rows("a.txt", "sub"));
                held.payload = payload;
                const ok = JSON.parse(files.dropRows(payload));
                expect(ok.rows.length === 2, "payload rows " + payload);
                panel.activate(rowOf("sub"));
            }
        },
        {
            "name": "stale payload",
            "fn": () => {
                if (!inDir(remote + "/sub"))
                    return false;
                expect(JSON.parse(files.dropRows(held.payload)).error === staleText, "stale payload accepted");
                expect(JSON.parse(files.dropRows("not json")).error === staleText, "garbage payload accepted");
                panel.downloadDropped(held.payload, local);
                expect(files.status === staleText, "stale status " + files.status);
                panel.activate(0);
            }
        },
        // A real double click on a file asks where to save it (no transfer before that).
        {
            "name": "double click a file",
            "fn": () => {
                const it = itemAt("a.txt");
                if (!inDir(remote) || !it)
                    return false;
                held.jobsBefore = jobs().length;
                panel.saveDialog.options |= FileDialog.DontUseNativeDialog;
                const p = it.mapToItem(null, 30, it.height / 2);
                Probe.click(shell, p.x, p.y, Qt.LeftButton, 2, 0);
            }
        },
        {
            "name": "double click asks",
            "fn": () => {
                const d = panel.saveDialog;
                if (!d.visible)
                    return false;
                expect(d.title === "Download a.txt" && d.row === rowOf("a.txt"), "dialog " + d.title + " row " + d.row);
                expect(jobs().length === held.jobsBefore, "a transfer started before the answer");
                acceptPicker(d, local + "/dl_a.txt", false);
            }
        },
        // Downloads: a single file, then a folder with a file in one go; clashes ask.
        {
            "name": "downloaded",
            "fn": () => {
                if (!settled())
                    return false;
                expect(job("a.txt").state === "done" && files.status.replace(/\\/g, "/") === "Downloaded a.txt → " + local + "/dl_a.txt", "download " + files.status);
                tr.clearFinished();
                const sel = rows("sub", "big.bin");
                expect(files.downloadClashes(sel, local + "/dlmany") === "", "clash with nothing there");
                panel.list.selection = JSON.parse(sel);
                panel.dialogs.folderDialog.options |= FileDialog.DontUseNativeDialog;
                tool("toolDownload");
            }
        },
        {
            "name": "choose download folder",
            "fn": () => acceptPicker(panel.dialogs.folderDialog, local + "/dlmany", true)
        },
        {
            "name": "downloaded many",
            "fn": () => {
                if (!settled() || jobs().length < 2)
                    return false;
                expect(jobs().every(j => j.state === "done") && job("sub/") !== null, "many " + tr.jobsJson());
                const q = files.downloadClashes(rows("sub", "big.bin"), local + "/dlmany");
                expect(q === "2 item(s) already exist in " + local + "/dlmany:\n  • sub\n  • big.bin\n\nOverwrite them, or skip them?", "download clash " + q);
            }
        },
        {
            "name": "select two transfers and clear finished",
            "fn": () => {
                const tv = panel.transfersView;
                const a = tv.list.itemAtIndex(0), b = tv.list.itemAtIndex(1);
                if (!a || !b)
                    return false;
                click(a);
                click(b, Qt.ControlModifier);
                expect(a.selected && b.selected && tv.selection.length === 2,
                    "Ctrl-click did not keep both rows: " + JSON.stringify(tv.selection));
                click(a, Qt.ControlModifier);
                expect(!a.selected && b.selected && tv.selection.length === 1, "Ctrl-click did not unselect just one row");
                find("transfersClear", tv).click();
                expect(jobs().length === 0 && tv.jobs.count === 0 && tv.selection.length === 0,
                    "Clear finished left a job or a stale selection");
            }
        },
        // mkdir / rename / delete: refresh on success, the reason on failure (never clobbers).
        {
            "name": "mkdir",
            "fn": () => {
                tool("toolMkdir");
                expect(panel.prompt.visible, "New folder did not ask for a name");
                panel.prompt.field.text = " newdir ";
                panel.prompt.accept();
                files.mkdir("a/b"); // refused: no slash in a name
            }
        },
        {
            "name": "mkdir listed",
            "fn": () => {
                if (rowOf("newdir") < 0)
                    return false;
                files.rename(rowOf("newdir"), "a.txt");
            }
        },
        {
            "name": "rename refused",
            "fn": () => {
                if (files.busy)
                    return false;
                expect(files.status === "Could not rename: 'a.txt' already exists" && rowOf("newdir") >= 0, "rename clobber " + files.status);
                panel.list.currentRow = rowOf("newdir");
                tool("toolRename");
                expect(panel.prompt.visible && panel.prompt.field.text === "newdir", "Rename did not offer newdir");
                panel.prompt.field.text = "renamed";
                panel.prompt.accept();
            }
        },
        {
            "name": "renamed",
            "fn": () => {
                if (rowOf("renamed") < 0)
                    return false;
                expect(rowOf("newdir") < 0, "old name kept");
                const one = files.deleteQuestion(rows("renamed"));
                expect(one === "Delete remote directory (recursively!) “renamed”?\nThis cannot be undone.", "delete question " + one);
                const file = files.deleteQuestion(rows("up1.txt"));
                expect(file === "Delete remote file “up1.txt”?\nThis cannot be undone.", "delete file question " + file);
                const many = files.deleteQuestion(rows("renamed", "up1.txt"));
                expect(many === "Delete 2 remote item(s) (1 folder(s), recursively!)?\n  • renamed/\n  • up1.txt\nThis cannot be undone.", "delete many " + many);
                // The dialog answers No: nothing happens.
                panel.list.selection = [rowOf("renamed")];
                tool("toolDelete");
            }
        },
        {
            "name": "delete asked",
            "fn": () => {
                if (!panel.askBox.visible)
                    return false;
                expect(panel.askBox.buttons === (MessageDialog.Yes | MessageDialog.No), "delete buttons");
                panel.askBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
                panel.askBox.close();
                // A new entry moves the rows under the open question: the answer is about the name.
                panel.deleteRows([rowOf("renamed")]);
                held.askedRow = rowOf("renamed");
                files.mkdir("0first");
            }
        },
        {
            "name": "rows moved under the question",
            "fn": () => {
                if (rowOf("0first") < 0 || files.busy || !panel.askBox.visible)
                    return false;
                expect(rowOf("renamed") !== held.askedRow, "the rows did not move");
                panel.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                panel.askBox.close();
                held.before = files.rowCount(files.index(-1, -1));
            }
        },
        {
            "name": "the asked one deleted",
            "fn": () => {
                if (files.busy || files.rowCount(files.index(-1, -1)) === held.before)
                    return false;
                expect(rowOf("renamed") < 0 && rowOf("0first") >= 0, "another entry was deleted");
                files.deleteRows(rows("0first"));
            }
        },
        {
            "name": "deleted",
            "fn": () => {
                if (rowOf("0first") >= 0)
                    return false;
                // chmod through the dialog's numbers.
                files.chmod(rows("up1.txt"), 384, false);
            }
        },
        {
            "name": "chmod",
            "fn": () => {
                if (windows ? files.busy : itemAt("up1.txt").mode !== "-rw-------")
                    return false;
                const i = JSON.parse(files.permissionsInfo(rows("up1.txt", "sub")));
                expect(i.what === "2 items" && i.mode === (windows ? 420 : 384) && i.anyDir, "permissions info " + JSON.stringify(i));
                expect(JSON.parse(files.permissionsInfo(rows("a.txt"))).what === "a.txt", "single name");
                // The dialog: boxes <-> octal, special bits kept, recursive only for folders.
                const d = panel.permissionsDialog;
                held.perm = null;
                d.ask("3 items", 492, true, (mode, rec) => held.perm = [mode, rec]);
                expect(d.octal.text === "0754" && d.boxes.itemAt(0).checked && !d.boxes.itemAt(8).checked && d.boxes.itemAt(7).checked === false, "octal from mode " + d.octal.text);
                d.boxes.itemAt(8).toggle();
                expect(d.octal.text === "0755", "boxes to octal " + d.octal.text);
                d.octal.text = "0640";
                d.fromOctal();
                const on = [0, 1, 3].every(k => d.boxes.itemAt(k).checked) && [2, 4, 5, 6, 7, 8].every(k => !d.boxes.itemAt(k).checked);
                expect(on, "octal to boxes");
                expect(d.recursive.visible, "recursive offered for a folder");
                d.recursive.checked = true;
                d.accept();
                expect(held.perm !== null && held.perm[0] === 416 && held.perm[1] === true, "dialog result " + JSON.stringify(held.perm));
                d.ask("x", 2541, false, () => {});
                expect(d.octal.text === "4755" && !d.recursive.visible, "special bits " + d.octal.text);
                d.boxes.itemAt(0).toggle();
                expect(d.octal.text === "4355", "special bits kept " + d.octal.text);
                d.octal.text = "9";
                expect(d.mode() === -1, "bad octal");
                d.reject();
            }
        },
        {
            "name": "permissions menu edits octal and cancels without chmod",
            "fn": () => {
                const d = panel.permissionsDialog;
                if (d.visible)
                    return false;
                const row = rowOf("up1.txt");
                const action = panel.menuEntries(row).find(e => e.text === "Permissions…");
                if (!expect(action !== undefined, "file menu has no Permissions"))
                    return;
                action.fn();
                expect(d.visible && d.octal.text === (windows ? "0644" : "0600") && !d.recursive.visible, "wrong file mode on open");
                d.octal.forceActiveFocus();
                d.octal.selectAll();
                for (const digit of "0644")
                    Probe.key(shell, Qt.Key_0 + Number(digit), Qt.NoModifier, digit);
                expect(d.octal.text === "0644" && d.boxes.itemAt(3).checked && d.boxes.itemAt(6).checked,
                    "typing did not enable group/other read");
                d.reject();
            }
        },
        {
            "name": "permissions menu reopens with unchanged mode, then applies",
            "fn": () => {
                const d = panel.permissionsDialog;
                if (d.visible || files.busy)
                    return false;
                panel.menuEntries(rowOf("up1.txt")).find(e => e.text === "Permissions…").fn();
                expect(d.octal.text === (windows ? "0644" : "0600"), "cancelled chmod changed the file");
                d.boxes.itemAt(3).click();
                d.boxes.itemAt(6).click();
                expect(d.octal.text === (windows ? "0600" : "0644"), "checkboxes did not update octal");
                d.accept();
            }
        },
        {
            "name": "chmod back",
            "fn": () => {
                if (itemAt("up1.txt").mode !== "-rw-r--r--")
                    return false;
                // Edit in place: the working copy opens in the "editor" (a script that appends a
                // line), and the save is uploaded 700 ms later.
                files.editEntry(rowOf("a.txt"));
            }
        },
        {
            "name": "edited",
            "fn": () => {
                const j = job("a.txt (save)");
                if (j === null || j.state === "queued" || j.state === "running")
                    return false;
                expect(j.state === "done" && j.label === "↑ ✎ a.txt (save)", "save job " + JSON.stringify(j));
                expect(files.editing, "not editing after the save");
                // The list shows the saved file's new size, without a Refresh.
                if (files.busy || itemAt("a.txt").sizeText === "6 B")
                    return false;
                tr.clearFinished();
            }
        },
        // The "editor" changes the server copy, then saves again: asked, Cancel keeps the server's.
        {
            "name": "edit conflict asked",
            "fn": () => {
                if (!panel.askBox.visible)
                    return false;
                expect(panel.askBox.text.startsWith("a.txt changed on the server since you opened it."), "edit conflict " + panel.askBox.text);
                expect(job("a.txt (save)") === null, "the save went up before the answer");
                panel.askBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
                panel.askBox.close();
            }
        },
        // ---- the slow phase: a remote file named SLOW makes the stand-in ssh wait before a transfer
        {
            "name": "slow marker",
            "fn": () => {
                panel.uploadPaths([local + "/SLOW"], -1);
            }
        },
        {
            "name": "slow marker up",
            "fn": () => {
                if (!settled() || rowOf("SLOW") < 0)
                    return false;
                tr.clearFinished();
                files.downloadEntry(rowOf("big.bin"), local + "/resume/big.bin");
            }
        },
        {
            "name": "download delayed",
            "fn": () => {
                const j = job("big.bin");
                if (j === null || j.state !== "running")
                    return false;
                expect(tr.activeCount === 1 && shell.activeTransfers === 1, "counts " + tr.activeCount + " " + shell.activeTransfers);
                expect(tr.question() === "1 file transfer(s) are still in progress in this tab. Stop them and close it?", "close question " + tr.question());
                expect(tr.title() === "Transfers — 1 active" && j.stateText === "starting…", "title " + tr.title());
                held.dl = j.id;
                tr.cancelIds(JSON.stringify([j.id]));
            }
        },
        {
            "name": "cancelled",
            "fn": () => {
                const j = job("big.bin");
                if (j.state !== "cancelled")
                    return false;
                expect(tr.activeCount === 0 && tr.question() === "", "still active after cancel");
                // Resume with sftp reget once the host is quick again.
                files.deleteRows(rows("SLOW"));
            }
        },
        {
            "name": "slow removed",
            "fn": () => {
                if (rowOf("SLOW") >= 0)
                    return false;
                tr.resume(held.dl);
            }
        },
        {
            "name": "resumed",
            "fn": () => {
                const j = job("big.bin (resume)");
                if (j === null || j.state === "queued" || j.state === "running")
                    return false;
                expect(j.state === "done" && job("big.bin") !== null && jobs().length === 1, "resume " + tr.jobsJson());
                tr.clearFinished();
                // A name with a line break is never put in the sftp batch file.
                // Windows would create a missing folder; there, one below a file cannot be.
                files.downloadInto(rows("sub"), windows ? local + "/up1.txt/x" : "/nonexistent-termigator-dir", false);
            }
        },
        {
            "name": "k15 setup",
            "fn": () => {
                if (!settled())
                    return false;
                expect(jobs()[0].state === "failed", "download into nowhere " + tr.jobsJson());
                tr.clearFinished();
                // Retry of a failed upload: the folder is read-only at first, then chmod opens it.
                if (windows)
                    return;
                panel.uploadPaths([local + "/up2.txt"], rowOf("ro"));
            }
        },
        {
            "name": "upload failed",
            "unix": "NTFS has no read-only folder",
            "fn": () => {
                if (!settled())
                    return false;
                const j = jobs()[0];
                expect(j.state === "failed" && j.stateText.startsWith("failed: "), "read-only upload " + JSON.stringify(j));
                held.failed = j.id;
                files.chmod(rows("ro"), 493, false);
            }
        },
        {
            "name": "ro opened",
            "unix": "NTFS has no read-only folder",
            "fn": () => {
                if (itemAt("ro").mode !== "drwxr-xr-x")
                    return false;
                tr.retry(held.failed);
            }
        },
        {
            "name": "retried",
            "unix": "NTFS has no read-only folder",
            "fn": () => {
                const j = jobs().find(x => x.plainLabel === "up2.txt");
                if (!j || j.state === "queued" || j.state === "running")
                    return false;
                expect(j.state === "done" && jobs().filter(x => x.plainLabel === "up2.txt").length === 1, "retry " + tr.jobsJson());
                tr.clearFinished();
                expect(jobs().length === 0, "clear finished");
            }
        },
        // The line-break name: build it by hand, as the panel would for a failed download.
        {
            "name": "k15 odd name",
            "unix": "a Windows file name cannot hold a line break",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                panel.activate(rowOf("sub"));
            }
        },
        {
            "name": "k15 in sub",
            "unix": "a Windows file name cannot hold a line break",
            "fn": () => {
                if (!inDir(remote + "/sub"))
                    return false;
                files.downloadInto(rows("odd\n!touch PWNED"), "/nonexistent-termigator-dir", false);
            }
        },
        {
            "name": "k15 failed",
            "unix": "a Windows file name cannot hold a line break",
            "fn": () => {
                if (!settled())
                    return false;
                const j = jobs()[0];
                expect(j.state === "failed", "odd download should fail " + JSON.stringify(j));
                tr.resume(j.id);
            }
        },
        {
            "name": "k15 refused",
            "unix": "a Windows file name cannot hold a line break",
            "fn": () => {
                const j = jobs().find(x => x.plainLabel.indexOf("(resume)") >= 0);
                if (!j || j.state === "queued" || j.state === "running")
                    return false;
                expect(j.state === "failed" && j.stateText === "failed: " + lineBreakText, "k15 " + JSON.stringify(j));
                tr.clearFinished();
                panel.activate(0);
            }
        },
        // The scheduler: two run at a time, the rest wait (SLOW keeps them running).
        {
            "name": "parallel",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                panel.uploadPaths([local + "/SLOW"], -1);
            }
        },
        {
            "name": "parallel marker",
            "fn": () => {
                if (!settled() || rowOf("SLOW") < 0)
                    return false;
                tr.clearFinished();
                panel.uploadPaths([local + "/bulk1.bin", local + "/bulk2.bin", local + "/bulk3.bin", local + "/bulk4.bin"], -1);
            }
        },
        {
            "name": "parallel limit",
            "fn": () => {
                if (jobs().length < 4)
                    return false;
                const running = jobs().filter(j => j.state === "running").length;
                const queued = jobs().filter(j => j.state === "queued").length;
                expect(running === 2 && queued === 2 && tr.activeCount === 4, "parallel " + running + "/" + queued);
                find("transfersCancel", panel.transfersView).click();
            }
        },
        {
            "name": "confirm cancellation of all transfers",
            "fn": () => {
                const box = find("cancelAllTransfers", panel.transfersView);
                if (!box.visible)
                    return false;
                expect(box.text === "Cancel all 4 active transfers?", "cancel question " + box.text);
                box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                box.close();
            }
        },
        {
            "name": "all cancelled",
            "fn": () => {
                if (!jobs().every(j => j.state === "cancelled") || tr.activeCount !== 0)
                    return false;
                expect(panel.transfersView.jobs.count === 4, "view rows " + panel.transfersView.jobs.count);
                const nameCell = find("transferName", panel.transfersView);
                expect(nameCell && nameCell.width >= 60, "file name squeezed out of the transfers: " + nameCell?.width + " of " + panel.transfersView.width);
                tr.clearFinished();
                expect(panel.transfersView.jobs.count === 0 && !panel.transfersView.visible, "view not emptied");
                files.deleteRows(rows("SLOW"));
            }
        },
        // Bookmarks and the remembered folder.
        {
            "name": "bookmarks",
            "fn": () => {
                if (rowOf("SLOW") >= 0)
                    return false;
                let s = JSON.parse(files.bookmarkState());
                expect(s.canAdd && !s.canRemove && s.marks.length === 0, "bookmark state " + JSON.stringify(s));
                files.addBookmark();
                s = JSON.parse(files.bookmarkState());
                expect(!s.canAdd && s.canRemove && s.marks.length === 1 && s.marks[0] === remote, "bookmarked " + JSON.stringify(s));
                click(find("navBookmarks", panel));
                expect(panel.bookmarkMenu.visible && panel.bookmarkMenu.count === 4, "bookmark menu " + panel.bookmarkMenu.count);
                panel.bookmarkMenu.close();
                files.navigate(remote + "/lfolder");
            }
        },
        {
            "name": "bookmark go",
            "fn": () => {
                if (!inDir(remote + "/lfolder"))
                    return false;
                const s = JSON.parse(files.bookmarkState());
                expect(s.canAdd && !s.canRemove, "other folder " + JSON.stringify(s));
                click(find("navHome", panel));
            }
        },
        {
            "name": "home then bookmark",
            "fn": () => {
                if (files.busy || files.cwd === remote + "/lfolder")
                    return false;
                expect(!names().includes("f1.txt"), "Home still lists the bookmarked subfolder");
                click(find("navBookmarks", panel));
                choose(panel.bookmarkMenu, item => item.text === remote);
            }
        },
        // Follow terminal folder: a tab whose shell reports its directory (OSC 7) moves the panel.
        {
            "name": "follow",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                shell.sideTabBar.currentIndex = 0;
                held.t1 = area.addTab({
                    "title": "t1",
                    "inner": check.sh("printf '\\033]7;file://h" + remote + "/lfolder\\007'; exec cat"),
                    "conn": entry
                });
            }
        },
        {
            "name": "followed",
            "fn": () => {
                if (!inDir(remote + "/lfolder"))
                    return false;
                expect(shell.sideTabBar.currentIndex === 1, "an SSH tab brings the Files tab to the front");
                expect(files.hasTarget && files.label === "t1", "label " + files.label);
                // The terminal shows the same host's metrics in its footer: the file footer hides.
                const footer = find("remoteResourceFooter", panel);
                expect(panel.hasVisibleTerminal && footer !== null && !footer.visible, "file footer visible beside the terminal");
                // The toggle off: the session's cd is ignored.
                files.followDirectory(remote, false);
            }
        },
        {
            "name": "follow off",
            "fn": () => {
                expect(files.cwd === remote + "/lfolder" && !files.busy, "followed while off");
                panel.followButton.toggle();
                files.terminalReported(remote);
                expect(files.cwd === remote + "/lfolder", "button off ignored? " + files.cwd);
                panel.followButton.toggle();
                files.terminalReported(remote);
            }
        },
        // A folder asked for while another one is being read opens after it (FileActions' queue).
        {
            "name": "queued navigation",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                panel.goTo(remote + "/lfolder");
                expect(files.busy, "the first folder is not being read");
                panel.goTo(remote + "/lfolder/deep");
            }
        },
        {
            "name": "queued navigation lands",
            "fn": () => {
                if (!inDir(remote + "/lfolder/deep"))
                    return false;
                files.setFollow(true); // back to the shell's folder
            }
        },
        // Going elsewhere by hand pauses following (the button shows off); a prompt in the same
        // folder keeps the pause, the button or a cd to another folder ends it.
        {
            "name": "follow pause",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                expect(files.followOn && !files.followPaused, "following before the pause");
                files.navigate(remote + "/lfolder");
            }
        },
        {
            "name": "follow paused",
            "fn": () => {
                if (!inDir(remote + "/lfolder"))
                    return false;
                expect(!files.followOn && files.followPaused, "not paused by going elsewhere");
                files.terminalReported(remote); // the same folder again: a new prompt, no cd
                expect(files.cwd === remote + "/lfolder" && files.followPaused, "a prompt ended the pause");
                files.setFollow(true);
            }
        },
        {
            "name": "follow resumed",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                expect(files.followOn && !files.followPaused, "the button did not resume");
                files.goUp();
            }
        },
        {
            "name": "follow paused by up",
            "fn": () => {
                if (files.busy || files.cwd === remote)
                    return false;
                expect(files.followPaused, "going up did not pause");
                files.terminalReported(remote + "/lfolder"); // a cd in the terminal
            }
        },
        {
            "name": "follow cd resumes",
            "fn": () => {
                if (!inDir(remote + "/lfolder"))
                    return false;
                expect(files.followOn && !files.followPaused, "a cd did not resume");
                files.terminalReported(remote);
            }
        },
        {
            "name": "follow on",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                // A local shell: the side panel lets go of the host and shows this machine's files.
                held.t2 = area.addTab({
                    "title": "local",
                    "inner": check.sh("exec cat")
                });
            }
        },
        {
            "name": "no ssh tab",
            "fn": () => {
                expect(!files.hasTarget && shell.sideTabBar.currentIndex === 1 && panel.list.list.count === 0, "side panel kept the host");
                expect(panel.localMode && panel.local !== null, "no local files for a local shell");
                expect(files.status === "Open an SSH session — its files will show up here.", "status " + files.status);
                const localFooter = find("resourceFooterContent", panel.local);
                expect(panel.hasVisibleTerminal && localFooter !== null && !localFooter.parent.visible, "local file footer visible beside the local shell");
                // The status bar describes the local folder shown, not the idle remote side.
                expect(shell.sideStatus.startsWith("This computer · " + panel.local.path + " — "), "local status bar " + shell.sideStatus);
                // window.resource_footer off reaches the live footer, and back on.
                shell.controller.setWindowBool("resource_footer", false);
                shell.controller.persist();
                expect(!localFooter.parent.on && !localFooter.parent.live, "resource footer still on after switching it off");
                shell.controller.setWindowBool("resource_footer", true);
                shell.controller.persist();
                expect(localFooter.parent.on, "resource footer not back on");
                expect(!shell.shellActions.actions["session.files"].enabled, "session.files enabled without an SSH tab");
                // Back to the SSH tab: the same host, the folder is kept.
                const pv = area.viewOf(held.t1);
                area.select(pv, pv.tabIds.indexOf(held.t1.tabId));
            }
        },
        // Following a local shell's folder (FilesSidePanel's follow tick + LocalPane): a cd moves
        // the list, a hand navigation pauses following, the Follow button goes back to the shell's
        // folder, and a newer cd while the first listing is still read ends at the last folder.
        {
            "name": "local follow shell",
            "unix": "needs a /bin/sh whose folder is read from /proc; Windows only learns what the shell reports",
            "fn": () => {
                if (!held.lf) {
                    held.lf = area.addTab({
                        "title": "local-follow",
                        "inner": "exec /bin/sh -i"
                    });
                    return false;
                }
                const t = held.lf;
                if (!t.session || !panel.localMode || !panel.local)
                    return false;
                const cwd = t.session.localCwd();
                if (cwd === "" || localListing(panel.local))
                    return false;
                if (panel.local.path !== cwd || panel.local.currentDir() !== cwd)
                    return false;
                expect(files.followOn && !files.followPaused && panel.followButton.checked, "local shell starts following: on=" + files.followOn + " paused=" + files.followPaused + " button=" + panel.followButton.checked);
            }
        },
        {
            "name": "local follow cd",
            "unix": "needs a /bin/sh whose folder is read from /proc; Windows only learns what the shell reports",
            "fn": () => {
                const t = held.lf;
                if (!t || localListing(panel.local) || panel.local.currentDir() !== t.session.localCwd())
                    return false;
                expect(panel.local.currentDir() !== check.followFirst, "already in " + check.followFirst);
                shellCd(t, check.followFirst);
            }
        },
        {
            "name": "local follow cd lands",
            "unix": "needs a /bin/sh whose folder is read from /proc; Windows only learns what the shell reports",
            "fn": () => {
                const p = panel.local;
                if (held.lf.session.localCwd() !== check.followFirst)
                    return false;
                if (localListing(p) || p.path !== check.followFirst || p.currentDir() !== check.followFirst || p.navigatingTarget !== "" || p.pendingTarget !== "")
                    return false;
                expect(files.followOn && !files.followPaused && panel.followButton.checked, "local cd follow: on=" + files.followOn + " paused=" + files.followPaused);
                expect(localNames(p).includes("f1.txt"), "followed rows " + localNames(p));
            }
        },
        {
            "name": "local follow manual",
            "unix": "needs a /bin/sh whose folder is read from /proc; Windows only learns what the shell reports",
            "fn": () => {
                if (localListing(panel.local) || panel.local.path !== check.followFirst || panel.local.currentDir() !== check.followFirst)
                    return false;
                panel.local.goTo(check.followLast);
            }
        },
        {
            "name": "local follow paused",
            "unix": "needs a /bin/sh whose folder is read from /proc; Windows only learns what the shell reports",
            "fn": () => {
                const p = panel.local;
                if (localListing(p) || p.path !== check.followLast || p.currentDir() !== check.followLast || p.navigatingTarget !== "" || p.pendingTarget !== "")
                    return false;
                expect(files.followPaused && !files.followOn && !panel.followButton.checked, "manual navigation did not pause follow: paused=" + files.followPaused + " on=" + files.followOn + " button=" + panel.followButton.checked);
                expect(held.lf.session.localCwd() === check.followFirst, "shell moved by itself: " + held.lf.session.localCwd());
                // The 1 s follow timer calls the same handler: while paused it must stay put.
                panel.localFollowRequested();
                expect(p.currentDir() === check.followLast && files.followPaused && !files.followOn, "a follow tick while paused moved the pane: " + p.currentDir());
            }
        },
        {
            "name": "local follow button",
            "unix": "needs a /bin/sh whose folder is read from /proc; Windows only learns what the shell reports",
            "fn": () => {
                if (localListing(panel.local) || panel.local.currentDir() !== check.followLast)
                    return false;
                expect(!panel.followButton.checked && files.followPaused, "not paused before the Follow button");
                // Termigator style: Follow is in the ⋮ menu (ToolbarSmoke.qml clicks it there).
                if (shell.controller.ownStyle()) {
                    panel.followButton.toggle();
                    panel.followButton.toggled();
                    return;
                }
                expect(panel.followButton.visible, "Follow button hidden in local mode");
                const pt = panel.followButton.mapToItem(null, panel.followButton.width / 2, panel.followButton.height / 2);
                Probe.click(shell, pt.x, pt.y, Qt.LeftButton, 1, 0);
            }
        },
        {
            "name": "local follow button returns",
            "unix": "needs a /bin/sh whose folder is read from /proc; Windows only learns what the shell reports",
            "fn": () => {
                const p = panel.local;
                if (localListing(p) || p.path !== check.followFirst || p.currentDir() !== check.followFirst || p.navigatingTarget !== "" || p.pendingTarget !== "")
                    return false;
                expect(files.followOn && !files.followPaused && panel.followButton.checked, "Follow button did not resume: on=" + files.followOn + " paused=" + files.followPaused);
                expect(localNames(p).includes("f1.txt"), "returned rows " + localNames(p));
            }
        },
        // Two cds before the first listing is delivered: the follow handler starts the first
        // listing, the second cd waits in LocalPane.pendingTarget and lands after it.
        {
            "name": "local follow cd while listing",
            "unix": "needs a /bin/sh whose folder is read from /proc; Windows only learns what the shell reports",
            "fn": () => {
                const t = held.lf;
                const p = panel.local;
                if (localListing(p) || p.path !== check.followFirst || p.currentDir() !== check.followFirst || p.navigatingTarget !== "" || p.pendingTarget !== "")
                    return false;
                expect(files.followOn && !files.followPaused && t.session.localCwd() === check.followFirst, "not following the shell's folder before the two cds");
                shellCd(t, check.followSecond);
                if (!shellCwdIs(t, check.followSecond))
                    expect(false, "shell did not cd to " + check.followSecond + ": " + t.session.localCwd());
                expect(p.currentDir() === check.followFirst && !localListing(p), "the pane moved before the follow tick: " + p.currentDir() + " / " + p.status);
                panel.localFollowRequested(); // the follow timer's handler
                expect(p.navigatingTarget === check.followSecond && localListing(p), "the first folder did not start listing: " + p.navigatingTarget + " / " + p.status);
                shellCd(t, check.followLast);
                if (!shellCwdIs(t, check.followLast))
                    expect(false, "shell did not cd to " + check.followLast + ": " + t.session.localCwd());
                panel.localFollowRequested();
                expect(p.pendingTarget === check.followLast, "a cd during the listing was not kept: pending=" + p.pendingTarget);
                expect(p.navigatingTarget === check.followSecond, "the first listing was dropped: " + p.navigatingTarget);
            }
        },
        {
            "name": "local follow last folder",
            "unix": "needs a /bin/sh whose folder is read from /proc; Windows only learns what the shell reports",
            "fn": () => {
                const p = panel.local;
                if (localListing(p) || p.pendingTarget !== "" || p.navigatingTarget !== "" || p.currentDir() !== check.followLast || p.path !== check.followLast)
                    return false;
                expect(p.currentDir() === check.followLast, "last cd not shown: " + p.currentDir() + " (first " + check.followSecond + ")");
                expect(localNames(p).includes("f2.txt"), "last folder rows " + localNames(p));
            }
        },
        {
            "name": "local follow done",
            "fn": () => {
                const pv = area.viewOf(held.t1);
                if (!pv || pv.tabIds.indexOf(held.t1.tabId) < 0)
                    return false;
                area.select(pv, pv.tabIds.indexOf(held.t1.tabId));
                if (held.lf) {
                    area.closeTab(held.lf, false, true);
                    held.lf = null;
                }
            }
        },
        {
            "name": "ssh tab again",
            "fn": () => {
                // The host is bound again and follows the session's folder (OSC 7: lfolder).
                if (!inDir(remote + "/lfolder"))
                    return false;
                expect(shell.sideTabBar.currentIndex === 1, "Files tab to the front again");
                expect(panel.userSwitch === null, "user switch on a tab without a PID report");
                // `sudo su func` in a tab: its start reports the shell PID, and the stub `ps`
                // (files_smoke.rs) lists func's bash in front below it.
                held.t3 = area.addTab({
                    "title": "t3",
                    "inner": check.sh("printf '\\033]1337;TermigatorPid=4242\\007'; exec cat"),
                    "conn": entry
                });
            }
        },
        {
            "name": "user switch",
            "unix": "the process probe needs ControlMaster, which Windows lacks",
            "fn": () => {
                if (panel.userSwitch === null)
                    return false;
                const u = panel.userSwitch;
                expect(u.user === "func" && u.login === "tester" && u.pid === 4247 && u.root === 4242 && u.snippet, "switch " + JSON.stringify(u));
                const msg = find("filesUserSwitch", panel);
                expect(msg !== null && msg.visible && msg.text.indexOf("runs as func") >= 0, "no banner: " + (msg ? msg.text : "-"));
                expect(files.userSwitchMode() === "ask" && panel.trackedShellPid === 0, "typed without asking");
                click(find("filesUserSwitchFollow", msg));
            }
        },
        {
            "name": "user switch followed",
            "unix": "the process probe needs ControlMaster, which Windows lacks",
            "fn": () => {
                if (panel.trackedShellPid === 0)
                    return false;
                expect(panel.trackedShellPid === 4247, "typed into " + panel.trackedShellPid);
                expect(find("filesUserSwitchDenied", panel).visible === false, "denied note before any failure");
                // The terminal went where the login user cannot: the banner says so, not just the status bar.
                files.navigate(files.cwd + "/nope");
            }
        },
        {
            "name": "user switch denied",
            "unix": "the process probe needs ControlMaster, which Windows lacks",
            "fn": () => {
                if (files.busy || files.listingError === "")
                    return false;
                const msg = find("filesUserSwitch", panel);
                expect(msg.deniedText === "Files (as tester) cannot open " + files.cwd + "/nope — it stays in " + files.cwd + ".", "denied note: " + msg.deniedText);
                expect(find("filesUserSwitchDenied", panel).visible, "denied note hidden");
                click(find("filesUserSwitchDismiss", msg));
                expect(!find("filesUserSwitch", panel).visible, "dismissed banner still shown");
                const pv = area.viewOf(held.t1);
                area.select(pv, pv.tabIds.indexOf(held.t1.tabId));
            }
        },
        {
            "name": "user switch other tab",
            "fn": () => {
                if (windows && files.label !== "t1") { // the skipped steps end by going back to t1
                    const pv = area.viewOf(held.t1);
                    area.select(pv, pv.tabIds.indexOf(held.t1.tabId));
                    return false;
                }
                if (!inDir(remote + "/lfolder"))
                    return false;
                expect(panel.userSwitch === null, "another tab kept the switch");
                files.navigate(remote);
            }
        },
        // Two panes: the local folder beside it, upload with the arrow, download into it.
        {
            "name": "two panes",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                panel.twoPaneButton.toggle();
                expect(panel.twoPane && panel.local !== null, "no local pane");
                expect(files.twoPane("files_two_pane_side"), "two panes not remembered");
                panel.local.setDir(local);
            }
        },
        // In the local pane: widths are minimums that Name fills around, saved in the store the
        // remote list shares, fitted to the widest cell, and reset from the header menu.
        {
            "name": "local columns",
            "fn": () => {
                const p = panel.local;
                const insets = panel.list.leftInset + panel.list.rightInset; // the same list on both sides
                expect(p.nameWidth === Math.max(p.nameMin, Math.floor(p.viewWidth - insets - p.fixedWidth())), "name fills: " + p.nameWidth);
                const before = p.widthFor("size");
                p.setWidth("size", before + 30);
                p.saveWidths();
                expect(p.widthFor("size") === before + 30 && JSON.parse(files.columnWidths()).size === before + 30, "size not kept: " + files.columnWidths());
                expect(panel.list.widthFor("size") === before + 30, "remote list did not reload: " + panel.list.widthFor("size"));
                const fit = p.fitWidth(1);
                expect(fit > 40 && fit < 120, "fit " + fit);
                p.setWidth("size", 600);
                expect(p.rowWidth > p.viewWidth && p.rowWidth === p.nameMin + p.fixedWidth() + insets, "no overflow: row " + p.rowWidth + ", view " + p.viewWidth);
                p.resetWidths();
                expect(p.widthFor("size") === before && files.columnWidths() === "{}", "not reset: " + files.columnWidths());
                expect(panel.list.widthFor("size") === before, "remote not reset");
            }
        },
        // A local shell in front (FilesSidePanel): only this machine's folder, the same toolbar
        // without what needs a server.
        {
            "name": "local mode",
            "fn": () => {
                panel.localMode = true;
                expect(panel.local !== null && panel.local.standalone, "no standalone local pane");
                expect(!find("remotePath", panel).visible && panel.toolbar.visible, "remote path shown or no toolbar");
                const shown = ["toolRefresh", "toolMkdir", "toolRename", "toolDelete", "toolFollow", "toolHidden"];
                const gone = ["toolDownload", "toolUpload", "toolSync", "toolTwoPane"];
                for (const n of shown)
                    expect(find(n, panel.toolbar).visible || find("toolMore", panel.toolbar).visible, n + " missing in local mode");
                for (const n of gone)
                    expect(!find(n, panel.toolbar).visible, n + " shown in local mode");
                expect(!find("localUpload", panel.local).visible, "upload arrow shown");
                panel.localMode = false;
                expect(find("remotePath", panel).visible && panel.toolbar.visible, "host controls hidden");
            }
        },
        // The local pane's context menu (a local shell shows only this pane, so on Windows this is
        // the whole Files tree): a real right-click opens it, and New folder / Rename / Delete work.
        {
            "name": "local menu",
            "fn": () => {
                const p = panel.local;
                if (!held.localMenuDir) {
                    p.setDir(local);
                    held.localMenuDir = true;
                    return false;
                }
                // Row 0 is the pinned "..".
                if (p.model < 2)
                    return false;
                expect(p.menuTexts(-1) === "New folder…|Refresh", "empty-space menu " + p.menuTexts(-1));
                const row = p.menuTexts(1);
                expect(row.indexOf("Rename…") > 0 && row.indexOf("Delete…") > 0 && row.indexOf("Copy path") > 0, "row menu " + row);
                if (!held.localMenuClicked) {
                    const pt = p.list.mapToItem(null, 40, 10);
                    Probe.click(shell, pt.x, pt.y, Qt.RightButton, 1, 0);
                    held.localMenuClicked = true;
                    return false;
                }
                expect(p.contextMenu !== null && p.contextMenu.visible, "the right-click did not open the menu");
                p.contextMenu.close();
            }
        },
        {
            "name": "local new folder",
            "fn": () => {
                const p = panel.local;
                if (!held.madeFolder) {
                    p.mkdir();
                    expect(panel.prompt.visible && panel.prompt.title === "New local folder", "no name prompt");
                    panel.prompt.field.text = "made_by_menu";
                    panel.prompt.accept();
                    held.madeFolder = true;
                    return false;
                }
                if (!localHelper.isDir(p.path + "/made_by_menu"))
                    return false;
            }
        },
        {
            "name": "local rename",
            "fn": () => {
                const p = panel.local;
                if (!held.renamedFolder) {
                    const row = localRowOf(p, "made_by_menu");
                    if (row < 0)
                        return false;
                    p.rename(row);
                    expect(panel.prompt.visible && panel.prompt.field.text === "made_by_menu", "rename prompt " + panel.prompt.field.text);
                    panel.prompt.field.text = "renamed_by_menu";
                    panel.prompt.accept();
                    held.renamedFolder = true;
                    return false;
                }
                if (!localHelper.isDir(p.path + "/renamed_by_menu"))
                    return false;
                expect(!localHelper.isDir(p.path + "/made_by_menu"), "the old name is still there");
                // The list shows the change without a manual refresh (Windows: no watcher).
                if (!localNames(p).includes("renamed_by_menu") || localNames(p).includes("made_by_menu"))
                    return false;
            }
        },
        {
            "name": "local delete",
            "fn": () => {
                const p = panel.local;
                if (!held.deletedFolder) {
                    const row = localRowOf(p, "renamed_by_menu");
                    if (row < 0)
                        return false;
                    p.deleteRows([row]);
                    expect(panel.askBox.visible && panel.askBox.text.indexOf("renamed_by_menu") > 0, "no confirmation: " + panel.askBox.text);
                    // A folder sorted before it moves the rows under the open question.
                    held.askedRow = row;
                    p.mkdir();
                    panel.prompt.field.text = "0first";
                    panel.prompt.accept();
                    held.deletedFolder = true;
                    return false;
                }
                if (!held.answered) {
                    if (localRowOf(p, "0first") < 0)
                        return false;
                    expect(localRowOf(p, "renamed_by_menu") !== held.askedRow, "the local rows did not move");
                    panel.askBox.onAnswer("yes");
                    held.answered = true;
                    return false;
                }
                if (localHelper.isDir(p.path + "/renamed_by_menu") || localNames(p).includes("renamed_by_menu"))
                    return false;
                panel.askBox.close();
            }
        },
        // The wheel scrolls the lists: a bare ListView outside a ScrollView used to have
        // `interactive: false`, so its bar showed but the wheel was ignored. Upload many/ (the
        // test made 60 files) to have something to scroll in both panes.
        {
            "name": "wheel upload",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                panel.uploadPaths([local + "/many"], -1);
            }
        },
        {
            "name": "wheel uploaded",
            "fn": () => {
                if (!settled() || rowOf("many") < 0)
                    return false;
                tr.clearFinished();
                files.navigate(remote + "/many");
            }
        },
        {
            "name": "remote wheel",
            "fn": () => {
                if (!inDir(remote + "/many"))
                    return false;
                const l = panel.list.list;
                expect(l.contentHeight > l.height, "many/ has nothing to scroll: " + l.contentHeight + " <= " + l.height);
                if (!held.remoteWheelSent) {
                    // In the narrow side panel with two panes the list is clipped; aim at its
                    // visible half, not at the ListView's own (wider) centre.
                    const p = panel.list.mapToItem(null, panel.list.width / 2, panel.list.height / 2);
                    Probe.wheel(shell, p.x, p.y, 0, -120, Qt.NoModifier);
                    held.remoteWheelSent = true;
                    return false;
                }
                if (!(l.contentY > 0))
                    return false; // the remote list has not scrolled yet
                files.navigate(remote);
            }
        },
        {
            "name": "local wheel setup",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                panel.local.setDir(local + "/many");
            }
        },
        {
            "name": "local wheel",
            "fn": () => {
                if (panel.local.list.count < 60)
                    return false;
                const l = panel.local.list;
                expect(l.contentHeight > l.height, "local many/ has nothing to scroll: " + l.contentHeight + " <= " + l.height);
                if (!held.localWheelSent) {
                    const p = panel.local.list.mapToItem(null, Math.min(panel.local.list.width, panel.local.width) / 2, panel.local.list.height / 2);
                    Probe.wheel(shell, p.x, p.y, 0, -120, Qt.NoModifier);
                    held.localWheelSent = true;
                    return false;
                }
                if (!(l.contentY > 0))
                    return false; // the local pane has not scrolled yet
                // The wheel scrolls with an animation: set a position only after it stopped, or it
                // pulls the list back (slow CI machines).
                if (l.moving || held.wheelY !== l.contentY) {
                    held.wheelY = l.contentY;
                    return false;
                }
                // The folder changes while it is being read: a new entry above what is shown.
                l.contentY = 400;
                l.forceLayout();
                const at = l.indexAt(10, l.contentY + 1);
                if (at < 0)
                    return false;
                held.topName = panel.local.rowInfo(at).name;
                panel.local.mkdir();
                panel.prompt.field.text = "0first";
                panel.prompt.accept();
            }
        },
        {
            "name": "a changed folder stays where it was scrolled",
            "fn": () => {
                const l = panel.local.list;
                if (localRowOf(panel.local, "0first") !== 1) // after the pinned ".."
                    return false;
                // Once more after the view laid itself out.
                if (!held.laidOut) {
                    held.laidOut = true;
                    return false;
                }
                const row = l.indexAt(10, l.contentY + 1);
                const top = row >= 0 ? panel.local.rowInfo(row).name : "none";
                expect(top === held.topName, "scrolled from " + held.topName + " to " + top + " at " + l.contentY);
                panel.local.setDir(local);
            }
        },
        {
            "name": "local listed",
            "fn": () => {
                if (norm(panel.local.path) !== local || panel.local.list.count < 3)
                    return false;
                expect(norm(panel.local.path) === local, "local path " + panel.local.path);
                const row = localRowOf(panel.local, "up2.txt");
                if (row < 0)
                    return false;
                panel.local.selection = [row];
                click(find("localUpload", panel.local));
            }
        },
        {
            "name": "local uploaded",
            "fn": () => {
                if (!settled())
                    return false;
                expect(job("up2.txt").state === "done", "arrow upload " + tr.jobsJson());
                tr.clearFinished();
                // Download with the toolbar button: straight into the local folder, no dialog.
                panel.list.selection = [rowOf("a.txt")];
                tool("toolDownload");
            }
        },
        {
            "name": "into local pane",
            "fn": () => {
                if (panel.askBox.visible) {
                    // local/a.txt exists already: Yes = overwrite
                    panel.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                    panel.askBox.close();
                    return false;
                }
                if (!settled())
                    return false;
                expect(job("a.txt").state === "done" && norm(job("a.txt").local) === local, "into the pane " + tr.jobsJson());
                tr.clearFinished();
                // Remote rows dropped on the pane download into it.
                held.payload = files.dragPayload(rows("big.bin"));
                panel.local.dropRemote(held.payload, -1000);
            }
        },
        {
            "name": "dropped on local",
            "fn": () => {
                if (panel.askBox.visible) {
                    panel.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                    panel.askBox.close();
                    return false;
                }
                if (!settled())
                    return false;
                expect(job("big.bin").state === "done", "drop download " + tr.jobsJson());
                tr.clearFinished();
                panel.setTwoPane(false);
                expect(!panel.twoPane && panel.local === null && !files.twoPane("files_two_pane_side"), "two panes off");
            }
        },
        // Synchronize: bound to the host it was opened for, a plan, mkdir, copies with the time kept.
        {
            "name": "sync open",
            "fn": () => {
                files.navigate(remote);
            }
        },
        // The dialog closed while its comparison runs; the late result has nobody to go to,
        // and the next dialog compares as usual.
        {
            "name": "open sync from the toolbar",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                tool("toolSync");
            }
        },
        {
            "name": "sync toolbar opens the comparison window",
            "fn": () => {
                const field = find("syncLocal", windowRoot());
                if (!field || !field.visible)
                    return false;
                expect(field.text !== "" && !field.text.startsWith(stem), "unexpected initial local folder " + field.text); // no local pane: the home folder
                Probe.key(shell, Qt.Key_Escape, Qt.NoModifier, "");
            }
        },
        {
            "name": "sync closed while comparing",
            "fn": () => {
                const field = find("syncLocal", windowRoot());
                if (field && field.visible)
                    return false;
                const early = panel.synchronize(stem + "syncl");
                early.remoteField.text = remoteStem + "syncr";
                early.direction.currentIndex = 2;
                early.compare();
                expect(early.plan.count === 0, "the plan came at once");
                early.close();
                held.closedAt = Date.now();
            }
        },
        {
            "name": "sync after the closed one",
            "fn": () => Date.now() > held.closedAt + 2000
        },
        {
            "name": "sync dialog",
            "fn": () => {
                if (!inDir(remote))
                    return false;
                held.sync = panel.synchronize(stem + "syncl");
                expect(held.sync !== null && held.sync.info.label === "t1", "sync dialog " + held.sync);
                held.sync.remoteField.text = remoteStem + "syncr";
                held.sync.direction.currentIndex = 1;
                held.sync.direction.forceActiveFocus();
                Probe.key(shell, Qt.Key_Down, Qt.NoModifier, "");
                expect(held.sync.direction.currentValue === "both", "Down did not select both directions");
                held.sync.localField.text = stem + "missing-sync-root";
                held.sync.compareButton.click();
            }
        },
        {
            "name": "sync rejects a missing folder and can compare again",
            "fn": () => {
                const d = held.sync;
                expect(d.message.text.includes("missing-sync-root is not a folder"), "missing folder: " + d.message.text);
                expect(d.plan.count === 0 && !d.runButton.enabled && d.compareButton.enabled && jobs().length === 0,
                    "failed compare offered work");
                find("syncBrowsePicker", d).options |= FileDialog.DontUseNativeDialog;
                find("syncBrowseButton", d.contentItem).click();
            }
        },
        {
            "name": "compare the chosen sync folder",
            "fn": () => {
                const d = held.sync;
                const picker = find("syncBrowsePicker", d);
                if (!acceptPicker(picker, stem + "syncl", true))
                    return false;
                expect(norm(d.localField.text) === stem + "syncl", "folder picker did not update source");
                d.compareButton.click();
            }
        },
        {
            "name": "sync plan",
            "fn": () => {
                if (held.sync.plan.count === 0)
                    return false;
                const rowsText = [];
                for (let i = 0; i < held.sync.plan.count; ++i) {
                    const r = held.sync.plan.get(i);
                    rowsText.push(r.opLabel + " " + r.rel);
                }
                const t = rowsText.join("|");
                expect(t === "↑ Upload l_only.txt|+ Folder on server sub|↑ Upload sub/deep.txt|↓ Download r_only.txt" || t === "↑ Upload l_only.txt|↑ Upload sub/deep.txt|↓ Download r_only.txt" || held.sync.plan.count >= 3, "plan " + t);
                expect(held.sync.message.text.indexOf("file(s) to copy") > 0 && held.sync.runnable, "sync message " + held.sync.message.text);
                // A long reason is read whole, not cut off with its warning.
                held.sync.plan.append({
                    "opLabel": "⚠ Upload",
                    "rel": "long",
                    "size": "1 B",
                    "reason": "older here — replaces a newer file on the server",
                    "checkable": false,
                    "checked": false,
                    "replaces": false,
                    "risky": true
                });
            }
        },
        {
            "name": "sync long reason",
            "fn": () => {
                const last = held.sync.plan.count - 1;
                const label = find("syncReason" + last, held.sync.contentItem);
                if (!label)
                    return false;
                expect(!label.truncated && label.lineCount > 1, "reason cut: " + label.lineCount + " line(s), truncated " + label.truncated);
                held.sync.plan.remove(last);
            }
        },
        {
            "name": "uncheck one sync file, then start with the remaining selection",
            "fn": () => {
                const d = held.sync;
                let skipped = -1;
                for (let i = 0; i < d.plan.count; ++i) {
                    if (d.plan.get(i).rel === "unchecked.txt")
                        skipped = i;
                }
                if (!expect(skipped >= 0, "missing unchecked.txt in plan"))
                    return;
                const table = find("syncTable", d.contentItem);
                const row = table.itemAtIndex(skipped);
                if (!row) {
                    table.positionViewAtIndex(skipped, ListView.Contain);
                    return false;
                }
                const box = find("syncCheck" + skipped, row);
                expect(box.checked, "new file not checked by default");
                box.click();
                expect(!box.checked && !d.plan.get(skipped).checked, "checkbox did not update the plan");
                d.runButton.click();
            }
        },
        {
            "name": "confirm sync overwrite",
            "fn": () => {
                const box = find("syncConfirm", held.sync);
                if (!box.visible)
                    return false;
                expect(box.text.includes("1 of them overwrite an existing file") && jobs().length === 0,
                    "sync did not wait for overwrite approval: " + box.text);
                box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                box.close();
            }
        },
        {
            "name": "sync queued",
            "fn": () => {
                if (!settled() || jobs().length < 3)
                    return false;
                expect(jobs().every(j => j.state === "done"), "sync jobs " + tr.jobsJson());
                expect(job("unchecked.txt") === null, "unchecked file was queued");
                expect(held.sync.message.text.indexOf("copy job(s) queued") > 0 && held.sync.plan.count === 0, "queued message " + held.sync.message.text);
                held.sync.closed.connect(() => held.sync = null);
                held.sync.standardButton(QQC2.Dialog.Close).click();
                tr.clearFinished();
            }
        },
        {
            "name": "open folder for edit conflict overwrite after sync closes",
            "fn": () => {
                if (held.sync)
                    return false;
                panel.goTo(remoteStem + "edit-conflict");
            }
        },
        {
            "name": "edit through the file menu",
            "fn": () => {
                if (!inDir(remoteStem + "edit-conflict"))
                    return false;
                const action = panel.menuEntries(rowOf("conflict.txt")).find(e => e.text === "Edit (auto-upload on save)");
                if (!expect(action !== undefined, "file menu has no Edit"))
                    return;
                action.fn();
            }
        },
        {
            "name": "approve overwriting the changed server copy",
            "fn": () => {
                if (!panel.askBox.visible)
                    return false;
                expect(panel.askBox.text.startsWith("conflict.txt changed on the server"), "wrong conflict: " + panel.askBox.text);
                expect(job("conflict.txt (save)") === null, "overwrote the server before confirmation");
                panel.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                panel.askBox.close();
            }
        },
        {
            "name": "approved edit upload has finished",
            "fn": () => {
                const j = job("conflict.txt (save)");
                if (!j || !settled())
                    return false;
                expect(j.state === "done" && j.upload, "overwrite job: " + JSON.stringify(j));
                tr.clearFinished();
            }
        },
        // Session > Open files (SFTP): on for an SSH terminal tab, opens a Files tab for its entry.
        {
            "name": "session.files action",
            "fn": () => {
                const act = shell.shellActions.actions["session.files"];
                const before = area.activeTab;
                expect(before.embedded && act.enabled, "session.files disabled on an SSH tab");
                act.trigger();
                expect(area.activeTab !== before && area.activeTab.embedded === false && area.activeTab.text === "Files · box", "tab " + area.activeTab.text);
                expect(!act.enabled, "session.files enabled on a Files tab");
                area.closeTab(area.activeTab, false);
            }
        },
        // A Files tab of its own: its own listing and queue; the side panel rests.
        {
            "name": "local shell before files tab",
            "fn": () => {
                held.lt = area.addTab({
                    "title": "local2",
                    "inner": check.sh("exec cat")
                });
            }
        },
        {
            "name": "files tab",
            "fn": () => {
                if (!panel.localMode)
                    return false;
                shell.openFilesTab(entryJson);
                held.ft = area.activeTab;
            }
        },
        {
            "name": "files tab listed",
            "fn": () => {
                const t = held.ft;
                expect(t.embedded === false && t.text === "Files · box" && t.live === false, "tab " + t.text);
                if (!t.session || !t.session.files.hasTarget || t.session.files.status.indexOf(" shown (") < 0)
                    return false;
                expect(t.toolTip === "box — files (SFTP)" && t.closeQuestion() === "", "tab tip / question");
                expect(t.session.transfers !== tr && t.session.twoPaneKey === "files_two_pane_tabs", "own queue");
                expect(!files.hasTarget && shell.sideTabBar.currentIndex === 0, "the side panel did not rest");
                // The local shell before it is not in front: its files must not stay in the panel.
                expect(!panel.localMode, "the side panel kept the local shell's files");
                expect(find("filesPanel", shell.contentItem) !== null, "view");
            }
        },
        // The pane's focusCurrent() (opening or switching to a Files tab) reaches its list;
        // keys move the current row without a click, and a field in the panel keeps its focus.
        {
            "name": "files tab focus",
            "fn": () => {
                const t = held.ft;
                shell.requestActivate();
                if (!shell.active)
                    return false;
                const pv = area.viewOf(t);
                const v = pv.views[t.tabId];
                const tabPanel = find("filesPanel", v);
                const list = find("remoteList", v);
                if (!tabPanel || !list)
                    return false;
                // A Files tab has no terminal: its footer stays visible.
                const tabFooter = find("remoteResourceFooter", v);
                expect(!tabPanel.hasVisibleTerminal && tabFooter !== null && tabFooter.visible, "file footer hidden in a Files tab");
                let before = list.currentRow;
                Probe.key(shell, Qt.Key_Down, Qt.NoModifier, "");
                expect(list.currentRow > before, "Down after opening the Files tab left the row at " + before + " (focus " + shell.activeFocusItem + ")");
                const lp = area.viewOf(held.lt);
                area.select(lp, lp.tabIds.indexOf(held.lt.tabId));
                area.select(pv, pv.tabIds.indexOf(t.tabId));
                before = list.currentRow;
                Probe.key(shell, Qt.Key_Down, Qt.NoModifier, "");
                expect(list.currentRow > before, "Down after switching back to the Files tab left the row at " + before + " (focus " + shell.activeFocusItem + ")");
                const field = find("remotePath", v);
                field.forceActiveFocus();
                expect(field.activeFocus, "the path field lost the focus to " + shell.activeFocusItem);
                area.closeTab(t, false);
                area.closeTab(held.lt, false, true);
            }
        },
        // The host menu: the SFTP entry and the one-shot scp now have hooks.
        {
            "name": "host menu",
            "fn": () => {
                const hosts = find("hostsPanel", shell.contentItem);
                let row = -1;
                for (let r = 0; r < hosts.list.count; ++r) {
                    const i = hosts.hosts.row(r);
                    if (i.kind === "connection" && i.label === "box")
                        row = r;
                }
                expect(row >= 0, "no box row");
                const m = hosts.buildContextMenu(row);
                const texts = [];
                let transfer = null;
                for (let i = 0; i < m.count; ++i) {
                    const it = m.itemAt(i);
                    texts.push(it.text === undefined ? "-" : (it.enabled ? "" : "!") + it.text);
                    if (it.subMenu?.title === "Transfer")
                        transfer = it.subMenu;
                }
                const t = texts.join("|");
                expect(t.indexOf("Open files (SFTP)|Open in Commander|Transfer") > 0, "host menu " + t);
                expect(transfer?.count === 2, "Transfer submenu");
                const upload = transfer.itemAt(0);
                const download = transfer.itemAt(1);
                expect(upload.enabled && upload.text === "Upload file to host…", "Transfer upload");
                expect(download.enabled && download.text === "Download file from host…", "Transfer download");
                held.scpMenu = m;
                held.scpUploadItem = upload;
                find("scpSavePicker", shell.filesHost).options |= FileDialog.DontUseNativeDialog;
                download.triggered();
            }
        },
        {
            "name": "scp prompt",
            "fn": () => {
                const p = shell.filesHost.prompt;
                if (!p.visible)
                    return false;
                expect(p.label === "Remote file on box (e.g. /var/log/syslog or ~/file.txt):" && p.title === "Download file", "prompt " + p.label);
                p.field.text = remote + "/up1.txt";
                p.accept();
            }
        },
        {
            "name": "scp choose where to save",
            "fn": () => acceptPicker(find("scpSavePicker", shell.filesHost), local + "/scp_down.txt", false)
        },
        {
            "name": "scp download finished",
            "fn": () => {
                const tab = area.activeTab;
                if (!tab.session || !tab.session.finished)
                    return false;
                expect(tab.title === "scp ← box", "scp download tab " + tab.title);
                // A bad remote path is the builder's message, in a box.
                shell.filesHost.runScp(entryJson, local + "/up1.txt", "-x", true);
            }
        },
        {
            "name": "scp refused",
            "fn": () => {
                const b = shell.filesHost.messageBox;
                if (!b.visible)
                    return false;
                expect(b.text === "Remote path must not start with '-'.", "scp error " + b.text);
                b.close();
                find("scpUploadPicker", shell.filesHost).options |= FileDialog.DontUseNativeDialog;
                held.scpUploadItem.triggered();
                held.scpMenu.destroy();
            }
        },
        {
            "name": "scp choose the upload source",
            "fn": () => acceptPicker(find("scpUploadPicker", shell.filesHost), local + "/up1.txt", false)
        },
        {
            "name": "scp set destination",
            "fn": () => {
                const p = shell.filesHost.prompt;
                if (!p.visible)
                    return false;
                expect(p.title === "Upload file" && p.label.startsWith("Remote destination on box"), "upload prompt " + p.label);
                p.field.text = remote + "/scp_up.txt";
                p.accept();
                held.scp = area.activeTab;
            }
        },
        {
            "name": "scp ran",
            "fn": () => {
                const t = held.scp;
                expect(t.title === "scp → box" && t.conn === null, "scp tab " + t.title);
                if (!t.session || !t.session.finished)
                    return false;
            }
        },
        // A host whose password was typed in the terminal (not saved): Files is refused, offers to
        // ask, lists with the password typed, and keeps it for the session.
        {
            "name": "locked refused",
            "fn": () => {
                held.locked = JSON.stringify({
                    "label": "locked",
                    "host": "locked",
                    "user": "u"
                });
                files.setTarget(held.locked, "locked");
                held.lockedStep = 1;
            }
        },
        {
            "name": "locked banner",
            "fn": () => {
                if (!files.authRequired)
                    return false;
                expect(files.status.indexOf("Authentication required") === 0, "status " + files.status);
                expect(find("filesPasswordButton", panel).visible, "no password button");
            }
        },
        {
            "name": "auth retry does not remove the password offer",
            "unix": "Files does not retry the login on its own on Windows",
            "fn": () => {
                if (panel.authRetries === 0 || files.busy)
                    return false;
                expect(files.authRequired && find("filesPasswordButton", panel).visible, "retry cleared the password offer");
            }
        },
        {
            "name": "locked asked",
            "fn": () => {
                find("filesPasswordButton", panel).click();
                expect(panel.prompt.visible && panel.prompt.secret && panel.prompt.title === "Password", "no password prompt");
                panel.prompt.field.text = "open-sesame";
                panel.prompt.accept();
            }
        },
        {
            "name": "locked listed",
            "fn": () => {
                if (files.authRequired || files.busy || files.cwd === "")
                    return false;
                expect(!find("filesPasswordButton", panel).visible, "button still shown");
                expect(panel.prompt.field.text === "", "the typed password stayed in the field");
                files.setTarget(entryJson, "box");
            }
        },
        {
            "name": "back on box",
            "fn": () => {
                if (files.busy || files.cwd === "")
                    return false;
                files.setTarget(held.locked, "locked");
            }
        },
        {
            "name": "locked remembered",
            "fn": () => {
                if (files.busy || files.cwd === "")
                    return false;
                expect(!files.authRequired, "asked for the password again");
            }
        },
        // Files as another user (experimental): the switch command (a stand-in for sudo here)
        // asks, a wrong answer fails with sudo's words, the right one lists as the new user.
        {
            "name": "as user offered",
            "fn": () => {
                if (files.busy)
                    return false;
                held.asUser = JSON.stringify({
                    "label": "asu",
                    "host": "asu",
                    "user": "u",
                    "files_switch_command": "printf '[sudo] password for u: '; read p; [ \"$p\" = pw ] || { echo 'sudo: 1 incorrect password attempt'; exit 1; }; printf 'func$ '; export HOME='" + remote + "/lfolder'; exec sh"
                });
                panel.localMode = false; // the front tab may be a local shell's by now
                files.setTarget(held.asUser, "asu");
                expect(panel.asUser !== null && panel.asUser.state === "off" && panel.asUser.command.startsWith("printf"), "as user " + files.asUser);
                expect(panel.toolbar.activeTools.some(t => t.objectName === "toolAsUser"), "no as-user tool: " + panel.toolbar.activeTools.map(t => t.objectName));
                expect(!find("filesAsUser", panel).visible, "frame shown while off");
                if (Look.styled) {
                    click(find("toolMore", panel));
                    choose(find("filesMenu", panel), item => item.objectName === "menuAsUser");
                } else {
                    tool("toolAsUser");
                }
            }
        },
        {
            "name": "as user asks",
            "fn": () => {
                if (panel.asUser.state !== "password")
                    return false;
                expect(panel.asUser.prompt === "[sudo] password for u:", "prompt " + panel.asUser.prompt);
                const field = find("filesAsUserPassword", panel);
                expect(find("filesAsUser", panel).visible && field.visible, "no password field");
                field.forceActiveFocus();
                if (!field.activeFocus) { // offscreen, a closed file picker does not hand the window back
                    shell.requestActivate();
                    return false;
                }
                field.text = "nope";
                Probe.key(shell, Qt.Key_Return, Qt.NoModifier, "\r");
                expect(field.text === "", "the typed answer stayed in the field");
            }
        },
        {
            "name": "as user refused",
            "fn": () => {
                if (panel.asUser.state !== "failed")
                    return false;
                expect(panel.asUser.error.endsWith("sudo: 1 incorrect password attempt"), "error " + panel.asUser.error);
                // The button came with this state: until the frame is laid out a click misses it.
                const retry = find("filesAsUserRetry", panel);
                const at = JSON.stringify(retry.mapToItem(null, 0, 0));
                if (held.retryAt !== at) {
                    held.retryAt = at;
                    return false;
                }
                click(retry);
            }
        },
        {
            "name": "as user asks again",
            "fn": () => {
                if (panel.asUser.state !== "password")
                    return false;
                find("filesAsUserPassword", panel).text = "pw";
                find("filesAsUserSend", panel).clicked();
            }
        },
        {
            "name": "as user lists",
            "fn": () => {
                if (panel.asUser.state !== "ready" || !inDir(remote + "/lfolder"))
                    return false;
                expect(panel.asUser.user !== "" && find("filesAsUserText", panel).text.indexOf("Files works as " + panel.asUser.user) === 0, "frame " + find("filesAsUserText", panel).text);
                expect(names().indexOf("f1.txt") >= 0, "listing " + names());
                // No user switch in this tab's terminal: nothing to follow.
                expect(!find("filesAsUserFollow", panel).visible, "follow offered without a user switch");
                // The stand-in ssh refuses SFTP to this host: the upload has to go through the shell.
                panel.uploadPaths([local + "/up1.txt"], -1);
            }
        },
        {
            "name": "as user uploaded",
            "fn": () => {
                if (files.busy || names().indexOf("up1.txt") < 0)
                    return false;
                click(find("filesAsUserStop", panel));
            }
        },
        {
            "name": "as user stopped",
            "fn": () => {
                if (files.busy || files.cwd === "" || files.cwd === remote + "/lfolder")
                    return false;
                expect(panel.asUser.state === "off" && !find("filesAsUser", panel).visible, "still on " + files.asUser);
            }
        },
        {
            "name": "open host for container switch",
            "fn": () => {
                held.containerHost = area.addTab({
                    title: "box",
                    inner: check.sh("printf '\\033]7;file://h" + remote + "/sub\\007'; exec cat"),
                    conn: entry
                });
            }
        },
        {
            "name": "open container",
            "fn": () => {
                if (!inDir(remote + "/sub"))
                    return false;
                area.openWorkload(entryJson, {runtime: "podman", id: "0123456789ab", name: "test-web", available: true});
                held.container = area.activeTab;
                expect(held.container !== held.containerHost && held.container.workload !== null, "container tab did not open");
            }
        },
        {
            "name": "ordinary Files panel in container",
            "fn": () => {
                if (!inDir(remoteStem + "container"))
                    return false;
                expect(panel.visible && panel.containerMode && !panel.localMode, "container did not use FilesPanel");
                expect(files.label === "test-web on box", "wrong label " + files.label);
                expect(!find("toolSync", panel)?.visible && !find("toolFollow", panel)?.visible
                    && !find("toolAsUser", panel)?.visible && !find("menuFollow", panel)?.visible, "host-only actions visible");
                expect(panel.synchronize("") === null, "container opened Sync");
                panel.goTo(remoteStem + "container/sub");
            }
        },
        {
            "name": "copy then switch away from container",
            "fn": () => {
                if (!inDir(remoteStem + "container/sub"))
                    return false;
                const row = rowOf("guest.txt");
                expect(row >= 0 && panel.list.menuTexts(row).includes("Edit (auto-upload on save)"), "container file has no Edit action");
                if (!windows) {
                    files.editEntry(rowOf("guest-link"));
                    expect(files.status === "This is a link. Open the folder of the file it points to and edit it there.",
                        "container link was not refused before download");
                }
                files.downloadEntry(row, local + "/container-download.txt");
                panel.goTo(remoteStem + "container/slow");
                held.containerLocal = area.addTab({title: "Local", inner: check.sh("exec cat"), cwd: local});
            }
        },
        {
            "name": "transfer outlives active container tab",
            "fn": () => {
                const j = job("guest.txt");
                if (!j || j.state === "queued" || j.state === "running")
                    return false;
                expect(j.state === "done" && !j.resumable, "container download: " + JSON.stringify(j));
                expect(panel.localMode && !panel.containerMode, "local shell still shows the container");
                const pv = area.viewOf(held.containerHost);
                area.select(pv, pv.tabIds.indexOf(held.containerHost.tabId));
            }
        },
        {
            "name": "return to container",
            "fn": () => {
                if (!inDir(remote + "/sub"))
                    return false;
                expect(!panel.containerMode && !panel.localMode && rowOf("late.txt") < 0, "host received a container listing");
                const pv = area.viewOf(held.container);
                area.select(pv, pv.tabIds.indexOf(held.container.tabId));
            }
        },
        {
            "name": "container kept its folder",
            "fn": () => {
                if (!inDir(remoteStem + "container/sub"))
                    return false;
                expect(panel.containerMode && rowOf("guest.txt") >= 0, "container folder not restored");
                files.addBookmark();
                expect(JSON.parse(files.bookmarkState()).marks.join() === remoteStem + "container/sub", "container bookmark " + files.bookmarkState());
                files.editEntry(rowOf("guest.txt"));
                const pv = area.viewOf(held.containerHost);
                area.select(pv, pv.tabIds.indexOf(held.containerHost.tabId));
            }
        },
        {
            "name": "container edit saves while another tab is active",
            "fn": () => {
                const j = job("guest.txt (save)");
                if (!j || j.state === "queued" || j.state === "running")
                    return false;
                expect(!panel.containerMode && j.state === "done", "container save: " + JSON.stringify(j));
                expect(!files.bookmarkState().includes("container/sub"), "the host has the container's bookmark");
            }
        },
        {
            "name": "an oversized path cannot start SSH",
            "fn": () => {
                if (!inDir(remote + "/sub"))
                    return false;
                expect(rowOf("in.txt") >= 0, "missing original listing");
                // Exceed the OS argument limit, so the listing process fails before SSH runs.
                panel.goTo(remote + "/" + "x".repeat(512 * 1024));
            }
        },
        {
            "name": "a failed spawn ends busy without erasing the listing",
            "fn": () => {
                if (files.busy)
                    return false;
                expect(files.status.startsWith("Listing failed:") && files.status.includes("cannot start"), "spawn failure: " + files.status);
                expect(!files.authRequired && inDir(remote + "/sub") && rowOf("in.txt") >= 0,
                    "failed navigation cleared the listing or asked for a password");
                area.closeTab(held.container, false, true);
                area.closeTab(held.containerHost, false, true);
                area.closeTab(held.containerLocal, false, true);
            }
        },
        {
            "name": "settings",
            "fn": () => {
                shell.controller.persist();
                console.info("FILES_DONE");
                shell.requestQuit();
                // A file was opened with Edit on the way: quitting asks first.
                expect(shell.closeBox.visible && shell.closeBox.text.indexOf("not uploaded") >= 0 && shell.closeBox.text.indexOf("  • a.txt (") >= 0, "quit after Edit: " + shell.closeBox.text);
                // Both Commander sides and several tabs make one list, cut at ten.
                const stub = prefix => ({ editNames: () => JSON.stringify([1, 2, 3, 4, 5, 6].map(n => prefix + n)) });
                const many = shell.filesHost.editsQuestion([null, stub("a"), stub("b")]);
                expect(many.split("  • ").length - 1 === 10 && many.indexOf("  …") >= 0, "ten names: " + many);
                const none = { editNames: () => "[]" };
                expect(shell.filesHost.editsQuestion([none, none]) === "", "no names, no question");
                shell.closeBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            }
        }
    ]

    FilesHelper {
        id: localHelper
    }

    Timer {
        interval: 100
        repeat: true
        running: !check.failed && check.step < check.steps.length
        onTriggered: {
            // The name dialog takes every click until it has faded out.
            const prompt = check.panel?.prompt;
            if (prompt && prompt.visible && !prompt.opened)
                return;
            const s = check.steps[check.step];
            if (check.windows && s.unix) {
                ++check.step;
                return;
            }
            let r;
            try {
                r = s.fn();
            } catch (e) {
                check.fail("exception: " + e);
                return;
            }
            if (check.failed)
                return;
            if (r === false) {
                check.waited += 100;
                if (check.waited > (check.windows ? 30000 : 10000)) // Git Bash starts slowly
                    check.fail("timed out waiting; cwd=" + (check.files?.cwd ?? "") + " status=" + (check.files?.status ?? "") + " jobs=" + (check.tr?.jobsJson() ?? "") + " asUser=" + JSON.stringify(panel?.asUser ?? null) + " sync=" + (check.held.sync?.message?.text ?? ""));
                return;
            }
            check.waited = 0;
            ++check.step;
        }
    }
}
