pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import Termigator
import Termigator.Look

// The Files panel: a
// remote file browser — toolbar, path bar, the listing (FileSide.qml), an optional local pane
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
    property bool containerMode: false
    // The terminal of this host is visible beside the panel (the side dock): its footer
    // already shows the resource metrics, so the file footers stay hidden.
    property bool hasVisibleTerminal: false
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
    readonly property alias list: remoteSide.fileList
    readonly property alias followButton: followTool
    readonly property alias hiddenButton: hiddenButton
    readonly property alias twoPaneButton: twoPaneTool
    readonly property alias pathField: remoteSide.pathField
    readonly property alias transfersView: transfersView
    readonly property alias localLoader: localPaneLoader
    readonly property alias dialogs: filesDialogs
    readonly property alias saveDialog: filesDialogs.saveFileDialog
    readonly property alias messageBox: filesDialogs.box
    readonly property alias askBox: filesDialogs.askDialog
    readonly property alias prompt: filesDialogs.promptDialog
    readonly property alias permissionsDialog: filesDialogs.permissionsDialog
    readonly property alias bookmarkMenu: filesDialogs.bookmarkMenu
    readonly property alias uploadMenu: filesDialogs.uploadMenu
    readonly property var local: localPaneLoader.item
    // The status line: the remote side's, or for a local shell this machine's folder (the local
    // pane's FilesCore status, which already names "This computer"; the remote side then only
    // has its "open an SSH session" hint).
    // Files as another user (experimental): files.asUser parsed, null without a switch command.
    readonly property var asUser: files.asUser ? JSON.parse(files.asUser) : null
    readonly property string statusText: localMode && local ? local.status : files.status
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

    function copyText(text) { return filesDialogs.copyText(text); }

    function inform(text) { return filesDialogs.inform(text); }

    function confirm(text, yesText, yes) { return filesDialogs.confirm(text, yesText, yes); }

    function held(core, rows, act) { return filesDialogs.held(core, rows, act); }

    function resolveClashes(question, go) { return filesDialogs.resolveClashes(question, go); }

    function fileMenu(c) { return filesDialogs.fileMenu(c); }

    function twoPaneDir() {
        return twoPane && local ? local.currentDir() : "";
    }

    // ---- columns, two panes

    function setColumn(key, on) {
        return remoteSide.fileList.setColumn(key, on);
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

    function goTo(path) {
        remoteSide.actions.goTo(path);
    }

    function goUp() {
        remoteSide.actions.goUp();
    }

    function downloadSelected() {
        const rows = remoteSide.fileList.entryRows();
        if (rows.length === 0) {
            inform(qsTr("Select remote files or folders first."));
            return;
        }
        if (twoPaneDir() !== "")
            downloadInto(rows, twoPaneDir()); // Straight into the local pane
        else if (rows.length === 1 && !remoteSide.fileList.info(rows[0]).isDir)
            downloadEntry(rows[0]);
        else
            downloadMany(rows);
    }

    function downloadEntry(row) {
        return remoteSide.actions.downloadEntry(row);
    }

    function downloadMany(rows) {
        return remoteSide.actions.downloadMany(rows);
    }

    function downloadInto(rows, target) {
        return remoteSide.actions.downloadInto(rows, target);
    }

    function uploadFiles() {
        return remoteSide.actions.uploadFiles();
    }

    function uploadFolder() {
        return remoteSide.actions.uploadFolder();
    }

    // Local files / folders into the folder of `row` (-1: the current one).
    function uploadPaths(paths, row) {
        return remoteSide.actions.uploadPaths(paths, row);
    }

    function droppedPaths(urls) {
        return remoteSide.actions.droppedPaths(urls);
    }

    function dropUrls(urls, y) {
        return remoteSide.actions.dropUrls(urls, y);
    }

    function mkdir() {
        if (localMode && local) {
            local.mkdir();
            return;
        }
        return remoteSide.actions.mkdir();
    }

    function rename(row) {
        return remoteSide.actions.rename(row);
    }

    function renameSelected() {
        if (localMode && local) {
            const row = local.currentRow;
            if (row < 0 || row >= local.model || local.rowInfo(row).kind !== "entry") {
                inform(qsTr("Select a local file or folder first."));
                return;
            }
            local.rename(row);
            return;
        }
        const row = remoteSide.fileList.currentRow;
        if (row < 0 || remoteSide.fileList.info(row).kind !== "entry") {
            inform(qsTr("Select a remote file or folder first."));
            return;
        }
        rename(row);
    }

    function deleteRows(rows) {
        if (rows.length === 0)
            return;
        return remoteSide.actions.deleteRows(rows);
    }

    function deleteSelected() {
        if (localMode && local) {
            const rows = local.selection.filter(r => local.rowInfo(r).kind === "entry");
            if (rows.length > 0)
                local.deleteRows(rows);
            else
                inform(qsTr("Select a local file or folder first."));
            return;
        }
        const rows = remoteSide.fileList.entryRows();
        if (rows.length === 0) {
            inform(qsTr("Select a remote file or folder first."));
            return;
        }
        deleteRows(rows);
    }

    function permissions(rows) {
        return remoteSide.actions.permissions(rows);
    }

    function downloadDropped(payload, target) {
        return remoteSide.actions.downloadDropped(payload, target);
    }

    // Compare / sync a local folder with the current remote one.
    function synchronize(localDir) { return filesDialogs.synchronize(localDir); }

    function fillBookmarks() { return filesDialogs.fillBookmarks(m => filesRoot.goTo(m)); }

    function menuEntries(row) {
        if (!files.hasTarget)
            return [];
        const i = row >= 0 ? remoteSide.fileList.info(row) : {
            "kind": "none"
        };
        // Right-click inside a multi-selection acts on all of it.
        const multi = i.kind === "entry" && remoteSide.fileList.selection.includes(row) ? remoteSide.fileList.entryRows() : [];
        const rows = multi.length > 1 ? multi : [row];
        return filesDialogs.fileMenu({
            "kind": "files",
            "local": false,
            "hasTarget": files.hasTarget,
            "row": row,
            "info": i,
            "multi": multi,
            "fn": {
                "files.go_up": () => filesRoot.goUp(),
                "files.open": () => files.activate(row),
                "files.open_with_default": () => files.activate(row),
                "files.edit": () => files.editEntry(row),
                "files.download": () => filesRoot.downloadEntry(row),
                "files.download_many": () => filesRoot.downloadMany(rows),
                "files.rename": () => filesRoot.rename(row),
                "files.permissions": () => filesRoot.permissions(rows),
                "files.delete": () => filesRoot.deleteRows(rows),
                "files.copy_path": () => filesRoot.copyText(files.copyPath(row)),
                "files.upload_files": () => filesRoot.uploadFiles(),
                "files.upload_folder": () => filesRoot.uploadFolder(),
                "files.mkdir": () => filesRoot.mkdir(),
                "files.refresh": () => files.refresh()
            }
        });
    }

    // The host's saved password is sealed: ask for the master password, then list again.
    function unlockVault() {
        const area = filesRoot.shell ? filesRoot.shell.panesArea : null;
        if (area && area.unlockVault)
            area.unlockVault(() => filesRoot.files.refresh());
        else
            filesRoot.inform(qsTr("The saved password is locked. Enter the master password to continue."));
    }

    Component.onCompleted: {
        remoteSide.fileList.applyColumns();
        if (!files || !session)
            return;
        const on = files.twoPane(session.twoPaneKey);
        if (on)
            setTwoPane(true);
        files.setActive(visible);
    }

    // Initial properties arrive after `visible` may already have changed (lazy creation).
    onVisibleChanged: if (files) files.setActive(visible)

    // Focus given to the panel (the pane's focusCurrent after a tab switch or window
    // activation) goes on to the active side's list, unless a field or another item inside the
    // panel already has it.
    onActiveFocusChanged: {
        if (!activeFocus)
            return;
        const w = Window.window;
        const item = w ? w.activeFocusItem : null;
        if (item !== null && item !== filesRoot)
            return;
        const target = localMode ? (local ? local.list : null) : remoteSide.fileList.list;
        if (target && !target.activeFocus)
            target.forceActiveFocus();
    }

    FilesHelper {
        id: helper
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 8
        spacing: 6

        // A local shell gets the same bar, without what needs a server (remoteOnly).
        // A grid of one row: the styled look puts the buttons in another order (Layout.column).
        GridLayout {
            id: toolbarFlow

            objectName: "filesToolbar"
            Layout.fillWidth: true
            // Styled: icons only, 270 px holds them all with no gaps between.
            property int spacing: Look.styled ? 0 : 2
            columnSpacing: spacing
            rowSpacing: 0
            Layout.minimumWidth: 0
            Layout.preferredWidth: 0

            property var tools: []
            readonly property var selectedRows: filesRoot.localMode
                ? (filesRoot.local ? filesRoot.local.selection.filter(r => filesRoot.local.rowInfo(r).kind === "entry") : [])
                : remoteSide.fileList.entryRows()
            readonly property var activeTools: tools.filter(t => !(t.remoteOnly && filesRoot.localMode)
                && !(filesRoot.containerMode && (t === syncTool || t === followTool || t === asUserTool))
                && !(t.asUserOnly && (filesRoot.asUser === null || filesRoot.localMode)))
            readonly property var primaryTools: activeTools.filter(t => !Look.styled || !t.inMore)
            readonly property bool separated: Look.styled && !filesRoot.localMode
            // Rename goes by the current row, as renameSelected does.
            readonly property bool renamable: {
                if (filesRoot.localMode) {
                    const l = filesRoot.local;
                    return !!l && l.currentRow >= 0 && l.currentRow < l.model && l.rowInfo(l.currentRow).kind === "entry";
                }
                const list = remoteSide.fileList;
                return list.currentRow >= 0 && list.currentRow < list.list.count && list.info(list.currentRow).kind === "entry";
            }
            readonly property int shown: {
                // The separator goes with the first tool after it.
                const widths = primaryTools.map(t => t.implicitWidth + (separated && t === mkdirTool ? toolSeparator.width + spacing : 0));
                const total = widths.reduce((sum, w) => sum + w, 0) + Math.max(0, widths.length - 1) * spacing;
                if (primaryTools.length === activeTools.length && total + spacing <= width)
                    return widths.length;
                let remaining = width - moreButton.implicitWidth - spacing; // the stretch takes a gap
                let count = 0;
                for (const w of widths) {
                    remaining -= w + spacing;
                    if (remaining < 0)
                        break;
                    ++count;
                }
                return count;
            }

            // Styled: every button keeps its place, in this order. The native order is the declared one.
            Component.onCompleted: {
                let items = Array.from(children);
                if (Look.styled) {
                    items = [uploadButton, downloadTool, toolSeparator, mkdirTool, renameTool, deleteTool, toolStretch, refreshTool, syncTool, followTool, hiddenButton, twoPaneTool, asUserTool, moreButton];
                    items.forEach((item, i) => {
                        item.Layout.row = 0;
                        item.Layout.column = i;
                    });
                }
                tools = items.filter(c => c instanceof QQC2.ToolButton && c !== moreButton);
            }

            HoverHandler {
                id: toolHover
            }

            component Tool: QQC2.ToolButton {
                id: tool

                property string tip
                // Styled: the tooltip and the name, when shorter than the native one.
                property string shortTip
                readonly property string hint: Look.styled && shortTip !== "" ? shortTip : tip
                // Hidden for a local shell's files.
                property bool remoteOnly: false
                // Only for a connection with an experimental switch command.
                property bool asUserOnly: false
                property int selectionMinimum: 0
                property bool inMore: false
                readonly property int primaryIndex: toolbarFlow.primaryTools.indexOf(tool)

                visible: primaryIndex >= 0 && primaryIndex < toolbarFlow.shown
                enabled: !Look.styled || selectionMinimum <= toolbarFlow.selectedRows.length
                display: QQC2.AbstractButton.IconOnly
                Accessible.name: hint
                // A disabled button is never `hovered`.
                QQC2.ToolTip.visible: hovered || !enabled && toolHover.hovered && contains(mapFromItem(toolbarFlow, toolHover.point.position))
                QQC2.ToolTip.text: hint
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }

            Tool {
                id: downloadTool

                objectName: "toolDownload"
                shortTip: qsTr("Download")
                remoteOnly: true
                selectionMinimum: 1
                icon.name: "download"
                tip: qsTr("Download the selected files / folders")
                onClicked: filesRoot.downloadSelected()
            }
            Tool {
                id: uploadButton

                objectName: "toolUpload"
                remoteOnly: true
                icon.name: "cloud-upload"
                shortTip: qsTr("Upload files (hold: a folder)")
                tip: qsTr("Upload files into the current folder (press and hold: upload a folder)")
                onClicked: filesRoot.uploadFiles()
                // Click = upload files; press-and-hold opens the menu.
                onPressAndHold: filesRoot.uploadMenu.popup(uploadButton, 0, uploadButton.height)
            }
            Tool {
                id: refreshTool

                objectName: "toolRefresh"
                icon.name: "view-refresh"
                shortTip: qsTr("Refresh (F5)")
                tip: qsTr("Refresh current folder")
                onClicked: filesRoot.localMode ? filesRoot.local.refresh() : filesRoot.files.refresh()
            }
            Tool {
                id: mkdirTool

                objectName: "toolMkdir"
                icon.name: "folder-new"
                shortTip: qsTr("New folder (Ctrl+N)")
                tip: filesRoot.localMode ? qsTr("Create a new folder") : qsTr("Create a new remote folder")
                onClicked: filesRoot.mkdir()
            }
            Tool {
                id: renameTool

                objectName: "toolRename"
                icon.name: "edit-rename"
                shortTip: qsTr("Rename (F2)")
                enabled: !Look.styled || toolbarFlow.renamable
                tip: qsTr("Rename selected")
                onClicked: filesRoot.renameSelected()
            }
            Tool {
                id: deleteTool

                objectName: "toolDelete"
                icon.name: "edit-delete"
                shortTip: qsTr("Delete (Del)")
                Binding on icon.color {
                    when: Look.styled
                    value: Kirigami.Theme.negativeTextColor
                }
                selectionMinimum: 1
                tip: qsTr("Delete selected")
                onClicked: filesRoot.deleteSelected()
            }
            Tool {
                id: syncTool

                objectName: "toolSync"
                remoteOnly: true
                inMore: true
                icon.name: "document-swap"
                tip: qsTr("Synchronize a local folder with this one (preview first, never deletes)")
                onClicked: filesRoot.synchronize("")
            }
            Tool {
                id: followTool

                objectName: "toolFollow"
                icon.name: "folder-sync"
                inMore: true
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
                tip: filesRoot.files.followPaused ? filesRoot.followPausedTip : qsTr("Follow terminal folder — go where the session cd's to (bash, zsh, fish, sh: set up at login,\nsee Settings → Terminal; by hand: terminal right-click → Enable folder tracking in this shell)")
            }
            Tool {
                id: hiddenButton

                objectName: "toolHidden"
                icon.name: "view-hidden"
                inMore: true
                checkable: true
                checked: true
                tip: qsTr("Show hidden files (dotfiles)")
                onCheckedChanged: filesRoot.files.setHidden(checked)
            }
            Tool {
                id: twoPaneTool

                objectName: "toolTwoPane"
                remoteOnly: true
                inMore: true
                icon.name: "view-split-left-right"
                checkable: true
                tip: qsTr("Show a local folder beside the remote one — drag between them")
                onCheckedChanged: filesRoot.setTwoPane(checked)
            }
            Tool {
                id: asUserTool

                objectName: "toolAsUser"
                asUserOnly: true
                inMore: true
                icon.name: "system-switch-user"
                checked: filesRoot.asUser !== null && filesRoot.asUser.state !== "off" && filesRoot.asUser.state !== "failed"
                tip: filesRoot.asUser === null ? "" : checked ? qsTr("Stop browsing as another user") : qsTr("Browse as another user (experimental): %1").arg(filesRoot.asUser.command)
                onClicked: checked ? filesRoot.files.stopAsUser() : filesRoot.files.startAsUser()
            }
            QQC2.ToolSeparator {
                id: toolSeparator

                visible: toolbarFlow.separated && mkdirTool.visible
                Layout.preferredHeight: moreButton.implicitHeight
                padding: 0
            }
            Tool {
                id: moreButton

                objectName: "toolMore"
                visible: toolbarFlow.shown < toolbarFlow.activeTools.length
                icon.name: "overflow-menu"
                tip: qsTr("More")
                checked: Look.styled && styledMenu.visible
                onClicked: {
                    if (!Look.styled)
                        moreMenu.popup(moreButton, 0, moreButton.height);
                    else
                        styledMenu.open();
                }
            }

            // Takes the rest of the row: styled, it sits before Refresh and the menu.
            Item {
                id: toolStretch

                Layout.fillWidth: true
                Layout.preferredHeight: moreButton.implicitHeight
            }

            QQC2.Menu {
                id: moreMenu
                objectName: "filesOverflowMenu"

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

            // A switch of the menu that mirrors its tool's state.
            component Switch: QQC2.MenuItem {
                id: item

                required property var tool
                property bool applies: true

                visible: applies
                icon.name: tool.icon.name
                checkable: true
                checked: tool.checked
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.text: tool.tip
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                onTriggered: {
                    tool.toggle();
                    tool.toggled(); // toggle() alone does not: Follow acts on it
                    // The click overwrote the binding, and the tool may have refused.
                    checked = Qt.binding(() => item.tool.checked);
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
                    hasVisibleTerminal: filesRoot.hasVisibleTerminal
                    showHidden: !filesRoot.localMode || hiddenButton.checked
                    host: filesRoot
                    onWidthsStored: remoteSide.fileList.loadWidths()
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

            FileSide {
                id: remoteSide

                visible: !filesRoot.localMode
                QQC2.SplitView.fillWidth: true
                QQC2.SplitView.minimumWidth: 40

                panel: filesRoot
                core: filesRoot.files
                dialogs: filesDialogs
                side: "remote"
                localTarget: false
                hasVisibleTerminal: filesRoot.hasVisibleTerminal

                upName: "navUp"
                homeName: "navHome"
                pathName: "remotePath"
                bookmarksName: "navBookmarks"
                cwd: filesRoot.files.cwd
                placeholder: qsTr("Remote path…")
                bookmarksTip: qsTr("Bookmarked folders on this host")
                goUp: () => filesRoot.goUp()
                goHome: () => filesRoot.goTo(".")
                goTo: text => filesRoot.goTo(text.trim())
                bookmarks: () => {
                    filesRoot.fillBookmarks();
                    filesRoot.bookmarkMenu.popup(remoteSide.bookmarkButton, 0, remoteSide.bookmarkButton.height);
                }

                bannerName: "filesVaultBanner"
                vaultTextName: "filesVaultText"
                unlockButtonName: "filesUnlockButton"
                bannerVisible: !filesRoot.localMode && filesRoot.files.vaultLocked
                unlock: () => filesRoot.unlockVault()

                accessibleName: qsTr("Remote files")
                emptyText: qsTr("Open an SSH session — its files will show up here.")
                menu: row => filesRoot.menuEntries(row)
                dragMime: rows => ({
                        [remoteSide.remoteMime]: filesRoot.files.dragPayload(JSON.stringify(rows))
                    })
                acceptsDrop: drag => drag.hasUrls && filesRoot.files.hasTarget && filesRoot.files.cwd !== "" && filesRoot.droppedPaths(drag.urls).length > 0
                dropped: (drop, y) => filesRoot.dropUrls(drop.urls, y)
                keepSelection: false
                optionalColumns: true
                onWidthsStored: if (filesRoot.local)
                    filesRoot.local.loadWidths()

                buttonName: ""
                passwordVisible: false
                askPassword: () => filesRoot.askPassword()
            }
        }

        // Transfer queue — progress, speed, cancel; browsing stays available.
        TransfersView {
            id: transfersView

            Layout.fillWidth: true
            transfers: filesRoot.transfers
            host: filesRoot.session.host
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
        // Kept outside the remote column so a local shell in front still offers it.
        PasswordRow {
            buttonName: "filesPasswordButton"
            visible: filesRoot.files.authRequired
            askPassword: () => filesRoot.askPassword()
        }
    }

    QQC2.Menu {
        id: styledMenu

        objectName: "filesMenu"
        parent: moreButton
        x: moreButton.width - width
        y: moreButton.height

        // The tools a very narrow panel has no room for.
        Instantiator {
            model: Look.styled ? toolbarFlow.tools.filter(t => !t.inMore) : []

            QQC2.MenuItem {
                required property var modelData

                visible: modelData.primaryIndex >= toolbarFlow.shown
                enabled: modelData.enabled
                icon.name: modelData.icon.name
                text: modelData.hint
                onTriggered: modelData.clicked()
            }
            onObjectAdded: (i, o) => styledMenu.insertItem(i, o)
            onObjectRemoved: (i, o) => styledMenu.removeItem(o)
        }

        QQC2.MenuItem {
            objectName: "menuUploadFolder"
            visible: !filesRoot.localMode
            icon.name: "folder-upload"
            text: qsTr("Upload folder…")
            onTriggered: filesRoot.uploadFolder()
        }
        QQC2.MenuItem {
            visible: !filesRoot.localMode && !filesRoot.containerMode
            icon.name: syncTool.icon.name
            text: qsTr("Synchronize…")
            onTriggered: syncTool.clicked()
        }
        QQC2.MenuSeparator {
            visible: !filesRoot.localMode
        }
        Switch {
            objectName: "menuHidden"
            tool: hiddenButton
            text: qsTr("Hidden files")
        }
        Switch {
            objectName: "menuFollow"
            tool: followTool
            applies: !filesRoot.containerMode
            text: qsTr("Follow terminal folder")
        }
        Switch {
            objectName: "menuTwoPane"
            tool: twoPaneTool
            applies: !filesRoot.localMode
            text: qsTr("Local folder beside")
        }
        QQC2.MenuItem {
            objectName: "menuAsUser"
            visible: toolbarFlow.activeTools.includes(asUserTool)
            checkable: true
            checked: asUserTool.checked
            icon.name: asUserTool.icon.name
            text: qsTr("Browse as another user")
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.text: asUserTool.tip
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            onTriggered: {
                asUserTool.clicked();
                checked = Qt.binding(() => asUserTool.checked);
            }
        }
    }

    property int authRetries: 0

    function askPassword() { return filesDialogs.askPassword(); }

    FilesDialogs {
        id: filesDialogs
        panel: filesRoot
    }
}
