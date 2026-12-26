import QtQuick
import Termigator

// The actions a file list performs on its rows: new folder, rename, delete, copy under a new
// name, view, edit, download, permissions, upload, copy path and "Open terminal here", plus the
// busy wait in front of them. The visual list (CommanderSide now; LocalPane / FilesPanel later)
// passes its own core, list and dialogs, and the callbacks that stay view-specific.
QtObject {
    id: actions

    required property var core
    required property var fileList
    required property var dialogs
    property bool localTarget: true
    // The host whose terminal opens "Open terminal here" (CommanderSide passes its own; null alone).
    property var host: null
    // Opens a URL with the default application; the smoke checks replace the caller's function.
    property var openExternally: url => Qt.openUrlExternally(url)
    // `activate(row)`: a folder under view enters it like Enter.
    property var activate: null
    // The copy-under-a-new-name route (tied to the Commander view: copyOnComputerAs/copyOnHostAs).
    property var runCopyAs: null
    // Called after the pending work ran, for the caller's own idle step (CommanderSide's pendingPath).
    property var afterBusy: null
    // The page's folder hook, run when a navigation executes (not when it is asked for while busy).
    property var openFolder: path => actions.core.navigate(path)

    // The shared navigation queue: a request made while the core is busy waits; the last target
    // wins, a user request (goTo / goUp) beats a follow, and the waiting target is dropped if the
    // page moved to another core or host binding meanwhile.
    property string pendingTarget: ""
    property bool pendingForUser: false
    property var pendingCore: null
    property string pendingBinding: ""

    property FilesHelper helper: FilesHelper {}

    // Row numbers do not outlive a dialog: find the entries again by name before acting.
    // A change asked for while the folder is being read waits for it: the core refuses a command when busy.
    // Queued in order; each runs once the core is idle again (a later one waits for an earlier one's command).
    property var pendingWork: []

    function rowInfo(row) {
        return JSON.parse(core.rowInfo(row));
    }

    function whenIdle(work) {
        if (core.busy)
            pendingWork.push(work);
        else
            work();
    }

    // The host shown, without the folder (bindingJson carries both).
    function bindingKey() {
        const json = core.bindingJson();
        if (json === "")
            return "";
        const b = JSON.parse(json);
        return JSON.stringify([b.conn, b.label]);
    }

    function rememberNavigation(target, user) {
        pendingTarget = target;
        pendingForUser = user;
        pendingCore = core;
        pendingBinding = bindingKey();
    }

    function runNavigationNow(target, user) {
        pendingTarget = "";
        pendingForUser = user;
        pendingCore = null;
        pendingBinding = "";
        openFolder(target);
        pendingForUser = false;
    }

    function goTo(path) {
        const target = !localTarget && path === "" ? "." : path;
        if (core.busy) {
            rememberNavigation(target, true);
            return;
        }
        runNavigationNow(target, true);
    }

    function follow(path) {
        if (core.busy) {
            // A user navigation already waiting wins; a later follow replaces an earlier one.
            if (pendingTarget === "" || !pendingForUser)
                rememberNavigation(path, false);
            return;
        }
        runNavigationNow(path, false);
    }

    function goUp() {
        if (!localTarget && !core.hasTarget)
            return;
        if (core.busy) {
            rememberNavigation("\u0000up", true);
            return;
        }
        if (localTarget)
            runNavigationNow(helper.parentDir(core.cwd !== "" ? core.cwd : helper.homeDir()), true);
        else
            core.goUp();
    }

    function runPendingNavigation() {
        if (core.busy || pendingTarget === "")
            return;
        const target = pendingTarget;
        pendingTarget = "";
        const sameTarget = core === pendingCore && bindingKey() === pendingBinding;
        pendingCore = null;
        pendingBinding = "";
        if (!sameTarget || (!localTarget && !core.hasTarget)) {
            pendingForUser = false;
            return;
        }
        if (target === "\u0000up") {
            if (localTarget)
                openFolder(helper.parentDir(core.cwd !== "" ? core.cwd : helper.homeDir()));
            else
                core.goUp();
        } else {
            openFolder(target);
        }
        pendingForUser = false;
    }

    // Upload onto existing names, and a server copy that changed since it was opened for editing.
    property Connections clashQuestions: Connections {
        target: actions.core

        // The answer goes to the panel that asked, whatever `actions.core` is by then.
        function onEditConflict(question, local) {
            const core = actions.core;
            actions.dialogs.confirm(question, qsTr("Upload"), () => core.editOverwrite(local));
        }

        function onUploadClashesFound(question) {
            const core = actions.core;
            actions.dialogs.resolveClashes(question, skip => core.uploadChecked(skip));
        }
    }

    onCoreChanged: {
        if (pendingTarget !== "") {
            pendingTarget = "";
            pendingForUser = false;
            pendingCore = null;
            pendingBinding = "";
        }
    }

    property Connections busyWatcher: Connections {
        target: actions.core

        function onBusyChanged() {
            if (actions.core.busy)
                return;
            while (!actions.core.busy && actions.pendingWork.length > 0) {
                actions.pendingWork.shift()();
                if (actions.core.busy)
                    return; // the folder asked for meanwhile comes after it
            }
            if (actions.afterBusy)
                actions.afterBusy();
            if (actions.core.busy)
                return;
            actions.runPendingNavigation();
        }
    }

    function mkdir() {
        if (!dialogs.promptDialog)
            return;
        if (localTarget) {
            dialogs.promptDialog.ask(qsTr("New local folder"), qsTr("Folder name:"), "", null, 0, name => mkdirHere(name));
            return;
        }
        if (!core.hasTarget || core.cwd === "")
            return;
        dialogs.promptDialog.ask(qsTr("New remote folder"), qsTr("Folder name:"), "", null, 0, text => mkdirHere(text));
    }

    // Waiting for a listing: not on whatever host or folder the side shows by then.
    function mkdirHere(name) {
        const at = [bindingKey(), core.cwd];
        whenIdle(() => {
            if (bindingKey() === at[0] && core.cwd === at[1])
                core.mkdir(name);
        });
    }

    function rename(row) {
        if (!dialogs.promptDialog)
            return;
        if (localTarget) {
            const i = rowInfo(row);
            if (i.kind !== "entry")
                return;
            const go = dialogs.held(core, [row], (now, name) => core.rename(now[0], name));
            dialogs.promptDialog.ask(qsTr("Rename"), qsTr("New name:"), i.name, null, 0, name => whenIdle(() => go(name)));
            return;
        }
        if (!core.hasTarget)
            return;
        const name = rowInfo(row).name;
        const goRemote = dialogs.held(core, [row], (now, text) => core.rename(now[0], text));
        dialogs.promptDialog.ask(qsTr("Rename"), qsTr("New name:"), name, null, 0, text => whenIdle(() => goRemote(text)));
    }

    function deleteSelected() {
        deleteRows(fileList.keyRows());
    }

    function deleteRows(rows) {
        if (!dialogs.promptDialog || rows.length === 0)
            return;
        if (localTarget) {
            const chosen = rows.filter(r => rowInfo(r).kind === "entry");
            if (chosen.length !== rows.length || chosen.length === 0)
                return;
            const question = chosen.length === 1 ? qsTr("Delete \"%1\" from this computer? A folder goes with everything in it.").arg(rowInfo(chosen[0]).name) : qsTr("Delete %1 items from this computer? Folders go with everything in them.").arg(chosen.length);
            const goDelete = dialogs.held(core, chosen, now => {
                fileList.selection = [];
                core.deleteRows(JSON.stringify(now));
            });
            dialogs.confirm(question, qsTr("Delete"), () => whenIdle(goDelete));
            return;
        }
        if (!core.hasTarget)
            return;
        const json = JSON.stringify(rows);
        const goDelete = dialogs.held(core, rows, now => core.deleteRows(JSON.stringify(now)));
        dialogs.confirm(core.deleteQuestion(json), qsTr("Delete"), () => whenIdle(goDelete));
    }

    // Shift+F5: copy the row in this folder under a new name (not the selection).
    function copyAs(row) {
        if (localTarget) {
            const i = rowInfo(row);
            if (i.kind !== "entry")
                return;
            const go = dialogs.held(core, [row], (now, name) => runCopyAs(now[0], name));
            dialogs.promptDialog.ask(qsTr("Copy under a new name"), qsTr("New name:"), i.name, null, 0, name => whenIdle(() => go(name)));
            return;
        }
        if (!core.hasTarget)
            return;
        const name = rowInfo(row).name;
        const goRemote = dialogs.held(core, [row], (now, text) => runCopyAs(now[0], text));
        dialogs.promptDialog.ask(qsTr("Copy under a new name"), qsTr("New name:"), name, null, 0, text => whenIdle(() => goRemote(text)));
    }

    // F4: edit a file. On a host the working copy saves back through `editEntry` / `pollEdits`;
    // on this computer the default application opens it.
    function editRow(row) {
        if (row < 0 || row >= fileList.list.count)
            return;
        const i = rowInfo(row);
        if (i.kind !== "entry" || i.isDir)
            return;
        if (localTarget) {
            if (helper.isExecutableName(i.name)) {
                dialogs.inform(qsTr("Not opened: executable file type"));
                return;
            }
            openExternally(helper.fileUrl(i.path));
            return;
        }
        core.editEntry(row);
    }

    // F3: view a file read-only. On this computer the default application opens it; on a host
    // the file is downloaded into a private temporary copy and opened, never uploaded back.
    // A folder under the cursor enters it like Enter.
    function viewRow(row) {
        if (row < 0 || row >= fileList.list.count)
            return;
        const i = rowInfo(row);
        if (i.kind !== "entry" && i.kind !== "up")
            return;
        if (i.kind === "up" || i.isDir) {
            activate(row);
            return;
        }
        if (localTarget) {
            if (helper.isExecutableName(i.name)) {
                dialogs.inform(qsTr("Not opened: executable file type"));
                return;
            }
            openExternally(helper.fileUrl(i.path));
            return;
        }
        core.viewEntry(row);
    }

    // Host only: the shared permissions dialog then `chmod` on the checked rows.
    function permissions(rows) {
        if (localTarget || !core.hasTarget || core.busy || rows.length === 0)
            return;
        dialogs.permissions(core, rows);
    }

    function downloadEntry(row) {
        if (!core.hasTarget || localTarget)
            return;
        dialogs.downloadEntry(core, row);
    }

    // Several items and/or folders → pick a local folder; folders go recursively.
    function downloadMany(rows) {
        if (!core.hasTarget || rows.length === 0)
            return;
        dialogs.folderDialog.download = dialogs.held(core, rows, (now, dir) => downloadInto(now, dir));
        dialogs.folderDialog.title = qsTr("Download %1 item(s) to folder").arg(rows.length);
        dialogs.folderDialog.currentFolder = helper.fileUrl(helper.homeDir());
        dialogs.folderDialog.mode = "download";
        dialogs.folderDialog.open();
    }

    function rowsJson(rows) {
        return JSON.stringify(rows);
    }

    function downloadInto(rows, target) {
        const json = rowsJson(rows);
        dialogs.resolveClashes(core.downloadClashes(json, target), dialogs.held(core, rows, (now, skip) => core.downloadInto(rowsJson(now), target, skip)));
    }

    // Remote rows dropped on the local pane — only if they still belong to the host and folder
    // shown (never act on another host's listing).
    function downloadDropped(payload, target) {
        const r = JSON.parse(core.dropRows(payload));
        if (r.error) {
            core.status = r.error;
            return;
        }
        downloadInto(r.rows, target);
    }

    function uploadFiles() {
        if (!core.hasTarget || core.cwd === "")
            return;
        dialogs.openDialog.open();
    }

    function uploadFolder() {
        if (!core.hasTarget || core.cwd === "")
            return;
        dialogs.folderDialog.title = qsTr("Upload folder to remote host");
        dialogs.folderDialog.currentFolder = helper.fileUrl(helper.homeDir());
        dialogs.folderDialog.mode = "upload";
        dialogs.folderDialog.open();
    }

    function uploadPaths(paths, row) {
        if (localTarget || paths.length === 0)
            return;
        dialogs.uploadPaths(core, paths, row);
    }

    function droppedPaths(urls) {
        return JSON.parse(core.localDropPaths(JSON.stringify(urls.map(u => u.toString()))));
    }

    // Dropping onto a folder row uploads into that folder, anywhere else into the current one.
    function dropUrls(urls, y) {
        const paths = droppedPaths(urls);
        if (!core.hasTarget || core.cwd === "" || paths.length === 0)
            return false;
        uploadPaths(paths, fileList.rowAt(y));
        return true;
    }

    function copyPath(row) {
        const i = rowInfo(row);
        dialogs.copyText(localTarget ? i.path : core.copyPath(row));
    }

    // "Open terminal here": a local shell starting in this side's folder, or an SSH tab to
    // the side's host with the same entry and a quoted `cd` typed after login.
    function openTerminalHere() {
        const dir = core.cwd;
        if (dir === "")
            return;
        const shell = host ? host.shell : null;
        if (!shell)
            return;
        if (localTarget) {
            if (shell.newLocalShellAt)
                shell.newLocalShellAt("", dir);
            return;
        }
        if (!core.hasTarget)
            return;
        const binding = core.bindingJson();
        if (binding === "")
            return;
        let entryJson = "";
        try {
            const b = JSON.parse(binding);
            entryJson = b && b.conn ? JSON.stringify(b.conn) : "";
        } catch (e) {
            entryJson = "";
        }
        if (entryJson === "") {
            dialogs.inform(qsTr("Cannot open a terminal for this host."));
            return;
        }
        const at = helper.terminalEntry(entryJson, dir);
        if (at === "") {
            dialogs.inform(qsTr("Cannot open a terminal for this host."));
            return;
        }
        let parsed = null;
        try {
            parsed = JSON.parse(at);
        } catch (e) {
            parsed = null;
        }
        if (parsed && parsed.error) {
            dialogs.inform(parsed.error);
            return;
        }
        if (shell.openConnection)
            shell.openConnection(at);
    }
}
