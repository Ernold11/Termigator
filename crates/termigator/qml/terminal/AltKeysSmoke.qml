import QtQuick
import Termigator.Terminal.Probe

// Offscreen check (tests/alt_keys_smoke.rs): Alt+letter in a terminal reaches the program in it
// while the Files panel shows buttons, which KDE's style gives an Alt+letter each. The window keeps
// its own Alt keys: Alt+1..9, the user's (the test binds Next tab to Alt+H, which a button has too)
// and the letters of a menu bar that shows. A step returning false is retried.
Item {
    id: check

    required property var shell
    readonly property string letters: "abcdefghijklmnopqrstuvwxyz"
    // On Windows the launcher provides an argv command line for Git Bash.
    readonly property string inner: Qt.application.arguments.find(a => a.startsWith("--alt-keys-inner="))?.slice("--alt-keys-inner=".length)
        ?? "stty -icanon -echo; printf 'ready:'; exec cat -v"
    property var area: null
    property var first: null
    property var second: null
    property var win: null
    property int step: 0
    property int waited: 0

    function fail(reason) {
        console.error("alt keys check: FAILED at step " + step + ": " + reason);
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

    function open(title) {
        return area.addTab({
            "title": title,
            "inner": inner,
            "conn": null
        });
    }

    // What the program in `tab` got, as `cat -v` shows it (Alt+a: ^[a), without the line breaks.
    function got(tab) {
        const text = tab.session ? tab.session.ext.history.replace(/\s/g, "") : "";
        return text.slice(text.indexOf("ready:") + 6);
    }

    function focused(tab) {
        const v = area.terminalHost.viewFor(tab);
        return area.activeTab === tab && v && v.term && v.term.activeFocus;
    }

    function alt(window, text) {
        Probe.key(window, text.toUpperCase().charCodeAt(0), Qt.AltModifier, text);
    }

    readonly property string plainLetters: letters.replace("h", "")
    readonly property string sent: plainLetters.replace(/./g, "^[$&")
    readonly property var fileMenu: shell.menuBar.menuAt(0)

    readonly property var steps: [
        () => {
            area = find("panesArea", shell.contentItem);
            if (!area || !area.terminalHost)
                return false;
            first = open("first");
            second = open("second");
            shell.sideTabBar.currentIndex = 1;
        },
        () => {
            const panel = find("filesPanel", shell.contentItem);
            if (!panel || !panel.visible || !first.session.ext.history.includes("ready:") || !second.session.ext.history.includes("ready:"))
                return false;
            shell.requestActivate();
            area.viewOf(second).focusCurrent();
            if (!shell.active || !focused(second))
                return false;
            for (const c of plainLetters)
                alt(shell, c);
        },
        () => {
            if (got(second) !== sent && waited < 20)
                return false;
            expect(got(second) === sent, "Alt+letter got " + got(second));
            expect(focused(second), "the terminal lost the focus");
            // The user's own key, then Alt+digit.
            alt(shell, "h");
        },
        () => {
            if (!focused(first) && waited < 20)
                return false;
            expect(focused(first), "Alt+H did not go to the next tab");
            alt(shell, "2");
        },
        () => {
            if (!focused(second))
                return false;
            alt(shell, "1");
        },
        () => {
            if (!focused(first))
                return false;
            expect(got(first) === "" && got(second) === sent, "the window's keys reached a terminal: " + got(first) + " / " + got(second));
            // The menu bar shows: its letters open its menus, the others still go to the terminal.
            shell.shellActions.actions["view.menubar"].trigger();
        },
        () => {
            if (!shell.menuBar.visible || shell.menuBar.height < 1 || !focused(first))
                return false;
            alt(shell, "b");
            alt(shell, "f");
        },
        () => {
            if (!fileMenu.opened)
                return false;
            fileMenu.close();
        },
        () => {
            if (fileMenu.visible || got(first) === "")
                return false;
            expect(got(first) === "^[b", "with the menu bar got " + got(first));
            area.detachTab(first);
        },
        // The main window's Alt+H and menu bar are not live in a detached window.
        () => {
            win = Object.keys(area.windows).map(k => area.windows[k])[0] || null;
            if (!win)
                return false;
            win.requestActivate();
            const v = area.terminalHost.viewFor(first);
            if (!win.active || !v || !v.term.activeFocus)
                return false;
            alt(win, "h");
            alt(win, "f");
        },
        () => {
            if (got(first) !== "^[b^[h^[f" && waited < 20)
                return false;
            expect(got(first) === "^[b^[h^[f", "detached got " + got(first));
            console.info("alt keys check: done");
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
                check.fail("timed out, first " + check.got(check.first) + ", second " + check.got(check.second));
                return;
            }
            check.waited = 0;
            ++check.step;
        }
    }
}
