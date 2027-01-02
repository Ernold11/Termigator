import QtQuick
import QtQuick.Window
import Termigator.Terminal.Probe

// Folder and host > Label > a label, with the garbage collector run while the menu is open: entries
// without an owner were deleted under the mouse and the app crashed.
Item {
    id: check

    required property var shell
    readonly property int runs: Number(Qt.application.arguments.find(a => a.startsWith("--rounds="))?.slice(9) ?? "6")
    property var panel
    property int step: 0
    property int rounds: 0
    property int waited: 0
    property real lastY: -1
    readonly property string rowName: rounds % 2 === 0 ? "prod" : "web"
    readonly property string labelId: rounds % 4 < 2 ? "staging" : "development"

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

    function entry(menu, pred) {
        for (let i = 0; i < menu.count; ++i) {
            const it = menu.itemAt(i);
            if (!it)
                throw new Error("entry " + i + " of " + menu.title + " is gone");
            if (pred(it))
                return it;
        }
        throw new Error("missing entry in " + menu.title);
    }

    // Clicks once the entry stands still: an opened menu is laid out a little later.
    function clicked(it) {
        const p = it.mapToItem(null, it.width / 2, it.height / 2);
        const still = p.y === lastY;
        lastY = still ? -1 : p.y;
        if (still)
            Probe.click(it.Window.window, p.x, p.y, Qt.LeftButton, 1, 0);
        return still;
    }

    function row(name) {
        for (let i = 0; i < panel.list.count; ++i)
            if (panel.hosts.row(i).label === name)
                return i;
        throw new Error("missing row " + name);
    }

    function label() {
        return entry(panel.contextMenu, it => it.subMenu?.title === "Label");
    }

    // Whether this step is done.
    function advance() {
        const menu = panel?.contextMenu;
        switch (step) {
        case 0:
            panel = find("hostsPanel", shell.contentItem);
            if (!panel)
                return false;
            panel.toggle(row("prod"));
            return true;
        case 1:
            panel.openContextMenu(row(rowName), 40, 40);
            return true;
        case 2:
            gc();
            return menu.opened && clicked(label());
        case 3:
            gc();
            return label().subMenu.opened && clicked(entry(label().subMenu, it => it.text.toLowerCase() === labelId));
        case 4:
            if (menu.visible)
                return false;
            if (panel.list.itemAtIndex(row(rowName)).environment !== labelId)
                throw new Error("the label of " + rowName + " is not " + labelId);
            if (++rounds === runs) {
                console.log("menu stress checked", rounds, "rounds");
                Qt.exit(0);
            }
            step = 0; // the next one is 1
            return true;
        }
    }

    Timer {
        interval: 35
        repeat: true
        running: check.rounds < check.runs
        onTriggered: {
            try {
                if (check.advance()) {
                    check.waited = 0;
                    ++check.step;
                } else if (++check.waited > 150) {
                    throw new Error("timed out");
                }
            } catch (e) {
                console.error("menu stress failed at round", check.rounds, "step", check.step, e);
                Qt.exit(1);
            }
        }
    }
}
