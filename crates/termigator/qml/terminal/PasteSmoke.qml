import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Window
import Termigator.Terminal.Probe

// Offscreen check (tests/paste_smoke.rs): one user action pastes once. Every gesture goes in as a
// real Qt event, into a real local shell (sh / cmd), and the marker it pastes is counted in the
// history after a settle time, so a late second paste (a closing dialog) is seen too.
Item {
    id: check

    required property var shell
    property var area: null
    property var host: null
    property var tab: null
    property var other: null
    property var win: null
    property int step: 0
    property int n: 0
    property string mark: ""
    property double since: 0
    property double deadline: 0

    function fail(reason) {
        const t = check.tab && check.tab.session ? check.tab.session.ext.history.slice(-400) : "<no session>";
        console.error("paste check: FAILED at step " + step + " (" + (steps[step] ? steps[step].name : "?") + "): " + reason + ", history tail: " + JSON.stringify(t));
        Qt.exit(1);
    }

    function findArea(item) {
        if (item.objectName === "panesArea")
            return item;
        for (const c of item.children) {
            const f = findArea(c);
            if (f)
                return f;
        }
        return null;
    }

    function view() {
        return host.viewFor(tab);
    }

    function key(k, modifiers, text) {
        Probe.key(win, k, modifiers || Qt.NoModifier, text || "");
    }

    // The middle of `item`, clicked in the window it is in (a popup may have its own).
    function click(item, button, count, modifiers) {
        const p = item.mapToItem(null, item.width / 2, item.height / 2);
        Probe.click(item.Window.window, p.x, p.y, button || Qt.LeftButton, count || 1, modifiers || Qt.NoModifier);
    }

    function clickTerm(button, modifiers) {
        const p = view().term.mapToItem(null, 4, 4);
        Probe.click(win, p.x, p.y, button, 1, modifiers || Qt.NoModifier);
    }

    function count(t, text) {
        return t.session.ext.history.split(text).length - 1;
    }

    function entry(menu, text) {
        for (let i = 0; i < menu.count; ++i) {
            const item = menu.itemAt(i);
            if (item.text !== undefined && item.text.replace(/&/g, "") === text)
                return i;
        }
        return -1;
    }

    function asked() {
        const d = view().pasteDialog;
        return d.visible && d.opened;
    }

    function button(which) {
        return view().pasteDialog.footer.standardButton(which);
    }

    // The steps of one gesture: copy a marker, do it, expect the marker `times` times.
    function gesture(name, acts, opts) {
        const o = opts || {};
        const out = [
            {
                "name": name,
                "fn": () => {
                    const d = view().pasteDialog;
                    if (d.visible)
                        return false;
                    check.mark = "PG" + (++check.n) + "Q";
                    // A comment, so an extra Enter that runs the line prints no second marker. A leading
                    // line end makes it a multiline paste that runs only an empty line.
                    const line = (Qt.platform.os === "windows" ? "rem " : "# ") + check.mark;
                    check.host.copyText(o.multiline ? "\n" + line : line);
                    view().term.forceActiveFocus();
                }
            }
        ];
        for (const fn of acts)
            out.push({
                "name": name,
                "fn": fn
            });
        out.push({
            "name": name + ": pasted",
            "fn": () => {
                if (o.times !== 0 && count(check.tab, check.mark) === 0)
                    return false;
                check.since = Date.now();
            }
        }, {
            "name": name + ": once",
            "fn": () => {
                if (Date.now() - check.since < 700)
                    return false;
                const tabs = o.both ? [check.tab, check.other] : [check.tab];
                const want = o.times === 0 ? 0 : 1;
                for (const t of tabs) {
                    if (count(t, check.mark) !== want)
                        return fail("pasted " + count(t, check.mark) + " times, not " + want);
                }
                // A new prompt, so the next marker does not wrap (the line is a comment). "z" first:
                // after Ctrl+V a shell takes the next key literally.
                key(Qt.Key_Z, Qt.NoModifier, "z");
                key(Qt.Key_Return, Qt.NoModifier, "\r");
            }
        });
        return out;
    }

    // The same for the multiline question: ask with Shift+Insert, then answer.
    function answered(name, answer) {
        return gesture("question, " + name, [() => key(Qt.Key_Insert, Qt.ShiftModifier), () => {
                    if (!asked())
                        return false;
                    answer();
                }], {
            "multiline": true
        });
    }

    function openMenu() {
        clickTerm(Qt.RightButton);
    }

    // Not s = s.concat(): qmlcachegen of Qt 6.10 runs out of memory on a long chain of those.
    function add(list, more) {
        for (const e of more)
            list.push(e);
    }

    function buildSteps() {
        const enter = () => key(Qt.Key_Return, Qt.NoModifier, "\r");
        const yes = () => button(QQC2.DialogButtonBox.Yes);
        let s = [
            {
                "name": "shell",
                "fn": () => {
                    if (!shell.newLocalShell)
                        return false;
                    area = findArea(shell.contentItem);
                    host = area.terminalHost;
                    win = shell;
                    shell.requestActivate();
                    shell.newLocalShell("");
                }
            },
            {
                "name": "prompt",
                "fn": () => {
                    tab = area.activeTab;
                    if (!tab || !tab.session || !view() || !view().term || tab.session.ext.history.trim() === "")
                        return false;
                }
            }
        ];
        add(s, gesture("Ctrl+Shift+V", [() => key(Qt.Key_V, Qt.ControlModifier | Qt.ShiftModifier, "\x16")]));
        add(s, gesture("Shift+Insert", [() => key(Qt.Key_Insert, Qt.ShiftModifier)]));
        add(s, gesture("Ctrl+Shift+Insert", [() => key(Qt.Key_Insert, Qt.ControlModifier | Qt.ShiftModifier)]));
        add(s, gesture("Edit → Paste action", [() => shell.shellActions.actions["edit.paste"].trigger()]));
        add(s, gesture("Edit → Paste Selection action", [() => shell.shellActions.actions["edit.paste_selection"].trigger()]));
        const editIndex = () => {
            for (let i = 0; i < shell.menuBar.count; ++i) {
                if (shell.menuBar.menuAt(i).title.replace(/&/g, "") === "Edit")
                    return i;
            }
            return -1;
        };
        const editMenu = () => shell.menuBar.menuAt(editIndex());
        s.push({
            "name": "menu bar",
            "fn": () => {
                const bar = shell.shellActions.actions["view.menubar"];
                if (!bar.checked)
                    bar.trigger();
            }
        });
        add(s, gesture("menu bar, clicked Edit → Paste", [() => {
                    if (!shell.menuBar.visible || shell.menuBar.height < 1)
                        return false;
                    click(shell.menuBar.itemAt(editIndex()));
                }, () => {
                    const m = editMenu();
                    if (!m.opened)
                        return false;
                    click(m.itemAt(entry(m, "Paste")));
                }]));
        add(s, gesture("menu bar, Alt+E then P", [() => key(Qt.Key_E, Qt.AltModifier, "e"), () => {
                    if (!editMenu().opened)
                        return false;
                    key(Qt.Key_P, Qt.NoModifier, "p");
                }]));
        add(s, gesture("middle click", [() => clickTerm(Qt.MiddleButton)]));
        add(s, gesture("right click (option on)", [() => {
                    view().term.pasteOnRightClick = true;
                    clickTerm(Qt.RightButton);
                    view().term.pasteOnRightClick = false;
                }]));
        add(s, gesture("context menu, clicked Paste", [openMenu, () => {
                    const m = view().menu;
                    if (!m.opened)
                        return false;
                    click(m.itemAt(entry(m, "Paste")));
                }]));
        for (const k of [[Qt.Key_Return, "\r", "Enter"], [Qt.Key_Space, " ", "Space"]])
            add(s, gesture("context menu, " + k[2] + " on Paste", [openMenu, () => {
                        const m = view().menu;
                        if (!m.opened)
                            return false;
                        m.currentIndex = entry(m, "Paste");
                        m.itemAt(m.currentIndex).forceActiveFocus(Qt.TabFocusReason);
                        Probe.key(m.itemAt(m.currentIndex).Window.window, k[0], Qt.NoModifier, k[1]);
                    }]));
        // A menu closes over a short transition too: a second click or Enter must not paste again.
        add(s, gesture("context menu, double-click Paste", [openMenu, () => {
                    const m = view().menu;
                    if (!m.opened)
                        return false;
                    click(m.itemAt(entry(m, "Paste")), Qt.LeftButton, 2);
                }]));
        add(s, gesture("context menu, Enter twice on Paste", [openMenu, () => {
                    const m = view().menu;
                    if (!m.opened)
                        return false;
                    m.currentIndex = entry(m, "Paste");
                    const item = m.itemAt(m.currentIndex);
                    item.forceActiveFocus(Qt.TabFocusReason);
                    const w = item.Window.window;
                    Probe.key(w, Qt.Key_Return, Qt.NoModifier, "\r");
                    Probe.key(w, Qt.Key_Return, Qt.NoModifier, "\r");
                }]));
        add(s, gesture("menu bar, double-click Edit → Paste", [() => click(shell.menuBar.itemAt(editIndex())), () => {
                    const m = editMenu();
                    if (!m.opened)
                        return false;
                    click(m.itemAt(entry(m, "Paste")), Qt.LeftButton, 2);
                }]));
        add(s, gesture("Ctrl+middle click", [() => clickTerm(Qt.MiddleButton, Qt.ControlModifier)]));
        add(s, answered("click Paste", () => click(yes())));
        add(s, answered("double-click Paste", () => click(yes(), Qt.LeftButton, 2)));
        add(s, answered("Enter", enter));
        add(s, answered("keypad Enter", () => key(Qt.Key_Enter, Qt.KeypadModifier, "\r")));
        add(s, answered("Enter twice", () => {
            enter();
            enter();
        }));
        add(s, answered("click Paste then Enter", () => {
            click(yes());
            enter();
        }));
        add(s, answered("Tab, Enter on Paste", () => {
            key(Qt.Key_Tab, Qt.NoModifier, "\t");
            enter();
        }));
        add(s, answered("Tab, Space on Paste", () => {
            key(Qt.Key_Tab, Qt.NoModifier, "\t");
            key(Qt.Key_Space, Qt.NoModifier, " ");
        }));
        // Ctrl+V is the program's key, not a paste (cmd's own line editor pastes on it).
        if (Qt.platform.os !== "windows")
            add(s, gesture("Ctrl+V", [() => key(Qt.Key_V, Qt.ControlModifier, "\x16")], {
                "times": 0
            }));
        // Local shells stay out of MultiExec: two connections running a shell.
        const connection = name => area.addTab({
                "title": name,
                "inner": Qt.platform.os === "windows" ? "cmd" : "exec sh",
                "conn": {
                    "name": name,
                    "host": name
                }
            });
        const ready = t => t.session !== null && t.session.ext.history.trim() !== "";
        s.push({
            "name": "connections",
            "fn": () => {
                connection("mx1");
                tab = area.activeTab;
                connection("mx2");
                other = area.activeTab;
            }
        }, {
            "name": "multiexec",
            "fn": () => {
                if (!ready(tab) || !ready(other))
                    return false;
                const pv = area.viewOf(tab);
                area.select(pv, pv.tabIds.indexOf(tab.tabId));
                shell.shellActions.actions["session.multiexec"].trigger();
            }
        });
        add(s, gesture("MultiExec Shift+Insert", [() => {
                    if (!tab.multiexecTarget || !other.multiexecTarget)
                        return false;
                    key(Qt.Key_Insert, Qt.ShiftModifier);
                }], {
            "both": true
        }));
        add(s, gesture("MultiExec clicked question", [() => key(Qt.Key_Insert, Qt.ShiftModifier), () => {
                    if (!asked())
                        return false;
                    click(yes());
                }], {
            "multiline": true,
            "both": true
        }));
        s.push({
            "name": "detach",
            "fn": () => {
                shell.shellActions.actions["session.multiexec"].trigger();
                area.detachTab(tab);
            }
        }, {
            "name": "detached",
            "fn": () => {
                const v = view();
                if (!v || !v.term || v.Window.window === null || v.Window.window === shell)
                    return false;
                win = v.Window.window;
                win.requestActivate();
                return win.active;
            }
        });
        add(s, gesture("detached Ctrl+Shift+V", [() => key(Qt.Key_V, Qt.ControlModifier | Qt.ShiftModifier, "\x16")]));
        add(s, gesture("detached Shift+Insert", [() => key(Qt.Key_Insert, Qt.ShiftModifier)]));
        s.push({
            "name": "done",
            "fn": () => {
                console.log("paste check: " + check.n + " gestures, each once");
                Qt.exit(0);
                return false;
            }
        });
        return s;
    }

    property var steps: []

    Component.onCompleted: {
        check.steps = buildSteps();
        check.deadline = Date.now() + 15000;
    }

    Timer {
        interval: 100
        repeat: true
        running: true
        onTriggered: {
            if (Date.now() > check.deadline)
                return check.fail("15 s elapsed");
            let result;
            try {
                result = check.steps[check.step].fn();
            } catch (e) {
                return check.fail("threw: " + e);
            }
            if (result !== false) {
                ++check.step;
                check.deadline = Date.now() + 15000;
            }
        }
    }
}
