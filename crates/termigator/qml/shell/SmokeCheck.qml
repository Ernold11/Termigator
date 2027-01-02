import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Window
import Termigator.Look
import Termigator.Terminal.Probe

// Smoke-test mode only (TERMIGATOR_SMOKE_TEST, see shell_qobj.rs; driven by tests/smoke.rs): checks
// the shell step by step with real key presses, saves a grab, prints "termigator smoke: ready", waits
// for the test's `toggle` on the control socket, then quits through the close question.
Item {
    id: check

    required property var shell
    property int step: 0
    property bool quitting: false
    property bool wasMaximized: false
    property int splitHits: 0
    property int waitTicks: 0
    readonly property string retry: "retry" // a step returns this to run again on the next tick
    property var dialog: null
    property var sizedWindow: null
    property var hits: []
    property var savedHandlers: []

    function fail(reason) {
        console.error("termigator smoke: FAILED at step " + step + ": " + reason);
        Qt.exit(1);
    }

    function expect(ok, what) {
        if (!ok)
            fail(what);
    }

    function press(key, modifiers, text) {
        Probe.key(shell, key, modifiers, text || "");
    }

    function actionOf(id) {
        return shell.shellActions.actions[id];
    }

    function findByName(name, item) {
        if (item.objectName === name)
            return item;
        for (const c of item.children) {
            const f = findByName(name, c);
            if (f)
                return f;
        }
        return null;
    }

    function matching(item, predicate) {
        if (item.visible && predicate(item))
            return item;
        for (const child of item.children) {
            const found = matching(child, predicate);
            if (found)
                return found;
        }
        return null;
    }

    function shortcutButton(standard) {
        const box = matching(dialog.contentItem, i => "standardButton" in i);
        return box.standardButton(standard);
    }

    function conflictAction(text) {
        const warning = matching(dialog.contentItem, i => "actions" in i && Array.from(i.actions).some(a => a.text === text));
        return Array.from(warning.actions).find(a => a.text === text);
    }

    function clickItem(item) {
        const p = item.mapToItem(null, item.width / 2, item.height / 2);
        Probe.click(shell, p.x, p.y, Qt.LeftButton, 1, 0);
    }

    readonly property var steps: [
        // An empty host list shows one placeholder (no second hint from the model above it).
        () => {
            const panel = findByName("hostsPanel", shell.contentItem);
            expect(panel !== null && panel.noConnections && panel.hosts.hint === "", "one empty state: " + (panel ? panel.hosts.hint : "no panel"));
        },
        // Menu bar: the order and texts of the action table.
        () => {
            const a = shell.shellActions;
            const bar = shell.menuBar;
            const tops = [];
            for (let i = 0; i < bar.count; ++i)
                tops.push(a.plain(bar.menuAt(i).title));
            expect(tops.join(",") === "File,Edit,View,Session,Tools,Settings,Help", "menus " + tops);
            const file = bar.menuAt(0);
            expect(file.itemAt(0).text === "New &tab", "first File entry " + file.itemAt(0).text);
            expect(a.menus["File/New connection"].count === 8, "New connection entries");
            expect(actionOf("file.quit").shortcut === "Ctrl+Shift+Q", "Quit key");
            expect(actionOf("edit.copy").enabled, "Copy not handled by the terminal");
            expect(actionOf("help.about").enabled, "About disabled");
        },
        // Menu bar: hidden by default, its menus behind the toolbar's ☰ (KHamburgerMenu layout);
        // Ctrl+Shift+M shows it (window.menubar) and the ☰ goes.
        () => {
            const menuButton = findByName("tbMenu", shell.header);
            expect(!shell.menuBar.visible && !actionOf("view.menubar").checked && menuButton.visible, "menu bar hidden, ☰ shown");
            menuButton.clicked();
        },
        () => {
            const all = shell.header.mainMenu;
            const label = it => it.subMenu ? shell.shellActions.plain(it.subMenu.title) + "›" : !it.text ? "-" : shell.shellActions.plain(it.text);
            const rows = m => {
                const out = [];
                for (let i = 0; i < m.count; ++i)
                    out.push(label(m.itemAt(i)));
                return out.join(",");
            };
            expect(all.visible && rows(all) === "Duplicate tab,Reconnect,Log output to file,-,Full screen,Show menubar,Zoom in,Reset zoom,Zoom out,-,Session›,Tools›,Settings›,Help›,-,More›", "☰ " + rows(all));
            const more = all.menuAt(all.count - 1);
            expect(rows(more) === "File›,Edit›,View›", "More " + rows(more));
            expect(all.menuAt(13).icon.name !== "" && more.menuAt(0).icon.name !== "", "submenu icons " + all.menuAt(13).icon.name);
            // Nothing the toolbar names or the top of ☰ already shows; most of the bar's icons have no names.
            const session = rows(all.menuAt(10));
            expect(rows(more.menuAt(0)).indexOf("New tab") < 0 && session.indexOf("Rename tab") >= 0 && session.indexOf("MultiExec") >= 0 && session.indexOf("Duplicate tab") < 0, "repeated entries " + session);
            all.close();
            waitTicks = 0;
        },
        () => {
            if (shell.header.mainMenu.visible && waitTicks++ < 40)
                return retry;
            shell.requestActivate();
            press(Qt.Key_M, Qt.ControlModifier | Qt.ShiftModifier);
            expect(shell.menuBar.visible && actionOf("view.menubar").checked && !findByName("tbMenu", shell.header).visible, "Ctrl+Shift+M shows the menu bar");
            expect(shell.controller.windowBool("menubar", false), "window.menubar not stored");
            press(Qt.Key_M, Qt.ControlModifier | Qt.ShiftModifier);
            expect(!shell.menuBar.visible && !shell.controller.windowBool("menubar", true), "Ctrl+Shift+M hides it");
        },
        // A lone Alt (Windows; TERMIGATOR_ALT_MENU here) shows the bar with its first menu open, a
        // second Alt closes both; Ctrl+Alt (AltGr on Windows) does nothing.
        () => {
            shell.requestActivate();
            press(Qt.Key_Alt, Qt.AltModifier);
            waitTicks = 0;
        },
        () => {
            if (shell.openMenuBarMenus().length === 0 && waitTicks++ < 20)
                return retry;
            expect(shell.menuBar.visible && shell.menubarPeek && shell.menuBar.menuAt(0).visible, "Alt opens the first menu");
            expect(!shell.controller.windowBool("menubar", true), "Alt changed window.menubar");
            press(Qt.Key_Alt, Qt.AltModifier);
            waitTicks = 0;
        },
        () => {
            if (shell.menubarPeek && waitTicks++ < 20)
                return retry;
            expect(!shell.menuBar.visible && shell.openMenuBarMenus().length === 0, "second Alt closes the menu and the bar");
            press(Qt.Key_Alt, Qt.ControlModifier | Qt.AltModifier);
        },
        () => {
            expect(!shell.menubarPeek && shell.openMenuBarMenus().length === 0, "Ctrl+Alt (AltGr) opened a menu");
        },
        // Toolbar: hidden from View, remembered in window.toolbar; its ☰ goes with it, so the menu
        // bar comes back (one of the two always shows).
        () => {
            expect(shell.header.visible && actionOf("view.toolbar").checked, "toolbar shown");
            actionOf("view.toolbar").trigger();
            expect(!shell.header.visible && !shell.controller.windowBool("toolbar", true), "toolbar hidden");
            expect(shell.menuBar.visible && shell.controller.windowBool("menubar", false), "menu bar with the toolbar hidden");
            actionOf("view.toolbar").trigger();
            expect(shell.header.visible && actionOf("view.toolbar").checked, "toolbar back");
            actionOf("view.menubar").trigger();
            expect(!shell.menuBar.visible && shell.header.visible, "menu bar hidden again");
            // Hiding the menu bar while the toolbar is hidden brings the toolbar back.
            actionOf("view.toolbar").trigger();
            actionOf("view.menubar").trigger();
            expect(!shell.menuBar.visible && shell.header.visible && shell.controller.windowBool("toolbar", false), "toolbar back for its ☰");
        },
        // Ctrl+Shift+B and F11 as key presses.
        () => {
            shell.requestActivate();
            // The status bar stays compact even when it outlives the side panel.
            const summary = shell.footer.contentItem.children[0];
            expect(shell.footer.visible && shell.footer.height <= Math.ceil(summary.implicitHeight) + (Look.styled ? 12 : 4), "status bar height " + shell.footer.height + " for text " + summary.implicitHeight);
            press(Qt.Key_B, Qt.ControlModifier | Qt.ShiftModifier);
            expect(!shell.sidebarVisible && !actionOf("view.sidebar").checked, "sidebar hidden");
            expect(shell.footer.visible && summary.text === shell.statusMessage, "shared status bar missing or showing side panel status");
            shell.controller.setWindowBool("resource_footer", false);
            shell.controller.persist();
            expect(!shell.footer.visible, "status bar shown without the side panel or resource footer");
            press(Qt.Key_B, Qt.ControlModifier | Qt.ShiftModifier);
            expect(shell.sidebarVisible && actionOf("view.sidebar").checked, "sidebar back");
            waitTicks = 0;
        },
        () => {
            if (shell.reveal < 1 && waitTicks++ < 20)
                return retry;
            expect(shell.footer.visible, "status bar back with the side panel");
            shell.controller.setWindowBool("resource_footer", true);
            shell.controller.persist();
            // Search hosts shows its field from behind the Files tab and from a hidden panel.
            shell.sideTabBar.currentIndex = 1;
            shell.sidebarVisible = false;
            actionOf("edit.search_hosts").trigger();
            const hosts = findByName("hostsPanel", shell.contentItem);
            expect(shell.sidebarVisible && shell.sideTabBar.currentIndex === 0 && hosts && hosts.search.activeFocus, "search hosts: the field is not in front");
            press(Qt.Key_F11, Qt.NoModifier);
        },
        () => {
            expect(actionOf("view.fullscreen").checked, "full screen checked");
            press(Qt.Key_F11, Qt.NoModifier);
        },
        () => {
            expect(!actionOf("view.fullscreen").checked, "full screen off");
            // An area's handler makes the primary key and the alternative live.
            shell.shellActions.handle("view.split_right", () => ++check.splitHits);
            press(Qt.Key_ParenLeft, Qt.ControlModifier, "(");
            expect(splitHits === 1, "Ctrl+( hits " + splitHits);
            press(Qt.Key_E, Qt.ControlModifier | Qt.ShiftModifier);
            expect(splitHits === 2, "split right hits " + splitHits);
            actionOf("view.split_right").handler = null;
            press(Qt.Key_E, Qt.ControlModifier | Qt.ShiftModifier);
            expect(splitHits === 2, "disabled action still fired");
        },
        // The toolbar's buttons trigger their actions (Files is in FilesSmoke); the arrow next to New opens its menu.
        () => {
            let hits = [];
            for (const id of ["file.new_tab", "view.split_right", "session.multiexec"]) {
                shell.shellActions.handle(id, () => hits.push(id));
                const btn = findByName("tb_" + id, shell.header);
                // Termigator style: MultiExec waits for a remote session; its action does not.
                if (id === "session.multiexec" && btn !== null && !btn.enabled) {
                    expect(shell.controller.ownStyle() && shell.multiexecEligible === 0 && actionOf(id).enabled, "MultiExec button disabled");
                    actionOf(id).handler = null;
                    continue;
                }
                if (id === "file.new_tab")
                    clickItem(findByName("tbNew", shell.header));
                else {
                    expect(btn !== null, "toolbar button " + id);
                    clickItem(btn);
                }
                expect(hits.join() === id, "toolbar click on " + id + ": " + hits);
                actionOf(id).handler = null;
                hits = [];
            }
            // ☰ leaves out what the bar shows: at the smallest width too, every button is inside it.
            const wide = shell.width;
            shell.width = shell.minimumWidth;
            for (const name of ["tbNew", "tbNewMenu", "tb_view.split_right", "tbSplitMenu", "tb_tools.tunnels", "tb_session.multiexec", "tbMenu"]) {
                const btn = findByName(name, shell.header);
                const at = btn.mapToItem(shell.header, 0, 0).x;
                expect((btn.visible || name === "tbMenu") && at >= 0 && at + btn.width <= shell.header.width + 0.5, name + " at " + at + " + " + btn.width + " of " + shell.header.width);
            }
            shell.width = wide;
            clickItem(findByName("tbNewMenu", shell.header));
            expect(shell.header.newMenu !== null && shell.header.newMenu.visible, "New arrow opens the menu");
            shell.header.newMenu.close();
            // The arrow next to Split: right and down.
            shell.shellActions.handle("view.split_right", () => hits.push("right"));
            shell.shellActions.handle("view.split_down", () => hits.push("down"));
            clickItem(findByName("tbSplitMenu", shell.header));
            const split = shell.header.splitMenu;
            expect(split.visible && split.count === 2, "Split arrow opens the menu");
            split.itemAt(1).action.trigger();
            split.close();
            expect(hits.join() === "down", "split down " + hits);
            actionOf("view.split_right").handler = null;
            actionOf("view.split_down").handler = null;
        },
        // File → Open config folder hands the config directory to the opener.
        () => {
            const urls = [];
            shell.openUrl = url => urls.push(url.toString());
            actionOf("file.open_config_folder").trigger();
            expect(urls.length === 1 && urls[0].startsWith("file:///"), "open config folder: " + urls);
        },
        // The shortcut list and its search.
        () => {
            actionOf("settings.shortcuts").trigger();
            dialog = shell.shortcutsWindow;
            expect(dialog !== null, "no shortcuts dialog");
            expect(dialog.shownCount === shell.shortcuts.rows.filter(r => r.keys.length > 0).length, "rows with keys");
            const all = matching(dialog.contentItem, i => "text" in i && i.text.startsWith("Show all actions"));
            all.click();
            expect(dialog.shownCount === shell.shortcuts.rows.length, "all rows");
            const search = matching(dialog.contentItem, i => "placeholderText" in i && i.placeholderText === "Search shortcuts…");
            search.text = "quit";
            expect(dialog.shownCount === 1, "search quit: " + dialog.shownCount);
            search.clear();
            all.click();
            dialog.requestActivate();
            dialog.list.forceActiveFocus();
        },
        // Keyboard only: the arrows pick an action, Enter records, Esc cancels; a screen reader
        // hears the action and its keys.
        () => {
            if (!dialog.list.activeFocus && ++check.waitTicks < 20)
                return check.retry;
            check.waitTicks = 0;
            Probe.key(dialog, Qt.Key_Down, 0, "");
            expect(dialog.selectedId === "file.new_tab", "Down picks the first action: " + dialog.selectedId);
            const name = dialog.list.currentItem ? dialog.list.currentItem.Accessible.name : "";
            expect(name.startsWith("New tab, ") && name.includes("Ctrl+Shift+T"), "row name: " + name);
            Probe.key(dialog, Qt.Key_Return, 0, "\r");
            expect(dialog.recordingFor === "file.new_tab", "Enter records");
            Probe.key(dialog, Qt.Key_Escape, 0, "\x1b");
            expect(dialog.recordingFor === "" && dialog.draft["file.new_tab"].join() === "Ctrl+Shift+T", "Esc cancels: " + dialog.draft["file.new_tab"]);
        },
        () => {
            dialog.list.currentItem.click();
            expect(dialog.selectedId === "file.new_tab" && dialog.list.activeFocus, "clicking a shortcut row did not focus it");
            const add = matching(dialog.contentItem, i => i instanceof QQC2.Button && i.text === "Add…");
            add.click();
            expect(dialog.recordingFor === "file.new_tab", "Add did not start listening for a shortcut");
            add.click();
            expect(dialog.recordingFor === "" && dialog.draft["file.new_tab"].join() === "Ctrl+Shift+T", "cancelling Add changed the shortcut");
            dialog.setKeys("file.new_tab", []);
            matching(dialog.contentItem, i => i instanceof QQC2.Button && i.text === "Default").click();
            expect(dialog.draft["file.new_tab"].join() === "Ctrl+Shift+T", "Default did not restore the selected action's key");
        },
        // Editing: record Alt+Tab and Mouse 4 for Next tab, refuse the shell's Ctrl+C and a bare
        // key, see and resolve a conflict (a fixed key cannot be taken over), save.
        () => {
            dialog.selectedId = "view.next_tab";
            dialog.startRecording();
            expect(dialog.recorder.recording, "recording");
            Probe.key(dialog, Qt.Key_C, Qt.ControlModifier, "\x03");
            expect(dialog.problem && dialog.problem.error !== "" && !dialog.draft["view.next_tab"].includes("Ctrl+C"), "Ctrl+C refused");
            dialog.startRecording();
            Probe.key(dialog, Qt.Key_A, 0, "a");
            expect(dialog.problem && dialog.problem.error !== "" && !dialog.draft["view.next_tab"].includes("A"), "a bare A refused");
            dialog.startRecording();
            Probe.key(dialog, Qt.Key_Tab, Qt.AltModifier, "\t");
            expect(dialog.draft["view.next_tab"].includes("Alt+Tab"), "Alt+Tab recorded: " + dialog.draft["view.next_tab"]);
            dialog.startRecording();
            Probe.click(dialog, 20, 20, Qt.BackButton, 1, 0);
            expect(dialog.draft["view.next_tab"].includes("BackButton"), "Mouse 4 recorded: " + dialog.draft["view.next_tab"]);
            expect(!dialog.recorder.recording && dialog.conflicts.length === 0, "no conflicts yet");
            dialog.selectedId = "session.duplicate";
            dialog.setKeys("session.duplicate", ["Ctrl+Shift+T"]);
            expect(dialog.conflicts.length === 1 && dialog.clashText().includes("New tab"), "conflict with New tab: " + dialog.clashText());
            expect(!shortcutButton(QQC2.DialogButtonBox.Ok).enabled, "OK permits conflicting shortcuts");
            conflictAction("Reassign").trigger();
            expect(dialog.conflicts.length === 0 && !dialog.draft["file.new_tab"].includes("Ctrl+Shift+T"), "taken over");
            dialog.setKeys("session.duplicate", ["F5"]);
            expect(dialog.conflicts.length === 1 && dialog.clashText().includes("Files (fixed key)") && !dialog.canTakeKeys(), "Files' F5 is fixed: " + dialog.clashText());
            dialog.setKeys("session.duplicate", ["Ctrl+Alt+D", "F5"]);
            conflictAction("Keep Existing").trigger();
            expect(dialog.conflicts.length === 0 && dialog.draft["session.duplicate"].join() === "Ctrl+Alt+D", "kept existing: " + dialog.draft["session.duplicate"]);
            dialog.setKeys("file.new_tab", ["Ctrl+Shift+T"]);
            dialog.setKeys("session.duplicate", []);
            shortcutButton(QQC2.DialogButtonBox.Ok).click();
            expect(shell.shortcutsWindow === null || !shell.shortcutsWindow.visible, "dialog closed after OK");
            shell.requestActivate();
        },
        // The new keys and gestures are live; Ctrl+wheel zooms by default.
        () => {
            const next = actionOf("view.next_tab"), zoom = actionOf("view.zoom_in");
            check.savedHandlers = [next.handler, zoom.handler];
            check.hits = [];
            next.handler = () => check.hits.push("next");
            zoom.handler = () => check.hits.push("zoom");
            expect(next.shortcut === "Ctrl+Tab" && shell.shortcuts.keys["view.next_tab"].includes("Alt+Tab"), "keys rebound");
            press(Qt.Key_Tab, Qt.AltModifier);
            Probe.click(shell, shell.width / 2, shell.height / 2, Qt.BackButton, 1, 0);
            // A notch of a mouse that sends 2 × 12 (seen on KDE Wayland): one zoom step.
            Probe.wheel(shell, shell.width / 2, shell.height / 2, 0, 12, Qt.ControlModifier);
            Probe.wheel(shell, shell.width / 2, shell.height / 2, 0, 12, Qt.ControlModifier);
        },
        // The wheel event arrives on a later tick.
        () => {
            if (check.hits.length < 3 && ++check.waitTicks < 20)
                return check.retry;
            check.waitTicks = 0;
            actionOf("view.next_tab").handler = check.savedHandlers[0];
            actionOf("view.zoom_in").handler = check.savedHandlers[1];
            expect(check.hits.join() === "next,next,zoom", "key, Mouse 4, Ctrl+wheel: " + check.hits);
        },
        // Restore Defaults puts every key back; one binding stays for smoke.rs to find saved.
        () => {
            actionOf("settings.shortcuts").trigger();
            dialog = shell.shortcutsWindow;
            shortcutButton(QQC2.DialogButtonBox.RestoreDefaults).click();
            expect(!dialog.draft["view.next_tab"].includes("Alt+Tab"), "defaults back");
            shortcutButton(QQC2.DialogButtonBox.Cancel).click();
            expect(!dialog.visible && shell.shortcuts.keys["view.next_tab"].includes("Alt+Tab"), "Cancel applied the restored defaults");
        },
        () => {
            actionOf("settings.shortcuts").trigger();
            dialog = shell.shortcutsWindow;
            expect(dialog.draft["view.next_tab"].includes("Alt+Tab"), "reopened dialog lost the saved binding");
            shortcutButton(QQC2.DialogButtonBox.RestoreDefaults).click();
            dialog.setKeys("view.prev_tab", ["Ctrl+Shift+F7"]);
            shortcutButton(QQC2.DialogButtonBox.Ok).click();
            expect(actionOf("view.prev_tab").shortcut === "Ctrl+Shift+F7" && shell.shortcuts.mouse["BackButton"] === undefined, "defaults live");
        },
        () => {
            actionOf("settings.shortcuts").trigger();
            dialog = shell.shortcutsWindow;
            dialog.setKeys("view.prev_tab", []);
            dialog.requestActivate();
        },
        () => {
            if (!dialog.active)
                return retry;
            Probe.key(dialog, Qt.Key_Escape, Qt.NoModifier, "");
            expect(!dialog.visible && actionOf("view.prev_tab").shortcut === "Ctrl+Shift+F7", "Escape saved the shortcuts draft");
            dialog = shell.openTips();
            dialog.requestActivate();
        },
        () => {
            if (!dialog.active)
                return retry;
            const scroll = matching(dialog.contentItem, i => i instanceof QQC2.ScrollView);
            scroll.forceActiveFocus();
            Probe.key(dialog, Qt.Key_PageDown, Qt.NoModifier, "");
            expect(scroll.contentItem.contentY > 0, "Page Down did not scroll the host tips");
            Probe.key(dialog, Qt.Key_Escape, Qt.NoModifier, "");
            expect(!dialog.visible, "Escape did not close the host tips");
        },
        // A step later: the closed window is destroyed only then.
        () => {
            dialog = shell.openTips();
        },
        () => {
            const box = matching(dialog.contentItem, i => i instanceof QQC2.DialogButtonBox);
            box.standardButton(QQC2.DialogButtonBox.Close).click();
            expect(!dialog || !dialog.visible, "Close did not dismiss the host tips");
        },
        // Status messages replace the summary for a while.
        () => {
            shell.listSummary = "3 entries";
            shell.notify("Saved");
            expect(shell.footer.contentChildren[0].text === "Saved", "status message");
            shell.statusMessage = "";
            expect(shell.footer.contentChildren[0].text === "3 entries", "summary back");
        },
        // A dialog size survives in window.dialog_sizes.
        () => {
            sizedWindow = sizedComponent.createObject(check);
            sizedWindow.show();
            sizedWindow.width = 300;
            sizedWindow.height = 222;
            sizedWindow.hide();
            const s = shell.controller.dialogSize("SmokeDialog");
            expect(s.width === 300 && s.height === 222, "stored " + s.width + "x" + s.height);
            sizedWindow.destroy();
            const again = sizedComponent.createObject(check);
            expect(again.width === 300 && again.height === 222, "restored " + again.width);
            again.destroy();
        },
        // The close question (confirm_close) keeps the window open until answered.
        () => {
            shell.liveSessions = 1;
            shell.requestQuit();
        },
        () => {
            expect(shell.visible && shell.closeBox.visible, "close question not asked");
            expect(shell.closeBox.text.startsWith("1 embedded session(s) are still running"), shell.closeBox.text);
            shell.closeBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            shell.closeBox.close();
        },
        // The tray's Quit asks too, also with the window hidden in the tray, and
        // Cancel keeps Termigator running there.
        () => {
            expect(shell.visible, "closed although answered No");
            shell.shuttingDown.connect(() => check.quitting = true);
            shell.hide();
            shell.trayQuitItem.triggered();
        },
        () => {
            expect(shell.closeBox.visible, "the tray's Quit did not ask");
            shell.closeBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            shell.closeBox.close();
        },
        () => {
            expect(!check.quitting && !shell.visible, "Cancel in the tray's Quit: quitting " + check.quitting + ", visible " + shell.visible);
            shell.show();
        },
        // window.close_to_tray without a tray icon: the close button still asks to quit (the
        // window cannot be stranded hidden).
        () => {
            shell.trayReady = false;
            shell.controller.setWindowBool("close_to_tray", true);
            shell.close();
        },
        () => {
            expect(shell.visible && shell.closeBox.visible, "close to tray without a tray did not ask");
            shell.closeBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            shell.closeBox.close();
        },
        // With the tray: the close button hides the window, nothing asks or shuts down; the
        // tray menu's Show / Restore brings it back maximized as it was.
        () => {
            shell.trayReady = true;
            shell.showMaximized();
        },
        () => {
            check.wasMaximized = shell.visibility === Window.Maximized;
            expect(shell.trayHideItem.enabled && !shell.trayShowItem.enabled, "tray items while shown");
            shell.close();
        },
        () => {
            expect(!shell.visible && !shell.closeBox.visible && !check.quitting, "close to tray: visible " + shell.visible + ", asked " + shell.closeBox.visible + ", quitting " + check.quitting);
            expect(shell.trayShowItem.enabled && !shell.trayHideItem.enabled, "tray items while hidden");
            shell.trayShowItem.triggered();
        },
        () => {
            expect(shell.visible, "Show / Restore did not bring the window back");
            if (check.wasMaximized)
                expect(shell.visibility === Window.Maximized, "not maximized again: " + shell.visibility);
            shell.trayHideItem.triggered();
        },
        () => {
            expect(!shell.visible && !check.quitting, "the tray's Hide");
            shell.restoreWindow();
            shell.showNormal();
        },
        () => {
            const g = Qt.rect(shell.x, shell.y, shell.width, shell.height);
            shell.close();
            shell.restoreWindow();
            expect(shell.visible && shell.width === g.width && shell.height === g.height, "size after the tray: " + shell.width + "x" + shell.height + " for " + g.width + "x" + g.height);
            shell.controller.setWindowBool("close_to_tray", false);
            shell.trayReady = false;
        },
        () => {
            expect(shell.visible, "the window did not come back");
            const started = shell.contentArea.grabToImage(result => {
                if (!result.saveToFile(shell.controller.smokeTestShot))
                    check.fail("cannot save the grab");
                console.info("termigator smoke: ready");
            });
            if (!started)
                fail("grab not started");
        }
    ]

    Component {
        id: sizedComponent

        Window {
            id: sized

            width: 200
            height: 150

            DialogSize {
                window: sized
                name: "SmokeDialog"
                controller: check.shell.controller
            }
        }
    }

    Timer {
        interval: 150
        repeat: true
        running: check.step < check.steps.length
        onTriggered: {
            let result;
            try {
                result = check.steps[check.step]();
            } catch (e) {
                check.fail("step " + check.step + " threw: " + e);
                return;
            }
            if (result !== check.retry)
                ++check.step;
        }
    }

    // The test's `termigator --toggle` equivalent: answer Yes and quit while the window may be hidden
    // (toggle hides an active window), which must still save the geometry.
    Connections {
        target: check.shell.controller

        function onRemoteCommand(command) {
            console.info("termigator smoke: remote=" + command);
            check.shell.requestQuit();
            Qt.callLater(() => {
                if (!check.shell.closeBox.visible)
                    check.fail("no close question for the final quit");
                // What a click on Yes delivers (the dialog may be a native QMessageBox).
                check.shell.closeBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                check.shell.closeBox.close();
            });
        }
    }
}
