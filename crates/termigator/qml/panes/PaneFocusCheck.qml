pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Window
import Termigator.Terminal.Probe

Item {
    id: check

    required property var shell
    readonly property var area: shell.panesArea
    readonly property bool windows: Qt.platform.os === "windows"
    // ConPTY converts VT input to console key events, so check the decoded key on Windows.
    // Not with [Console]::ReadKey: .NET leaves out Alt with an arrow. <L3> is Left with Alt (1) + Shift (2).
    readonly property string reader: windows
        ? 'powershell.exe -NoProfile -Command "[Console]::Write(\'ready:\'); while ($true) { $k = $Host.UI.RawUI.ReadKey(\'NoEcho,IncludeKeyDown\'); $m = [int]$k.ControlKeyState; if ([int]$k.Character -ge 32) { [Console]::Write($k.Character) } elseif ($k.VirtualKeyCode -eq 37) { [Console]::Write(\'<L\' + ([int][bool]($m -band 3) + 2 * [int][bool]($m -band 16)) + \'>\') } }"'
        : "stty -icanon -echo; printf 'ready:'; exec cat -v"
    readonly property string leftInput: windows ? "<L3>" : "^[[1;4D"
    property var terminals: []
    property var expected: []
    property var topLeft: null
    property var topRight: null
    property var bottomLeft: null
    property var bottomRight: null
    property var commander: null
    property var detached: null
    property int step: 0
    property int waited: 0
    property string failure: ""

    function find(item, name) {
        if (item.objectName === name)
            return item;
        for (const child of item.children) {
            const hit = find(child, name);
            if (hit)
                return hit;
        }
        return null;
    }

    function open(pane, title) {
        const tab = area.addTab({ "title": title, "inner": reader }, { "pane": pane });
        terminals.push(tab);
        expected.push("");
        return tab;
    }

    function history(tab) {
        return tab.session?.ext.history.replace(/\s/g, "") ?? "";
    }

    function expect(ok, reason) {
        if (!ok && failure === "")
            failure = reason;
        return ok;
    }

    function active(pane, tab) {
        return expect(area.activePane === pane && area.activeTab === tab && area.paneViews[pane].accent,
            "expected active pane " + pane + ", tab " + (tab?.title ?? "empty") + "; got " + area.activePane + ", " + area.activeTab?.title);
    }

    function arrow(window, key) {
        Probe.key(window, key, Qt.AltModifier | Qt.ShiftModifier, ""); // qmllint disable unqualified
    }

    function mark(tab, text) {
        if (!active(area.tabLoc[tab.tabId].pane, tab))
            return;
        expect(area.terminalHost.viewFor(tab).term.activeFocus, "keyboard not in " + tab.title);
        const footer = find(shell.footer, "sharedResourceFooter");
        expect(footer.core === area.activeView.footerCore, "footer did not follow " + tab.title);
        Probe.key(shell, text.toUpperCase().charCodeAt(0), Qt.NoModifier, text); // qmllint disable unqualified
        expected[terminals.indexOf(tab)] += text;
    }

    // The letters mark() types: none is in "ready:" or leftInput.
    function typed(text) {
        return "tomqushbnc".split("").filter(c => text.includes(c));
    }

    // ConPTY may draw the screen again after a resize: which letters arrived, not how often.
    function redrawnMatch(got, want) {
        return typed(got).join("") === typed(want).join("") && got.includes(leftInput) === want.includes(leftInput);
    }

    function outputsMatch() {
        for (let i = 0; i < terminals.length; ++i) {
            const tab = terminals[i];
            const out = history(tab);
            if (!out.includes("ready:"))
                return false;
            const got = out.slice(out.indexOf("ready:") + 6);
            if (windows ? redrawnMatch(got, expected[i]) : got === expected[i])
                continue;
            if (windows ? typed(got).some(c => !expected[i].includes(c)) : !expected[i].startsWith(got))
                expect(false, tab.title + " got " + got + ", expected " + expected[i]);
            return false;
        }
        return true;
    }

    readonly property var steps: [
        () => topLeft = open(area.activePane, "top left"),
        () => {
            shell.requestActivate();
            if (!shell.active || !area.terminalHost.viewFor(topLeft).term.activeFocus)
                return false;
            const menu = shell.shellActions.menus["View/Focus pane"];
            expect(menu.count === 4 && [0, 1, 2, 3].every(i => !menu.itemAt(i).enabled), "focus menu enabled with one pane");
            arrow(shell, Qt.Key_Left);
            expected[0] = leftInput;
        },
        () => {
            const tl = area.activePane;
            area.split("right");
            const tr = area.activePane;
            area.split("bottom");
            bottomRight = open(area.activePane, "bottom right");
            area.setActive(tl);
            area.split("bottom");
            bottomLeft = open(area.activePane, "bottom left");
            open(tr, "top right first");
            topRight = open(tr, "top right current");
            area.paneViews[tl].focusCurrent();
        },
        () => {
            expect(area.viewOf(topRight).current === 1, "top right does not have its second tab selected");
            arrow(shell, Qt.Key_Right);
            mark(topRight, "t");
        },
        () => {
            arrow(shell, Qt.Key_Down);
            mark(bottomRight, "o");
        },
        () => {
            arrow(shell, Qt.Key_Left);
            mark(bottomLeft, "m");
        },
        () => {
            arrow(shell, Qt.Key_Up);
            mark(topLeft, "u");
        },
        () => {
            arrow(shell, Qt.Key_Left);
            mark(topLeft, "q");
        },
        () => {
            const hosts = find(shell.contentItem, "hostsPanel");
            hosts.search.forceActiveFocus();
            expect(hosts.search.activeFocus && area.activeTab === topLeft, "sidebar search did not get focus");
            arrow(shell, Qt.Key_Right);
            mark(topRight, "s");
        },
        () => {
            const hosts = find(shell.contentItem, "hostsPanel");
            hosts.list.forceActiveFocus();
            expect(hosts.list.activeFocus && area.activeTab === topRight, "host list did not get focus");
            arrow(shell, Qt.Key_Down);
            mark(bottomRight, "h");
            arrow(shell, Qt.Key_Left);
            mark(bottomLeft, "b");
        },
        () => {
            const pane = area.activePane;
            const index = terminals.indexOf(bottomLeft);
            area.closeTab(bottomLeft, true, true);
            terminals.splice(index, 1);
            expected.splice(index, 1);
            arrow(shell, Qt.Key_Up);
            if (!active(area.tabLoc[topLeft.tabId].pane, topLeft))
                return;
            arrow(shell, Qt.Key_Down);
            expect(active(pane, null) && area.paneViews[pane].activeFocus, "empty pane did not get focus");
            arrow(shell, Qt.Key_Up);
            mark(topLeft, "n");
        },
        () => {
            area.viewOf(topRight).focusCurrent();
            commander = shell.openCommanderTab();
            area.viewOf(topLeft).focusCurrent();
            arrow(shell, Qt.Key_Right);
            if (!active(area.tabLoc[commander.tabId].pane, commander))
                return;
            expect(area.activeView.card.activeSide.list.activeFocus, "Commander list did not get focus");
            arrow(shell, Qt.Key_Down);
            mark(bottomRight, "c");
        },
        () => {
            area.detachTab(bottomRight);
            detached = area.viewOf(bottomRight).Window.window;
        },
        () => {
            detached.requestActivate();
            if (!detached.active || !area.terminalHost.viewFor(bottomRight).term.activeFocus)
                return false;
            const pane = area.activePane;
            arrow(detached, Qt.Key_Left);
            expect(area.activePane === pane, "detached key changed the main pane");
            expected[terminals.indexOf(bottomRight)] += leftInput;
        },
        () => Qt.exit(0)
    ]

    Timer {
        interval: 50
        repeat: true
        running: check.step < check.steps.length && check.failure === ""
        onTriggered: {
            try {
                if (check.outputsMatch() && check.steps[check.step]() !== false) {
                    ++check.step;
                    check.waited = 0;
                } else if (++check.waited === 200) {
                    check.expect(false, "timed out; outputs: " + check.terminals.map(check.history).join(" / "));
                }
            } catch (e) {
                check.expect(false, String(e));
            }
            if (check.failure !== "") {
                console.error("pane focus check: FAILED at step " + check.step + ": " + check.failure);
                Qt.exit(1);
            }
        }
    }
}
