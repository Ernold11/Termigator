pragma ComponentBehavior: Bound
import QtQuick
import Termigator

// The Files side tab: side-dock switching. An active SSH tab brings the Files tab to the front and
// points the panel at its connection, a local shell shows this machine's files there; anything
// else (RDP, no tabs) brings Hosts back. The panel follows the folder the active session reports with OSC 7 (`remoteCwd`). A Files
// tab is its own browser, so the side panel rests for it. With window.sidebar_keep_tab the panel still
// follows the active tab, but the side tab in front stays the user's choice.
Item {
    id: side

    required property var shell
    readonly property var host: shell.filesHost
    readonly property var area: shell.panesArea
    readonly property var tab: area ? area.activeTab : null
    readonly property var containerTab: tab && tab.workload && tab.workload.runtime ? tab : null
    // The side dock sits beside the active tab: an SSH terminal or local shell shows the same
    // metrics in its own footer.
    readonly property bool terminalVisible: tab !== null && (containerTab !== null || host.connOf(tab) !== null || isLocalShell(tab))
    property var panel: null
    property var session: null
    // The side dock's minimum width (ShellWindow.qml): the panel's toolbar must fit on one row.
    readonly property real minimumPanelWidth: panel ? panel.minimumPanelWidth : 0

    // The Files panel is the heavy part of this tab: create it on the first Files tab / SSH
    // session, not at startup (the benchmark showed ~45 ms and ~5 MB of window startup).
    function ensurePanel() {
        if (panel)
            return;
        if (!session)
            session = host.newSession("files_two_pane_side");
        panel = panelComponent.createObject(side, {
            "session": session,
            "files": session.files,
            "transfers": session.transfers
        });
        panel.hasVisibleTerminal = Qt.binding(() => side.terminalVisible);
        panel.containerMode = Qt.binding(() => side.containerTab !== null);
        panel.anchors.fill = side;
    }

    // Who runs the terminal (`sudo su func`): Files' own connection lists the processes below the
    // shell the folder-tracking start reported (remote::terminal_user), once the terminal has been
    // quiet for a tick after new output. `typeFor`: the shell the banner's button asked for.
    property int seenOutput: -1
    property int probedOutput: -1
    property int typeFor: 0

    function sshSession() {
        const t = tab;
        return panel && !panel.localMode && containerTab === null && t && t.session && host.connOf(t) !== null ? t.session : null;
    }

    function probeUser() {
        const s = sshSession();
        if (!s || session.files.userSwitchMode() === "off")
            return;
        const n = s.core.outputCount();
        if (n !== seenOutput) {
            seenOutput = n; // output still coming: wait for a quiet tick
            return;
        }
        if (n !== probedOutput && session.files.probeTerminalUser(s.core.shellPid()))
            probedOutput = n;
    }

    // A probe answered: type the folder hook into the new user's shell if asked to ("always", or
    // the banner's button) — only into the bash/zsh prompt this tab's probe just found in front,
    // once per shell. ^U first, so a half-typed command line is never run with it.
    function userProbed() {
        const s = sshSession();
        const u = panel && session.files.terminalUser ? JSON.parse(session.files.terminalUser) : null;
        if (!s || !u || u.root !== s.core.shellPid() || !u.snippet || u.pid === panel.trackedShellPid)
            return;
        if (u.pid !== typeFor && session.files.userSwitchMode() !== "always")
            return;
        typeFor = 0;
        panel.trackedShellPid = u.pid;
        s.ext.sendText("\x15 " + s.core.osc7Snippet() + "\n"); // a leading space keeps it out of the history
    }

    // The banner's button: probe again first, the prompt may be gone since the banner came up.
    function followShell() {
        const s = sshSession();
        const u = panel ? panel.userSwitch : null;
        if (!s || !u)
            return;
        typeFor = u.pid;
        session.files.probeTerminalUser(s.core.shellPid());
    }

    Timer {
        interval: 1500
        repeat: true
        running: side.panel !== null && !side.panel.localMode && side.tab !== null && !!side.tab.session
        onTriggered: side.probeUser()
    }

    Connections {
        target: side.panel

        function onShellTrackingRequested() {
            side.followShell();
        }
    }

    Connections {
        target: side.session ? side.session.files : null

        function onTerminalUserProbed() {
            side.userProbed();
        }
    }

    function showSideTab(index) {
        if (!shell.sidebarKeepTab)
            shell.sideTabBar.currentIndex = index;
    }

    // Points the panel at the active tab's connection and shows the matching side tab.
    function update() {
        seenOutput = -1;
        probedOutput = -1;
        typeFor = 0;
        const t = tab;
        const container = !!(t && t.workload && t.workload.runtime);
        const conn = container ? Object.assign({}, t.conn, {
            "container": {"runtime": t.workload.runtime, "id": t.workload.id, "name": t.workload.name}
        }) : host.connOf(t);
        if (conn !== null) {
            ensurePanel();
            showSideTab(1);
            const json = JSON.stringify(conn);
            const label = container
                ? qsTr("%1 on %2").arg(t.workload.name).arg(helper.entryLabel(JSON.stringify(t.conn)))
                : t.title || helper.entryLabel(json);
            // Two tabs may run shells in the same container but own different folders.
            if (container)
                session.files.setTarget("", "");
            session.files.setTarget(json, label);
            // The panel's position is per tab (R21): remember what it showed here and go to
            // this tab's folder (following on: its terminal's, paused/off: what Files showed).
            session.files.activateTab(t.tabId);
            const cwd = t.session ? t.session.remoteCwd : "";
            if (cwd && !container)
                session.files.terminalReported(cwd);
        } else if (isLocalShell(t)) {
            // A local shell: the panel shows this machine's files, following the shell's folder.
            ensurePanel();
            session.files.setTarget("", "");
            session.files.activateTab(t.tabId);
            panel.localMode = true;
            followLocal();
            showSideTab(1); // the shell's files in front, as for SSH
        } else {
            if (session)
                session.files.setTarget("", "");
            // No shell in front (none left, or a Files / RDP tab): this machine's files go too.
            if (panel)
                panel.localMode = false;
            showSideTab(0);
        }
        if (panel && conn !== null)
            panel.localMode = false;
    }

    // An embedded tab that runs a plain command, not a connection.
    function isLocalShell(t) {
        return !!t && t.embedded && !t.workload && t.conn === null && !!t.session;
    }

    // The shell's folder, read every second: only a new folder counts as a cd (it ends a pause
    // the user made by going elsewhere in Files), and the Follow button decides.
    function followLocal() {
        const t = tab;
        if (!panel || !panel.local || !isLocalShell(t))
            return;
        const files = session.files;
        const dir = t.session.localCwd();
        if (dir === "")
            return;
        files.terminalReported(dir);
        if (files.followOn && dir !== panel.local.currentDir())
            panel.local.setDir(dir);
    }

    // The shell's folder is read, not pushed: every second while a local shell is in front.
    Timer {
        interval: 1000
        running: side.panel !== null && side.panel.localMode
        repeat: true
        onTriggered: side.followLocal()
    }

    onTabChanged: update()

    Component.onCompleted: {
        if (tab)
            update();
    }

    // A click on the Files tab with no SSH session still shows the panel (and its last state).
    Connections {
        target: side.shell.sideTabBar

        function onCurrentIndexChanged() {
            if (side.shell.sideTabBar.currentIndex === 1)
                side.ensurePanel();
        }
    }

    FilesHelper {
        id: helper
    }

    // "Follow terminal folder": the active session's shell reported a new directory.
    Connections {
        target: side.tab && side.tab.session ? side.tab.session : null
        ignoreUnknownSignals: true

        // A local shell goes through followLocal() only: OSC 7 spells the same folder in another
        // way (/C:/x, or through a symlink), which would count as a cd.
        function onRemoteDirectoryChanged(path) {
            if (side.panel && side.containerTab === null && !side.isLocalShell(side.tab))
                side.panel.files.terminalReported(path);
        }
    }

    // Made with its session as an initial property: a binding to it would be read once before it is set.
    Component {
        id: panelComponent

        FilesPanel {
            statusInFooter: true
            onLocalFollowRequested: side.followLocal()
        }
    }
}
