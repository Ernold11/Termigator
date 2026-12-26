import QtQuick
import QtQuick.Controls as QQC2

// Smoke-only check (tests/theme_smoke.rs): in the context menu of a host and in its Label submenu
// (coloured dots) every icon, every text and every key starts or ends in the same column, whatever
// the style, and no text runs into its key. In a small window, which cuts the menu, its scroll bar
// shows without scrolling and stands beside the entries. Prints a line per entry; exits 3 after a failed expectation, else 0.
Item {
    id: check

    required property var shell
    property var panel: null
    property int step: 0
    property bool bad: false

    function all(item, pred) {
        const out = [];
        for (const child of item.children) {
            if (pred(child))
                out.push(child);
            out.push(...all(child, pred));
        }
        return out;
    }

    function wrong(what) {
        console.log("menu columns WRONG: " + what);
        bad = true;
    }

    function measure(menu, name, icons) {
        const seen = {};
        const same = (column, x, text) => {
            if (seen[column] === undefined)
                seen[column] = x;
            else if (Math.abs(seen[column] - x) > 0.6)
                wrong(`${name}: ${column} of "${text}" at ${x}, others at ${seen[column]}`);
        };
        for (let i = 0; i < menu.count; ++i) {
            const it = menu.itemAt(i);
            if (!it.text)
                continue;
            const icon = all(it, c => "isMask" in c && c.visible && c.source.toString() !== "" && !c.source.toString().startsWith("go-next") && !c.source.toString().startsWith("arrow-"))[0];
            const labels = all(it, c => "elide" in c && "text" in c && c.visible && c.text !== "").sort((a, b) => a.mapToItem(it, 0, 0).x - b.mapToItem(it, 0, 0).x);
            const left = labels[0].mapToItem(it, 0, 0).x;
            console.log(`menu columns ${name} | ${it.text} | icon ${icon ? icon.mapToItem(it, 0, 0).x : "-"} | text ${left}`);
            if (icon)
                same("icon", icon.mapToItem(it, 0, 0).x, it.text);
            else if (icons)
                wrong(`${name}: "${it.text}" has no icon`);
            same("text", left, it.text);
            if (it.shortcutText) {
                const key = labels[labels.length - 1];
                same("key", key.mapToItem(it, key.width, 0).x, it.text);
                if (left + labels[0].contentWidth > key.mapToItem(it, 0, 0).x)
                    wrong(`${name}: "${it.text}" runs into its key`);
            }
        }
    }

    Timer {
        interval: 700
        running: true
        repeat: true
        onTriggered: {
            if (check.step === 0) {
                check.shell.width = 760;
                check.shell.height = 480;
            } else if (check.step === 1) {
                check.panel = check.all(check.shell.contentItem, c => c.objectName === "hostsPanel")[0];
                for (let r = 0; r < check.panel.list.count; ++r)
                    if (check.panel.info(r).kind === "connection")
                        check.panel.openContextMenu(r, 10, 10);
            } else if (check.step === 2) {
                const m = check.panel.contextMenu;
                check.measure(m, "host", true);
                const bar = m.bar;
                const left = bar.mapToItem(m.contentItem, 0, 0).x;
                console.log(`menu columns bar: ${m.contentItem.height} of ${m.contentItem.contentHeight} shown, bar at ${left}, entries ${m.contentItem.width} wide`);
                if (m.contentItem.height >= m.contentItem.contentHeight)
                    check.wrong("the window does not cut the menu, nothing to check");
                if (!bar.visible || bar.width < 5 || bar.policy !== QQC2.ScrollBar.AlwaysOn || bar.contentItem.opacity < 0.9)
                    check.wrong("the menu is cut and shows no scroll bar");
                if (left + 0.6 < m.contentItem.width)
                    check.wrong("the scroll bar covers the entries");
                for (let i = 0; i < m.count; ++i)
                    if (m.menuAt(i) && m.menuAt(i).title === "Label") {
                        m.currentIndex = i;
                        m.menuAt(i).popup(m.itemAt(i), 20, 0);
                        check.sub = m.menuAt(i);
                    }
            } else {
                check.measure(check.sub, "label", false);
                const marks = check.all(check.sub.contentItem, c => c.objectName === "labelMark" && c.visible && c.width > 5);
                if (marks.length !== 4 || new Set(marks.map(c => c.color.toString())).size !== 4)
                    check.wrong("the label marks do not show their colours");
                Qt.exit(check.bad ? 3 : 0);
            }
            check.step++;
        }
    }

    property var sub: null

    Timer {
        interval: 30000
        running: true
        onTriggered: Qt.exit(4)
    }
}
