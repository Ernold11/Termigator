import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Window
import Termigator.Terminal.Probe

// Smoke-only check (tests/picker_focus_smoke.rs): the keyboard after the connection picker (File →
// New tab, File → Connect to…) closes. A tab it opened has the keyboard without a click; Escape gives
// it back to the tab that had it. Each way runs with the picker in the window's scene (Linux) and as
// a window of its own (Windows), on every system: closing the latter hands the focus back late. Last, the session of a hidden tab ends while another window
// is in use: back in ours, the keyboard is still in the tab in front.
Item {
    id: check

    required property var shell
    readonly property var area: shell.panesArea
    readonly property var picker: area.picker
    readonly property var ways: {
        const out = [];
        for (const type of [QQC2.Popup.Item, QQC2.Popup.Window]) {
            for (const action of ["file.new_tab", "file.connect_to"]) {
                for (const way of ["local", "host", "click", "escape"])
                    out.push({
                        "type": type,
                        "action": action,
                        "way": way
                    });
            }
        }
        out.push({
            "way": "ended"
        });
        return out;
    }
    property int step: 0
    property int phase: 0
    property int quiet: 0
    property int tabs: 0
    property bool failed: false
    property var hidden: null // "ended": the tab behind the current one
    // Waits for Enter, then fails: the tab stays with "Session stopped" over it.
    readonly property string waiter: Qt.platform.os === "windows" ? "cmd /d /c \"pause>nul & exit 3\"" : "sh -c 'read x; exit 3'"

    function describe() {
        const w = ways[step];
        if (w.way === "ended")
            return "a hidden session ended";
        return (w.type === QQC2.Popup.Window ? "own window" : "in scene") + ", " + w.action + ", " + w.way;
    }

    function expect(ok, what) {
        if (ok)
            return;
        failed = true;
        console.error("termigator picker focus: FAILED (" + describe() + "): " + what);
    }

    Window {
        id: other

        width: 200
        height: 100
    }

    // The view the keyboard types into: "" when it is the current tab's.
    function misplaced() {
        const view = area.paneViews[area.activePane].views[area.activeTab.tabId];
        for (let i = shell.activeFocusItem; i; i = i.parent) {
            if (i === view)
                return shell.active ? "" : "the window is not active";
        }
        for (const t of area.tabList) {
            const other = area.viewOf(t).views[t.tabId];
            for (let i = shell.activeFocusItem; i; i = i.parent) {
                if (i === other)
                    return "the keyboard is in tab " + t.title;
            }
        }
        return "the keyboard is in " + shell.activeFocusItem;
    }

    function press(key, text) {
        Probe.key(picker.contentItem.Window.window, key, Qt.NoModifier, text); // qmllint disable unqualified
    }

    function choose() {
        const way = ways[step].way;
        if (way === "escape") {
            press(Qt.Key_Escape, "");
            return;
        }
        if (way === "host") {
            picker.text = "u@h" + step + ".invalid";
            picker.pickDefault();
        }
        if (way === "click") {
            const row = picker.list.itemAtIndex(0);
            const p = row.mapToItem(null, row.width / 2, row.height / 2);
            Probe.click(row.Window.window, p.x, p.y, Qt.LeftButton, 1, 0); // qmllint disable unqualified
            return;
        }
        press(Qt.Key_Return, "\r");
    }

    Timer {
        interval: 50
        running: true
        repeat: true
        onTriggered: {
            if (check.phase === 0) {
                if (check.ways[check.step].way === "ended" && !check.hidden) {
                    check.area.openInner(check.waiter, "ending", "embedded", "");
                    check.hidden = check.area.activeTab;
                    check.area.newLocalShell("");
                }
                if (!check.area.activeTab)
                    check.area.newLocalShell("");
                check.area.viewOf(check.area.activeTab).focusCurrent();
                check.shell.requestActivate();
                if (check.misplaced() !== "")
                    return; // the launcher ends a check that never gets there
                check.tabs = check.area.tabList.length;
                check.phase = 1;
                if (check.hidden) {
                    other.show();
                    other.requestActivate();
                    return;
                }
                check.area.newTabPicker = true;
                check.picker.popupType = check.ways[check.step].type;
                check.shell.shellActions.actions[check.ways[check.step].action].trigger();
            } else if (check.phase === 1) {
                if (check.hidden) {
                    if (other.active && check.shell.activeFocusItem === null && !check.hidden.session.finished)
                        check.hidden.session.ext.sendText("\r");
                    if (!check.hidden.session.overlayActive)
                        return;
                    other.close();
                    check.shell.requestActivate();
                } else {
                    if (!check.picker.opened || !check.picker.contentItem.Window.window.active)
                        return;
                    check.choose();
                }
                check.quiet = 0;
                check.phase = 2;
            } else {
                // The popup's exit transition is over; then a few ticks for a late focus change.
                if (check.picker.visible)
                    return;
                // Windows gives the main window back its activation; offscreen has no window manager to.
                if (Qt.platform.pluginName === "offscreen")
                    check.shell.requestActivate();
                if (++check.quiet < 6)
                    return;
                const opened = ["escape", "ended"].includes(check.ways[check.step].way) ? 0 : 1;
                check.expect(check.area.tabList.length === check.tabs + opened, "tabs " + check.tabs + " -> " + check.area.tabList.length);
                const wrong = check.misplaced();
                check.expect(wrong === "", wrong);
                check.phase = 0;
                if (++check.step === check.ways.length) {
                    stop();
                    if (!check.failed)
                        console.info("termigator picker focus: ok");
                    Qt.exit(check.failed ? 3 : 0);
                }
            }
        }
    }
}
