pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
// qmllint disable import
import Termigator

// The local half of the two-pane Files view:
// WinSCP's Commander layout. A local folder beside the remote listing: drag files from here onto
// the remote list to upload (plain file URLs, the same drop the file manager makes), drag remote
// rows here to download into this folder, or use the → button. Its own FilesCore lists this
// computer; FileList draws the rows like the remote side.
ColumnLayout {
    id: pane

    property string startDir: ""
    // The folder shown (the core's cwd in this system's spelling); "" until the first listing.
    readonly property string path: localCore.cwd
    readonly property alias status: localCore.status
    // Selected rows (as in FileList) and the anchor/current row.
    property alias selection: fileSide.selection
    property alias currentRow: fileSide.currentRow
    property alias anchorRow: fileSide.anchorRow
    readonly property alias list: fileSide.list
    // The number of rows, read with rowInfo(row).
    readonly property int model: fileSide.list.count
    readonly property alias pathField: fileSide.pathField
    readonly property alias contextMenu: fileSide.contextMenu
    // A branch of the core that lists this computer.
    property bool standalone: false
    // A terminal for this computer is visible beside the pane (FilesSidePanel): hide the footer.
    property bool hasVisibleTerminal: false
    // The Files bar's "Show hidden files" for a local shell; the two-pane side shows all.
    property bool showHidden: true
    // Column widths are FileList's and share the remote store (launch.files_column_widths).
    readonly property var defaultWidths: ({
            "size": 74,
            "modified": 132
        })
    property alias widths: fileSide.widths
    property alias nameMinimumWidth: fileSide.nameMinimumWidth
    readonly property real nameMin: fileSide.fileList.nameMin
    readonly property real scrollBarWidth: fileSide.fileList.scrollBarWidth
    readonly property real viewWidth: fileSide.fileList.viewWidth
    readonly property real nameWidth: fileSide.fileList.nameWidth
    readonly property real rowWidth: fileSide.fileList.rowWidth
    // The remote FilesCore: its target says whether uploading is possible, and its store holds
    // the shared column widths.
    property var files: null
    // The Files panel: its prompt, confirmation and message boxes serve the context menu.
    property var host: null
    // Opens a local file with the default application; the smoke check replaces it.
    property var openExternally: url => Qt.openUrlExternally(url)

    signal uploadRequested(var paths)
    signal remoteDropped(string payload, string target)
    signal dirChanged(string path)
    // The user went to another folder here (not the shell's folder being followed).
    signal userNavigated
    // The widths were saved or reset: the remote list reloads them.
    signal widthsStored

    // A navigation asked for while a listing runs waits for its end (FileActions' queue).
    readonly property alias pendingTarget: fileSide.actions.pendingTarget
    readonly property alias pendingForUser: fileSide.actions.pendingForUser
    // What the user confirmed while the folder was being read again (FolderWatch): done after it.
    readonly property alias pendingWork: fileSide.actions.pendingWork
    property string navigatingTarget: ""
    property bool navigateLanded: false
    property string failedTarget: ""
    property string notifiedPath: ""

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
        if (files === null)
            return;
        fileSide.fileList.saveWidths();
    }

    function resetWidths() {
        fileSide.fileList.resetWidths();
    }

    function loadWidths() {
        if (files !== null)
            fileSide.fileList.loadWidths();
    }

    function fitWidth(column) {
        return fileSide.fileList.fitWidth(column);
    }

    // Through QUrl: a hand-made "file://" + path breaks Windows drive paths (C:\dir).
    function toUrl(p) {
        return helper.fileUrl(p);
    }

    function currentDir() {
        return path !== "" ? path : helper.homeDir();
    }

    function normalizeDir(p) {
        // Windows paths keep one spelling (C:\dir), whatever the caller used: the shell reports
        // backslashes, the follow timer compares them.
        const win = /^[A-Za-z]:/.test(p);
        if (win)
            p = p.length === 2 ? p + "\\" : p.replace(/\//g, "\\");
        const clean = p.length > (win ? 3 : 1) ? p.replace(win ? /\\+$/ : /\/+$/, "") : p;
        return clean === "" ? "/" : clean;
    }

    function rowInfo(row) {
        return JSON.parse(localCore.rowInfo(row));
    }

    function navigateTo(target) {
        navigatingTarget = target;
        navigateLanded = false;
        localCore.navigate(target);
        if (!localCore.busy) {
            // The engine refused it (no target): do not keep it as a pending folder.
            failedTarget = target;
            navigatingTarget = "";
            pathField.text = currentDir();
        }
    }

    // FileActions' openFolder hook: checks again when a queued navigation executes.
    function openFolder(path) {
        const target = normalizeDir(path);
        if (target === currentDir()) {
            pathField.text = currentDir();
            return;
        }
        if (target === failedTarget && !pendingForUser) {
            pathField.text = currentDir();
            return;
        }
        if (!helper.isDir(target)) {
            pathField.text = currentDir();
            return;
        }
        if (target === failedTarget)
            failedTarget = "";
        pathField.text = target;
        navigateTo(target);
    }

    function setDir(p, user) {
        const byUser = user === true;
        if (p === "" || !helper.isDir(p)) {
            pathField.text = currentDir();
            return;
        }
        const target = normalizeDir(p);
        if (target === currentDir() && !localCore.busy) {
            pathField.text = currentDir();
            return;
        }
        if (target === failedTarget && !byUser) {
            pathField.text = currentDir();
            return;
        }
        if (target === failedTarget)
            failedTarget = "";
        if (byUser && target !== currentDir())
            userNavigated();
        pathField.text = target;
        if (byUser)
            fileSide.actions.goTo(target);
        else
            fileSide.actions.follow(target);
    }

    function goTo(p) {
        setDir(p, true);
    }

    function goUp() {
        const target = normalizeDir(helper.parentDir(currentDir()));
        if (!helper.isDir(target)) {
            pathField.text = currentDir();
            return;
        }
        if (target === currentDir() && !localCore.busy) {
            pathField.text = currentDir();
            return;
        }
        if (target === failedTarget)
            failedTarget = "";
        if (target !== currentDir())
            userNavigated();
        pathField.text = target;
        fileSide.actions.goUp();
    }

    function selectedPaths() {
        const out = [];
        for (const r of selection) {
            const i = rowInfo(r);
            if (i.kind === "entry")
                out.push(i.path);
        }
        return out;
    }

    function uploadSelected() {
        const paths = selectedPaths();
        if (paths.length > 0)
            uploadRequested(paths);
    }

    function activate(row) {
        const i = rowInfo(row);
        // ".." through goUp(): a user's move, so following the shell's folder pauses.
        if (i.kind === "up")
            goUp();
        else if (i.kind !== "entry")
            return;
        else if (i.isDir)
            goTo(i.path);
        else if (helper.isExecutableName(i.name)) {
            actionsDialogs.inform(qsTr("Not opened: executable file type"));
            return;
        } else
            openExternally(helper.fileUrl(i.path));
    }

    // ---- the context menu (the remote list's menu for the local side)

    function refresh() {
        if (!localCore.hasTarget || localCore.busy)
            return;
        failedTarget = "";
        localCore.refresh();
    }

    function whenIdle(work) {
        return fileSide.actions.whenIdle(work);
    }

    function copyPath(row) {
        return fileSide.actions.copyPath(row);
    }

    // FileList's panel hooks.
    function mkdir() {
        fileSide.actions.mkdir();
    }

    function rename(row) {
        fileSide.actions.rename(row);
    }

    function deleteRows(rows) {
        fileSide.actions.deleteRows(rows);
    }

    // [{text, keys, fn}] and "-" for separators; `row` -1 = empty space. The same order as the
    // remote list's menu (FileSide), without what only a server has (permissions, edit).
    function menuEntries(row) {
        const i = row >= 0 ? rowInfo(row) : {
            "kind": "none"
        };
        // Right-click inside a multi-selection acts on all of it (never the pinned "..").
        const multi = i.kind === "entry" && selection.includes(row) ? selection.filter(r => rowInfo(r).kind === "entry") : [];
        const rows = multi.length > 1 ? multi : [row];
        return host ? host.fileMenu({
            "kind": "files",
            "local": true,
            "hasTarget": false,
            "canUpload": !standalone && files && files.hasTarget,
            "row": row,
            "info": i,
            "multi": multi,
            "fn": {
                "files.open": () => activate(row),
                "files.open_with_default": () => activate(row),
                "files.upload_row": () => {
                    selection = [row];
                    uploadSelected();
                },
                "files.upload_rows": () => {
                    selection = multi;
                    uploadSelected();
                },
                "files.rename": () => rename(row),
                "files.delete": () => deleteRows(rows),
                "files.copy_path": () => copyPath(row),
                "files.show_in_manager": () => Qt.openUrlExternally(toUrl(i.isDir ? i.path : helper.parentDir(i.path))),
                "files.mkdir": () => mkdir(),
                "files.refresh": () => refresh()
            }
        }) : [];
    }

    function menuTexts(row) {
        return fileSide.fileList.menuTexts(row);
    }

    // Remote rows dropped here: into the folder under the cursor, else this one.
    function dropRemote(payload, y) {
        const row = fileSide.fileList.rowAt(y);
        const i = row >= 0 ? rowInfo(row) : {
            "kind": "none"
        };
        const target = i.kind === "entry" && i.isDir ? i.path : currentDir();
        remoteDropped(payload, target);
    }

    function settle() {
        if (localCore.busy)
            return;
        if (navigatingTarget !== "") {
            const failed = !navigateLanded && navigatingTarget !== currentDir();
            failedTarget = failed ? navigatingTarget : "";
            navigatingTarget = "";
            navigateLanded = false;
            if (failed)
                pathField.text = currentDir();
        }
    }

    function handleCwdChanged() {
        const now = localCore.cwd;
        if (now === "")
            return;
        if (navigatingTarget !== "")
            navigateLanded = true;
        if (now === notifiedPath)
            return;
        notifiedPath = now;
        pathField.text = now;
        dirChanged(now);
    }

    // As the remote side (FilesPanel), so both lists start at the same height.
    spacing: 6

    FilesHelper {
        id: helper
    }

    QtObject {
        id: actionsDialogs

        readonly property var promptDialog: pane.host ? pane.host.prompt : null

        function held(core, rows, act) {
            return pane.host ? pane.host.held(core, rows, act) : null;
        }

        function confirm(text, yesText, yes) {
            if (pane.host)
                pane.host.confirm(text, yesText, yes);
        }

        function copyText(text) {
            if (pane.host)
                pane.host.copyText(text);
        }

        function inform(text) {
            if (pane.host)
                pane.host.inform(text);
        }
    }

    // qmllint disable unresolved-type
    FilesCore {
        id: localCore
        onCwdChanged: pane.handleCwdChanged()
        onLocalOpFailed: text => {
            if (text !== "" && pane.host)
                pane.host.inform(text);
        }
    }

    FolderWatch {
        path: pane.path
        onFolderChanged: localCore.folderChanged()
    }

    onShowHiddenChanged: localCore.setHidden(showHidden)

    Component.onCompleted: {
        loadWidths();
        localCore.setHidden(showHidden);
        localCore.setActive(true);
        localCore.setLocalTarget(startDir !== "" ? startDir : helper.homeDir(), "This computer");
    }

    FileSide {
        id: fileSide

        Layout.fillWidth: true
        Layout.fillHeight: true

        panel: pane
        core: localCore
        dialogs: actionsDialogs
        side: "local"
        localTarget: true
        hasVisibleTerminal: pane.hasVisibleTerminal

        upName: "localUp"
        homeName: "localHome"
        pathName: "localPath"
        bookmarksName: "localBookmarks"
        showBookmarks: false
        cwd: localCore.cwd
        placeholder: qsTr("Local folder…")
        trailing: Component {
            QQC2.ToolButton {
                objectName: "localUpload"
                visible: !pane.standalone
                icon.name: "go-next"
                // The text is what a screen reader says; IconOnly keeps it off screen.
                text: qsTr("Upload the selected files / folders into the remote folder")
                display: QQC2.AbstractButton.IconOnly
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.text: text
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                onClicked: pane.uploadSelected()
            }
        }
        goUp: () => pane.goUp()
        goHome: () => pane.goTo(helper.homeDir())
        goTo: text => pane.goTo(helper.expandUser(text.trim()))
        bookmarks: () => {}

        bannerName: ""
        vaultTextName: ""
        unlockButtonName: ""
        bannerVisible: false
        unlock: () => {}

        buttonName: ""
        passwordVisible: false
        askPassword: () => {}

        accessibleName: qsTr("Local files")
        keepSelection: true
        optionalColumns: false
        menu: row => pane.menuEntries(row)
        dragMime: rows => ({
                "text/uri-list": rows.map(r => helper.fileUrl(pane.rowInfo(r).path)).join("\r\n")
            })
        acceptsDrop: drag => drag.formats.indexOf(fileSide.remoteMime) >= 0
        dropped: (drop, y) => {
            if (drop.formats.indexOf(fileSide.remoteMime) < 0)
                return false;
            pane.dropRemote(drop.getDataAsString(fileSide.remoteMime), y);
            return true;
        }
        onWidthsStored: pane.widthsStored()

        openFolder: path => pane.openFolder(path)
        afterBusy: () => pane.settle()
    }
}
