import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator
import "../shell/keys.js" as KeyNames

// The Hosts side tab: search, Add ▾, the local-shell button, the host tree, its context menus, drag
// & drop and keys. The rows and every config change come from HostListModel (sidebar_qobj.rs);
// this file saves with controller.persist() and opens tabs / editors through the shell's hooks
// (a hook that is still null disables what needs it).
FocusScope {
    id: panel

    required property var shell
    readonly property alias hosts: hostModel
    readonly property alias list: listView
    readonly property alias search: toolbar.searchField
    readonly property alias shellButton: toolbar.shellButton
    readonly property alias messageBox: dialogs.messageBox
    readonly property alias saveQuestion: dialogs.saveQuestionBox
    readonly property alias prompt: dialogs.promptDialog
    readonly property alias deleteFolderDialog: dialogs.deleteFolder
    // Selected rows (sorted) and the current row; both reset with the model.
    property var selection: []
    property int currentRow: -1
    property int anchorRow: -1
    // The row whose name is edited in place (F2), -1 for none.
    property int editingRow: -1
    // Bumped when the tree's clipboard changes, so the rows read `isCut` again.
    property int clipVersion: 0
    // Settings → Appearance: one line per host (default) or two (user@host under the name).
    property bool detailed: shell.controller.windowBool("host_list_detailed", false)
    // Settings → Labels → "Show the label's name in the host list".
    property bool labelBadges: shell.controller.windowBool("environment_badge", true)
    property QQC2.Menu contextMenu: null
    property QQC2.Menu addMenu: null
    property QQC2.Menu shellMenu: null
    readonly property var tools: hostModel.tools()
    readonly property var iconChoices: hostModel.iconChoices()
    // The registry includes background tabs and tabs in detached windows.
    readonly property var sessionConnections: {
        const area = shell.panesArea;
        const running = [];
        const lost = [];
        for (const tab of area ? area.tabList : []) {
            if (!tab.conn || tab.closingByUser)
                continue;
            // Still logging in: neither.
            if (tab.live && !tab.connecting)
                running.push(tab.conn);
            // (A container's shell may end with ssh's code for a failed connection.)
            else if (tab.transportLost || tab.connectionFailed && !tab.workload)
                lost.push(tab.conn);
        }
        return {running, lost};
    }
    property var openHostIndices: []
    property var lostHostIndices: []
    readonly property alias workloadDiscovery: discovery
    property var availabilityByHost: ({})
    property bool availabilityEnabled: false
    property double availabilityNow: Date.now()

    onSessionConnectionsChanged: updateHostSessions()
    onOpenHostIndicesChanged: Qt.callLater(updateAvailability)
    onVisibleChanged: Qt.callLater(updateAvailability)

    function updateAvailability() {
        hostModel.watchAvailability(visible && shell.sidebarVisible && shell.sideTabBar.currentIndex === 0,
            JSON.stringify(openHostIndices));
    }

    Timer {
        interval: 30000
        repeat: true
        running: panel.availabilityEnabled
        onTriggered: panel.availabilityNow = Date.now()
    }

    function updateHostSessions() {
        openHostIndices = hostModel.openHostIndices(JSON.stringify(sessionConnections.running));
        lostHostIndices = hostModel.openHostIndices(JSON.stringify(sessionConnections.lost));
    }

    function refreshWorkloads(index) {
        discovery.refreshManually(index);
    }

    HostsWorkloads {
        id: discovery
        sidebar: panel
        Component.onCompleted: {
            panel.shell.workloadTargets = () => discovery.targets();
            panel.shell.workloadRow = (conn, workload) => discovery.rowOf(conn, workload);
            panel.shell.refreshWorkload = conn => discovery.refresh(discovery.keyOf(conn), false);
        }
    }

    objectName: "hostsPanel"

    // No saved connection or folder yet (favorites do not count): the list shows how to start.
    property bool noConnections: false

    function updateEmpty() {
        return selectionOps.updateEmpty();
    }

    Connections {
        target: panel.shell.controller

        function onConfigChanged() {
            panel.detailed = panel.shell.controller.windowBool("host_list_detailed", false);
            panel.labelBadges = panel.shell.controller.windowBool("environment_badge", true);
        }
    }

    // ---- rows and selection ------------------------------------------------------------

    function info(row) {
        return selectionOps.info(row);
    }

    function setCurrent(row, select) {
        return selectionOps.setCurrent(row, select);
    }

    function selectRange(from, to) {
        return selectionOps.selectRange(from, to);
    }

    function toggleSelected(row) {
        return selectionOps.toggleSelected(row);
    }

    function selectAll() {
        return selectionOps.selectAll();
    }

    function toggle(row) {
        return selectionOps.toggle(row);
    }

    // Called before anything that needs the list as it will be.
    function finishFold() {
        selectionOps.finishFold(-1);
    }

    function reveal(kind, index) {
        return selectionOps.reveal(kind, index);
    }

    // ---- outcomes, boxes and prompts ---------------------------------------------------

    // A mutation's outcome (sidebar_qobj.rs `Outcome`): save, report, select.
    function finish(o, title) {
        return dialogs.finish(o, title);
    }

    function inform(text, title, icon) {
        return dialogs.inform(text, title, icon);
    }

    function ask(text, yesText, onYes) {
        return dialogs.ask(text, yesText, onYes);
    }

    // ---- flows -----------------------------------------------

    function focusFilter() {
        return selectionOps.focusFilter();
    }

    function openEntry(i) {
        return selectionOps.openEntry(i);
    }

    function activate(row) {
        return selectionOps.activate(row);
    }

    // The editor's OK: "" once stored, else the reason, which the editor shows in place.
    function store(out) {
        if (out.warning || out.info)
            return out.warning || out.info;
        finish(out);
        return "";
    }

    function addEntry(kind, group) {
        if (shell.openEditor)
            shell.openEditor(kind, "", group || "", data => store(hostModel.storeEntry(kind, "", -1, data)));
    }

    function editEntry(i) {
        const kind = i.kind === "favorite" ? "favorite" : i.protocol;
        if (shell.openEditor)
            shell.openEditor(kind, hostModel.entryJson(i.kind, i.index), "", data => store(hostModel.storeEntry(kind, i.kind, i.index, data)));
    }

    // Offer Update only for the same target and route, so the entry keeps only its own secrets.
    function saveFromTab(conn) {
        if (!shell.openEditor)
            return;
        const p = hostModel.tabSavePlan(JSON.stringify(conn));
        const addNew = () => shell.openEditor(p.kind, JSON.stringify(p.entry), p.entry.group || "", data => store(hostModel.storeEntry(p.kind, "", -1, data)));
        if (p.existing < 0) {
            addNew();
            return;
        }
        saveQuestion.onYes = () => shell.openEditor(p.mergedKind, JSON.stringify(p.merged), "", data => store(hostModel.storeEntry(p.mergedKind, "connection", p.existing, data)), hostModel.entryJson("connection", p.existing));
        saveQuestion.onNo = addNew;
        saveQuestion.text = qsTr("“%1” is already in Hosts.\n\nUpdate that entry, or add a new one?").arg(p.existingLabel);
        saveQuestion.open();
    }

    function duplicate(i) {
        finish(hostModel.duplicate(i.kind, i.index));
    }

    function moveBy(i, delta) {
        finish(hostModel.moveBy(i.kind, i.index, delta));
    }

    function moveToGroup(i) {
        const choices = ["(top level)"].concat(hostModel.groupNames());
        const at = i.group ? choices.indexOf(i.group) : 0;
        prompt.ask(qsTr("Move to folder"), qsTr("Folder (type a new name to create it; use / to nest, e.g. prod/web):"), "", choices, Math.max(at, 0), name => finish(hostModel.moveToGroup(i.kind, i.index, name)));
    }

    // After a delete the row that took the deleted one's place (else the last row) is current.
    function keepRow(row) {
        return selectionOps.keepRow(row);
    }

    function removeEntry(i) {
        const at = currentRow;
        ask(qsTr("Remove “%1” from Hosts?\n\nOnly this entry is removed.").arg(i.label), qsTr("Remove"), () => {
            finish(hostModel.removeEntry(i.kind, i.index));
            keepRow(at);
        });
    }

    function addGroup(parentPath) {
        const where = parentPath ? qsTr(" inside “%1”").arg(parentPath) : "";
        prompt.ask(qsTr("New folder"), qsTr("Folder name%1\n(use / to nest deeper):").arg(where), "", null, 0, name => {
            finish(hostModel.addGroup(parentPath, name));
            listView.forceActiveFocus();
        });
    }

    // F2 / Rename: the name in place in the row, for entries and folders (not Recent).
    function startRename(row) {
        row = selectionOps.finishFold(row);
        const i = info(row);
        if (!i || i.kind === "recent")
            return;
        setCurrent(row, true);
        editingRow = row;
    }

    // The field's Enter, or leaving it (`blur`: the focus went elsewhere and stays there):
    // "" once renamed or unchanged, else the reason and the field stays.
    function commitRename(row, text, blur) {
        const i = info(row);
        if (!i || editingRow !== row)
            return "";
        const out = i.kind === "group" ? hostModel.renameFolder(i.path, text) : hostModel.renameEntry(i.kind, i.index, text);
        if (out.warning)
            return out.warning;
        editingRow = -1;
        finish(out);
        if (!blur)
            listView.forceActiveFocus();
        return "";
    }

    function cancelRename(blur) {
        editingRow = -1;
        if (!blur)
            listView.forceActiveFocus();
    }

    // Into another folder (not itself or below it); a typed path that does not exist is created.
    function moveFolder(path) {
        const parentPath = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
        const choices = ["(top level)"].concat(hostModel.folderMoveTargets(path));
        const at = parentPath ? choices.indexOf(parentPath) : 0;
        prompt.ask(qsTr("Move folder"), qsTr("Move “%1” with its contents into:").arg(path), "", choices, Math.max(at, 0), dest => finish(hostModel.moveFolder(path, dest)));
    }

    // An empty folder asks Yes / No; one with entries or subfolders asks where they go (into
    // the parent unless another choice is made).
    function deleteGroup(path) {
        const at = currentRow;
        const done = out => {
            finish(out);
            keepRow(at);
        };
        const c = hostModel.folderContents(path);
        if (!c.question) {
            ask(qsTr("Delete the empty folder “%1”?").arg(path), qsTr("Delete Folder"), () => done(hostModel.deleteGroup(path)));
            return;
        }
        deleteFolderDialog.ask(path, c.question, c.parent, hostModel.folderMoveTargets(path), (mode, dest) => done(mode === "delete" ? hostModel.deleteGroup(path) : hostModel.deleteFolderInto(path, dest)));
    }

    // Ctrl+C / Ctrl+X: the selection when the current row is in it, else the current row.
    function copyRows(cut) {
        const rows = selection.includes(currentRow) ? selection : currentRow >= 0 ? [currentRow] : [];
        if (rows.length === 0)
            return;
        finish(hostModel.copyRows(rows, cut));
        ++clipVersion;
    }

    // Ctrl+V: into the folder of `row` (the folder itself, an entry's folder; -1 = top level).
    function pasteAt(row) {
        finish(hostModel.pasteAt(row), qsTr("Paste"));
        ++clipVersion;
        listView.forceActiveFocus();
    }

    // Where New folder / New connection go from the list: the folder of `row`.
    function folderAt(row) {
        return selectionOps.folderAt(row);
    }

    function connectMany(indices) {
        for (const i of indices)
            openEntry({ kind: "connection", index: i });
    }

    function connectSideBySide(indices) {
        // The regular bulk actions use config order. This layout follows the visible list
        // instead, counting a connection selected in both Recent and its folder only once.
        const remaining = new Set(indices);
        const entries = [];
        for (const row of selection) {
            const i = info(row);
            if (i && i.kind === "connection" && remaining.delete(i.index))
                entries.push(hostModel.openJson(i.kind, i.index));
        }
        Qt.callLater(shell.panesArea.connectSideBySide, entries);
    }

    function bulkApply(indices, changes) {
        finish(hostModel.bulkApply(indices, JSON.stringify(changes)));
    }

    // Bulk edit: the tick-to-change dialog, then the same apply as the icon menu.
    function bulkEdit(indices) {
        shell.openBulkEdit(indices.length, hostModel.groupNames(), changes => bulkApply(indices, changes));
    }

    function bulkMove(indices) {
        const choices = ["(top level)"].concat(hostModel.groupNames());
        prompt.ask(qsTr("Move to folder"), qsTr("Folder for %1 entries (type a new name to create it):").arg(indices.length), "", choices, 0, name => bulkApply(indices, {
            "group": name
        }));
    }

    function bulkDelete(indices) {
        const at = currentRow;
        ask(qsTr("Remove %1 entries from config?").arg(indices.length), qsTr("Remove"), () => {
            finish(hostModel.bulkDelete(indices));
            keepRow(at);
        });
    }

    function copyCommand(index) {
        finish(hostModel.copyCommand(index));
    }

    function copyAddress(index) {
        finish(hostModel.copyAddress(index));
    }

    function testConnection(index) {
        shell.panes.testConnection(hostModel.entryJson("connection", index));
    }

    function runNettool(key, index) {
        const o = hostModel.nettool(index, key);
        if (o.warning)
            inform(o.warning, qsTr("Network tools"), "warning");
        else if (o.cmd && shell.openInner)
            shell.openInner(o.cmd, o.title, "embedded", "");
    }

    function openShell(path) {
        if (shell.newLocalShell)
            shell.newLocalShell(path);
    }

    // The menu-bar actions that act on the list's current row.
    function copyFromSelection() {
        const i = info(currentRow);
        if (!i)
            inform(qsTr("Select a connection in the Hosts panel first."));
        else if (i.kind !== "connection")
            inform(qsTr("Copy command applies to SSH/RDP connections only (not favorites)."));
        else
            copyCommand(i.index);
    }

    function testFromSelection() {
        const i = info(currentRow);
        if (!i || i.kind !== "connection")
            inform(qsTr("Select an SSH / RDP / VNC connection in the Hosts panel first."));
        else
            testConnection(i.index);
    }

    function nettoolFromSelection(key) {
        const i = info(currentRow);
        if (!i || i.kind !== "connection" || i.protocol === "serial")
            inform(qsTr("Select a host (SSH / RDP / VNC / Telnet) in the Hosts panel first."), qsTr("Network tools"));
        else
            runNettool(key, i.index);
    }

    // ---- keys: forwarded to HostsKeys.qml ----------------------------------------------

    function listKey(event) { return keys.listKey(event); }

    // ---- menus: forwarded to HostsMenus.qml ---------------------------------------------

    function buildContextMenu(row) { return menus.buildContextMenu(row); }
    function openContextMenu(row, x, y) { return menus.openContextMenu(row, x, y); }
    function importAction(id) { return menus.importAction(id); }
    function buildAddMenu() { return menus.buildAddMenu(); }
    function buildShellMenu() { return menus.buildShellMenu(); }
    function popupShellMenu() { return menus.popupShellMenu(); }
    function unavailableKinds() { return menus.unavailableKinds(); }
    function kindNote(kind) { return menus.kindNote(kind); }

    // ---- drag & drop (SidebarTree) -----------------------------------------------------

    function dropTarget(x, y) {
        const row = listView.indexAt(x, y + listView.contentY);
        const item = row >= 0 ? (listView.itemAtIndex(row) as HostRow) : null;
        const fraction = item ? Math.min(1, (y + listView.contentY - item.y) / item.bodyHeight) : 0;
        return {
            "row": row,
            "fraction": fraction
        };
    }

    function dragOver(x, y) {
        const t = dropTarget(x, y);
        listView.dropRow = t.row;
        listView.dropZone = t.row >= 0 ? hostModel.dropZone(t.row, t.fraction) : -1;
        // Auto-scroll near the edges, as QAbstractItemView does.
        const edge = 16;
        if (y < edge)
            listView.contentY = Math.max(0, listView.contentY - 8);
        else if (y > listView.height - edge)
            listView.contentY = Math.max(0, Math.min(listView.contentHeight - listView.height, listView.contentY + 8));
    }

    function dropRows(current, selected, row, fraction) {
        finish(hostModel.dropRows(current, selected, row, fraction));
    }

    function endDrag(x, y, drop) {
        const t = dropTarget(x, y);
        const zone = listView.dropZone;
        listView.dropRow = -1;
        listView.dropZone = -1;
        if (drop && (t.row < 0 || zone >= 0))
            dropRows(currentRow, selection, t.row, t.fraction);
    }

    Component.onCompleted: {
        hostModel.refresh();
        shell.listSummary = Qt.binding(() => hostModel.status);
        shell.saveToHosts = conn => panel.saveFromTab(conn);
        shell.recentHosts = hostModel.recentHosts();
        shell.openRecentHost = index => panel.openEntry({kind: "connection", index: index});
        Qt.callLater(updateAvailability);
        const a = shell.shellActions;
        const live = (id, hook) => {
            const act = a.actions[id];
            act.enabled = Qt.binding(() => act.handler !== null && panel.shell[hook] !== null);
        };
        const unavailable = unavailableKinds();
        // From the focused list (Ctrl+Shift+N there) a new entry goes into the selected
        // folder; from anywhere else to the top level.
        const here = () => listView.activeFocus ? folderAt(currentRow) : "";
        for (const kind of ["ssh", "rdp", "vnc", "telnet", "serial", "favorite"]) {
            a.handle("file.new." + kind, () => addEntry(kind, here()));
            live("file.new." + kind, "openEditor");
            if (unavailable[kind]) {
                const act = a.actions["file.new." + kind];
                act.enabled = false;
                act.text = act.text + " (" + kindNote(kind) + ")";
            }
        }
        a.handle("file.new.folder", () => addGroup("")); // Ctrl+N in the list: hostlist.new_folder
        a.handle("edit.search_hosts", () => {
            // The field may be behind the Files tab or in a hidden panel.
            shell.sidebarVisible = true;
            shell.sideTabBar.currentIndex = 0;
            focusFilter();
        });
        a.handle("edit.copy_conn_command", () => copyFromSelection());
        a.handle("tools.test_connection", () => testFromSelection());
        for (const id of ["edit.copy_conn_command", "tools.test_connection"]) {
            const act = a.actions[id];
            act.enabled = Qt.binding(() => {
                const i = panel.info(panel.currentRow);
                return act.handler !== null && i !== null && i.kind === "connection";
            });
        }
        for (const t of tools) {
            const id = "tools.net." + t[0];
            a.handle(id, () => nettoolFromSelection(t[0]));
            const act = a.actions[id];
            act.enabled = Qt.binding(() => {
                const i = panel.info(panel.currentRow);
                return act.handler !== null && panel.shell.openInner !== null && i !== null && i.kind === "connection" && i.protocol !== "serial";
            });
        }
    }

    // Ctrl+L focuses the search from anywhere in the panel (never a window shortcut).
    Keys.onPressed: event => {
        if (event.key === Qt.Key_L && (event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) === Qt.ControlModifier) {
            focusFilter();
            event.accepted = true;
        }
    }

    HostListModel {
        id: hostModel

        // A refresh rebuilds every row and puts the list back at the top; a change made in
        // place (duplicate, rename, move) keeps where the user was. A new filter starts at the top.
        property real keptY: 0
        property string keptFilter: ""

        onModelAboutToBeReset: {
            selectionOps.dropFold();
            keptY = listView.contentY - listView.originY;
            keptFilter = panel.search.text;
        }
        onModelReset: {
            Qt.callLater(panel.updateAvailability);
            panel.selection = [];
            panel.currentRow = -1;
            panel.anchorRow = -1;
            panel.editingRow = -1;
            if (keptFilter !== panel.search.text)
                return;
            // After this event (a reveal follows the refresh at once and would measure rows that
            // are not laid out yet): back to the kept place, then the current row in sight.
            Qt.callLater(() => {
                listView.forceLayout();
                listView.contentY = listView.originY + Math.max(0, Math.min(keptY, listView.contentHeight - listView.height));
                if (panel.currentRow >= 0)
                    listView.positionViewAtIndex(panel.currentRow, ListView.Contain);
            });
        }
    }

    Connections {
        target: panel.shell.controller

        function onConfigChanged() {
            panel.finishFold();
            panel.updateHostSessions();
            discovery.sync();
            hostModel.refresh();
            panel.shell.recentHosts = hostModel.recentHosts();
            Qt.callLater(panel.updateAvailability);
        }
    }

    Connections {
        target: panel.shell.sideTabBar
        function onCurrentIndexChanged() {
            Qt.callLater(panel.updateAvailability);
        }
    }

    Connections {
        target: hostModel
        function onAvailabilityChanged(statuses, enabled) {
            panel.availabilityByHost = statuses;
            panel.availabilityEnabled = enabled;
            panel.availabilityNow = Date.now();
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: 12
        anchors.topMargin: 12
        anchors.rightMargin: 10
        anchors.bottomMargin: 10
        spacing: 9

    // The search with compact Add ▾ / local-shell buttons beside it.
    HostsToolbar {
        id: toolbar
        panel: panel
        Layout.fillWidth: true
    }

        QQC2.Frame {
            Layout.fillWidth: true
            Layout.fillHeight: true
            padding: 2

            ColumnLayout {
                anchors.fill: parent
                spacing: 0

                QQC2.Label {
                    Layout.fillWidth: true
                    visible: hostModel.hint !== ""
                    text: hostModel.hint
                    font.italic: true
                    wrapMode: Text.Wrap
                    horizontalAlignment: Text.AlignHCenter
                    padding: 6
                }

                ListView {
                    id: listView
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    QQC2.ScrollBar.vertical: QQC2.ScrollBar {
                        id: vbar
                    }
                    rightMargin: vbar.visible ? vbar.width : 0

                    property int dropRow: -1
                    property int dropZone: -1

                    objectName: "hostList"
                    model: hostModel
                    clip: true
                    focus: true
                    activeFocusOnTab: true
                    // Desktop list: wheel and scroll bar scroll it, a mouse drag is DnD.
                    // (Outside a ScrollView a non-interactive ListView ignores the wheel.)
                    interactive: true
                    boundsBehavior: Flickable.StopAtBounds
                    Accessible.role: Accessible.List
                    Accessible.name: qsTr("Hosts and favorites")
                    Keys.onPressed: event => panel.listKey(event)
                    onCountChanged: panel.updateEmpty()

                    // Flickable's own wheel handling restarts its scroll animation on every event and
                    // drops the unfinished distance, so a fast (free-spinning) wheel crawls.
                    Kirigami.WheelHandler {
                        target: listView
                    }

                    // Clicks below the last row (behind the rows): clear the selection;
                    // right-click: the empty-space menu.
                    MouseArea {
                        parent: listView
                        z: -1
                        anchors.fill: parent
                        acceptedButtons: Qt.LeftButton | Qt.RightButton
                        preventStealing: true
                        onPressed: mouse => {
                            listView.forceActiveFocus(Qt.MouseFocusReason);
                            panel.finishFold();
                            if (!(mouse.modifiers & (Qt.ControlModifier | Qt.ShiftModifier)))
                                panel.setCurrent(-1, true);
                            if (mouse.button === Qt.RightButton)
                                panel.openContextMenu(-1, mouse.x, mouse.y);
                        }
                    }

                    Kirigami.PlaceholderMessage {
                        parent: listView
                        anchors.centerIn: parent
                        width: parent.width - Kirigami.Units.gridUnit * 2
                        visible: panel.noConnections && panel.search.text === ""
                        icon.name: "network-server"
                        text: qsTr("No connections yet")
                        explanation: qsTr("Add a host, or bring in the ones you already use.")
                        helpfulAction: Kirigami.Action {
                            icon.name: "list-add"
                            text: qsTr("New SSH connection…")
                            enabled: panel.shell.openEditor !== null
                            onTriggered: panel.addEntry("ssh", "")
                        }

                        QQC2.Button {
                            readonly property var act: panel.importAction("file.import.ssh_config")

                            Layout.alignment: Qt.AlignHCenter
                            icon.name: "document-import"
                            text: qsTr("Import ~/.ssh/config hosts…")
                            enabled: act !== null && act.enabled
                            onClicked: act.trigger()
                        }
                    }

                    delegate: HostRow {
                        id: rowItem

                        required property int connectionIndex

                        fold: index > selectionOps.foldHeader && index <= selectionOps.foldLast ? selectionOps.fold : 1
                        turn: index === selectionOps.foldHeader ? selectionOps.fold : expanded ? 1 : 0

                        sessionOpen: panel.openHostIndices.includes(connectionIndex)
                        sessionLost: !sessionOpen && panel.lostHostIndices.includes(connectionIndex)
                        availabilityEnabled: panel.availabilityEnabled && connectionIndex >= 0
                        availability: {
                            const result = panel.availabilityByHost[connectionIndex];
                            return result && (!result.expires || result.expires > panel.availabilityNow) ? result : null;
                        }
                        readonly property string workloadHost: draggable ? discovery.hostKeys[connectionIndex] ?? "" : ""
                        workloadInfo: discovery.results[workloadHost] ?? null
                        workloadNeedle: discovery.needle
                        workloadsExpanded: foundWorkloads.length > 0 || discovery.expanded(workloadHost)
                        compact: !panel.detailed
                        labelBadge: panel.labelBadges
                        selected: panel.selection.includes(index)
                        current: index === panel.currentRow && listView.activeFocus
                        dropZone: listView.dropRow === index ? listView.dropZone : -1
                        cut: panel.clipVersion >= 0 && panel.hosts.isCut(index)
                        // (A delegate being made has index -1 for a moment.)
                        editing: panel.editingRow >= 0 && index === panel.editingRow
                        onCommitRequested: (text, blur) => {
                            const err = panel.commitRename(index, text, blur);
                            if (err !== "" && blur)
                                panel.cancelRename(true);
                            else
                                rowItem.renameError = err;
                        }
                        onCancelRequested: panel.cancelRename(false)
                        onWorkloadsToggled: expanded => discovery.setExpanded(workloadHost, expanded)
                        onWorkloadsRefresh: panel.refreshWorkloads(connectionIndex)
                        onWorkloadCopy: text => panel.shell.panesArea?.copyText(text)
                        onWorkloadNavigate: delta => {
                            listView.forceActiveFocus(Qt.ShortcutFocusReason);
                            panel.setCurrent(Math.min(index + delta, listView.count - 1), true);
                        }
                        onWorkloadFocused: child => {
                            panel.currentRow = index;
                            const p = child.mapToItem(listView, 0, 0);
                            if (p.y < 0)
                                listView.contentY += p.y;
                            else if (p.y + child.height > listView.height)
                                listView.contentY += p.y + child.height - listView.height;
                        }
                        onWorkloadRequested: workload => {
                            const entry = hostModel.openJson("connection", connectionIndex);
                            if (entry !== "" && panel.shell.panesArea)
                                panel.shell.panesArea.openWorkload(entry, workload);
                        }

                        MouseArea {
                            id: rowMouse

                            property point origin
                            property bool dragging: false
                            property bool pendingSingle: false

                            width: rowItem.width
                            height: rowItem.bodyHeight
                            enabled: !rowItem.editing // clicks go to the rename field
                            acceptedButtons: Qt.LeftButton | Qt.RightButton
                            // The list is interactive only for the wheel: it must not take a fast drag.
                            preventStealing: true

                            onPressed: mouse => {
                                listView.forceActiveFocus(Qt.MouseFocusReason);
                                origin = Qt.point(mouse.x, mouse.y);
                                dragging = false;
                                pendingSingle = false;
                                const ctrl = mouse.modifiers & Qt.ControlModifier;
                                const shift = mouse.modifiers & Qt.ShiftModifier;
                                if (mouse.button === Qt.LeftButton && rowItem.arrowHit(mouse.x)) {
                                    panel.toggle(rowItem.index);
                                    return;
                                }
                                if (selectionOps.foldHeader >= 0) {
                                    selectionOps.pressDuringFold(rowItem.index, mouse.button, mouse.modifiers, mapToItem(listView, mouse.x, mouse.y));
                                    return;
                                }
                                if (shift && panel.anchorRow >= 0) {
                                    panel.currentRow = rowItem.index;
                                    panel.selectRange(panel.anchorRow, rowItem.index);
                                } else if (ctrl) {
                                    panel.currentRow = rowItem.index;
                                    panel.toggleSelected(rowItem.index);
                                } else if (rowItem.selected) {
                                    // Kept for a drag of the whole selection or the menu.
                                    panel.currentRow = rowItem.index;
                                    pendingSingle = mouse.button === Qt.LeftButton;
                                } else {
                                    panel.setCurrent(rowItem.index, true);
                                }
                                if (mouse.button === Qt.RightButton) {
                                    const p = mapToItem(listView, mouse.x, mouse.y);
                                    panel.openContextMenu(rowItem.index, p.x, p.y);
                                }
                            }
                            onPositionChanged: mouse => {
                                if (!(mouse.buttons & Qt.LeftButton))
                                    return;
                                const p = mapToItem(listView, mouse.x, mouse.y);
                                if (!dragging) {
                                    const far = Math.abs(mouse.x - origin.x) + Math.abs(mouse.y - origin.y) >= Application.styleHints.startDragDistance;
                                    // The Recent section is not draggable.
                                    if (!far || !rowItem.draggable)
                                        return;
                                    dragging = true;
                                    pendingSingle = false;
                                }
                                panel.dragOver(p.x, p.y);
                            }
                            onReleased: mouse => {
                                if (dragging) {
                                    const p = mapToItem(listView, mouse.x, mouse.y);
                                    dragging = false;
                                    panel.endDrag(p.x, p.y, true);
                                } else if (pendingSingle) {
                                    panel.setCurrent(rowItem.index, true);
                                }
                                pendingSingle = false;
                            }
                            onCanceled: {
                                if (dragging)
                                    panel.endDrag(0, 0, false);
                                dragging = false;
                            }
                            onDoubleClicked: mouse => {
                                if (mouse.button === Qt.LeftButton && !rowItem.arrowHit(mouse.x))
                                    panel.activate(rowItem.index);
                            }
                        }
                    }
                }
            }
        }
    }

    HostsSelection {
        id: selectionOps
        panel: panel
    }

    HostsKeys {
        id: keys
        panel: panel
    }

    HostsMenus {
        id: menus
        panel: panel
    }

    HostsDialogs {
        id: dialogs
        panel: panel
    }
}
