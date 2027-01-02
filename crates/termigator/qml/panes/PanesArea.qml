import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator

// Terminal panes, tabs, detached windows and session restore. ShellWindow's
// `panesComponent`. The pane tree lives in PanesController (panes_qobj.rs); every change goes through it and then sync(), which updates the views.
//
// What it sets on the shell: openConnection, quickConnectHandler, openInner, newLocalShell,
// liveSessions, the window title, the handlers of the pane / tab actions (file.new_tab,
// view.split_*, view.focus_pane_*, view.move_tab_*, view.close_pane, view.next_tab / prev_tab, tabs.goto_*,
// session.rename /
// duplicate / reconnect / detach / close_tab), and `last_session` on shuttingDown()
// (window.session_restore); restores it at start. Connection tabs keep their entry in
// PaneTab.conn (detectDistro: one opened from the host list).
//
// Tab contents (terminal, Files, RDP on Windows — qml/rdp/) — set or call these here:
//   tabContent        Component of a tab's view; the terminal area sets the terminal
//                     (qml/terminal/); the
//                     placeholder at the bottom is the fallback. Created for a tab wherever it is shown with `tab` (its PaneTab)
//                     and destroyed and created again when the tab moves (split, detach, attach),
//                     so keep the session in `tab.session`. `visible` = the tab is current in its
//                     pane / window; `visible && Window.active` = the user sees it (attention).
//                     A tab's own PaneTab.content (Files) replaces it for that tab.
//   PaneTab           the tab's model: what PanesArea sets, what the view's owner sets
//                     (live, iconName, toolTip, textColor, logActive, recordingActive, session,
//                     closeQuestion) and the signals closing / logRequested / recordingRequested.
//   addTab(props, where, at)  a new tab: props = PaneTab properties (title, inner, conn, extraEnv,
//                     embedded, content, iconName…); where = {pane: id} or {window: id}, default
//                     the active pane; at = index (only with `where`). Returns its PaneTab.
//   closeTab(tab, keepPane, sure)   asks tab.closeQuestion(), then about a live session (unless sure); emits tab.closing.
//   restartTab(tab)   the session again in the same slot, pane or window (the R key, the
//                     disconnect notice); tabReopened(old, new) follows, as for Reconnect.
//   unlockVault       the vault area sets: fn(retry, cancelled) asks for the master password,
//                     then calls retry() once unlocked, else cancelled() (optional).
//                     Unset: the "Cannot decrypt" warning.
//   testConnection    ToolsHost sets: fn(connJson) for "Test connection…" of a tab and of the host list.
//   disconnectNotice  the sidebar sets: fn(tab, label, livedSeconds), called for a connection
//                     tab that
//                     ended on its own while window.notify_on_disconnect is on.
//   The snapshot stores every `embedded` tab as {title, conn (without password) or inner}.
FocusScope {
    id: area

    required property var shell
    property Component tabContent: placeholderContent
    property var unlockVault: null
    property var testConnection: null
    property var disconnectNotice: null

    readonly property alias controller: controller
    readonly property alias tabComponent: tabComponent
    readonly property alias logWindowComponent: logWindowComponent
    readonly property alias rdpHost: rdpTabs
    readonly property alias terminalHost: terminals
    readonly property alias messageBox: messageBox
    readonly property alias questionBox: questionBox
    property var tabList: []
    property var logWindows: [] // containers' logs in windows of their own; their tabs are not in tabList
    property var paneViews: ({})
    property var windows: ({})
    property var tabLoc: ({}) // tab id -> {pane, index} or {window, index}
    // window.new_tab_picker (Settings → Application; default on Windows only, issue #6): File →
    // New tab asks where to connect instead of opening the local shell.
    property bool newTabPicker: readNewTabPicker()
    property int activePane: 0
    // window.active_pane_line: the accent line over that pane.
    property bool activeLine: readActiveLine()
    property int paneCount: 1
    property var activeTab: null
    property var activeView: null
    readonly property int liveCount: tabList.filter(t => t.embedded && t.working).length
    property var rootSplit: null
    property string shapeKey: ""
    // True while rebuild() moves the panes: focus jumping between them then is not the user's
    // choice, and acting on it re-entered sync() and rebuilt again until the JS stack overflowed.
    property bool rebuilding: false
    property size pendingWindowSize: Qt.size(0, 0)
    readonly property alias picker: picker
    property alias tabDrag: tabDragger.tabDrag // see TabDrag.qml
    readonly property string tabMime: "application/x-termigator-tab"
    readonly property real dockGuide: 40 // the side of a dock cross square (hitZone's `guide`)

    signal tabReopened(var oldTab, var newTab)

    function tabById(id) {
        return tabList.find(t => t.tabId === id) || null;
    }

    // Titles over 32 characters are cut to 31 plus "…" (code points, not UTF-16 units).
    function shortTitle(title) {
        const cp = [...title];
        return cp.length <= 32 ? title : cp.slice(0, 31).join("") + "…";
    }

    function logWindowOf(tab) {
        return logWindows.find(w => w.tab === tab) ?? null;
    }

    function viewOf(tab) {
        const l = tab ? tabLoc[tab.tabId] : undefined;
        if (!l)
            return null;
        return l.window !== undefined ? windows[l.window].view : paneViews[l.pane];
    }

    function readActiveLine(): bool {
        return shell.controller.windowBool("active_pane_line", true);
    }

    function readNewTabPicker() {
        return shell.controller.windowBool("new_tab_picker", Qt.platform.os === "windows");
    }

    function message(text) {
        messageBox.text = text;
        messageBox.open();
    }

    // `yesText`: the button that runs yes().
    function ask(text, yesText, yes) {
        questionBox.text = text;
        questionBox.yesText = yesText;
        questionBox.yes = yes;
        questionBox.open();
    }

    // ---- the layout -> the views

    function sync() {
        const layout = controller.layout();
        const loc = {};
        for (const l of layout.tab_loc)
            loc[l.tab] = l.window !== undefined ? {
                "window": l.window,
                "index": l.index
            } : {
                "pane": l.pane,
                "index": l.index
            };
        const seenPanes = {};
        for (const p of layout.panes) {
            seenPanes[p.id] = true;
            if (paneViews[p.id])
                paneViews[p.id].main = p.main;
            else
                paneViews[p.id] = paneComponent.createObject(paneHolder, {
                    "area": area,
                    "paneId": p.id,
                    "main": p.main
                });
        }
        const seenWindows = {};
        for (const d of layout.detached)
            seenWindows[d.id] = true;
        tabLoc = loc;
        for (const p of layout.panes)
            paneViews[p.id].setTabs(p.tabs, p.current);
        const hadFocus = area.activeFocus;
        const rebuilt = layout.shape_key !== shapeKey;
        if (rebuilt) {
            rebuild(layout.root);
            shapeKey = layout.shape_key;
        }
        for (const id in paneViews) {
            if (!seenPanes[id]) {
                paneViews[id].destroy();
                delete paneViews[id];
            }
        }
        const fresh = [];
        for (const d of layout.detached) {
            let w = windows[d.id];
            if (!w) {
                // The size of the pane the tab came from, at least 480x320. A copy: the property read
                // as it is stays a reference, and the reset below would make it 0x0.
                const main = paneViews[0];
                const size = pendingWindowSize.width > 0 ? Qt.size(pendingWindowSize.width, pendingWindowSize.height) : Qt.size(Math.max(480, main.width), Math.max(320, main.height));
                pendingWindowSize = Qt.size(0, 0);
                w = windowComponent.createObject(area, {
                    "area": area,
                    "windowId": d.id,
                    "width": size.width,
                    "height": size.height
                });
                windows[d.id] = w;
                fresh.push(w);
            }
            w.view.setTabs(d.tabs, d.current);
        }
        for (const id in windows) {
            if (!seenWindows[id]) {
                windows[id].destroy();
                delete windows[id];
            }
        }
        activePane = layout.active;
        paneCount = layout.panes.length;
        activeTab = paneViews[activePane].currentTab;
        activeView = activeTab ? paneViews[activePane].views[activeTab.tabId] : null;
        for (const w of fresh) {
            w.show();
            w.raise();
            w.requestActivate();
        }
        if (hadFocus && rebuilt)
            paneViews[activePane].focusCurrent(); // reparenting the panes dropped it
    }

    // Logs panes that overlap or have no room: the splitter did not lay them out after a rebuild.
    function checkLayout(when) {
        const ids = Object.keys(paneViews);
        const rects = ids.map(id => ({
                    "id": id,
                    "r": itemRect(paneViews[id])
                }));
        let bad = "";
        for (let i = 0; i < rects.length; ++i) {
            const a = rects[i].r;
            if (a.width < 1 || a.height < 1)
                bad += " pane " + rects[i].id + " has no room " + JSON.stringify(a);
            for (let j = i + 1; j < rects.length; ++j) {
                const b = rects[j].r;
                if (a.x < b.x + b.width - 1 && b.x < a.x + a.width - 1 && a.y < b.y + b.height - 1 && b.y < a.y + a.height - 1)
                    bad += " panes " + rects[i].id + "," + rects[j].id + " overlap " + JSON.stringify(a) + JSON.stringify(b);
            }
        }
        if (bad !== "")
            console.warn("termigator: stale pane layout (" + when + "):" + bad);
    }

    // A new splitter tree around the existing pane views (they and their tabs' views survive).
    function rebuild(json) {
        // Out of the old splitters before they go. Not to null: the panes would turn invisible and
        // visible again, which crashes QQuickSplitView (Qt 6); parkHolder keeps them visible.
        rebuilding = true;
        try {
            for (const id in paneViews)
                paneViews[id].parent = parkHolder;
            const old = rootSplit;
            rootSplit = buildSplit(json, splitHolder);
            rootSplit.anchors.fill = splitHolder;
            if (old)
                old.destroy();
        } finally {
            rebuilding = false;
        }
        Qt.callLater(nudgeLayout, true);
        layoutCheck.restart();
    }

    // A new SplitView sometimes keeps the panes where the old one had them until something resizes
    // it (dragging a handle did: two layouts on top of each other, a second tab bar's close
    // button). Flipping a child's `fill` makes it lay out again; the next tick flips it back.
    function nudgeLayout(again) {
        const walk = s => {
            for (let i = 0; i < s.count; ++i) {
                const c = s.itemAt(i);
                if (c.isSplit)
                    walk(c);
                c.fill = !c.fill;
            }
        };
        if (rootSplit)
            walk(rootSplit);
        if (again)
            Qt.callLater(nudgeLayout, false);
    }

    Timer {
        id: layoutCheck

        interval: 300
        onTriggered: area.checkLayout("300 ms later")
    }

    function buildSplit(json, parentItem) {
        const s = splitComponent.createObject(parentItem, {
            "orientation": json.orientation === "h" ? Qt.Horizontal : Qt.Vertical
        });
        for (const c of json.children) {
            if (c.type === "split")
                buildSplit(c, s);
            else
                paneViews[c.id].parent = s; // a SplitView adopts a new child item as its last
        }
        // Sizes the view never reported (0) split the space evenly.
        const n = s.count;
        const known = json.sizes.length === n && json.sizes.every(x => x > 0);
        for (let i = 0; i < n; ++i)
            s.itemAt(i).fill = i === n - 1; // a pane that was last before still has it set
        s.setShares(known ? json.sizes : Array(n).fill(1));
        return s;
    }

    // The splitters' current sizes into the tree, before it changes and before a snapshot.
    function syncSizes() {
        const walk = (s, path) => {
            const sizes = [];
            for (let i = 0; i < s.count; ++i) {
                const c = s.itemAt(i);
                sizes.push(Math.round(s.orientation === Qt.Horizontal ? c.width : c.height));
                if (c.isSplit)
                    walk(c, path.concat([i]));
            }
            controller.setSizes(JSON.stringify(path), JSON.stringify(sizes));
        };
        if (rootSplit)
            walk(rootSplit, []);
    }

    // ---- tabs

    function makeTab(id, props) { return tabOps.makeTab(id, props); }
    function addTab(props, where, at) { return tabOps.addTab(props, where, at); }
    function openLog(props) { return tabOps.openLog(props); }
    function closeLog(w) { return tabOps.closeLog(w); }
    function logToTab(w) { return tabOps.logToTab(w); }
    function reveal(tab) { return tabOps.reveal(tab); }
    function select(view, index) { return tabOps.select(view, index); }
    function setActive(pane) { return tabOps.setActive(pane); }
    function closeTab(tab, keepPane, sure) { return tabOps.closeTab(tab, keepPane, sure); }
    function closePane(sure) { return tabOps.closePane(sure); }
    function split(dock) { return tabOps.split(dock); }
    function moveTabToward(dock) { return tabOps.moveTabToward(dock); }
    function cycleTab(step) { return tabOps.cycleTab(step); }
    function gotoTab(n) { return tabOps.gotoTab(n); }
    function renameTab(tab) { return tabOps.renameTab(tab); }
    function applyRename(tab, text) { return tabOps.applyRename(tab, text); }
    function duplicateTab(tab) { return tabOps.duplicateTab(tab); }
    function reconnectTab(tab, sure) { return tabOps.reconnectTab(tab, sure); }
    function restartTab(tab, login) { return tabOps.restartTab(tab, login); }
    function readLogin(tab) { return tabOps.readLogin(tab); }
    function canDetach(tab) { return tabOps.canDetach(tab); }
    function detachTab(tab) { return tabOps.detachTab(tab); }
    function attachTab(tab) { return tabOps.attachTab(tab); }
    function closeWindow(id) { return tabOps.closeWindow(id); }
    function closeWindowTabs(id) { return tabOps.closeWindowTabs(id); }

    // ---- dragging a tab (TabDrag.qml; DockOverlay shows tabDrag)

    function itemRect(item, to) {
        const p = item.mapToItem(to || area, 0, 0);
        return Qt.rect(p.x, p.y, item.width, item.height);
    }

    function edgeRect(dock) {
        return tabDragger.edgeRect(dock);
    }

    function beginTabDrag(tab, view, handler) {
        return tabDragger.beginTabDrag(tab, view, handler);
    }

    function updateTabDrag(p, host) {
        return tabDragger.updateTabDrag(p, host);
    }

    function cancelTabDrag() {
        return tabDragger.cancelTabDrag();
    }

    function endHandlerDrag() {
        return tabDragger.endHandlerDrag();
    }

    function finishTabDrag() {
        return tabDragger.finishTabDrag();
    }

    function startSystemDrag() {
        return tabDragger.startSystemDrag();
    }

    function tabDragEntered(drag, host) {
        return tabDragger.tabDragEntered(drag, host);
    }

    function tabDragExited(host) {
        return tabDragger.tabDragExited(host);
    }

    function tabDropped(drop, host) {
        return tabDragger.tabDropped(drop, host);
    }

    function endSystemDrag(action, at) {
        return tabDragger.endSystemDrag(action, at);
    }

    // ---- opening (the shell's hooks)

    function open(inner, title, mode, env, error, props) {
        return paneOpen.openTab(inner, title, mode, env, error, props);
    }
    function openInner(inner, title, mode, extraEnvJson) { return paneOpen.openInner(inner, title, mode, extraEnvJson); }
    function screenSize() { return paneOpen.screenSize(); }
    function paneSize() { return paneOpen.paneSize(); }
    function openConnection(entryJson) { return paneOpen.openConnection(entryJson); }
    function connectSideBySide(entries) { paneOpen.connectSideBySide(entries); }

    function copyText(text) { terminals.copyText(text); }

    // The host's entry as a tab in `workload` (a container, its log or a guest) opens it, else null.
    function workloadEntry(entry, workload) {
        const command = controller.workloadCommand(workload.runtime || workload.kind,
                                                  workload.id || String(workload.vmid), workload.node || "", workload.logs === true);
        return command === "" ? null : Object.assign({}, entry, {
            "remote_command": command,
            "files_only": false,
            "use_mosh": false,
            "startup_commands": "",
            "auto_reconnect": false,
            "local_forwards": [],
            "remote_forwards": []
        });
    }

    // The open log of a container, in its window or a tab (a restored one goes by the name).
    function logTab(entry, workload) {
        const host = c => JSON.stringify(["label", "host", "port", "user", "proxy_jump"].map(k => c[k] ?? null).concat([].concat(c.extra_ssh_args ?? []).join(" ")));
        return logWindows.map(w => w.tab).concat(tabList).find(t => t.workload?.logs && t.workload.runtime === workload.runtime
            && [workload.id, workload.name].includes(t.workload.id) && host(t.conn) === host(entry));
    }

    function openWorkload(entryJson, workload) {
        if (workload.logs !== true && workload.available === false)
            return;
        const entry = workloadEntry(JSON.parse(entryJson), workload);
        const open = entry && workload.logs ? logTab(entry, workload) : null;
        if (open)
            return reveal(open.session?.finished ? restartTab(open) || open : open);
        if (entry)
            return paneOpen.openConnection(JSON.stringify(entry), workload);
    }
    function quickConnect(text) { return paneOpen.quickConnect(text); }
    function newLocalShell(shellPath) { return paneOpen.newLocalShell(shellPath); }
    function newLocalShellAt(shellPath, cwd) { return paneOpen.newLocalShellAt(shellPath, cwd); }
    function newShellIn(windowId) { return paneOpen.newShellIn(windowId); }

    // ---- menus (tab bar context menu, detached window tab menu)

    function tabMenuEntries(tab, detached) { return paneMenus.tabMenuEntries(tab, detached); }
    function shellMenuEntries() { return paneMenus.shellMenuEntries(); }

    // ---- start and exit

    function runningLabels(tabs) {
        return JSON.stringify(tabs.filter(t => t.working && t.environment !== "").map(t => ({
                    "title": t.title,
                    "environment": t.environment,
                    "embedded": t.embedded
                })));
    }

    function restore() {
        const list = controller.restore();
        if (list.length === 0)
            return;
        restoreFrom(list, 0, -1);
    }

    // Session restore: a sealed password with the vault locked asks for the master
    // password (a Cancel opens that tab without the password and the next one asks again); the
    // tabs after it wait for the answer. `skip`: the record whose question was just cancelled.
    function restoreFrom(list, from, skip) {
        for (let i = from; i < list.length; ++i) {
            const r = list[i];
            let props = {
                "title": r.title,
                "inner": r.inner
            };
            if (r.inner === undefined) {
                // Never the host itself in place of its container.
                const entry = r.workload ? workloadEntry(r.entry, r.workload) : r.entry;
                const p = entry ? controller.reopenPlan(JSON.stringify(entry)) : {};
                if (p.locked && unlockVault && skip !== i) {
                    unlockVault(() => restoreFrom(list, i, -1), () => restoreFrom(list, i, i));
                    return;
                }
                props = p.inner === undefined ? null : {
                    "title": r.title,
                    "inner": p.inner,
                    "conn": entry,
                    "workload": r.workload || null,
                    "sshUser": p.sshUser !== undefined ? p.sshUser : null,
                    "extraEnv": Object.keys(p.env).length > 0 ? p.env : null
                };
            }
            if (props)
                makeTab(r.tab, props);
            else
                controller.removeTab(r.tab, !r.detached); // a detached window's pane stays in place
        }
        sync();
    }

    function shutdown() {
        syncSizes();
        const records = {};
        for (const t of tabList) {
            if (t.embedded)
                records[t.tabId] = {
                    "title": t.title,
                    "conn": t.conn,
                    "inner": t.inner,
                    "workload": t.workload
                };
        }
        controller.saveSnapshot(JSON.stringify(records));
        for (const t of tabList.concat(logWindows.map(w => w.tab))) {
            t.closingByUser = true;
            t.closing();
        }
        for (const id in windows)
            windows[id].hide();
        for (const w of logWindows)
            w.hide();
    }

    objectName: "panesArea"

    PanesController {
        id: controller
    }

    Item {
        id: splitHolder

        anchors.fill: parent
    }

    DockOverlay {
        anchors.fill: splitHolder
        z: 10
        area: area
    }

    TabDrag {
        id: tabDragger

        anchors.fill: parent
        z: 11
        area: area
    }

    // Zero-size and visible: where the pane views wait while the splitters are rebuilt.
    Item {
        id: parkHolder

        width: 0
        height: 0
    }

    // Pane views live here (QObject parent) while the splitters around them come and go.
    Item {
        id: paneHolder

        visible: false
    }

    component SplitNode: QQC2.SplitView {
        id: node

        handle: SplitGrip {
            horizontal: node.orientation === Qt.Horizontal
        }
        readonly property bool isSplit: true
        property real prefSize: -1
        property bool fill: false
        // Each child's part of the room: the window or the side panel changing size keeps them,
        // dragging a handle sets them.
        property var shares: []
        readonly property real extent: orientation === Qt.Horizontal ? width : height

        function setShares(sizes) {
            const sum = sizes.reduce((a, b) => a + b, 0);
            shares = sizes.map(x => x / sum);
            spread();
        }
        function spread() {
            const room = extent - 8 * (count - 1); // SplitGrip
            if (resizing || shares.length !== count || room <= 0)
                return;
            for (let i = 0; i < count; ++i)
                itemAt(i).prefSize = shares[i] * room;
        }

        onExtentChanged: spread()
        onResizingChanged: {
            if (!resizing)
                setShares(Array.from({length: count}, (_, i) => orientation === Qt.Horizontal ? itemAt(i).width : itemAt(i).height));
        }

        QQC2.SplitView.fillWidth: fill
        QQC2.SplitView.fillHeight: fill
        QQC2.SplitView.preferredWidth: prefSize
        QQC2.SplitView.preferredHeight: prefSize
    }

    Component {
        id: splitComponent

        SplitNode {}
    }

    Component {
        id: paneComponent

        PaneView {}
    }

    Component {
        id: tabComponent

        PaneTab {}
    }

    Component {
        id: windowComponent

        DetachedWindow {}
    }

    Component {
        id: logWindowComponent

        LogWindow {}
    }

    // Until the terminal is set: the tab's title and command.
    Component {
        id: placeholderContent

        FocusScope {
            id: placeholder

            property var tab

            ColumnLayout {
                anchors.centerIn: parent
                width: Math.min(implicitWidth, parent.width - 2 * Kirigami.Units.largeSpacing)

                Kirigami.Heading {
                    Layout.fillWidth: true
                    level: 3
                    horizontalAlignment: Text.AlignHCenter
                    elide: Text.ElideRight
                    text: placeholder.tab ? placeholder.tab.title : ""
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.WrapAnywhere
                    textFormat: Text.PlainText
                    font: Kirigami.Theme.fixedWidthFont
                    text: placeholder.tab ? placeholder.tab.inner : ""
                }
            }
        }
    }

    ConnectionPicker {
        id: picker

        property int tabBefore: 0

        controller: area.shell.controller
        connect: text => area.quickConnect(text)
        localShell: () => area.newLocalShell("")
        openWorkload: target => area.openWorkload(JSON.stringify(target.conn), target.workload)
        onAboutToShow: {
            tabBefore = area.activeTab ? area.activeTab.tabId : 0;
            workloads = area.shell.workloadTargets();
        }
        // Closing gives the keyboard back to the tab that had it, after the new tab took it (#22).
        onClosed: {
            if (area.activeTab && area.activeTab.tabId !== tabBefore)
                area.viewOf(area.activeTab).focusCurrent();
        }
    }

    MessageBox {
        id: messageBox

        title: "Termigator"
        buttons: MessageDialog.Ok
    }

    MessageBox {
        id: questionBox

        property var yes: null

        title: "Termigator"
        buttons: MessageDialog.Yes | MessageDialog.No
        onButtonClicked: (button, role) => {
            const fn = yes;
            yes = null;
            if (button === MessageDialog.Yes && fn)
                fn();
        }
    }

    Connections {
        target: area.shell.controller

        function onConfigChanged() {
            area.newTabPicker = area.readNewTabPicker();
            area.activeLine = area.readActiveLine();
        }
    }

    // The saved passwords were locked: a command tab (scp, ssh-copy-id) cannot get its own again,
    // so Reconnect and Duplicate refuse. A connection's tab reads it from the entry again.
    Connections {
        target: area.shell.vaultHost ?? null

        function onPasswordsLocked() {
            for (const t of area.tabList.concat(area.logWindows.map(w => w.tab))) {
                if (t.conn) {
                    const old = t.conn; // a fresh object on every read
                    const conn = area.shell.vaultHost.withoutPlainPassword(old);
                    if (conn !== old)
                        t.conn = conn;
                    continue;
                }
                if (t.extraEnv === null)
                    continue;
                t.extraEnv = null;
                t.loginLost = true;
            }
        }
    }

    Connections {
        target: area.shell

        function onShuttingDown() {
            area.shutdown();
        }
    }

    // The terminal behind every embedded tab, the terminal actions and MultiExec.
    TerminalHost {
        id: terminals

        panes: area
    }

    // RDP tabs on Windows (the Remote Desktop control): `{rdp}` plans.
    RdpHost {
        id: rdpTabs

        panes: area
    }

    Component.onCompleted: {
        tabContent = terminals.viewComponent;
        sync();
        shell.panes = area;
        shell.openConnection = entryJson => area.openConnection(entryJson);
        shell.quickConnectHandler = text => area.quickConnect(text);
        shell.openInner = (inner, title, mode, env) => area.openInner(inner, title, mode, env);
        shell.newLocalShell = path => area.newLocalShell(path);
        shell.newLocalShellAt = (path, cwd) => area.newLocalShellAt(path, cwd);
        shell.liveSessions = Qt.binding(() => area.liveCount);
        // The window title names the active pane's current tab.
        shell.title = Qt.binding(() => {
            const t = area.activeTab ? area.activeTab.text.trim() : "";
            return t !== "" ? t + " — Termigator" : "Termigator";
        });
        const a = shell.shellActions;
        a.handle("file.new_tab", () => area.newTabPicker ? picker.start() : area.newLocalShell(""));
        a.handle("file.connect_to", () => picker.start());
        a.handle("view.split_left", () => area.split("left"));
        a.handle("view.split_right", () => area.split("right"));
        a.handle("view.split_up", () => area.split("top"));
        a.handle("view.split_down", () => area.split("bottom"));
        for (const [direction, dock] of [["left", "left"], ["right", "right"], ["up", "top"], ["down", "bottom"]]) {
            const id = "view.focus_pane_" + direction;
            a.handle(id, () => tabOps.focusPaneToward(dock));
            a.actions[id].enabled = Qt.binding(() => area.paneCount > 1);
        }
        a.handle("view.move_tab_left", () => area.moveTabToward("left"));
        a.handle("view.move_tab_right", () => area.moveTabToward("right"));
        a.handle("view.move_tab_up", () => area.moveTabToward("top"));
        a.handle("view.move_tab_down", () => area.moveTabToward("bottom"));
        a.handle("view.close_pane", () => area.closePane());
        a.handle("view.next_tab", () => area.cycleTab(1));
        a.handle("view.prev_tab", () => area.cycleTab(-1));
        for (let n = 1; n <= 8; ++n)
            a.handle("tabs.goto_" + n, () => area.gotoTab(n));
        a.handle("tabs.goto_last", () => area.gotoTab(9));
        a.handle("session.rename", () => {
            if (area.activeTab)
                area.renameTab(area.activeTab);
            else
                area.message(qsTr("No terminal tab to rename."));
        });
        a.handle("session.duplicate", () => area.duplicateTab(area.activeTab));
        a.handle("session.reconnect", () => area.reconnectTab(area.activeTab));
        a.handle("session.detach", () => {
            if (area.activeTab)
                area.detachTab(area.activeTab);
        });
        a.handle("session.close_tab", () => area.closeTab(area.activeTab));
        Qt.callLater(area.restore);
    }

    TabOps {
        id: tabOps
        area: area
    }

    PaneOpen {
        id: paneOpen
        area: area
    }

    PaneMenus {
        id: paneMenus
        area: area
    }
}
