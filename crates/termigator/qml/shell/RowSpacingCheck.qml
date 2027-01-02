import QtQuick
import QtQuick.Controls as QQC2

// Offscreen check (tests/row_spacing_smoke.rs): in every list of the app, the selected (or current)
// row keeps its text, icons, marks and buttons at least 4 px inside the left and right edges of
// what is highlighted and inside it vertically, and none of them lies over another. Geometry is
// compared (for a text: where the letters are, not how wide its box is), at the usual and at the
// narrow width of each panel, with long names. Every violation is reported, then the check fails.
Item {
    id: check

    required property var shell
    property var panel: null
    property var win: null
    property var dlg: null
    property var view: null
    property var tabs: []
    property int step: 0
    property int waited: 0
    property int failures: 0
    property int measured: 0
    readonly property string longName: "a very long name that no row has room for, ever-so-long"
    readonly property real gap: 4

    // TERMIGATOR_ROW_SHOTS=<dir>: the host list, to look at.
    function shot(name) {
        const dir = Qt.application.arguments.find(a => a.startsWith("--row-shots="));
        if (dir)
            panel.grabToImage(image => image.saveToFile(dir.slice("--row-shots=".length) + "/" + name + ".png"));
    }

    function report(why) {
        failures++;
        console.error("termigator row spacing: " + why);
    }

    function find(name, item) {
        if (!item)
            return null;
        if (item.objectName === name)
            return item;
        for (const c of item.children) {
            const hit = find(name, c);
            if (hit)
                return hit;
        }
        return null;
    }

    function describe(item) {
        const t = item.text !== undefined && item.text !== "" ? " \"" + String(item.text).slice(0, 24) + "\"" : "";
        return String(item).split("(")[0].split("_QML")[0] + (item.objectName ? "#" + item.objectName : "") + t;
    }

    function isA(item, type) {
        return String(item).startsWith(type);
    }

    // What `item` draws: texts, icons, pictures, small marks, buttons and bars, in `row`'s coordinates.
    function leaves(item, row, bg, out) {
        if (!item.visible || item.opacity === 0)
            return out;
        if (item !== row && item !== bg) {
            // A rect, not the origin: a turned item (the tree's arrow) has its corner elsewhere.
            const at = item.mapToItem(row, Qt.rect(0, 0, item.width, item.height));
            let r = {
                x: at.x,
                y: at.y,
                w: at.width,
                h: at.height
            };
            const text = item.contentWidth !== undefined && item.horizontalAlignment !== undefined && item.lineCount !== undefined;
            const button = item.clicked !== undefined && item.down !== undefined;
            const picture = item.source !== undefined && (item.isMask !== undefined || item.fillMode !== undefined);
            const mark = isA(item, "QQuickRectangle") && item.children.length === 0 && item.width <= 16 && item.height <= 16 && (item.color.a > 0 || item.border.width > 0);
            const bar = item.indeterminate !== undefined;
            if (text) {
                if (item.text !== "") {
                    const w = Math.min(item.contentWidth, item.width);
                    const h = Math.min(item.contentHeight, item.height);
                    if (item.effectiveHorizontalAlignment === Text.AlignRight)
                        r.x += item.width - w;
                    else if (item.effectiveHorizontalAlignment === Text.AlignHCenter)
                        r.x += (item.width - w) / 2;
                    if (item.verticalAlignment === Text.AlignVCenter)
                        r.y += (item.height - h) / 2;
                    else if (item.verticalAlignment === Text.AlignBottom)
                        r.y += item.height - h;
                    r.w = w;
                    r.h = h;
                    out.push({
                        item: item,
                        r: r
                    });
                }
                return out;
            }
            if (button || picture || mark || bar) {
                if (r.w > 0 && r.h > 0)
                    out.push({
                        item: item,
                        r: r
                    });
                return out;
            }
        }
        for (const c of item.children)
            leaves(c, row, bg, out);
        return out;
    }

    function contains(a, b) {
        return b.x >= a.x - 0.5 && b.y >= a.y - 0.5 && b.x + b.w <= a.x + a.w + 0.5 && b.y + b.h <= a.y + a.h + 0.5;
    }

    function px(n) {
        return Math.round(n * 10) / 10;
    }

    // `bg`: the item that is highlighted (`row` itself for a row that paints its own colour).
    function measure(where, row, bg) {
        if (!row || !bg) {
            report(where + ": no row (" + row + ") or background (" + bg + ")");
            return;
        }
        const at = bg === row ? Qt.point(0, 0) : bg.mapToItem(row, 0, 0);
        const b = {
            x: at.x,
            y: at.y,
            w: bg.width,
            h: bg.height
        };
        const found = leaves(row, row, bg, []);
        if (found.length === 0)
            report(where + ": nothing to measure in the row");
        measured += found.length;
        for (const leaf of found) {
            const r = leaf.r;
            // Below the highlighted line: a row's own list of containers, measured by itself.
            if (r.y >= b.y + b.h)
                continue;
            // The tree's arrow in KDE's style: left of the highlight, clear of it.
            if (leaf.item.objectName === "folderArrow" && r.x + r.w <= b.x - gap)
                continue;
            const left = r.x - b.x, right = b.x + b.w - r.x - r.w;
            const top = r.y - b.y, bottom = b.y + b.h - r.y - r.h;
            if (left < gap - 0.1 || right < gap - 0.1 || top < -0.5 || bottom < -0.5)
                report(where + ": " + describe(leaf.item) + " left " + px(left) + " right " + px(right) + " top " + px(top) + " bottom " + px(bottom) + " (row " + px(b.w) + "x" + px(b.h) + ")");
        }
        for (let i = 0; i < found.length; ++i)
            for (let j = i + 1; j < found.length; ++j) {
                const a = found[i].r, c = found[j].r;
                const w = Math.min(a.x + a.w, c.x + c.w) - Math.max(a.x, c.x);
                const h = Math.min(a.y + a.h, c.y + c.h) - Math.max(a.y, c.y);
                // One inside the other is layering (a logo on its badge).
                if (w > 0.5 && h > 0.5 && !contains(a, c) && !contains(c, a))
                    report(where + ": " + describe(found[i].item) + " lies over " + describe(found[j].item) + " by " + px(w) + "x" + px(h));
            }
    }

    // ---- the places

    function hostRow(label) {
        for (let r = 0; r < panel.list.count; ++r)
            if (panel.hosts.row(r).label === label)
                return r;
        return -1;
    }

    function hostBackground(row) {
        return Array.from(row.children).find(c => isA(c, "QQuickRectangle") && c.y === 2 && c.height === row.bodyHeight - 4);
    }

    function measureHosts(width) {
        for (const [what, label] of [["folder", "prod"], ["host in a folder", "web " + longName], ["host", "desk " + longName]]) {
            const index = hostRow(label);
            panel.list.positionViewAtIndex(index, ListView.Contain);
            panel.setCurrent(index, true);
            panel.list.forceLayout();
            const row = panel.list.itemAtIndex(index);
            measure(width + " " + what + " (sidebar/HostRow.qml)", row, row ? hostBackground(row) : null);
            if (what === "host" && row && find("hostName", row).width < 30)
                report(width + " host: no room left for the name (" + px(find("hostName", row).width) + ")");
        }
    }

    function measureWorkload(width) {
        const row = panel.list.itemAtIndex(hostRow("desk " + longName));
        const workload = find("workloadRow", row);
        if (workload)
            workload.forceActiveFocus();
        measure(width + " container (sidebar/HostWorkloadRows.qml)", workload, workload ? workload.background : null);
    }

    function sidebarWidth(width) {
        for (let item = panel; item; item = item.parent)
            item.QQC2.SplitView.preferredWidth = width;
    }

    function measureListRow(where, list, index) {
        list.currentIndex = index;
        list.forceLayout();
        const row = list.itemAtIndex(index);
        measure(where, row, row ? row.background ?? row : null);
    }

    function measureFileRow(width, side, name) {
        const row = side.list.itemAtIndex(0);
        if (!row) {
            report(width + " " + name + ": no rows");
            return;
        }
        // The long file, after ".." in name order.
        let index = -1;
        for (let i = 0; i < side.list.count; ++i)
            if (side.list.itemAtIndex(i)?.name?.startsWith("a very long"))
                index = i;
        if (index < 0) {
            report(width + " " + name + ": the long file is not among " + side.list.count + " rows" + (side.currentDir ? " of " + side.currentDir() : ""));
            return;
        }
        // The FileList around the ListView.
        let rows = side.list;
        while (rows.selection === undefined)
            rows = rows.parent;
        rows.selection = [index];
        rows.currentRow = index;
        side.list.positionViewAtIndex(index, ListView.Contain);
        side.list.forceLayout();
        const item = side.list.itemAtIndex(index);
        measure(width + " " + name + " (files/FileList.qml)", item, item);
    }

    function measureTransfers(width) {
        const list = find("transfersList", view);
        const transfers = list.parent;
        if (list.count === 0)
            transfers.jobs.append({
                id: 1,
                label: "↑ " + longName,
                tooltip: "",
                jobState: "running",
                percent: 40,
                speed: "12.3 MB/s",
                stateText: "4.1 MB of 10.2 MB"
            });
        transfers.selection = [1];
        list.forceLayout();
        const row = list.itemAtIndex(0);
        measure(width + " transfer (files/TransfersView.qml)", row, row);
    }

    function tabButton(tab, item) {
        if (item.objectName === "tabButton" && item.tab === tab)
            return item;
        for (const c of Array.from(item.children).concat(item.item ? [item.item] : [])) {
            const hit = tabButton(tab, c);
            if (hit)
                return hit;
        }
        return null;
    }

    function measureTabs(width) {
        for (const tab of tabs) {
            const button = tabButton(tab, shell.panesArea.viewOf(tab));
            measure(width + " " + (button?.checked ? "active" : "inactive") + " tab (panes/PaneView.qml)", button, button?.background ?? null);
        }
    }

    function measureDialog(width, window, where, list) {
        const n = Math.min(list.count, 12);
        for (let i = 0; i < n; ++i)
            measureListRow(width + " " + where + " row " + i, list, i);
        if (n === 0)
            report(width + " " + where + ": an empty list");
    }

    // A window at its usual size, then as narrow as it allows.
    function dialogSteps(where, open, list) {
        return [() => {
                dlg = open();
            }, () => {
                if (!dlg || !dlg.visible || list(dlg).count === 0)
                    return false;
                measureDialog("usual", dlg, where, list(dlg));
                dlg.width = dlg.minimumWidth;
            }, () => {
                measureDialog("narrow", dlg, where, list(dlg));
                dlg.close();
            }];
    }

    readonly property var steps: [() => {
            panel = find("hostsPanel", shell.contentItem);
            const area = shell.panesArea;
            if (!panel || !area)
                return false;
            // A host with containers, as sidebar/SidebarSmoke.qml sets one up (no session).
            const conn = JSON.parse(panel.hosts.entryJson("connection", 1));
            const tab = area.tabComponent.createObject(area, {tabId: -2, title: "Desk", embedded: false, live: true, conn: conn});
            tab.session = {core: {refreshWorkloads: () => true}};
            tab.workloadHost = "test-host";
            area.tabList = area.tabList.concat([tab]);
            panel.workloadDiscovery.sync();
            tab.workloadResult = {ticket: 1, issues: [], rows: [{id: "0123456789ab", name: longName, runtime: "docker", state: "running", status: "Up 3 days", available: true}]};
            panel.workloadDiscovery.sync();
            panel.setCurrent(hostRow("prod"), true);
        }, () => {
            if (hostRow("web " + longName) < 0)
                panel.toggle(hostRow("prod"));
        }, () => {
            measureHosts("usual");
        }, () => {
            const row = panel.list.itemAtIndex(hostRow("desk " + longName));
            if (!find("workloadRow", row))
                return false;
            measureWorkload("usual");
            shot("hosts-container");
        }, () => {
            // A step later: the grab is taken with the next frame.
            sidebarWidth(0);
        }, () => {
            measureHosts("narrow");
        }, () => {
            measureWorkload("narrow");
            shot("hosts-narrow");
        }, () => {
            sidebarWidth(280);
            const area = shell.panesArea;
            area.tabList = [];
            // Windows: not the default shell, which may be WSL with a home of its own.
            const local = Qt.platform.os === "windows" ? "cmd.exe" : "";
            shell.newLocalShell(local);
            shell.newLocalShell(local);
        }, () => {
            const list = shell.panesArea.tabList;
            if (list.length < 2 || !tabButton(list[1], shell.panesArea.viewOf(list[1])))
                return false;
            list[0].title = longName;
            list[1].title = longName;
            tabs = [list[0], list[1]];
        }, () => {
            measureTabs("usual");
            shell.width = shell.minimumWidth;
        }, () => {
            measureTabs("narrow");
            shell.width = 1100;
            shell.shellActions.actions["file.new_commander_tab"].trigger();
        }, () => {
            view = find("commanderView", shell.contentItem);
            const left = find("commanderLeft", view), right = find("commanderRight", view);
            if (!left || left.list.count < 2 || !right || right.list.count < 1 || left.files.busy)
                return false;
            right.goTo(left.files.localDir());
        }, () => {
            const right = find("commanderRight", view);
            if (right.files.busy || right.list.count < 2)
                return false;
            measureFileRow("usual", find("commanderLeft", view), "Commander left");
            measureFileRow("usual", right, "Commander right");
            measureTransfers("usual");
            shell.width = shell.minimumWidth;
        }, () => {
            measureFileRow("narrow", find("commanderLeft", view), "Commander left");
            measureFileRow("narrow", find("commanderRight", view), "Commander right");
            measureTransfers("narrow");
            shell.width = 1100;
            // The Files panel beside the local shell.
            shell.panesArea.select(shell.panesArea.viewOf(tabs[0]), 0);
            shell.sideTabBar.currentIndex = 1;
        }, () => {
            const files = find("filesPanel", shell.contentItem);
            if (!files || !files.local || files.local.model < 2)
                return false;
            measureFileRow("usual", files.local, "Files");
            sidebarWidth(0);
            for (let item = files; item; item = item.parent)
                item.QQC2.SplitView.preferredWidth = 0;
        }, () => {
            measureFileRow("narrow", find("filesPanel", shell.contentItem).local, "Files");
            sidebarWidth(280);
            shell.sideTabBar.currentIndex = 0;
            shell.panesArea.picker.open();
        }, () => {
            const picker = shell.panesArea.picker;
            if (!picker.opened || picker.list.count === 0)
                return false;
            measureDialog("usual", picker, "connection picker (panes/ConnectionPicker.qml)", picker.list);
            picker.width = 320;
        }, () => {
            const picker = shell.panesArea.picker;
            picker.list.forceLayout();
            if (check.waited < 3)
                return false;
            measureDialog("narrow", picker, "connection picker (panes/ConnectionPicker.qml)", picker.list);
            picker.close();
        }]
        .concat(dialogSteps("settings pages (preferences/PreferencesDialog.qml)", () => {
                shell.shellActions.actions["settings.configure"].trigger();
                return shell.preferencesDialog;
            }, d => d.pageList))
        .concat(dialogSteps("shortcuts (shell/ShortcutsDialog.qml)", () => {
                shell.shellActions.actions["settings.shortcuts"].trigger();
                return shell.shortcutsWindow;
            }, d => d.list))
        .concat(dialogSteps("tunnels (tools/TunnelsDialog.qml)", () => {
                shell.shellActions.actions["tools.tunnels"].trigger();
                return shell.tools.tunnelsWindow;
            }, d => d.list))
        .concat(dialogSteps("snippets (tools/SnippetsDialog.qml)", () => shell.tools.manageSnippets(), d => d.list))
        .concat(dialogSteps("credentials (vault/CredentialsDialog.qml)", () => shell.vaultHost.openCredentials(), d => d.list))
        .concat(dialogSteps("SSH keys (vault/SshKeysDialog.qml)", () => shell.vaultHost.openSshKeys(), d => d.table))

    Timer {
        interval: 150
        repeat: true
        running: check.step < check.steps.length
        onTriggered: {
            try {
                if (check.steps[check.step]() === false) {
                    if (++check.waited < 50)
                        return;
                    check.report("step " + check.step + " timed out");
                }
            } catch (e) {
                check.report("step " + check.step + " threw: " + e + " (line " + e.lineNumber + ")");
            }
            check.waited = 0;
            if (++check.step === check.steps.length) {
                console.info("termigator row spacing: done, " + check.measured + " things measured");
                Qt.exit(check.failures === 0 ? 0 : 1);
            }
        }
    }
}
