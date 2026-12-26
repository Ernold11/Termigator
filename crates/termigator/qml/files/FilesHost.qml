import QtQuick
import QtQuick.Dialogs
import Termigator

// The Files side of the window. ShellWindow instantiates one; it sets the
// shell's hooks:
//   shell.openFilesTab(entryJson)          a Files tab for an entry (files_only entries, "Open files")
//   shell.openCommanderTab(entryJson?)     a Commander tab (two columns, one transfer queue); with
//                                          an entry the right side starts at that SSH host
//   shell.scpTransfer(entryJson, upload)   the host menu's one-shot scp (runs in a terminal tab)
// and keeps `shell.activeTransfers` (the close question counts them).
//
//   viewComponent        the content of a Files tab (a FilesPanel for `tab.session`)
//   newSession(key)      a FilesSession for the side panel
//   ensureSession(tab)   the tab's FilesSession, made on first use and kept in `tab.session`
//   ensureCommanderSession(tab)  the tab's CommanderSession, made on first use
//   reportTransfers      FilesSession tells how many of its transfers are active
//   runScp(...)          the end of the host menu's flow, once the paths are known
Item {
    id: host

    required property var shell
    readonly property alias viewComponent: filesViewComponent
    readonly property alias messageBox: box
    readonly property alias prompt: promptDialog
    property var counts: ({})
    readonly property var byTab: ({})
    // Names the queues; a box so that newSession() in a binding does not depend on itself.
    readonly property var serial: ({
            "n": 0
        })
    // Where a one-shot scp is asked for: the file, then the remote path.
    property string scpEntry: ""
    // The host a Commander tab being opened should start on the right (consumed by its session).
    property string pendingCommanderEntry: ""
    property string pendingCommanderLabel: ""

    visible: false

    function reportTransfers(key, n) {
        const c = Object.assign({}, counts);
        if (n > 0)
            c[key] = n;
        else
            delete c[key];
        counts = c;
        shell.activeTransfers = Object.values(c).reduce((a, b) => a + b, 0);
    }

    // A local path as a `file:` URL (FilesHelper: QUrl, right for Windows drive paths too).
    function fileUrl(p) {
        return helper.fileUrl(p);
    }

    function warn(text) {
        box.text = text;
        box.open();
    }

    function newSession(twoPaneKey) {
        serial.n += 1;
        return sessionComponent.createObject(host, {
            "host": host,
            "key": "files" + serial.n,
            "twoPaneKey": twoPaneKey
        });
    }

    // Looked up by tab id in a plain object, not in `tab.session`: this is called from the view's
    // `session` binding, which must not depend on the property it ends up setting.
    function ensureSession(tab) {
        let s = byTab[tab.tabId];
        if (!s) {
            s = newSession("files_two_pane_tabs");
            byTab[tab.tabId] = s;
            tab.session = s;
        }
        return s;
    }

    // What closing a card would lose: unfinished transfers, and edits still being watched.
    function closeQuestion(session, cores) {
        return [session.transfers.question(), editsQuestion(cores)].filter(t => t !== "").join("\n\n");
    }

    function editsQuestion(cores) {
        const names = [];
        for (const c of cores)
            if (c)
                names.push(...JSON.parse(c.editNames()));
        if (names.length === 0)
            return "";
        const shown = names.slice(0, 10).map(n => "  • " + n);
        if (names.length > 10)
            shown.push("  …");
        return qsTr("Opened with Edit here:\n%1\n\nChanges saved after closing are not uploaded. Close anyway?").arg(shown.join("\n"));
    }

    // The same for quitting: every session still alive (the side panel's, the cards').
    function quitQuestion() {
        const cores = [];
        for (const s of host.children)
            cores.push(s.files, s.leftSide && s.leftSide.files, s.rightSide && s.rightSide.files);
        return editsQuestion(cores);
    }

    // The host's files in a tab of their own, no terminal.
    function openTab(entryJson) {
        const area = shell.panesArea;
        if (!area)
            return null;
        const entry = JSON.parse(entryJson);
        const label = helper.entryLabel(entryJson);
        const tab = area.addTab({
            "title": "Files · " + label,
            "embedded": false,
            "conn": entry,
            "content": filesViewComponent,
            "toolTip": qsTr("%1 — files (SFTP)").arg(label)
        });
        const session = ensureSession(tab);
        session.files.setTarget(entryJson, label);
        tab.closeQuestion = () => closeQuestion(session, [session.files]);
        tab.closing.connect(() => {
            session.shutdown(); // stop its scp jobs
            delete byTab[tab.tabId];
            session.destroy();
        });
        helper.touchRecent(entryJson);
        shell.controller.persist();
        return tab;
    }

    // A Commander card: two columns (this computer / a host) with one shared transfer queue.
    // Its sides' FilesCores live in the view; the session keeps the queue and stops them.
    function ensureCommanderSession(tab) {
        let s = byTab[tab.tabId];
        if (!s) {
            serial.n += 1;
            s = commanderSessionComponent.createObject(host, {
                "host": host,
                "key": "commander" + serial.n,
                "openEntry": pendingCommanderEntry,
                "openLabel": pendingCommanderLabel
            });
            pendingCommanderEntry = "";
            pendingCommanderLabel = "";
            byTab[tab.tabId] = s;
            tab.session = s;
        }
        return s;
    }

    // A Commander card; with `entryJson` (an SSH host, "Open in Commander") the right side starts
    // at that host and the left one at the last local folder, as for a plain card.
    function openCommanderTab(entryJson) {
        if (!shell.commanderOn)
            return null;
        const area = shell.panesArea;
        if (!area)
            return null;
        const hasEntry = typeof entryJson === "string" && entryJson !== "" && helper.isSsh(entryJson);
        pendingCommanderEntry = hasEntry ? entryJson : "";
        pendingCommanderLabel = hasEntry ? helper.entryLabel(entryJson) : "";
        const tab = area.addTab({
            "title": "Commander",
            "embedded": false,
            "content": commanderViewComponent,
            "toolTip": qsTr("Commander — two file columns with one transfer queue")
        });
        const session = ensureCommanderSession(tab);
        tab.closeQuestion = () => closeQuestion(session, [session.leftSide && session.leftSide.files, session.rightSide && session.rightSide.files]);
        shell.ownSidebar(tab, false); // the two columns get the whole width
        tab.closing.connect(() => {
            shell.dropSidebar(tab);
            session.shutdown();
            delete byTab[tab.tabId];
            session.destroy();
        });
        return tab;
    }

    // ---- the host menu's one-shot scp (scp transfer from a list item)

    function scpTransfer(entryJson, upload) {
        if (!helper.isSsh(entryJson))
            return;
        scpEntry = entryJson;
        const label = helper.entryLabel(entryJson);
        if (upload) {
            uploadPick.title = qsTr("Upload file to %1").arg(label);
            uploadPick.open();
        } else {
            askRemote(label, false, "");
        }
    }

    function askRemote(label, upload, local) {
        if (upload)
            promptDialog.ask(qsTr("Upload file"), qsTr("Remote destination on %1\n(directory or target path; ~/ = home):").arg(label), "~/", null, 0, remote => {
                if (remote.trim() !== "")
                    runScp(scpEntry, local, remote.trim(), true);
            });
        else
            promptDialog.ask(qsTr("Download file"), qsTr("Remote file on %1 (e.g. /var/log/syslog or ~/file.txt):").arg(label), "", null, 0, remote => {
                if (remote.trim() === "")
                    return;
                saveDownload.remote = remote.trim();
                saveDownload.title = qsTr("Save file from %1").arg(label);
                saveDownload.currentFile = helper.fileUrl(helper.homeDir() + "/" + helper.suggestedName(remote));
                saveDownload.open();
            });
    }

    // Builds the scp line and runs it in a terminal tab (or the entry's external terminal).
    function runScp(entryJson, local, remote, upload) {
        const p = JSON.parse(helper.scpPlan(entryJson, local, remote, upload));
        if (p.error) {
            warn(p.error);
            return;
        }
        if (p.locked) {
            const area = shell.panesArea;
            if (area && area.unlockVault)
                area.unlockVault(() => host.runScp(entryJson, local, remote, upload));
            else
                warn(p.text);
            return;
        }
        if (p.cmd === undefined || !shell.openInner)
            return;
        shell.openInner(p.cmd, p.title, p.mode, JSON.stringify(p.env));
    }

    // The tab's SSH entry (embedded terminal tabs only — a Files tab has none), else null.
    function connOf(t) {
        if (!t || !t.embedded || t.conn === null || typeof t.conn !== "object")
            return null;
        return helper.isSsh(JSON.stringify(t.conn)) ? t.conn : null;
    }

    Component.onCompleted: {
        shell.openFilesTab = json => host.openTab(json);
        shell.openCommanderTab = json => host.openCommanderTab(json);
        shell.commanderQuestion = commanderBox;
        shell.scpTransfer = (json, upload) => host.scpTransfer(json, upload);
        shell.shellActions.handle("file.new_commander_tab", () => {
            if (host.shell.commanderOn)
                host.openCommanderTab();
            else
                commanderBox.open();
        });
        // While off, the menu entry says what it is before asking.
        const act = shell.shellActions.actions["file.new_commander_tab"];
        const label = act.text;
        act.text = Qt.binding(() => host.shell.commanderOn ? label : label + qsTr(" (experimental)…"));
        const tip = act.tip;
        act.tip = Qt.binding(() => host.shell.commanderOn ? tip : qsTr("Commander: two file columns with one shared transfer queue. Experimental, currently off. Click to turn it on…"));
        // Files for the current tab: on only for an SSH tab.
        const conn = () => connOf(shell.panesArea ? shell.panesArea.activeTab : null);
        shell.shellActions.handle("session.files", () => {
            const c = conn();
            if (c !== null)
                host.openTab(JSON.stringify(c));
        });
        shell.shellActions.actions["session.files"].enabled = Qt.binding(() => conn() !== null);
    }

    FilesHelper {
        id: helper
    }

    MessageBox {
        id: commanderBox

        title: qsTr("Commander")
        text: qsTr("The Commander is experimental. Turn it on and open a Commander tab?")
        informativeText: qsTr("Two file columns for copying between this computer and hosts. Check the result of important copies and moves. You can turn it off in Settings → Application.")
        buttons: MessageDialog.Yes | MessageDialog.No
        yesText: qsTr("Turn On and Open")
        onButtonClicked: (button, role) => {
            if (button !== MessageDialog.Yes)
                return;
            host.shell.controller.setWindowBool("commander_experimental", true);
            host.shell.controller.persist();
            host.shell.commanderOn = true;
            host.openCommanderTab();
        }
    }

    // The window is closing for good: stop every panel's transfers.
    Connections {
        target: host.shell

        function onShuttingDown() {
            for (const c of host.children)
                if (typeof c.shutdown === "function")
                    c.shutdown();
        }
    }

    Component {
        id: sessionComponent

        FilesSession {}
    }

    Component {
        id: filesViewComponent

        // The panel is made with its session as an initial property: a binding to it would be
        // read once before it is set. A FocusScope so the pane's focusCurrent() (tab switch,
        // window activation) reaches the panel's active list.
        FocusScope {
            id: view

            required property var tab

            Component.onCompleted: {
                const s = host.ensureSession(tab);
                const p = panelComponent.createObject(view, {
                    "session": s,
                    "files": s.files,
                    "transfers": s.transfers,
                    "focus": true
                });
                p.anchors.fill = view;
            }
        }
    }

    Component {
        id: panelComponent

        FilesPanel {}
    }

    Component {
        id: commanderSessionComponent

        CommanderSession {}
    }

    Component {
        id: commanderViewComponent

        // Made with its session as an initial property, like the Files panel. A FocusScope so the
        // pane's focusCurrent() (tab switch, window activation) reaches the card's active list.
        FocusScope {
            id: commanderView

            required property var tab

            Component.onCompleted: {
                const s = host.ensureCommanderSession(commanderView.tab);
                const v = commanderComponent.createObject(commanderView, {
                    "session": s,
                    "focus": true
                });
                v.anchors.fill = commanderView;
            }
        }
    }

    Component {
        id: commanderComponent

        CommanderView {}
    }

    MessageBox {
        id: box

        title: "Termigator"
        buttons: MessageDialog.Ok
    }

    PromptDialog {
        id: promptDialog
    }

    FileDialog {
        id: uploadPick

        fileMode: FileDialog.OpenFile
        onAccepted: host.askRemote(helper.entryLabel(host.scpEntry), true, helper.localPath(selectedFile.toString()))
    }

    FileDialog {
        id: saveDownload

        property string remote: ""

        fileMode: FileDialog.SaveFile
        onAccepted: host.runScp(host.scpEntry, helper.localPath(selectedFile.toString()), remote, false)
    }
}
