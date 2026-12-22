pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
// qmllint disable import
import Termigator

// One column of the Commander card (CommanderView.qml): this computer or a host. Its own
// FilesCore lists the place, FileList draws the rows, and the panel hooks below reuse the
// local pane's / Files panel's flows through the shared FilesDialogs.
ColumnLayout {
    id: sideItem

    // "left" / "right": FileList's object names (leftListView, rightListView, …).
    required property string side
    // The shared queue's key (CommanderSession.registerQueue names it).
    required property string transfersId
    // The Commander's own drag format: {side, dir, names} for a drop on the other column.
    readonly property string commanderMime: "application/x-termigator-commander-entries"
    // The FilesHost (warn, shell persistence); null when the side is used alone.
    property var host: null
    // Which column has the keyboard focus (CommanderView sets it from listFocused).
    property bool active: false
    // Remember the local folder as launch.files_local_dir (only the left side does).
    property bool rememberDir: true
    // The place shown: this computer or an SSH host.
    property bool localTarget: true
    property string place: qsTr("This computer")
    // The colour of the host's label (its environment / quick-connect label), "" for this computer.
    property string labelColorHint: ""
    // Show hidden files in this column; CommanderView binds and remembers it per column.
    property bool showHidden: true
    // The hidden switch reacts to checked changes only after this side is set up.
    property bool showHiddenReady: false
    // A folder to open once the place just picked finishes its first listing (side swap).
    property string pendingPath: ""
    readonly property string placeColor: localTarget ? "" : (labelColorHint !== "" ? labelColorHint : labelColor(place))
    // The CommanderView this side belongs to (switchSide, copySelected, moveSelected).
    property var commanderView: null
    // The place picker (ConnectionPicker): one per side, like the listing it changes.
    readonly property alias placePicker: placePicker
    // Emitted when the listing gets the keyboard focus; CommanderView makes this side active.
    signal listFocused()
    // The column widths were saved or reset: the other Commander column reloads them.
    signal widthsStored()

    // FilesDialogs reads panel.files and authRetries (the password retry timer).
    property int authRetries: 0

    readonly property alias files: core
    readonly property alias list: fileSide.list
    readonly property alias selection: fileSide.selection
    readonly property alias currentRow: fileSide.currentRow
    readonly property alias anchorRow: fileSide.anchorRow
    readonly property alias contextMenu: fileSide.contextMenu
    readonly property alias pathField: fileSide.pathField
    readonly property alias widths: fileSide.widths
    readonly property alias nameMinimumWidth: fileSide.nameMinimumWidth
    readonly property int model: fileSide.list.count
    readonly property real nameMin: fileSide.fileList.nameMin
    readonly property real scrollBarWidth: fileSide.fileList.scrollBarWidth
    readonly property real viewWidth: fileSide.fileList.viewWidth
    readonly property real nameWidth: fileSide.fileList.nameWidth
    readonly property real rowWidth: fileSide.fileList.rowWidth
    readonly property alias askBox: sideDialogs.askDialog
    readonly property alias messageBox: sideDialogs.box
    readonly property alias prompt: sideDialogs.promptDialog
    readonly property alias permissionsDialog: sideDialogs.permissionsDialog
    readonly property alias bookmarkMenu: sideDialogs.bookmarkMenu
    readonly property var hiddenButton: fileSide.trailingItem ? fileSide.trailingItem.hiddenButton : null

    function widthFor(key) {
        return fileSide.fileList.widthFor(key);
    }

    function fixedWidth() {
        return fileSide.fileList.fixedWidth();
    }

    function setWidth(key, w) {
        fileSide.fileList.setWidth(key, w);
    }

    function saveWidths() {
        fileSide.fileList.saveWidths();
    }

    function resetWidths() {
        fileSide.fileList.resetWidths();
    }

    function loadWidths() {
        fileSide.fileList.loadWidths();
    }

    function fitWidth(column) {
        return fileSide.fileList.fitWidth(column);
    }

    function rowInfo(row) {
        return JSON.parse(core.rowInfo(row));
    }

    // Space on a folder: ask for its recursive size in the background (filled into the Size
    // cell and counted in the status line until the list is refreshed).
    function sizeFolder(row) {
        if (row < 0 || row >= model)
            return;
        const i = rowInfo(row);
        if (i.kind === "entry" && i.isDir)
            core.requestDirSize(row);
    }

    // The label colour of a host (Quick connect's environment); "" when it has none.
    function labelColor(text) {
        if (!host || !host.shell || !host.shell.controller)
            return "";
        const l = host.shell.controller.quickLabel(text);
        return l && l.color ? String(l.color) : "";
    }

    // ConnectionPicker's connect: quick-connect text -> a saved or unsaved SSH entry on this side.
    function openPlace(text) {
        const controller = host ? host.shell.controller : null;
        if (!controller)
            return qsTr("No connection chooser here.");
        const r = controller.quickEntry(text);
        if (!r)
            return qsTr("Invalid target.");
        if (r.error)
            return String(r.error);
        const entryJson = JSON.stringify(r.entry);
        if (!helper.isSsh(entryJson))
            return qsTr("Files need an SSH host.");
        showHost(entryJson, r.label ? String(r.label) : "");
        return "";
    }

    // Shows this computer starting in `path` (empty: the home folder).
    function showComputer(path) {
        pendingPath = "";
        localTarget = true;
        place = qsTr("This computer");
        labelColorHint = "";
        core.setUpRow(true); // ".." as on a host side and in the Files local pane
        core.setLocalTarget(path && path !== "" ? path : helper.homeDir(), place);
    }

    // Shows a host entry (JSON, as stored); `label` is its row label.
    function showHost(entryJson, label) {
        pendingPath = "";
        localTarget = false;
        place = label && label !== "" ? label : helper.entryLabel(entryJson);
        labelColorHint = colorOfEntry(entryJson);
        if (labelColorHint === "")
            labelColorHint = labelColor(place);
        core.setUpRow(true);
        core.setTarget(entryJson, place);
        fileSide.fileList.applyColumns();
    }

    // The entry's own environment colour, when it carries one (a picked entry already has the
    // effective one); otherwise "" so the label lookup in the config answers.
    function colorOfEntry(entryJson) {
        if (!host || !host.shell || !host.shell.controller)
            return "";
        try {
            const e = JSON.parse(entryJson);
            const env = e && typeof e === "object" ? String(e.environment || "").trim() : "";
            return env !== "" ? String(host.shell.controller.environmentColor(env) || "") : "";
        } catch (err) {
            return "";
        }
    }

    function goTo(path) {
        const raw = String(path === undefined || path === null ? "" : path).trim();
        if (localTarget) {
            const p = helper.expandUser(raw);
            if (p === "" || !helper.isDir(p)) {
                pathField.text = core.cwd;
                return;
            }
            fileSide.actions.goTo(p);
        } else {
            fileSide.actions.goTo(raw);
        }
    }

    // The place and folder shown, for the card's same-folder and swap keys.
    function placeState() {
        if (localTarget)
            return { "local": true, "entry": "", "label": "", "path": core.cwd };
        let entry = "";
        try {
            const b = JSON.parse(core.bindingJson());
            entry = b && b.conn ? JSON.stringify(b.conn) : "";
        } catch (e) {
            entry = "";
        }
        if (entry === "")
            return null;
        return { "local": false, "entry": entry, "label": place, "path": core.cwd };
    }

    // The jump hosts count: one private address behind two of them is two machines.
    function hostKeyOf(obj) {
        const jump = obj && (obj.proxy_jump || obj.jumphost || obj.jump_host) || "";
        return String(obj && obj.user || "") + "@" + String(obj && obj.host || "") + ":" + String(obj && obj.port || "22") + " " + String(jump);
    }

    // This side already shows the host of `entryJson` (JSON, as stored).
    function sameHost(entryJson) {
        if (localTarget)
            return false;
        const mine = core.bindingJson();
        if (!mine || !entryJson)
            return false;
        try {
            const a = JSON.parse(mine);
            const b = JSON.parse(entryJson);
            return !!(a && a.conn && b) && hostKeyOf(a.conn) === hostKeyOf(b);
        } catch (e) {
            return false;
        }
    }

    // Opens a place and folder captured by `placeState` on the other side (Ctrl+U).
    function openPlaceState(st) {
        if (!st)
            return;
        const path = st.path ? String(st.path) : "";
        if (st.local) {
            if (localTarget && core.cwd !== "") {
                place = qsTr("This computer");
                labelColorHint = "";
                if (path !== "" && path !== core.cwd)
                    goTo(path);
                return;
            }
            showComputer(path);
            return;
        }
        if (!st.entry)
            return;
        if (sameHost(st.entry) && core.cwd !== "") {
            if (path !== "" && path !== core.cwd)
                goTo(path);
            return;
        }
        showHost(st.entry, st.label || "");
        if (path !== "")
            pendingPath = path;
    }

    // Opens a local file or URL with the default application; the smoke check replaces it.
    property var openExternally: url => Qt.openUrlExternally(url)

    function goUp() {
        if (localTarget && !core.busy) {
            const parent = helper.parentDir(core.cwd);
            if (parent !== "" && parent !== core.cwd)
                goTo(parent);
            return;
        }
        fileSide.actions.goUp();
    }

    function activate(row) {
        if (localTarget) {
            const i = rowInfo(row);
            if (i.kind === "up") {
                goUp();
            } else if (i.kind === "entry") {
                if (i.isDir) {
                    goTo(i.path);
                } else if (helper.isExecutableName(i.name)) {
                    inform(qsTr("Not opened: executable file type"));
                    return;
                } else {
                    openExternally(helper.fileUrl(i.path));
                }
            }
            return;
        }
        if (core.activate(row) === "download")
            downloadEntry(row);
    }

    // ---- dialogs / flows shared with LocalPane and FilesPanel

    // Through QUrl: a hand-made "file://" + path breaks Windows drive paths (C:\dir).
    function urlToPath(url) {
        return helper.localPath(url.toString());
    }

    function pathToUrl(p) {
        return helper.fileUrl(p);
    }

    function copyText(text) {
        return sideDialogs.copyText(text);
    }

    function askPassword() {
        return sideDialogs.askPassword();
    }

    // The host's saved password is sealed: ask for the master password, then list again.
    function unlockVault() {
        const area = host && host.shell ? host.shell.panesArea : null;
        if (area && area.unlockVault)
            area.unlockVault(() => core.refresh());
        else if (host)
            host.warn(qsTr("The saved password is locked. Enter the master password to continue."));
        else
            inform(qsTr("The saved password is locked. Enter the master password to continue."));
    }

    function inform(text) {
        return sideDialogs.inform(text);
    }

    function confirm(text, yesText, yes) { return sideDialogs.confirm(text, yesText, yes); }

    function resolveClashes(question, go) { return sideDialogs.resolveClashes(question, go); }

    // The rows the Commander operation acts on: the selection, or the current row.
    // The rows F8 / Delete act on: the marks, else the cursor row (FileList.keyRows).
    function keyRows() {
        return fileSide.fileList.keyRows();
    }

    function selectedRows() {
        const out = [];
        const picked = selection.length > 0 ? selection : (currentRow >= 0 ? [currentRow] : []);
        for (const r of picked) {
            if (r >= 0 && r < model && rowInfo(r).kind === "entry" && !out.includes(r))
                out.push(r);
        }
        return out;
    }

    function selectRows(rows) {
        fileSide.fileList.selection = rows.slice();
        fileSide.fileList.currentRow = rows.length > 0 ? rows[rows.length - 1] : -1;
        fileSide.fileList.anchorRow = fileSide.fileList.currentRow;
    }

    // ---- drag and drop (Commander: rows move between the columns; file manager URLs upload)

    function draggedEntries(rows) {
        const out = [];
        for (const r of rows) {
            if (r < 0 || r >= model)
                continue;
            const i = rowInfo(r);
            if (i.kind === "entry")
                out.push({
                    "row": r,
                    "name": i.name,
                    "path": i.path
                });
        }
        return out;
    }

    // The same MIME data Files writes (local file URLs / remote entries) plus the Commander
    // payload naming this column and the dragged rows, so the other column can copy them.
    function dragMimeFor(rows) {
        const entries = draggedEntries(rows);
        if (entries.length === 0)
            return {};
        const out = {};
        if (localTarget)
            out["text/uri-list"] = entries.map(e => helper.fileUrl(e.path)).join("\r\n");
        else if (core.hasTarget && core.cwd !== "")
            out[fileSide.remoteMime] = core.dragPayload(JSON.stringify(entries.map(e => e.row)));
        out[commanderMime] = JSON.stringify({
            "side": sideItem.side,
            "dir": core.cwd,
            "names": entries.map(e => e.name)
        });
        return out;
    }

    function dropSource(payloadJson) {
        let p = null;
        try {
            p = JSON.parse(payloadJson);
        } catch (e) {
            return null;
        }
        if (!p || typeof p !== "object" || p.side === sideItem.side || !commanderView)
            return null;
        const from = p.side === "left" ? commanderView.leftSide : (p.side === "right" ? commanderView.rightSide : null);
        if (!from || from === sideItem)
            return null;
        if (String(p.dir || "") !== String(from.files.cwd || ""))
            return null;
        const names = Array.isArray(p.names) ? p.names : [];
        const rows = [];
        for (let r = 0; r < from.model; ++r) {
            const i = from.rowInfo(r);
            if (i.kind !== "entry" || !names.includes(i.name) || rows.includes(r))
                continue;
            rows.push(r);
        }
        return rows.length > 0 ? {
            "from": from,
            "rows": rows
        } : null;
    }

    function acceptsDropOf(drag) {
        if (drag.formats.indexOf(commanderMime) >= 0)
            return dropSource(drag.getDataAsString(commanderMime)) !== null;
        if (localTarget)
            return false;
        return drag.hasUrls && core.hasTarget && core.cwd !== "" && droppedPaths(drag.urls).length > 0;
    }

    function droppedAt(drop, y) {
        if (drop.formats.indexOf(commanderMime) >= 0)
            return dropCommander(drop.getDataAsString(commanderMime), y);
        if (localTarget)
            return false;
        return dropUrls(drop.urls, y);
    }

    // Rows from the other column: the same route as F5 (copy) into the folder row under the
    // drop, else the current folder. A drop onto the source column itself does nothing.
    function dropCommander(payloadJson, y) {
        const src = dropSource(payloadJson);
        if (!src)
            return false;
        const row = fileSide.fileList.rowAt(y);
        const i = row >= 0 ? rowInfo(row) : {
            "kind": "none"
        };
        const dir = i.kind === "entry" && i.isDir ? i.path : core.cwd;
        commanderView.dropOperation(src.from, src.rows, false, dir);
        return true;
    }

    function droppedPaths(urls) {
        return fileSide.actions.droppedPaths(urls);
    }

    function dropUrls(urls, y) {
        return fileSide.actions.dropUrls(urls, y);
    }

    // Row numbers do not outlive a dialog: find the entries again by name before acting.
    // A change asked for while the folder is being read waits for it: the core refuses a command when busy.
    // FileActions keeps the queue; the side keeps the same name (and runs its own idle step after it).
    readonly property alias pendingWork: fileSide.actions.pendingWork

    function whenIdle(work) {
        return fileSide.actions.whenIdle(work);
    }

    function runPendingPath() {
        if (core.busy || pendingPath === "")
            return;
        const next = pendingPath;
        pendingPath = "";
        // A user navigation asked for while the new place was listed wins over the old folder.
        if (fileSide.actions.pendingTarget !== "" && fileSide.actions.pendingForUser)
            return;
        if (next !== "" && next !== core.cwd)
            goTo(next);
    }

    function held(core, rows, act) { return sideDialogs.held(core, rows, act); }

    // FilesDialogs' synchronize picker: the other column's local folder when this side is a host.
    function twoPaneDir() {
        if (localTarget || !commanderView)
            return "";
        const other = sideItem.side === "left" ? commanderView.rightSide : commanderView.leftSide;
        return other && other.localTarget ? other.files.cwd : "";
    }

    function synchronizeFolders(direction) {
        return sideDialogs.synchronize(twoPaneDir(), direction);
    }

    function uploadFiles() {}

    function uploadFolder() {}

    function uploadPaths(paths, row) {
        return fileSide.actions.uploadPaths(paths, row);
    }

    function mkdir() {
        return fileSide.actions.mkdir();
    }

    function rename(row) {
        return fileSide.actions.rename(row);
    }

    function renameCurrent() {
        if (currentRow >= 0 && rowInfo(currentRow).kind === "entry")
            rename(currentRow);
    }

    // Shift+F5: copy the current row in this folder under a new name (not the selection).
    function copyAsCurrent() {
        if (currentRow >= 0 && rowInfo(currentRow).kind === "entry")
            copyAs(currentRow);
    }

    function copyAs(row) {
        return fileSide.actions.copyAs(row);
    }

    function runCopyAs(row, text) {
        if (!commanderView)
            return;
        const i = rowInfo(row);
        if (i.kind !== "entry")
            return;
        const name = String(text === undefined || text === null ? "" : text).trim();
        if (name === "") {
            inform(qsTr("The name is empty."));
            return;
        }
        if (name === "." || name === "..") {
            inform(qsTr("\"%1\" is not a usable name.").arg(name));
            return;
        }
        if (name.indexOf("/") >= 0 || name.indexOf("\\") >= 0) {
            inform(qsTr("A name cannot contain / or \\."));
            return;
        }
        for (let r = 0; r < model; ++r) {
            const other = rowInfo(r);
            if (other.kind === "entry" && other.name === name) {
                inform(qsTr("\"%1\" already exists.").arg(name));
                return;
            }
        }
        let route = null;
        try {
            route = JSON.parse(helper.commanderCopyAs(JSON.stringify(commanderView.sideJson(sideItem)), JSON.stringify({
                "name": i.name,
                "isDir": !!i.isDir
            }), name));
        } catch (e) {
            inform(String(e));
            return;
        }
        if (!route || route.error) {
            inform(route && route.error ? route.error : qsTr("Cannot copy under a new name."));
            return;
        }
        if (route.route === "computer")
            commanderView.session.transfers.copyOnComputerAs(route.source, route.folder, route.name, sideItem.side);
        else if (route.route === "host")
            core.copyOnHostAs(route.source, route.target);
    }

    // F4: edit a file. On a host the working copy saves back through `editEntry` / `pollEdits`;
    // on this computer the default application opens it.
    function editRow(row) {
        return fileSide.actions.editRow(row);
    }

    function editCurrent() {
        if (currentRow >= 0)
            editRow(currentRow);
    }

    // F3: view a file read-only. On this computer the default application opens it; on a host
    // the file is downloaded into a private temporary copy and opened, never uploaded back.
    // A folder under the cursor enters it like Enter.
    function viewRow(row) {
        return fileSide.actions.viewRow(row);
    }

    function viewCurrent() {
        if (currentRow >= 0)
            viewRow(currentRow);
    }

    // Host only: the shared permissions dialog then `chmod` on the checked rows.
    function permissions(rows) {
        return fileSide.actions.permissions(rows);
    }

    // F8 / Delete and the F8 bar button: the rows Delete acts on (FileList.keyRows).
    function deleteSelected() {
        return fileSide.actions.deleteSelected();
    }

    // The list's extra keys (FileList.extraKey): Tab / F5 / F6 go to the view, the rest is this
    // side's own. F2 is FileList's rename, F4 edits the current file.
    function extraKey(key, mods) {
        if (mods === 0) {
            if (key === Qt.Key_Tab) {
                if (!commanderView)
                    return false;
                commanderView.switchSide();
                return true;
            }
            if (key === Qt.Key_F5) {
                if (!commanderView)
                    return false;
                commanderView.copySelected();
                return true;
            }
            if (key === Qt.Key_F6) {
                if (!commanderView)
                    return false;
                commanderView.moveSelected();
                return true;
            }
            if (key === Qt.Key_F3) {
                viewCurrent();
                return true;
            }
            if (key === Qt.Key_F4) {
                editCurrent();
                return true;
            }
            if (key === Qt.Key_F7) {
                mkdir();
                return true;
            }
            if (key === Qt.Key_F8 || key === Qt.Key_Delete) {
                deleteSelected();
                return true;
            }
        } else if (key === Qt.Key_F5 && mods === Qt.ShiftModifier) {
            copyAsCurrent();
            return true;
        }
        if (key === Qt.Key_R && mods === Qt.ControlModifier) {
            core.refresh();
            return true;
        }
        if (key === Qt.Key_T && mods === Qt.ControlModifier) {
            openTerminalHere();
            return true;
        }
        if (key === Qt.Key_I && mods === Qt.AltModifier) {
            if (!commanderView)
                return false;
            commanderView.openSameFolder();
            return true;
        }
        if (key === Qt.Key_U && mods === Qt.ControlModifier) {
            if (!commanderView)
                return false;
            commanderView.swapSides();
            return true;
        }
        if (key === Qt.Key_S && mods === (Qt.ControlModifier | Qt.ShiftModifier)) {
            if (!commanderView)
                return false;
            commanderView.synchronizeFolders();
            return true;
        }
        return false;
    }

    function deleteRows(rows) {
        return fileSide.actions.deleteRows(rows);
    }

    function downloadEntry(row) {
        return fileSide.actions.downloadEntry(row);
    }

    function copyFromMenu(row, move) {
        if (!commanderView)
            return;
        if (!selection.includes(row))
            selectRows([row]);
        if (move)
            commanderView.moveSelected();
        else
            commanderView.copySelected();
    }

    // "Open terminal here": a local shell starting in this side's folder, or an SSH tab to
    // the side's host with the same entry and a quoted `cd` typed after login.
    function openTerminalHere() {
        return fileSide.actions.openTerminalHere();
    }

    function copyPath(row) {
        return fileSide.actions.copyPath(row);
    }

    function menuEntries(row) {
        if (!localTarget && !core.hasTarget)
            return [];
        const i = row >= 0 ? rowInfo(row) : {
            "kind": "none"
        };
        const isEntry = i.kind === "entry";
        const multi = isEntry && selection.includes(row) ? selection.slice() : [];
        const rows = multi.length > 1 ? multi : [row];
        return sideDialogs.fileMenu({
            "kind": "commander",
            "local": localTarget,
            "hasTarget": core.hasTarget,
            "row": row,
            "info": i,
            "multi": multi,
            "fn": {
                "files.open": () => activate(row),
                "files.open_with_default": () => activate(row),
                "files.view": () => viewRow(row),
                "files.edit": () => editRow(row),
                "files.download": () => downloadEntry(row),
                "commander.copy_other": () => copyFromMenu(row, false),
                "commander.copy_as": () => copyAs(row),
                "commander.move": () => copyFromMenu(row, true),
                "files.rename": () => rename(row),
                "files.permissions": () => permissions(rows),
                "files.delete": () => deleteRows(rows),
                "files.copy_path": () => copyPath(row),
                "files.show_in_manager": () => Qt.openUrlExternally(pathToUrl(i.isDir ? i.path : helper.parentDir(i.path))),
                "files.open_terminal": () => openTerminalHere(),
                "files.mkdir": () => mkdir(),
                "files.refresh": () => core.refresh()
            }
        });
    }

    function fillBookmarks() { return sideDialogs.fillBookmarks(m => sideItem.goTo(m)); }

    function handleCwdChanged() {
        const now = core.cwd;
        if (now === "") {
            core.refreshFreeSpace();
            return;
        }
        pathField.text = now;
        if (localTarget && rememberDir)
            core.setLocalDir(now);
        core.refreshFreeSpace();
    }

    onActiveChanged: {
        if (active && core.cwd !== "")
            core.refreshFreeSpace();
    }

    spacing: 2

    FilesHelper {
        id: helper
    }

    // qmllint disable unresolved-type
    FilesCore {
        id: core

        transfersId: sideItem.transfersId
        transfersOwner: sideItem.side
        onCwdChanged: sideItem.handleCwdChanged()
        onWarning: text => {
            if (sideItem.host)
                sideItem.host.warn(text);
            else
                sideItem.inform(text);
        }
        onPersistRequested: {
            if (sideItem.host)
                sideItem.host.shell.controller.persist();
        }
        onOpenUrl: path => sideItem.openExternally(sideItem.host ? sideItem.host.fileUrl(path) : helper.fileUrl(path))
        onLocalOpFailed: text => {
            if (text !== "")
                sideItem.inform(text);
        }
    }

    FolderWatch {
        path: sideItem.localTarget ? core.cwd : ""
        onFolderChanged: core.folderChanged()
    }

    onShowHiddenChanged: core.setHidden(showHidden)

    Component.onCompleted: {
        loadWidths();
        core.setActive(true);
        core.setHidden(showHidden);
        showHiddenReady = true;
    }

    Item {
        Layout.fillWidth: true
        Layout.fillHeight: true

        RowLayout {
            id: sideRow

            anchors.fill: parent
            spacing: 2

            FileSide {
                id: fileSide

                Layout.fillWidth: true
                Layout.fillHeight: true

                panel: sideItem
                core: sideItem.files
                dialogs: sideDialogs
                side: sideItem.side
                localTarget: sideItem.localTarget
                host: sideItem.host

                upName: sideItem.side + "Up"
                homeName: sideItem.side + "Home"
                pathName: sideItem.side + "Path"
                bookmarksName: sideItem.side + "Bookmarks"
                cwd: sideItem.files.cwd
                placeholder: sideItem.localTarget ? qsTr("Local folder…") : qsTr("Remote path…")
                middleMaximumWidth: Math.max(80, sideItem.width / 3) + 6
                leading: Component {
                    QQC2.ToolButton {
                        objectName: sideItem.side + "SidePanelStart"
                        readonly property var panelShell: sideItem.host ? sideItem.host.shell : null
                        readonly property bool panelShown: panelShell ? panelShell.sidebarVisible : true
                        readonly property bool panelRight: panelShell ? panelShell.sidebarRight : false
                        // On the column next to the side panel, at its outer edge.
                        visible: panelShell !== null && !panelRight && sideItem.side === "left"
                        icon.name: "sidebar-" + (panelShown ? "collapse" : "expand") + (panelRight ? "-right" : "-left")
                        text: panelShown ? qsTr("Hide side panel") : qsTr("Show side panel")
                        display: QQC2.AbstractButton.IconOnly
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.text: text + " (Ctrl+Shift+B)"
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        onClicked: panelShell.sidebarVisible = !panelShell.sidebarVisible
                    }
                }
                middle: Component {
                    RowLayout {
                        spacing: 2

                        QQC2.Button {
                            objectName: sideItem.side + "Place"
                            text: sideItem.place
                            icon.name: sideItem.localTarget ? "computer" : "network-server"
                            flat: true
                            font.weight: sideItem.active ? Font.DemiBold : Font.Normal
                            QQC2.ToolTip.visible: hovered
                            QQC2.ToolTip.text: qsTr("Choose where this side browses")
                            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                            onClicked: sideItem.placePicker.start()
                        }
                        EnvMark {
                            objectName: sideItem.side + "PlaceColor"
                            environment: ""
                            colorHint: sideItem.placeColor
                            Layout.preferredWidth: 4
                            Layout.preferredHeight: Kirigami.Units.iconSizes.small
                            radius: 2
                        }
                    }
                }
                trailing: Component {
                    RowLayout {
                        spacing: 2
                        property alias hiddenButton: hiddenBtn

                        QQC2.ToolButton {
                            id: hiddenBtn
                            objectName: sideItem.side + "Hidden"
                            icon.name: "view-hidden"
                            checkable: true
                            checked: sideItem.showHidden
                            text: qsTr("Show hidden files (dotfiles)")
                            display: QQC2.AbstractButton.IconOnly
                            QQC2.ToolTip.visible: hovered
                            QQC2.ToolTip.text: text
                            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                            onCheckedChanged: {
                                if (!sideItem.showHiddenReady)
                                    return;
                                if (sideItem.commanderView)
                                    sideItem.commanderView.setShowHidden(sideItem, checked);
                                else
                                    sideItem.showHidden = checked;
                                checked = Qt.binding(() => sideItem.showHidden);
                            }
                        }
                        QQC2.ToolButton {
                            objectName: sideItem.side + "SidePanelEnd"
                            readonly property var panelShell: sideItem.host ? sideItem.host.shell : null
                            readonly property bool panelShown: panelShell ? panelShell.sidebarVisible : true
                            readonly property bool panelRight: panelShell ? panelShell.sidebarRight : false
                            // On the column next to the side panel, at its outer edge.
                            visible: panelShell !== null && panelRight && sideItem.side === "right"
                            icon.name: "sidebar-" + (panelShown ? "collapse" : "expand") + (panelRight ? "-right" : "-left")
                            text: panelShown ? qsTr("Hide side panel") : qsTr("Show side panel")
                            display: QQC2.AbstractButton.IconOnly
                            QQC2.ToolTip.visible: hovered
                            QQC2.ToolTip.text: text + " (Ctrl+Shift+B)"
                            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                            onClicked: panelShell.sidebarVisible = !panelShell.sidebarVisible
                        }
                    }
                }
                goUp: () => sideItem.goUp()
                goHome: () => sideItem.goTo(sideItem.localTarget ? helper.homeDir() : ".")
                goTo: text => sideItem.goTo(text)
                bookmarks: () => {
                    sideItem.fillBookmarks();
                    sideItem.bookmarkMenu.popup(fileSide.bookmarkButton, 0, fileSide.bookmarkButton.height);
                }

                bannerName: sideItem.side + "VaultBanner"
                vaultTextName: sideItem.side + "VaultText"
                unlockButtonName: sideItem.side + "UnlockButton"
                bannerVisible: !sideItem.localTarget && sideItem.files.vaultLocked
                unlock: () => sideItem.unlockVault()

                accessibleName: sideItem.side === "left" ? qsTr("Left files") : qsTr("Right files")
                emptyText: sideItem.localTarget ? "" : qsTr("No host selected.")
                keepSelection: sideItem.localTarget
                optionalColumns: !sideItem.localTarget
                commanderKeys: true
                extraKey: (key, mods) => sideItem.extraKey(key, mods)
                menu: row => sideItem.menuEntries(row)
                dragMime: rows => sideItem.dragMimeFor(rows)
                acceptsDrop: drag => sideItem.acceptsDropOf(drag)
                dropped: (drop, y) => sideItem.droppedAt(drop, y)
                onFocused: sideItem.listFocused()
                onWidthsStored: sideItem.widthsStored()

                buttonName: sideItem.side + "PasswordButton"
                passwordVisible: !sideItem.localTarget && sideItem.files.authRequired
                askPassword: () => sideItem.askPassword()

                openExternally: url => sideItem.openExternally(url)
                activate: row => sideItem.activate(row)
                runCopyAs: (row, text) => sideItem.runCopyAs(row, text)
                afterBusy: () => sideItem.runPendingPath()
            }
        }

        // The active side: an accent line over its list (Tab and F5 / F6 work from here).
        Rectangle {
            objectName: sideItem.side + "ActiveMark"
            x: 0
            y: sideRow.y + fileSide.y + fileSide.fileList.y - 4
            width: sideItem.width
            height: 2
            color: sideItem.active ? Kirigami.Theme.highlightColor : "transparent"
            z: 2
        }
    }

    ConnectionPicker {
        id: placePicker

        objectName: sideItem.side + "PlacePicker"
        controller: sideItem.host ? sideItem.host.shell.controller : null
        connect: text => sideItem.openPlace(text)
        localShell: () => sideItem.showComputer("")
        localLabel: qsTr("This computer")
    }

    FilesDialogs {
        id: sideDialogs
        panel: sideItem
    }
}
