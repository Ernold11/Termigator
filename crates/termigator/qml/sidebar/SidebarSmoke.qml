import QtQuick
import QtQuick.Dialogs
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import Termigator.Look
import Termigator.Terminal.Probe

// Offscreen check of the host list (tests/sidebar_smoke.rs): rows, status, search, keys, the
// context menus' texts and order, null hooks, hooks stubbed like the panes and editors would set them, editor
// validation, copy, duplicate, move, drop, the probe dialog; saves a grab and quits with 0
// (1 after a console.error). A step returning false is retried (up to 10 s).
Item {
    id: check

    required property var shell
    property int step: 0
    property int waited: 0
    property var panel: null
    property real fullHeight: 0
    property real listY: 0
    property var opened: []
    property var inner: []
    property var shells: []
    property var editor: null
    property var bulkCall: null
    property var loopProbe: null
    // The "Test connection" window opened last.
    property var probe: null

    function toolsHost() {
        return Array.from(shell.contentItem.children).find(c => "lastNotice" in c);
    }

    function findText(item, text) {
        if (item.text === text && "click" in item)
            return item;
        for (const c of item.children) {
            const hit = findText(c, text);
            if (hit)
                return hit;
        }
        return null;
    }

    TextEdit {
        id: clipboard

        visible: false
    }

    function fail(reason) {
        console.error("termigator sidebar smoke: FAILED at step " + step + ": " + reason);
        Qt.exit(1);
    }

    function expect(ok, what) {
        if (!ok)
            fail(what);
        return ok;
    }

    function find(name, item, text) {
        if (item.objectName === name && (text === undefined || item.text === text))
            return item;
        for (const child of item.children) {
            const hit = find(name, child, text);
            if (hit)
                return hit;
        }
        return null;
    }

    function press(key, modifiers, text) {
        Probe.key(shell, key, modifiers || Qt.NoModifier, text || "");
    }

    function type(text) {
        for (const ch of text)
            press(ch.toUpperCase().charCodeAt(0), Qt.NoModifier, ch);
    }

    function rows() {
        const out = [];
        for (let r = 0; r < panel.list.count; ++r)
            out.push(panel.hosts.row(r).label);
        return out.join(",");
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

    function rowPoint(label) {
        const row = panel.list.itemAtIndex(rowOf(label));
        return row.mapToItem(null, row.width / 2, row.bodyHeight / 2);
    }

    function clickRow(label, modifiers) {
        const p = rowPoint(label);
        Probe.click(shell, p.x, p.y, Qt.LeftButton, 1, modifiers);
    }

    function rowOf(label) {
        for (let r = 0; r < panel.list.count; ++r)
            if (panel.hosts.row(r).label === label)
                return r;
        return -1;
    }

    // "text" per item, "-" per separator, "Title>" per submenu, "!" before a disabled entry.
    function menuTexts(menu) {
        const out = [];
        for (let i = 0; i < menu.count; ++i) {
            const it = menu.itemAt(i);
            if (it.subMenu)
                out.push(it.subMenu.title + ">");
            else if (it.text === undefined)
                out.push("-");
            else
                out.push((it.enabled ? "" : "!") + it.text);
        }
        return out.join("|");
    }

    function menuAt(row) {
        const m = panel.buildContextMenu(row);
        const t = menuTexts(m);
        m.destroy();
        return t;
    }

    function submenu(menu, title) {
        for (let i = 0; i < menu.count; ++i) {
            const sub = menu.menuAt(i);
            if (sub?.title === title)
                return sub;
        }
        return null;
    }

    // The connections in the shared config, in order.
    function conns() {
        const out = [];
        for (let i = 0; ; ++i) {
            const json = panel.hosts.entryJson("connection", i);
            if (json === "")
                return out;
            out.push(JSON.parse(json));
        }
    }

    function groupOf(label) {
        const c = conns().find(e => e.label === label);
        return c && c.group ? c.group : "";
    }

    // Top-level folders, in the order shown.
    function topFolders() {
        const out = [];
        for (let r = 0; r < panel.list.count; ++r) {
            const i = panel.hosts.row(r);
            if (i.kind === "group" && i.depth === 0)
                out.push(i.label);
        }
        return out.join(",");
    }

    function entries() {
        return conns().map(c => c.label).join(",");
    }

    readonly property var steps: [
        // The panel in the Hosts tab, the rows of the collapsed tree, the status bar summary.
        () => {
            panel = find("hostsPanel", shell.contentItem);
            if (!expect(panel !== null, "no hosts panel"))
                return;
            expect(rows() === "prod,desk,broken,top", "rows " + rows());
            expect(panel.hosts.status === "5 entries · 2 folder(s)", "status " + panel.hosts.status);
            expect(shell.listSummary === panel.hosts.status, "summary " + shell.listSummary);
            const top = panel.list.itemAtIndex(rowOf("top"));
            expect(top.badge === (Qt.platform.os === "windows" ? "" : "ext") && top.subtitle === "htop", "favorite row " + top.badge + " " + top.subtitle);
            const broken = panel.list.itemAtIndex(rowOf("broken"));
            expect(broken.error && broken.iconName === "dialog-warning", "error row");
            expect(broken.tooltip.endsWith("SSH gateway 'gone' is not a saved SSH entry."), broken.tooltip);
            const desk = panel.list.itemAtIndex(rowOf("desk"));
            expect(desk.badge === "rdp" && desk.subtitle === "u@10.0.0.7", "rdp row " + desk.badge + " " + desk.subtitle);
            expect(panel.list.itemAtIndex(0).badge === "2", "folder count chip");
            shell.requestActivate();
        },
        () => {
            const area = shell.panesArea;
            if (!area || !shell.active)
                return false;
            const index = rowOf("desk");
            const row = panel.list.itemAtIndex(index);
            const dot = find("sessionMark", row);
            const otherMark = find("sessionMark", panel.list.itemAtIndex(rowOf("broken")));
            const labelMark = find("envMark", row);
            const textLeft = row.textLeft;
            const desk = conns().find(c => c.label === "desk");
            if (!expect(dot && !dot.visible, "no session dot before opening a tab"))
                return;
            // Exercise the session registry without creating tab bars in the offscreen style.
            const existing = area.tabList;
            const other = area.tabComponent.createObject(area, {tabId: -1, title: "Other route", embedded: false, live: true,
                conn: Object.assign({}, desk, {ssh_gateway: "another-route"})});
            area.tabList = existing.concat([other]);
            expect(!row.sessionOpen, "another route marked the saved host");
            const first = area.tabComponent.createObject(area, {tabId: -2, title: "Desk", embedded: false, live: true, conn: desk});
            const second = area.tabComponent.createObject(area, {tabId: -3, title: "Desk again", embedded: false, live: true, conn: desk});
            const discovery = panel.workloadDiscovery;
            const key = "test-host";
            let firstQueries = 0;
            let secondQueries = 0;
            first.session = {core: {refreshWorkloads: () => { ++firstQueries; return true; }}};
            second.session = {core: {refreshWorkloads: () => { ++secondQueries; return true; }}};
            first.workloadHost = key;
            area.tabList = existing.concat([other, first]);
            discovery.sync();
            expect(firstQueries === 1, "login did not request the workload list");
            second.workloadHost = key;
            area.tabList = existing.concat([other, first, second]);
            discovery.sync();
            expect(firstQueries === 1 && secondQueries === 0, "a second tab repeated the host query");
            expect(dot.visible, "running tabs did not mark the host");

            const rows = [
                {id: "0123456789ab", name: "test-web", runtime: "docker", state: "running", status: "Up 3 days", available: true},
                {id: "0123456789ac", name: "test-zoo", runtime: "docker", state: "running", status: "Up 6 seconds", available: true},
                {id: "0123456789ad", name: "test-app", runtime: "podman", state: "running", status: "Up 4 seconds (healthy)", available: true},
                {id: "0123456789ae", name: "test-stopped", runtime: "podman", state: "stopped", status: "Exited (137) Less than a second ago", available: false},
                {vmid: 101, name: "test-lxc", node: "pve-test", kind: "lxc", state: "running", status: "running", available: true},
                {vmid: 102, name: "test-vm", node: "pve-test", kind: "qemu", state: "busy", status: "paused", available: false},
            ];
            // One for each of thousands of hosts makes the list slow and large.
            expect(!find("workloadToggle", row), "a host without containers has their button");
            expect(!find("renameField", row), "a row keeps a name field nobody uses");
            first.workloadResult = {ticket: 1, rows, issues: []};
            discovery.sync();
            const toggle = find("workloadToggle", row);
            expect(toggle.visible && row.workloadsExpanded && toggle.text === "4 / 6", "missing default expansion or count");
            for (const group of ["Docker", "Podman", "Proxmox VE"])
                expect(!!find("workloadGroup", row, group), "missing heading " + group);
            const web = find("workloadRow", row, "test-web");
            const zoo = find("workloadRow", row, "test-zoo");
            const vm = find("workloadRow", row, "test-vm");
            const stopped = find("workloadRow", row, "test-stopped");
            if (!expect(web && zoo && vm && stopped, "missing workload rows"))
                return;
            const mark = find("workloadMark", web);
            const busy = find("workloadMark", vm);
            const hollow = find("workloadMark", stopped);
            expect(mark.color === dot.color && busy.color === row.markColor(Kirigami.Theme.neutralTextColor)
                && hollow.color.a === 0 && hollow.border.width === 1, "incorrect workload marks");
            expect(mark.mapToItem(row, 0, 0).x === dot.x, "workload status not in the session column");
            const edge = web.background.mapToItem(row, web.background.width, 0).x;
            expect(edge === row.width - 3 && edge - mark.mapToItem(row, mark.width, 0).x >= 6, "the selection touches the workload mark: " + edge + " of " + row.width);
            expect(web.Accessible.name.includes("Up 3 days") && stopped.Accessible.name.includes("Stopped"), "workload status not accessible");

            panel.setCurrent(index, true);
            panel.list.forceActiveFocus();
            press(Qt.Key_Right);
            expect(web.activeFocus, "Right did not enter the workload group");
            press(Qt.Key_Down);
            expect(zoo.activeFocus, "Down did not move to the next workload");
            press(Qt.Key_Up);
            expect(web.activeFocus, "Up did not move to the previous workload");
            let requested = false;
            const onRequested = () => requested = true;
            row.workloadRequested.connect(onRequested);
            stopped.doubleClicked();
            row.workloadRequested.disconnect(onRequested);
            expect(!requested, "double-click requested a shell for a stopped container");
            press(Qt.Key_Menu);
            const menu = web.contextMenu;
            expect(menu.visible && menuTexts(menu) === "Open Shell|Show Logs|Copy Name|Copy ID|Refresh", "workload menu not opened");
            first.workloadResult = {ticket: 2, rows: rows.map(r => Object.assign({}, r)), issues: []};
            discovery.sync();
            expect(find("workloadRow", row, "test-web") === web && web.contextMenu === menu && menu.visible,
                "unchanged response rebuilt a workload row or menu");
            const updated = rows.map(r => r.name === "test-web"
                ? Object.assign({}, r, {state: "bad", status: "Exited (1) 6 seconds ago", available: false}) : r);
            first.workloadResult = {ticket: 3, rows: updated, issues: []};
            discovery.sync();
            expect(mark.color === row.markColor(Kirigami.Theme.negativeTextColor) && mark.border.color === row.selectedInk
                && menu.visible && menu.itemAt(0).text === "Open Shell (Not running)" && !menu.itemAt(0).enabled
                && menu.itemAt(1).enabled,
                "state change lost the menu or did not update its action and mark");
            first.workloadResult = {ticket: 4, rows: updated.map(r => r.name === "test-web"
                ? Object.assign({}, r, {state: "stopped"}) : r), issues: []};
            discovery.sync();
            web.parent.forceLayout();
            gc();
            expect(find("workloadRow", row, "test-web") === web && menu.visible,
                "moving the stopped row lost its item or menu");
            expect(web.y > zoo.y, "stopped workload was not sorted last");
            menu.itemAt(2).click();
            clipboard.paste();
            expect(clipboard.text === "test-web", "Copy Name did not copy the container's name");
            menu.close();
            stopped.showMenu();
            expect(menuTexts(stopped.contextMenu) === "!Open Shell (Stopped)|Show Logs|Copy Name|Copy ID|Refresh", "stopped workload menu");
            stopped.contextMenu.close();
            vm.showMenu();
            expect(!menuTexts(vm.contextMenu).includes("Show Logs"), "Proxmox console offered container logs");
            vm.contextMenu.close();
            const partial = discovery.merge({
                rows: [
                    {id: "pve:100", runtime: "proxmox", name: "old"},
                    {kind: "lxc", node: "node", vmid: 101, name: "old without id"},
                    {kind: "qemu", node: "node", vmid: 101, name: "still missing"},
                    {kind: "qemu", node: "node", vmid: 101, name: "duplicate"},
                    {id: "docker:gone", runtime: "docker", name: "gone"}
                ]
            }, {
                rows: [
                    {id: "pve:100", runtime: "proxmox", name: "fresh"},
                    {kind: "lxc", node: "node", vmid: 101, name: "fresh without id"},
                    {id: "docker:new", runtime: "docker", name: "new"}
                ],
                issues: [{source: "proxmox", code: "truncated"}]
            });
            expect(partial.stale && partial.rows.map(r => r.name).join("|") === "fresh|fresh without id|new|still missing",
                "partial workload refresh did not keep fresh rows and only missing old rows");
            first.workloadResult = {ticket: 5, rows: [], issues: [{source: "", code: "failed"}]};
            discovery.sync();
            expect(row.workloadInfo.stale && row.workloads.length === 6 && find("workloadIssues", row).text.includes("out of date"),
                "failed refresh cleared or failed to flag the previous list");
            first.workloadResult = {ticket: 6, rows: [], issues: [{source: "", code: "no_connection"}]};
            discovery.sync();
            expect(row.workloads.length === 6 && find("workloadIssues", row).text === qsTr("Workload list is out of date"),
                "a missing connection was not told apart from a failed refresh");
            shell.sidebarVisible = false;
            discovery.refreshVisible();
            expect(firstQueries === 1, "a hidden sidebar polled");
            shell.sidebarVisible = true;
            toggle.clicked();
            expect(!row.workloadsExpanded && !find("workloadRow", row), "collapse did not hide workloads");
            discovery.refreshVisible();
            expect(firstQueries === 1, "collapsed host polled");
            toggle.clicked();
            expect(row.workloadsExpanded && firstQueries === 2, "expansion did not refresh");
            row.workloadsRefresh();
            expect(firstQueries === 3, "manual refresh did not use the existing tab");
            discovery.refreshVisible();
            expect(firstQueries === 4 && secondQueries === 0, "visible expanded host did not poll once");

            expect(dot.x === otherMark.x, "host status marks are not in the same column");
            expect(row.textLeft === textLeft, "the session dot moved the host name");
            expect(Math.abs(dot.y + dot.height / 2 - labelMark.y - labelMark.height / 2) <= 0.5,
                "the session dot and the label mark are not vertically aligned");
            first.live = false;
            first.workloadResult = {ticket: 6, rows: [], issues: []};
            discovery.sync();
            expect(dot.visible && secondQueries === 1 && row.workloads.length === 6,
                "closing the first tab accepted a late result or did not hand off refresh");
            area.tabList = existing.concat([other, first]);
            discovery.sync();
            expect(!dot.visible, "the ended tab kept the dot after the last live tab closed");
            expect(row.workloads.length === 0, "ended session kept its workloads in the host list");
            first.transportLost = true;
            expect(dot.visible && row.sessionLost && !row.sessionOpen, "lost connection did not show a status");
            first.transportLost = false;
            expect(!dot.visible, "a mark without a lost or failed connection");
            first.connectionFailed = true;
            expect(dot.visible && row.sessionLost, "a failed first connection did not mark the host");
            first.workload = {name: "x"};
            expect(!dot.visible, "a container's exit code marked the host");
            first.workload = null;
            second.workloadHost = "large-host";
            area.tabList = existing.concat([other, first, second]);
            discovery.sync();
            second.workloadResult = {ticket: 7, rows: Array.from({length: 9}, (_, i) =>
                Object.assign({}, rows[0], {id: "0123456789b" + i, name: "workload-" + i})), issues: []};
            discovery.sync();
            expect(row.sessionOpen && !row.sessionLost, "lost connection took precedence over a live tab");
            expect(row.workloads.length === 9 && !row.workloadsExpanded && find("workloadToggle", row).text === "9 / 9",
                "large workload list did not start collapsed");
            area.tabList = existing.concat([other, first]);
            discovery.sync();
            first.closingByUser = true;
            expect(!dot.visible, "a closed tab left a disconnect marker");
            expect(panel.list.itemAtIndex(index) === row, "session changes reset the host list");

            const unsigned = "Containers are listed once a terminal on this host is signed in";
            const missing = "Containers are listed over the resource footer's connection.";
            const ssh = conns().find(c => c.label === "web");
            const sshTab = area.tabComponent.createObject(area, {tabId: -4, title: "SSH",
                embedded: false, live: true, conn: ssh});
            area.tabList = existing.concat([sshTab]);
            const sshIndex = panel.hosts.openHostIndices(JSON.stringify([ssh]))[0];
            expect(panel.openHostIndices.includes(sshIndex) && !discovery.hostKeys[sshIndex],
                "live SSH host should be known independently of the footer");
            const prodRow = rowOf("prod");
            panel.toggle(prodRow);
            expect(menuAt(rowOf("web")).includes("Refresh containers"), "live SSH host without a footer has no Refresh");
            expect(!menuAt(rowOf("desk")).includes("Refresh containers"), "non-SSH host offered Refresh");
            panel.toggle(prodRow);
            panel.refreshWorkloads(sshIndex);
            expect(panel.messageBox.visible && panel.messageBox.text.startsWith(unsigned), "no host key was silent");
            panel.messageBox.close();

            const sshKey = "ssh-test";
            sshTab.workloadHost = sshKey;
            let accepted = false;
            sshTab.session = {core: {refreshWorkloads: () => accepted}};
            panel.refreshWorkloads(sshIndex);
            expect(panel.messageBox.visible && panel.messageBox.text.startsWith(unsigned), "refused refresh was silent");
            panel.messageBox.close();
            accepted = true;
            const response = (ticket, issues) => {
                sshTab.workloadResult = {ticket, rows: [], issues};
                discovery.sync();
            };
            const noConnection = [{source: "", code: "no_connection"}];
            response(8, noConnection);
            expect(!panel.messageBox.visible, "automatic refresh displayed a message");
            panel.refreshWorkloads(sshIndex);
            expect(!panel.messageBox.visible, "an outstanding request displayed a message");
            response(9, noConnection);
            expect(panel.messageBox.visible && panel.messageBox.text.startsWith(missing), "no_connection reply was silent");
            panel.messageBox.close();
            panel.refreshWorkloads(sshIndex);
            response(10, []);
            expect(panel.messageBox.visible && panel.messageBox.text === "No containers or virtual machines found on this host.",
                "empty reply was silent");
            panel.messageBox.close();
            for (const [status, state] of [["Paused", "busy"], ["Dead", "bad"]]) {
                sshTab.workloadResult = {ticket: sshTab.workloadResult.ticket + 1,
                    rows: [Object.assign({}, rows[0], {status, state, available: false})], issues: []};
                discovery.sync();
                panel.toggle(prodRow);
                const guest = find("workloadRow", panel.list.itemAtIndex(rowOf("web")), "test-web");
                if (!expect(!!guest, "missing " + status + " container row"))
                    return;
                guest.showMenu();
                expect(!guest.contextMenu.itemAt(0).enabled && guest.contextMenu.itemAt(1).enabled,
                    status + " should allow logs but not shell");
                guest.contextMenu.close();
                panel.toggle(prodRow);
            }
            // The search finds a container, also in a list the user collapsed.
            area.tabList = existing.concat([first]);
            first.closingByUser = false;
            first.live = true;
            first.workloadHost = key;
            first.workloadResult = {ticket: 20, rows, issues: []};
            discovery.sync();
            discovery.setExpanded(key, false);
            panel.search.text = "test-Z";
            panel.list.forceLayout();
            const found = panel.list.itemAtIndex(rowOf("desk"));
            expect(rowOf("broken") < 0 && found && found.workloadsExpanded && found.workloads.map(w => w.name).join() === "test-zoo",
                "the search did not find the container: " + rowOf("desk") + " " + found?.workloads.map(w => w.name));
            const shortStatus = find("workloadRow", found, "test-zoo");
            expect(!!shortStatus && !find("workloadRow", found, "test-web"), "rows beside the found container");
            panel.search.text = "";
            panel.list.forceLayout();
            const kept = panel.list.itemAtIndex(rowOf("desk"));
            expect(!kept.workloadsExpanded && kept.workloads.length === 6, "the search changed the collapsed list");
            discovery.choices = Object.create(null);
            area.tabList = existing;
            sshTab.destroy();
            second.destroy();
            first.destroy();
            other.destroy();
            panel.setCurrent(-1, true);
            panel.list.forceActiveFocus();
        },
        // Settings → Appearance: the list is one line per host by default, two when asked for.
        () => {
            const desk = panel.list.itemAtIndex(rowOf("desk"));
            expect(!panel.detailed && desk.compact && !desk.showSubtitle && !desk.chipShown, "not compact by default");
            const compactHeight = desk.implicitHeight;
            expect(compactHeight > 0 && compactHeight < (Look.styled ? 36 : 30), "compact row height " + compactHeight);
            panel.detailed = true;
            expect(!desk.compact && desk.showSubtitle && desk.implicitHeight >= 36, "detailed row " + desk.implicitHeight);
            expect(desk.implicitHeight > compactHeight + 8, "detailed not taller: " + desk.implicitHeight + " vs " + compactHeight);
            panel.detailed = false;
            expect(desk.compact && desk.implicitHeight === compactHeight, "compact again " + desk.implicitHeight);
        },
        // A refresh that changes nothing keeps the rows (no model reset: the delegates, the scroll
        // position and the selection stay); the pointer over a row marks it hovered.
        () => {
            let resets = 0;
            const count = () => resets++;
            panel.hosts.modelReset.connect(count);
            panel.hosts.refresh();
            panel.hosts.modelReset.disconnect(count);
            expect(resets === 0, "an unchanged refresh reset the model " + resets + " times");
            const desk = panel.list.itemAtIndex(rowOf("desk"));
            const at = desk.mapToItem(null, desk.width / 2, desk.height / 2);
            Probe.move(shell, at.x - 40, at.y, at.x, at.y, 4);
        },
        () => {
            const desk = panel.list.itemAtIndex(rowOf("desk"));
            if (!desk.hovered)
                return false;
            const other = panel.list.itemAtIndex(rowOf("prod"));
            const at = other.mapToItem(null, other.width / 2, other.height / 2);
            Probe.move(shell, at.x, at.y, at.x, at.y, 1);
        },
        () => {
            const desk = panel.list.itemAtIndex(rowOf("desk"));
            if (desk.hovered)
                return false;
            expect(panel.list.itemAtIndex(rowOf("prod")).hovered, "the row under the pointer is not hovered");
        },
        // Keys: the list has focus; Down, Right expands, Enter toggles a folder too.
        () => {
            panel.list.forceActiveFocus();
            press(Qt.Key_Down);
            press(Qt.Key_Right);
        },
        () => {
            expect(panel.currentRow === 0 && rows() === "prod,db,web,desk,broken,top", "expanded " + rows());
            const db = panel.list.itemAtIndex(1);
            expect(db.kind === "group" && db.depth === 1, "subfolder row");
            const web = panel.list.itemAtIndex(rowOf("web"));
            expect(web.distroColor === "#E95420" && web.subtitle === "admin@10.0.0.5", "distro row " + web.distroColor + " " + web.subtitle);
            // The environment's bar and the tooltip line; desk has none.
            const mark = findByName("envMark", web);
            const badge = findByName("distroBadge", web);
            expect(web.environment === "production" && mark.visible && web.tooltip.indexOf("Label: Production") >= 0, "environment row " + web.environment);
            expect(badge.x - (mark.x + mark.width) >= 5, "the distro badge is too close to the label mark");
            expect(web.flat || mark.height > badge.height, "the label bar is shorter than the distro badge");
            const wm = menuAt(rowOf("web"));
            expect(wm === "Connect / Run|Open files (SFTP)|Open in Commander|Transfer>|-|Test connection…|Network tools>|Copy>|-|Edit…|Rename|Label>|Set icon>|Organize>|-|Delete…", "ssh host menu " + wm);
            expect(panel.list.itemAtIndex(rowOf("desk")).environment === "", "desk environment");
            // A folder's environment goes to everything inside without its own.
            const db0 = JSON.parse(panel.hosts.openJson("connection", 1));
            expect(db0.environment === undefined, "db has no environment yet " + JSON.stringify(db0));
            panel.finish(panel.hosts.setGroupEnvironment("prod", "staging"));
            const dbRow = panel.list.itemAtIndex(rowOf("db"));
            expect(dbRow.environment === "staging" && panel.list.itemAtIndex(rowOf("prod")).environment === "staging", "inherited " + dbRow.environment);
            expect(panel.list.itemAtIndex(rowOf("web")).environment === "production", "own environment wins");
            expect(JSON.parse(panel.hosts.openJson("connection", 1)).environment === "staging" && JSON.parse(panel.hosts.entryJson("connection", 1)).environment === undefined, "opened with the folder's, stored without");
            expect(panel.hosts.groupEnvironment("prod/db").from === "prod", "inherited from");
            panel.finish(panel.hosts.setGroupEnvironment("prod", ""));
            expect(panel.list.itemAtIndex(rowOf("db")).environment === "", "cleared");
            // An entry's own category wins over the folder's; the row gets its name and colour.
            const deskIndex = conns().findIndex(c => c.label === "desk");
            panel.finish(panel.hosts.setEntryEnvironment("connection", deskIndex, "development"));
            const deskRow = panel.list.itemAtIndex(rowOf("desk"));
            expect(deskRow.environment === "development" && deskRow.environmentName === "Development" && deskRow.environmentColor === "#27ae60", "entry environment " + deskRow.environment + " " + deskRow.environmentName + " " + deskRow.environmentColor);
            expect(deskRow.tooltip.indexOf("Label: Development") >= 0, "entry environment tooltip " + deskRow.tooltip);
            panel.finish(panel.hosts.setEntryEnvironment("connection", deskIndex, ""));
            expect(panel.list.itemAtIndex(rowOf("desk")).environment === "", "entry environment cleared");
            panel.setCurrent(0, true); // the rebuilds above dropped the current row
            panel.list.forceActiveFocus();
            press(Qt.Key_Return);
        },
        () => {
            expect(rows() === "prod,desk,broken,top", "Enter on a folder " + rows());
            expect(panel.currentRow === 0, "current kept " + panel.currentRow);
        },
        // Hooks are null: Enter on an entry and the menus' hook entries do nothing / are disabled.
        () => {
            // The merged areas (panes, editors, Files) set these at startup.
            shell.openConnection = null;
            shell.openInner = null;
            shell.newLocalShell = null;
            shell.openFilesTab = null;
            shell.openCommanderTab = null;
            shell.openEditor = null;
            shell.openBulkEdit = null;
            panel.setCurrent(rowOf("desk"), true);
            press(Qt.Key_Return);
            const m = menuAt(rowOf("desk"));
            expect(m === "!Connect / Run|Test connection…|Network tools>|Copy>|-|!Edit…|Rename|Label>|Set icon>|Organize>|-|Delete…", "rdp menu " + m);
        },
        // The menus of the list context menu: texts and order.
        () => {
            // Hints such as " (no telnet client)" depend on the machine, not on the menu.
            const empty = menuAt(-1).replace(/ \([^)]*\)/g, "");
            expect(empty === "!Add SSH connection…|!Add RDP connection…|!Add VNC connection…|!Add Telnet connection…|!Add serial connection…|!Add favorite command…|-|New folder…|!Paste|-|Sort>", "empty menu " + empty);
            const folder = panel.buildContextMenu(0);
            expect(menuTexts(folder) === "Expand|-|!Add SSH connection here…|Add other here>|New subfolder…|-|Rename folder|Label>|Organize>|-|Delete folder…", "folder menu " + menuTexts(folder));
            const other = menuTexts(submenu(folder, "Add other here")).replace(/ \([^)]*\)/g, "");
            expect(other === "!Add RDP connection here…|!Add VNC connection here…|!Add Telnet connection here…|!Add serial connection here…|!Add favorite command here…", "folder add menu " + other);
            const folderOrg = menuTexts(submenu(folder, "Organize"));
            expect(folderOrg === "Move folder to…|-|Cut folder|Copy folder|!Paste into folder|-|Move up|Move down|-|Sort list: manual|Sort list: A–Z|Sort list: Z–A", "folder organize menu " + folderOrg);
            folder.destroy();
            const fav = menuAt(rowOf("top"));
            expect(fav === "!Connect / Run|-|!Edit…|Rename|Organize>|-|Delete…", "favorite menu " + fav);
            const m = panel.buildContextMenu(rowOf("desk"));
            const net = submenu(m, "Network tools");
            expect(menuTexts(net) === "!Ping|!Trace route|!DNS lookup|!Check port|!Scan common ports", "network tools " + menuTexts(net));
            const copy = menuTexts(submenu(m, "Copy"));
            expect(copy === "RDP command|Address", "copy menu " + copy);
            const org = menuTexts(submenu(m, "Organize"));
            expect(org === "Pin to top|Duplicate entry|Move to folder…|-|Cut entry|Copy entry|!Paste entry|-|Move up|Move down|-|Sort list: manual|Sort list: A–Z|Sort list: Z–A", "entry organize menu " + org);
            const env = submenu(m, "Label");
            expect(env !== null, "entry environment menu missing");
            expect(menuTexts(env) === "Inherit from folder (none)|Production|Staging|Test|Development", "entry environment menu " + menuTexts(env));
            const envColors = ["#da4453", "#f67400", "#9b59b6", "#27ae60"];
            for (let i = 0; i < envColors.length; ++i) {
                const mark = find("labelMark", env.itemAt(i + 1).contentItem);
                expect(mark && String(mark.color).toLowerCase() === envColors[i], "environment dot " + i + " " + mark?.color);
            }
            m.destroy();
            clickRow("broken", Qt.NoModifier);
            clickRow("prod", Qt.ShiftModifier);
            expect(panel.selection.join() === [rowOf("prod"), rowOf("desk"), rowOf("broken")].join() && panel.currentRow === rowOf("prod"),
                "Shift-click did not select the inclusive range: " + panel.selection);
            clickRow("desk", Qt.ControlModifier);
            expect(panel.selection.join() === [rowOf("prod"), rowOf("broken")].join(), "Ctrl-click did not remove the middle row");
            // Ctrl+A selects every row; the menu on a selected row is the multi one (connections only).
            panel.list.forceActiveFocus();
            press(Qt.Key_A, Qt.ControlModifier);
        },
        () => {
            expect(panel.selection.length === panel.list.count, "Ctrl+A " + panel.selection);
            const multi = menuAt(rowOf("desk"));
            expect(multi === "!Connect 2 entries|!Connect side by side|-|!Edit 2 entries…|Move 2 entries to folder…|Set icon>|-|Cut|Copy|-|Delete 2 entries…", "multi menu " + multi);
            // Delete with several connections selected: the bulk question; answer No.
            press(Qt.Key_Delete);
        },
        () => {
            expect(panel.messageBox.text === "Remove 2 entries from config?", "bulk delete " + panel.messageBox.text);
            panel.messageBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            panel.messageBox.close();
            expect(entries() === "web,db,desk,broken", "deleted on No " + entries());
            shell.requestActivate();
        },
        // Ctrl+F from the list focuses the search (once the box gave the focus back); typing
        // filters; Escape clears.
        () => {
            panel.list.forceActiveFocus();
            panel.setCurrent(rowOf("desk"), true);
            press(Qt.Key_F, Qt.ControlModifier);
        },
        () => {
            expect(panel.search.activeFocus, "Ctrl+F did not focus the search");
            type("db");
        },
        () => {
            expect(panel.search.text === "db" && rows() === "prod,db,db", "search rows " + rows() + " / " + panel.search.text);
            expect(panel.hosts.status === "1 result · search active", "search status " + panel.hosts.status);
            press(Qt.Key_Escape);
        },
        () => {
            expect(panel.search.text === "" && rows() === "prod,desk,broken,top", "Escape " + rows());
            // Now the hooks panes / editors / Files set.
            shell.openConnection = json => check.opened.push(JSON.parse(json).label);
            shell.openInner = (cmd, title, mode, env) => check.inner.push(title + "|" + mode);
            shell.newLocalShell = path => check.shells.push(path);
            shell.openEditor = (kind, json, group, done, stored) => {
                check.editor = {
                    "kind": kind,
                    "json": json,
                    "group": group,
                    "done": done,
                    "stored": stored
                };
            };
            // "Edit N entries…" hands the count and the folders to the dialog's hook.
            shell.openBulkEdit = (count, groups, done) => {
                check.bulkCall = {
                    "count": count,
                    "groups": groups.join(","),
                    "done": done
                };
            };
            panel.bulkEdit([2, 3]);
            expect(check.bulkCall !== null && check.bulkCall.count === 2 && check.bulkCall.groups === "prod,prod/db", "bulk edit hook " + JSON.stringify(check.bulkCall));
            check.bulkCall.done({}); // nothing ticked: nothing changes
            panel.list.forceActiveFocus();
            panel.setCurrent(rowOf("desk"), true);
            press(Qt.Key_Return);
        },
        () => {
            expect(opened.join() === "desk", "opened " + opened);
            // A double click on the entry opens it too (Enter is checked above).
            const row = panel.list.itemAtIndex(rowOf("desk"));
            const at = row.mapToItem(null, row.width / 3, row.height / 2);
            Probe.click(shell, at.x, at.y, Qt.LeftButton, 2, 0);
            expect(opened.join() === "desk,desk", "double click opened " + opened);
            const m = menuAt(rowOf("desk"));
            expect(m.startsWith("Connect / Run|Test connection…|Network tools>|Copy>|-|Edit…|"), "live menu " + m);
            shell.shellActions.actions["tools.net.ping"].trigger();
            expect(inner.join() === "Ping: 10.0.0.7|embedded" || panel.messageBox.text.indexOf("not installed") >= 0, "nettool " + inner + " " + panel.messageBox.text);
            panel.messageBox.close(); // open without ping installed; it would take the keys below
            panel.search.text = "desk";
            expect(rows() === "desk", "filter before clicking Clear");
            panel.search.rightActions.find(a => a.icon.name === "edit-clear").trigger();
            expect(panel.search.text === "" && rowOf("broken") >= 0, "Clear did not restore the rows");
            find("sidebarShell", panel).clicked();
            expect(shells.join() === "", "shell button " + JSON.stringify(shells));
        },
        () => {
            if (Look.styled)
                return;
            if (panel.messageBox.visible || !shell.active) {
                shell.requestActivate();
                return false;
            }
            find("sidebarShellMenu", panel).click();
        },
        () => {
            if (Look.styled)
                return;
            const menu = panel.shellMenu;
            if (!menu?.opened)
                return false;
            const available = panel.hosts.shells();
            expect(menu.itemAt(0).text === "Local shell", "shell menu lost the default shell");
            const index = available.findIndex(sh => sh.available);
            if (menu.count > 1 && index >= 0) {
                for (let i = 0; i < available.length; ++i)
                    expect(menu.itemAt(i + 2).text === available[i].label && menu.itemAt(i + 2).enabled === available[i].available, "wrong shell menu row " + i);
                menu.itemAt(index + 2).click();
                expect(shells[1] === available[index].id, "shell menu did not launch the chosen shell");
            } else {
                menu.itemAt(0).click();
                expect(shells.length === 2 && shells[1] === "", "shell menu did not launch the default");
            }
        },
        () => {
            // The warning and the shell menu must both release the keyboard.
            if (panel.messageBox.visible || panel.shellMenu?.visible || !shell.active) {
                shell.requestActivate();
                return false;
            }
            // Alt+Down moves the entry (within its folder), persisted.
            panel.setCurrent(rowOf("desk"), true);
            panel.list.forceActiveFocus();
            press(Qt.Key_Down, Qt.AltModifier);
        },
        () => {
            expect(entries() === "web,db,broken,desk", "Alt+Down " + entries());
            expect(rows() === "prod,broken,desk,top" && panel.currentRow === rowOf("desk"), "moved row " + rows() + " " + panel.currentRow);
            press(Qt.Key_Up, Qt.AltModifier);
        },
        () => {
            expect(entries() === "web,db,desk,broken", "Alt+Up " + entries());
            // Copy command: the clipboard text and the status-bar notice.
            panel.setCurrent(rowOf("desk"), true);
            panel.copyFromSelection();
            expect(shell.statusMessage === "Copied the RDP command of “desk” to the clipboard.", "copy " + shell.statusMessage);
            panel.copyAddress(panel.info(rowOf("desk")).index);
            expect(shell.statusMessage === "Copied the address “u@10.0.0.7” to the clipboard.", "address " + shell.statusMessage);
            // A short window, so the list scrolls (checked after the duplicate).
            check.fullHeight = shell.height;
            shell.height = Look.styled ? 260 : 230;
        },
        () => {
            const l = panel.list;
            expect(l.contentHeight > l.height + 20, "list does not scroll: " + l.contentHeight + " in " + l.height);
            l.contentY = l.originY + l.contentHeight - l.height;
            check.listY = l.contentY;
            // Duplicate: inserted after the original and selected; the list stays where it was.
            panel.duplicate(panel.info(rowOf("desk")));
        },
        () => {
            expect(entries() === "web,db,desk,desk (copy),broken", "duplicate " + entries());
            expect(panel.currentRow === rowOf("desk (copy)"), "duplicate selected " + panel.currentRow);
            expect(panel.list.contentY >= check.listY - 1, "the list jumped from " + check.listY + " to " + panel.list.contentY + " row " + panel.currentRow + " at " + (panel.list.itemAtIndex(panel.currentRow) ? panel.list.itemAtIndex(panel.currentRow).y + "+" + panel.list.itemAtIndex(panel.currentRow).height : "none") + " view " + panel.list.height + " content " + panel.list.contentHeight);
            shell.height = check.fullHeight;
            // Edit… opens the editor for the entry; its result is validated, stored and saved.
            panel.editEntry(panel.info(panel.currentRow));
        },
        () => {
            expect(editor !== null && editor.kind === "rdp" && JSON.parse(editor.json).label === "desk (copy)", "editor " + JSON.stringify(editor));
            const err = editor.done(JSON.stringify({
                "protocol": "rdp",
                "user": "u"
            }));
            expect(err === "Enter a host." && !panel.messageBox.visible, "edit validation " + err);
        },
        () => {
            editor.done(JSON.stringify({
                "protocol": "rdp",
                "host": "10.0.0.9",
                "user": "u"
            }));
            expect(entries() === "web,db,desk,u@10.0.0.9,broken", "edited " + entries());
            // Add ▾ → SSH connection… opens a new top-level entry.
            editor = null;
            panel.setCurrent(rowOf("prod"), true);
            find("sidebarAdd", panel).click();
        },
        () => {
            const menu = panel.addMenu;
            if (!menu?.opened)
                return false;
            expect(menu.itemAt(0).text === "SSH connection…" && menu.itemAt(0).enabled, "no SSH action in Add");
            menu.itemAt(0).click();
            expect(editor !== null && editor.kind === "ssh" && editor.json === "" && editor.group === "", "add editor " + JSON.stringify(editor));
            // The reason goes back to the editor, which stays open; no message box.
            const err = editor.done(JSON.stringify({
                "host": "10.0.0.10",
                "group": "prod"
            }));
            expect(err === "Enter host and user." && !panel.messageBox.visible, "add validation " + err);
        },
        () => {
            editor.done(JSON.stringify({
                "host": "10.0.0.10",
                "user": "ops",
                "group": "prod"
            }));
            expect(entries() === "web,db,desk,u@10.0.0.9,broken,ops@10.0.0.10", "added " + entries());
            // Drag & drop: desk onto the prod folder (the middle of the row = "on").
            const desk = rowOf("desk");
            panel.setCurrent(desk, true);
            expect(panel.hosts.dropZone(rowOf("prod"), 0.5) === 1 && panel.hosts.dropZone(rowOf("prod"), 0.1) === 0, "drop zones");
            const a = rowPoint("desk"), b = rowPoint("prod");
            Probe.drag(shell, a.x, a.y, b.x, b.y, Qt.LeftButton, Qt.NoModifier);
        },
        () => {
            expect(conns().find(c => c.label === "desk").group === "prod", "dropped " + JSON.stringify(conns().map(c => c.group)));
            expect(rows().startsWith("prod,") && rowOf("desk") > 0 && panel.currentRow === rowOf("desk"), "revealed " + rows() + " " + panel.currentRow);
            // Move to folder through the prompt (editable combo), a new nested folder.
            panel.moveToGroup(panel.info(rowOf("desk")));
        },
        () => {
            expect(panel.prompt.visible && panel.prompt.title === "Move to folder", "prompt " + panel.prompt.title);
            if (!panel.prompt.opened)
                return false;
            // Typed at once, with no click: the prompt opens with the old name selected.
            expect(panel.prompt.combo.contentItem.activeFocus, "the folder prompt opened without the keyboard in its field");
            type("lab/new");
            press(Qt.Key_Return, Qt.NoModifier, "\r");
        },
        () => {
            expect(conns().find(c => c.label === "desk").group === "lab/new", "moved " + JSON.stringify(conns().map(c => c.group)));
            expect(panel.info(panel.currentRow).label === "desk", "selected after move");
            // Probe of a refused local port, off the GUI thread.
            loopProbe = {
                "label": "loop",
                "host": "127.0.0.1",
                "port": 1,
                "user": "u"
            };
            probe = toolsHost().testConnection(JSON.stringify(loopProbe));
            expect(probe.visible && probe.title === "Test connection — loop", "probe dialog " + probe.title);
        },
        () => {
            if (probe.running)
                return false;
            expect(probe.outcome === false && probe.headline !== "" && probe.steps.length > 0, "probe report " + probe.headline);
            findText(probe.contentItem, "Test again").click();
            expect(probe.running && probe.outcome === null && probe.steps.length === 0, "retry kept the old result");
        },
        () => {
            if (probe.running)
                return false;
            expect(probe.outcome === false && probe.steps.length > 0, "retry did not publish its result");
            probe.close();
            // The shell's menu actions handled here: File → New → Folder… asks for a name.
            shell.shellActions.actions["file.new.folder"].trigger();
        },
        () => {
            expect(panel.prompt.visible && panel.prompt.title === "New folder", "new folder prompt " + panel.prompt.title);
            if (!panel.prompt.opened || !panel.prompt.field.activeFocus)
                return false;
            // No name, no OK: neither the button nor Enter closes it.
            for (const nothing of ["", "  "]) {
                panel.prompt.field.text = nothing;
                panel.prompt.field.accepted();
                expect(panel.prompt.visible && !panel.prompt.standardButton(QQC2.Dialog.Ok).enabled, "New folder took no name");
            }
            panel.prompt.field.text = "empty";
            expect(panel.prompt.standardButton(QQC2.Dialog.Ok).enabled, "OK stayed off with a name");
            press(Qt.Key_Return, Qt.NoModifier, "\r");
            expect(rowOf("empty") >= 0, "new folder row " + rows());
            expect(shell.shellActions.actions["file.new.ssh"].enabled, "New SSH action disabled with an editor");
            // Offscreen, a closed message box stays the focus window until the shell asks back.
            shell.requestActivate();
        },
        // Delete on a folder with entries: the dialog asks where they go; into another folder.
        () => {
            panel.list.forceActiveFocus();
            panel.setCurrent(rowOf("prod"), true);
            press(Qt.Key_Delete);
        },
        () => {
            const d = panel.deleteFolderDialog;
            expect(d.visible && d.question === "The “prod” folder holds 3 entries and 1 subfolder.\nWhat should happen to them?", "delete folder " + d.question);
            expect(d.toParent.checked && d.toParent.text === "Move them to the top level", "default choice " + d.toParent.text);
            expect(JSON.stringify(d.target.model) === JSON.stringify(["empty", "lab", "lab/new"]), "targets " + JSON.stringify(d.target.model));
            d.deleteAll.click();
            d.standardButton(QQC2.Dialog.Cancel).click();
            expect(panel.hosts.groupNames().includes("prod") && groupOf("db") === "prod/db", "Cancel deleted the folder or its entries");
        },
        () => {
            const d = panel.deleteFolderDialog;
            if (d.visible)
                return false;
            panel.list.forceActiveFocus();
            press(Qt.Key_Delete);
            expect(d.visible && d.toParent.checked, "reopened question retained the destructive choice");
            const i = d.target.find("empty");
            d.target.currentIndex = i;
            d.target.activated(i);
            expect(d.toOther.checked, "selecting a destination did not select Move");
            d.standardButton(QQC2.Dialog.Ok).click();
            expect(entries() === "web,db,desk,u@10.0.0.9,broken,ops@10.0.0.10", "entries kept " + entries());
            expect(groupOf("web") === "empty" && groupOf("db") === "empty/db" && groupOf("ops@10.0.0.10") === "empty", "moved into empty " + JSON.stringify(conns().map(c => c.group)));
            expect(panel.hosts.groupNames().indexOf("prod") < 0, "prod gone " + panel.hosts.groupNames());
            // Move folder to…: the picker leaves out the folder itself and what is below it.
            panel.moveFolder("empty/db");
        },
        () => {
            expect(panel.prompt.visible && panel.prompt.title === "Move folder", "move prompt " + panel.prompt.title);
            expect(panel.prompt.choices.indexOf("empty/db") < 0 && panel.prompt.choices[0] === "(top level)", "move targets " + panel.prompt.choices);
            panel.prompt.combo.editText = "lab";
            panel.prompt.accept();
            expect(groupOf("db") === "lab/db", "folder moved " + groupOf("db"));
        },
        () => {
            // The closing dialog hands the focus back when its exit ends; a rename started
            // before that loses its field's focus (and commits the old name) — seen on Windows.
            if (panel.prompt.visible)
                return false;
            // Rename folder: the name in place in its row; Enter takes it.
            shell.requestActivate();
            panel.startRename(panel.hosts.groupRow("lab"));
        },
        () => {
            // The rebuilt list may not have created the row's delegate yet (seen on Windows).
            const row = panel.list.itemAtIndex(panel.editingRow);
            const field = row ? row.renameField : null;
            if (field === null || !field.activeFocus)
                return false;
            expect(field.text === "lab" && field.selectedText === "lab", "rename field " + field.text + " / " + field.selectedText);
            field.text = "infra";
            press(Qt.Key_Return);
        },
        () => {
            expect(panel.editingRow === -1 && groupOf("db") === "infra/db" && groupOf("desk") === "infra/new", "renamed " + JSON.stringify(conns().map(c => c.group)));
            // The last entry dragged out of a folder: the folder stays, empty.
            const row = panel.hosts.reveal("connection", conns().findIndex(c => c.label === "db"));
            expect(row >= 0, "db shown");
            panel.dropRows(row, [row], -1, 0);
            expect(groupOf("db") === "" && panel.hosts.groupNames().indexOf("infra/db") >= 0, "emptied folder kept " + panel.hosts.groupNames());
            // Delete with its contents.
            panel.deleteGroup("empty");
        },
        () => {
            const d = panel.deleteFolderDialog;
            expect(d.visible && d.question === "The “empty” folder holds 2 entries.\nWhat should happen to them?", "delete empty " + d.question);
            d.deleteAll.checked = true;
            d.accept();
            expect(entries() === "db,desk,u@10.0.0.9,broken", "folder deleted " + entries());
            // Into the parent folder.
            panel.deleteGroup("infra/new");
        },
        () => {
            const d = panel.deleteFolderDialog;
            expect(d.visible && d.toParent.text === "Move them to the parent folder “infra”", "parent choice " + d.toParent.text);
            d.accept();
            expect(groupOf("desk") === "infra" && panel.hosts.groupNames().indexOf("infra/new") < 0, "into the parent " + groupOf("desk"));
            // An empty folder only asks Yes / No.
            panel.deleteGroup("infra/db");
            expect(panel.messageBox.text === "Delete the empty folder “infra/db”?", "empty folder question " + panel.messageBox.text);
            panel.messageBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            panel.messageBox.close();
            expect(panel.deleteFolderDialog.path === "infra/new" && panel.hosts.groupNames().indexOf("infra/db") < 0, "empty folder deleted " + panel.hosts.groupNames());
            shell.requestActivate();
            panel.addGroup("infra");
        },
        () => {
            panel.prompt.field.text = "kept";
            panel.prompt.accept();
            expect(panel.hosts.groupNames().indexOf("infra/kept") >= 0, "subfolder " + panel.hosts.groupNames());
            // "Add to Hosts…" on a tab: the hook, then a new connection without its password.
            expect(typeof shell.saveToHosts === "function", "saveToHosts hook");
            editor = null;
            shell.saveToHosts({
                "label": "ops@192.0.2.20",
                "host": "192.0.2.20",
                "user": "ops",
                "port": null,
                "terminal": "embedded",
                "password": "tab-secret"
            });
            const e = editor ? JSON.parse(editor.json) : null;
            expect(e !== null && editor.kind === "ssh" && e.host === "192.0.2.20" && e.password === undefined && !panel.saveQuestion.visible, "add to hosts " + JSON.stringify(editor));
            editor.done(JSON.stringify({
                "label": "jump",
                "host": "192.0.2.20",
                "user": "ops"
            }));
            expect(entries() === "db,desk,u@10.0.0.9,broken,jump", "added from tab " + entries());
        },
        // The same target again (another name, port 22 spelled out): the question; No adds anew.
        () => {
            editor = null;
            shell.saveToHosts({
                "label": "ops@192.0.2.20",
                "host": "192.0.2.20",
                "user": "ops",
                "port": 22
            });
            expect(editor === null && panel.saveQuestion.text.indexOf("“jump”") >= 0, "duplicate question " + panel.saveQuestion.text);
            panel.saveQuestion.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            panel.saveQuestion.close();
            expect(editor !== null && editor.kind === "ssh" && JSON.parse(editor.json).label === "ops@192.0.2.20", "create new " + JSON.stringify(editor));
            editor.done(JSON.stringify({
                "label": "ops@192.0.2.20",
                "host": "192.0.2.20",
                "user": "ops",
                "port": 22
            }));
            expect(entries() === "db,desk,u@10.0.0.9,broken,jump,ops@192.0.2.20", "created anew " + entries());
        },
        () => {
            editor = null;
            shell.saveToHosts({
                "label": "DESK",
                "protocol": "rdp",
                "host": "10.0.0.70",
                "user": "u"
            });
            expect(editor !== null && !panel.saveQuestion.visible && JSON.parse(editor.json).host === "10.0.0.70", "same name on another server " + JSON.stringify(editor));
            editor = null;
            shell.saveToHosts({
                "label": "DESK",
                "protocol": "rdp",
                "host": "10.0.0.7",
                "user": "u",
                "fullscreen": true
            });
            panel.saveQuestion.buttonClicked(MessageDialog.Cancel, MessageDialog.RejectRole);
            panel.saveQuestion.close();
            expect(editor === null, "cancel " + JSON.stringify(editor));
            shell.saveToHosts({
                "label": "DESK",
                "protocol": "rdp",
                "host": "10.0.0.7",
                "user": "u",
                "fullscreen": true
            });
            panel.saveQuestion.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            // The saved entry goes along as it is: its encrypted password opens only as that one.
            expect(editor !== null && JSON.parse(editor.stored).fullscreen === undefined && JSON.parse(editor.stored).label === "desk", "stored entry " + (editor && editor.stored));
            panel.saveQuestion.close();
            const m = editor ? JSON.parse(editor.json) : null;
            expect(m !== null && editor.kind === "rdp" && m.label === "desk" && m.host === "10.0.0.7" && m.fullscreen === true && m.group === "infra", "update " + JSON.stringify(editor));
            editor.done(JSON.stringify(m));
            const desk = conns().find(c => c.label === "desk");
            expect(entries() === "db,desk,u@10.0.0.9,broken,jump,ops@192.0.2.20" && desk.host === "10.0.0.7" && desk.fullscreen === true && desk.group === "infra", "updated " + JSON.stringify(desk));
        },
        // Manual folder order: Alt+Up on a folder, a folder dropped below another; then the sort modes.
        () => {
            panel.finish(panel.hosts.addGroup("", "aa"));
            panel.finish(panel.hosts.addGroup("", "zz"));
            expect(topFolders() === "aa,infra,zz", "new folders " + topFolders());
            shell.requestActivate();
            panel.list.forceActiveFocus();
            panel.setCurrent(rowOf("zz"), true);
            press(Qt.Key_Up, Qt.AltModifier);
        },
        () => {
            expect(topFolders() === "aa,zz,infra" && panel.currentRow === rowOf("zz"), "folder Alt+Up " + topFolders());
            panel.dropRows(rowOf("aa"), [rowOf("aa")], rowOf("infra"), 0.95);
            expect(topFolders() === "zz,infra,aa", "folder dropped below " + topFolders());
            const sort = panel.buildContextMenu(-1);
            const s = sort.itemAt(sort.count - 1).subMenu;
            expect(menuTexts(s) === "Manual (drag to reorder)|Name A–Z|Name Z–A" && s.itemAt(0).checked, "sort menu " + menuTexts(s));
            sort.destroy();
            const folder = panel.buildContextMenu(rowOf("zz"));
            const organize = submenu(folder, "Organize");
            const manual = organize.itemAt(organize.count - 3);
            expect(manual.text === "Sort list: manual" && manual.checked, "manual sort in Organize");
            organize.itemAt(organize.count - 2).triggered();
            folder.destroy();
        },
        () => {
            expect(panel.hosts.sortMode() === "az" && topFolders() === "aa,infra,zz", "A–Z " + topFolders());
            const folder = panel.buildContextMenu(rowOf("zz"));
            const organize = menuTexts(submenu(folder, "Organize"));
            expect(organize.indexOf("!Move up|!Move down") >= 0, "move disabled when sorted " + organize);
            folder.destroy();
            panel.list.forceActiveFocus();
            panel.setCurrent(rowOf("zz"), true);
            press(Qt.Key_Up, Qt.AltModifier);
            expect(topFolders() === "aa,infra,zz", "Alt+Up ignored when sorted " + topFolders());
            panel.finish(panel.hosts.setSortMode("manual"));
        },
        () => {
            expect(topFolders() === "zz,infra,aa", "manual order kept " + topFolders());
            // Searching hides siblings: a folder does not move then.
            panel.hosts.setFilter("infra");
            panel.finish(panel.hosts.moveFolderBy("infra", -1));
            panel.hosts.setFilter("");
            expect(topFolders() === "zz,infra,aa", "no move while searching " + topFolders());
            panel.finish(panel.hosts.setSortMode("za"));
            expect(topFolders() === "zz,infra,aa", "Z–A " + topFolders());
        },
        // Menu-bar actions that act on the current row: greyed out without a connection.
        () => {
            const acts = shell.shellActions.actions;
            const ids = ["edit.copy_conn_command", "tools.test_connection"].concat(panel.tools.map(t => "tools.net." + t[0]));
            const all = on => ids.every(id => acts[id].enabled === on);
            panel.hosts.setFilter("");
            panel.setCurrent(-1, true);
            expect(all(false), "actions enabled without a row");
            panel.hosts.setFilter("desk");
            expect(panel.currentRow === -1 && all(false), "filter kept the row " + panel.currentRow);
            panel.setCurrent(rowOf("desk"), true);
            expect(panel.info(panel.currentRow).kind === "connection", "desk is not a connection");
            expect(all(true), "connection did not enable the actions");
            panel.hosts.setFilter("");
            expect(panel.currentRow === -1 && all(false), "filter kept the connection action enabled");
            panel.setCurrent(rowOf("zz"), true);
            expect(panel.info(panel.currentRow).kind === "group" && all(false), "folder enabled actions");
            panel.setCurrent(rowOf("top"), true);
            expect(panel.info(panel.currentRow).kind === "favorite" && all(false), "favorite enabled actions");
        },
        () => {
            shell.shellActions.actions["file.new.ssh"].trigger();
            expect(editor?.kind === "ssh", "New SSH did not open an editor");
            editor.done(JSON.stringify(loopProbe));
            panel.search.text = "loop";
            panel.setCurrent(rowOf("loop"), true);
            shell.shellActions.actions["tools.test_connection"].trigger();
            probe = toolsHost().lastTest;
            expect(probe && probe.visible && probe.title === "Test connection — loop", "Tools did not probe the selected host");
        },
        () => {
            if (probe.running)
                return false;
            expect(probe.outcome === false && probe.steps.length > 0, "Tools probe did not publish its result");
            probe.close();
            panel.search.text = "";
        },
        () => {
            if (!shell.active) {
                shell.requestActivate();
                return false;
            }
            clickRow("loop", Qt.NoModifier);
            clickRow("broken", Qt.ControlModifier);
            const menu = panel.buildContextMenu(rowOf("loop"));
            expect(menu.itemAt(0).text === "Connect 2 entries", "not a two-connection menu");
            const before = opened.length;
            menu.itemAt(0).click();
            expect(opened.slice(before).includes("loop"), "bulk connect did not open the selected valid host");
            menu.itemAt(4).click();
            expect(panel.prompt.visible && panel.prompt.label.startsWith("Folder for 2 entries"), "bulk move did not ask for a destination");
            menu.destroy();
        },
        () => {
            if (!panel.prompt.opened)
                return false;
            panel.prompt.combo.editText = "discarded";
            panel.prompt.standardButton(QQC2.Dialog.Cancel).click();
            expect(panel.prompt.done === null && groupOf("loop") !== "discarded" && groupOf("broken") !== "discarded", "Cancel retained or applied the move");
        },
        () => {
            const started = shell.contentArea.grabToImage(result => {
                if (!result.saveToFile(shell.controller.smokeTestShot))
                    check.fail("cannot save the grab");
                console.info("termigator sidebar smoke: done");
                Qt.exit(0);
            });
            if (!started)
                fail("grab not started");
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
            check.waited = 0;
            ++check.step;
        }
    }
}
