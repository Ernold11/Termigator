pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator

// The Files panel: a
// remote file browser — toolbar, path bar, the listing (RemoteList.qml), an optional local pane
// beside it (LocalPane.qml, WinSCP's Commander layout), the transfer queue (TransfersView.qml)
// and a status line. The side panel (FilesSidePanel.qml) points it at the active SSH tab; a
// Files tab (FilesHost.qml) is bound to one entry. The state is `session.files` (FilesCore:
// listing and commands) and `session.transfers` (TransfersCore: the queue), which outlive this
// view; what is here is the dialogs and the flows between them (clash questions, selections).
FocusScope {
    id: filesRoot

    required property var session
    required property var files
    required property var transfers
    readonly property var shell: session.host.shell
    property bool twoPane: false
    // In the side dock the window's status bar shows the status line instead (ShellWindow).
    property bool statusInFooter: false
    // A local shell is in front: only this machine's folder, no host (FilesSidePanel.qml).
    property bool localMode: false
    // "Follow terminal folder" state lives in `files` (FilesCore) per terminal tab (R21):
    // `followOn` (the button's switch, off while paused) and `followPaused` (the tip). The
    // button, or a cd in the terminal to another folder, takes a pause back up.
    // Local mode: go to the shell's folder now (FilesSidePanel reads it).
    signal localFollowRequested
    // The terminal runs as another user than Files (`sudo su func`, FilesSidePanel probes it):
    // {user, login, pid, root, snippet} or null. Dismissing hides that one switch; the folder hook
    // typed into its shell (FilesSidePanel) is remembered by PID.
    readonly property var userSwitch: files.terminalUser ? JSON.parse(files.terminalUser) : null
    property string dismissedUserSwitch: ""
    property int trackedShellPid: 0
    // "Follow its folder" on the banner: FilesSidePanel types the hook into that shell.
    signal shellTrackingRequested
    readonly property string followPausedTip: qsTr("Following paused: you went to another folder here.\nClick to go back to the terminal's folder (a cd in the terminal does it too).")
    readonly property alias list: remote
    readonly property alias followButton: followTool
    readonly property alias hiddenButton: hiddenButton
    readonly property alias twoPaneButton: twoPaneTool
    readonly property alias pathField: pathField
    readonly property alias transfersView: transfersView
    readonly property alias localLoader: localPaneLoader
    readonly property alias saveDialog: dialogs.saveFileDialog
    readonly property alias messageBox: dialogs.box
    readonly property alias askBox: dialogs.askDialog
    readonly property alias prompt: dialogs.promptDialog
    readonly property alias permissionsDialog: dialogs.permissionsDialog
    readonly property alias bookmarkMenu: dialogs.bookmarkMenu
    readonly property alias uploadMenu: dialogs.uploadMenu
    readonly property var local: localPaneLoader.item
    // The status line: the remote side's, or for a local shell this machine's folder (the remote
    // side then only has its "open an SSH session" hint).
    // Files as another user (experimental): files.asUser parsed, null without a switch command.
    readonly property var asUser: files.asUser ? JSON.parse(files.asUser) : null
    readonly property string statusText: localMode && local ? qsTr("This computer · %1 — %2 shown").arg(local.path).arg(local.model.count) : files.status
    readonly property alias toolbar: toolbarFlow

    // The side dock and the window minimum width bind to it (ShellWindow.qml): the toolbar no
    // longer sets it, the icons that do not fit hide behind its overflow button.
    readonly property real minimumPanelWidth: 140

    objectName: "filesPanel"

    // ---- small helpers

    // Through QUrl: a hand-made "file://" + path breaks Windows drive paths (C:\dir).
    function urlToPath(url) {
        return helper.localPath(url.toString());
    }

    function pathToUrl(p) {
        return helper.fileUrl(p);
    }

    function copyText(text) { return dialogs.copyText(text); }

    function inform(text) { return dialogs.inform(text); }

    // A question: the `yesText` button runs `yes()`, the other one is Cancel.
    function confirm(text, yesText, yes) {
        askBox.mode = "yesno";
        askBox.yesText = yesText;
        askBox.onAnswer = answer => {
            if (answer === "yes")
                yes();
        };
        askBox.text = text;
        askBox.open();
    }

    // Row numbers do not outlive a dialog: an upload that ends or the followed folder lists again
    // under it. Returns a function that calls `act` with where these entries of `core` are by then;
    // in another folder, or with one of them gone, it does nothing and says so.
    function held(core, rows, act) {
        const payload = core.dragPayload(rowsJson(rows));
        const asked = JSON.parse(payload).entries.length;
        return (...answer) => {
            if (asked === 0)
                return;
            const now = JSON.parse(core.dropRows(payload));
            if (now.error || now.rows.length !== asked)
                inform(qsTr("The folder changed in the meantime. Nothing was done; please try again."));
            else
                act(now.rows, ...answer);
        };
    }

    // The name-clash question: Overwrite (Yes), Skip (No), Cancel = do nothing. `go(skipClashes)`.
    function resolveClashes(question, go) {
        if (question === "") {
            go(false);
            return;
        }
        askBox.mode = "yesnocancel";
        askBox.yesText = "";
        askBox.buttonTexts = {
            [MessageDialog.Yes]: qsTr("Overwrite"),
            [MessageDialog.No]: qsTr("Skip")
        };
        askBox.onAnswer = answer => {
            if (answer === "yes")
                go(false);
            else if (answer === "no")
                go(true);
        };
        askBox.text = question;
        askBox.open();
    }

    function rowsJson(rows) {
        return JSON.stringify(rows);
    }

    function twoPaneDir() {
        return twoPane && local ? local.currentDir() : "";
    }

    // ---- columns, two panes

    function applyColumns() {
        const shown = JSON.parse(files.shownColumns());
        remote.showPermissions = shown.includes("permissions");
        remote.showOwner = shown.includes("owner");
    }

    function setColumn(key, on) {
        files.setColumn(key, on); // kept in launch.files_columns, saved with it
        applyColumns();
    }

    function setTwoPane(on) {
        twoPane = on;
        if (twoPaneTool.checked !== on)
            twoPaneTool.checked = on;
        files.setTwoPane(session.twoPaneKey, on);
    }

    // ---- flows

    function activate(row) {
        if (files.activate(row) === "download")
            downloadEntry(row);
    }

    function downloadSelected() {
        const rows = remote.entryRows();
        if (rows.length === 0) {
            inform(qsTr("Select remote files or folders first."));
            return;
        }
        if (twoPaneDir() !== "")
            downloadInto(rows, twoPaneDir()); // Straight into the local pane
        else if (rows.length === 1 && !remote.info(rows[0]).isDir)
            downloadEntry(rows[0]);
        else
            downloadMany(rows);
    }

    function downloadEntry(row) {
        if (!files.hasTarget)
            return;
        const name = remote.info(row).name;
        saveDialog.row = row;
        saveDialog.download = held(files, [row], (now, path) => files.downloadEntry(now[0], path));
        saveDialog.title = qsTr("Download %1").arg(name);
        saveDialog.currentFile = pathToUrl(helper.homeDir() + "/" + name);
        saveDialog.open();
    }

    // Several items and/or folders → pick a local folder; folders go recursively.
    function downloadMany(rows) {
        if (!files.hasTarget || rows.length === 0)
            return;
        dialogs.folderDialog.download = held(files, rows, (now, dir) => downloadInto(now, dir));
        dialogs.folderDialog.title = qsTr("Download %1 item(s) to folder").arg(rows.length);
        dialogs.folderDialog.currentFolder = pathToUrl(helper.homeDir());
        dialogs.folderDialog.mode = "download";
        dialogs.folderDialog.open();
    }

    function downloadInto(rows, target) {
        const json = rowsJson(rows);
        resolveClashes(files.downloadClashes(json, target), held(files, rows, (now, skip) => files.downloadInto(rowsJson(now), target, skip)));
    }

    function uploadFiles() {
        if (!files.hasTarget || files.cwd === "")
            return;
        dialogs.openDialog.open();
    }

    function uploadFolder() {
        if (!files.hasTarget || files.cwd === "")
            return;
        dialogs.folderDialog.title = qsTr("Upload folder to remote host");
        dialogs.folderDialog.currentFolder = pathToUrl(helper.homeDir());
        dialogs.folderDialog.mode = "upload";
        dialogs.folderDialog.open();
    }

    // Local files / folders into the folder of `row` (-1: the current one).
    // An upload into another folder looked at it first; same question as for this one.
    Connections {
        target: filesRoot.files
        function onUploadClashesFound(question) {
            filesRoot.resolveClashes(question, skip => filesRoot.files.uploadChecked(skip));
        }
        // The server copy of an edited file changed since it was opened.
        function onEditConflict(question, local) {
            filesRoot.confirm(question, qsTr("Upload"), () => filesRoot.files.editOverwrite(local));
        }
    }

    function uploadPaths(paths, row) {
        if (paths.length === 0)
            return;
        const json = JSON.stringify(paths);
        const into = row >= 0 && remote.info(row).kind === "entry";
        const go = into ? held(files, [row], (now, skip) => files.uploadPaths(json, now[0], skip)) : skip => files.uploadPaths(json, row, skip);
        resolveClashes(files.uploadClashes(json, row), go);
    }

    // The name prompt of the local pane's menu (New folder, Rename).
    function askText(title, label, text, done) {
        prompt.ask(title, label, text, null, 0, done);
    }

    function mkdir() {
        if (localMode && local) {
            local.makeFolder();
            return;
        }
        if (!files.hasTarget || files.busy || files.cwd === "")
            return;
        prompt.ask(qsTr("New remote folder"), qsTr("Folder name:"), "", null, 0, text => files.mkdir(text));
    }

    function rename(row) {
        if (!files.hasTarget || files.busy)
            return;
        const name = remote.info(row).name;
        prompt.ask(qsTr("Rename"), qsTr("New name:"), name, null, 0, held(files, [row], (now, text) => files.rename(now[0], text)));
    }

    function renameSelected() {
        if (localMode && local) {
            if (local.selection.length === 1)
                local.renameEntry(local.selection[0]);
            else
                inform(qsTr("Select one local file or folder first."));
            return;
        }
        const row = remote.currentRow;
        if (row < 0 || remote.info(row).kind !== "entry") {
            inform(qsTr("Select a remote file or folder first."));
            return;
        }
        rename(row);
    }

    function deleteRows(rows) {
        if (!files.hasTarget || files.busy || rows.length === 0)
            return;
        const json = rowsJson(rows);
        confirm(files.deleteQuestion(json), qsTr("Delete"), held(files, rows, now => files.deleteRows(rowsJson(now))));
    }

    function deleteSelected() {
        if (localMode && local) {
            if (local.selection.length > 0)
                local.deleteEntries(local.selection.slice());
            else
                inform(qsTr("Select a local file or folder first."));
            return;
        }
        const rows = remote.entryRows();
        if (rows.length === 0) {
            inform(qsTr("Select a remote file or folder first."));
            return;
        }
        deleteRows(rows);
    }

    function permissions(rows) {
        if (!files.hasTarget || files.busy || rows.length === 0)
            return;
        const json = rowsJson(rows);
        const i = JSON.parse(files.permissionsInfo(json));
        permissionsDialog.ask(i.what, i.mode, i.anyDir, held(files, rows, (now, mode, recursive) => files.chmod(rowsJson(now), mode, recursive)));
    }

    // Remote rows dropped on the local pane — only if they still belong to the host and folder
    // shown (never act on another host's listing).
    function downloadDropped(payload, target) {
        const r = JSON.parse(files.dropRows(payload));
        if (r.error) {
            files.status = r.error;
            return;
        }
        downloadInto(r.rows, target);
    }

    // Compare / sync a local folder with the current remote one.
    function synchronize(localDir) { return dialogs.synchronize(localDir); }

    function fillBookmarks() {
        while (bookmarkMenu.count > 0)
            bookmarkMenu.takeItem(0).destroy();
        const s = JSON.parse(files.bookmarkState());
        const add = (text, fn, enabled) => {
            bookmarkMenu.addItem(dialogs.menuItemRef.createObject(null, {
                "text": text,
                "run": fn,
                "enabled": enabled
            }));
        };
        add(qsTr("Bookmark this folder"), () => files.addBookmark(), s.canAdd);
        add(qsTr("Remove bookmark"), () => files.removeBookmark(), s.canRemove);
        if (s.marks.length > 0)
            bookmarkMenu.addItem(dialogs.separatorRef.createObject(null));
        for (const m of s.marks)
            add(m, () => files.navigate(m), true);
    }

    Component.onCompleted: {
        applyColumns();
        if (!files || !session)
            return;
        const on = files.twoPane(session.twoPaneKey);
        if (on)
            setTwoPane(true);
        files.setActive(visible);
    }

    // Initial properties arrive after `visible` may already have changed (lazy creation).
    onVisibleChanged: if (files) files.setActive(visible)

    FilesHelper {
        id: helper
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 8
        spacing: 6

        // Layout: an icon toolbar on top, the path bar below it, then the listing.
        // A local shell gets the same bar, without what needs a server (remoteOnly).
        Row {
            id: toolbarFlow

            objectName: "filesToolbar"
            Layout.fillWidth: true
            spacing: 2

            // The icons that do not fit hide behind the » button (its menu runs the same action).
            // One icon's width is measured once and kept: a hidden Files tab reports no width.
            property real toolWidth: 0
            property var tools: []
            readonly property var activeTools: tools.filter(t => !(t.remoteOnly && filesRoot.localMode) && !(t.asUserOnly && (filesRoot.asUser === null || filesRoot.localMode)))
            readonly property real firstWidth: children.length > 0 ? children[0].implicitWidth : 0
            readonly property int shown: {
                const n = activeTools.length;
                if (toolWidth <= 0 || width >= n * toolWidth + (n - 1) * spacing)
                    return n;
                return Math.max(0, Math.floor((width - moreButton.implicitWidth) / (toolWidth + spacing)));
            }

            onFirstWidthChanged: toolWidth = Math.max(toolWidth, firstWidth)
            function relayout() {
                tools.forEach(t => {
                    const i = activeTools.indexOf(t);
                    t.visible = i >= 0 && i < shown;
                });
            }

            onShownChanged: relayout()
            onActiveToolsChanged: relayout()
            Component.onCompleted: {
                tools = Array.from(children).filter(c => c !== moreButton);
                relayout();
            }

            component Tool: QQC2.ToolButton {
                property string tip
                // Hidden for a local shell's files.
                property bool remoteOnly: false
                // Only for a connection with an experimental switch command.
                property bool asUserOnly: false

                display: QQC2.AbstractButton.IconOnly
                Accessible.name: tip
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.text: tip
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }

            Tool {
                objectName: "toolDownload"
                remoteOnly: true
                icon.name: "download"
                tip: qsTr("Download the selected files / folders")
                onClicked: filesRoot.downloadSelected()
            }
            Tool {
                id: uploadButton

                objectName: "toolUpload"
                remoteOnly: true
                icon.name: "cloud-upload"
                tip: qsTr("Upload files into the current directory (press and hold: upload a folder)")
                onClicked: filesRoot.uploadFiles()
                // Click = upload files; press-and-hold opens the menu.
                onPressAndHold: uploadMenu.popup(uploadButton, 0, uploadButton.height)
            }
            Tool {
                objectName: "toolRefresh"
                icon.name: "view-refresh"
                tip: qsTr("Refresh current folder")
                onClicked: filesRoot.localMode ? filesRoot.local.refresh() : filesRoot.files.refresh()
            }
            Tool {
                objectName: "toolMkdir"
                icon.name: "folder-new"
                tip: filesRoot.localMode ? qsTr("Create a new folder") : qsTr("Create a new remote folder")
                onClicked: filesRoot.mkdir()
            }
            Tool {
                objectName: "toolRename"
                icon.name: "edit-rename"
                tip: qsTr("Rename selected")
                onClicked: filesRoot.renameSelected()
            }
            Tool {
                objectName: "toolDelete"
                icon.name: "edit-delete"
                tip: qsTr("Delete selected")
                onClicked: filesRoot.deleteSelected()
            }
            Tool {
                objectName: "toolSync"
                remoteOnly: true
                icon.name: "document-swap"
                tip: qsTr("Synchronize a local folder with this one (preview first, never deletes)")
                onClicked: filesRoot.synchronize("")
            }
            Tool {
                id: followTool

                objectName: "toolFollow"
                icon.name: "folder-sync"
                checkable: true
                checked: filesRoot.files.followOn
                onToggled: {
                    filesRoot.files.setFollow(checked);
                    // A click overwrites the binding: put it back, so a later pause shows.
                    checked = Qt.binding(() => filesRoot.files.followOn);
                    // In local mode "on" goes to the shell's folder at once (FilesSidePanel).
                    if (filesRoot.localMode && checked)
                        filesRoot.localFollowRequested();
                }
                tip: filesRoot.files.followPaused ? filesRoot.followPausedTip : qsTr("Follow terminal folder — go where the session cd's to (bash, zsh, fish, sh: set up at login,\nsee Preferences → Terminal; by hand: terminal right-click → Enable folder tracking in this shell)")
            }
            Tool {
                id: hiddenButton

                objectName: "toolHidden"
                icon.name: "view-hidden"
                checkable: true
                checked: true
                tip: qsTr("Show hidden files (dotfiles)")
                onCheckedChanged: filesRoot.files.setHidden(checked)
            }
            Tool {
                id: twoPaneTool

                objectName: "toolTwoPane"
                remoteOnly: true
                icon.name: "view-split-left-right"
                checkable: true
                tip: qsTr("Show a local folder beside the remote one — drag between them")
                onCheckedChanged: filesRoot.setTwoPane(checked)
            }
            Tool {
                objectName: "toolAsUser"
                asUserOnly: true
                icon.name: "system-switch-user"
                checked: filesRoot.asUser !== null && filesRoot.asUser.state !== "off" && filesRoot.asUser.state !== "failed"
                tip: filesRoot.asUser === null ? "" : checked ? qsTr("Stop browsing as another user") : qsTr("Browse as another user (experimental): %1").arg(filesRoot.asUser.command)
                onClicked: checked ? filesRoot.files.stopAsUser() : filesRoot.files.startAsUser()
            }
            Tool {
                id: moreButton

                objectName: "toolMore"
                visible: toolbarFlow.shown < toolbarFlow.activeTools.length
                icon.name: "overflow-menu"
                tip: qsTr("More")
                onClicked: moreMenu.popup(moreButton, 0, moreButton.height)
            }

            QQC2.Menu {
                id: moreMenu

                Instantiator {
                    model: toolbarFlow.tools

                    QQC2.MenuItem {
                        required property var modelData

                        visible: !modelData.visible && toolbarFlow.activeTools.includes(modelData)
                        icon.name: modelData.icon.name
                        text: (modelData.checkable ? (modelData.checked ? "\u2611 " : "\u2610 ") : "") + modelData.tip.split("\n")[0]
                        onTriggered: modelData.checkable ? modelData.toggle() : modelData.clicked()
                    }
                    onObjectAdded: (i, o) => moreMenu.insertItem(i, o)
                    onObjectRemoved: (i, o) => moreMenu.removeItem(o)
                }
            }
        }

        FilesBanners {
            objectName: "filesBanners"
            panel: filesRoot
            Layout.fillWidth: true
            // A nested layout fills height by default: with no banner shown it took half the panel.
            Layout.fillHeight: false
        }

    // The remote half (path bar + list) and an optional local pane beside it.
        QQC2.SplitView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            orientation: Qt.Horizontal

            Loader {
                id: localPaneLoader

                QQC2.SplitView.preferredWidth: parent.width / 2
                QQC2.SplitView.minimumWidth: 120
                active: filesRoot.twoPane || filesRoot.localMode
                visible: active
                QQC2.SplitView.fillWidth: filesRoot.localMode
                sourceComponent: LocalPane {
                    startDir: filesRoot.files.localDir()
                    files: filesRoot.files
                    standalone: filesRoot.localMode
                    showHidden: !filesRoot.localMode || hiddenButton.checked
                    host: filesRoot
                    onWidthsStored: remote.loadWidths()
                    onUploadRequested: paths => filesRoot.uploadPaths(paths, -1)
                    onRemoteDropped: (payload, target) => filesRoot.downloadDropped(payload, target)
                    onDirChanged: path => filesRoot.files.setLocalDir(path)
                    onUserNavigated: {
                        // The local pane went elsewhere: following pauses (in files, R21).
                        if (filesRoot.localMode)
                            filesRoot.files.userNavigated();
                    }
                }
            }

            ColumnLayout {
                visible: !filesRoot.localMode
                QQC2.SplitView.fillWidth: true
                QQC2.SplitView.minimumWidth: 40
                spacing: 6

                RowLayout {
                    Layout.fillWidth: true
                    spacing: 2

                    Tool {
                        objectName: "navUp"
                        icon.name: "go-up"
                        tip: qsTr("Parent directory")
                        onClicked: filesRoot.files.goUp()
                    }
                    Tool {
                        objectName: "navHome"
                        icon.name: "go-home"
                        tip: qsTr("Home directory")
                        onClicked: filesRoot.files.navigate(".")
                    }
                    QQC2.TextField {
                        id: pathField

                        objectName: "remotePath"
                        Layout.fillWidth: true
                        placeholderText: qsTr("Remote path…")
                        placeholderTextColor: Qt.alpha(Kirigami.Theme.textColor, 0.65)
                        text: filesRoot.files.cwd
                        onAccepted: filesRoot.files.navigate(text.trim() || ".")
                    }
                    Tool {
                        id: bookmarkButton

                        objectName: "navBookmarks"
                        icon.name: "bookmarks"
                        tip: qsTr("Bookmarked folders on this host")
                        onClicked: {
                            filesRoot.fillBookmarks();
                            bookmarkMenu.popup(bookmarkButton, 0, bookmarkButton.height);
                        }
                    }
                }

                RemoteList {
                    id: remote

                    onWidthsStored: if (filesRoot.local)
                        filesRoot.local.loadWidths()
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    panel: filesRoot
                    files: filesRoot.files
                }
            }
        }

        // Transfer queue — progress, speed, cancel; browsing stays available.
        TransfersView {
            id: transfersView

            Layout.fillWidth: true
            transfers: filesRoot.transfers
        }

        TextEdit {
            id: statusLabel

            objectName: "filesStatus"
            visible: !filesRoot.statusInFooter
            Layout.fillWidth: true
            readOnly: true
            selectByMouse: true
            wrapMode: Text.Wrap
            color: Kirigami.Theme.textColor
            selectedTextColor: Kirigami.Theme.highlightedTextColor
            selectionColor: Kirigami.Theme.highlightColor
            font: Kirigami.Theme.defaultFont
            text: filesRoot.statusText
        }

        // The password was typed in the terminal and is not saved: ask for it here (kept in memory
        // for this session). Meanwhile the panel retries, since the terminal's own login usually
        // makes a connection Files can share within moments (not on Windows: no shared connection).
        RowLayout {
            Layout.fillWidth: true
            visible: filesRoot.files.authRequired

            QQC2.Button {
                objectName: "filesPasswordButton"
                text: qsTr("Enter password…")
                icon.name: "dialog-password"
                onClicked: filesRoot.askPassword()
            }
        }
    }

    property int authRetries: 0

    function askPassword() { return dialogs.askPassword(); }

    FilesDialogs {
        id: dialogs
        panel: filesRoot
    }
}
