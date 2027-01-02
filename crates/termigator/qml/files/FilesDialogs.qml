import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import Termigator

// The Files panel's menus and dialogs: upload / bookmarks, message and question boxes, the name
// prompt, permissions, the file and folder pickers and the sync window. FilesPanel aliases them.
Item {
    id: dialogs

    required property var panel

    visible: false

    readonly property alias bookmarkMenu: bookmarkPopup
    readonly property alias uploadMenu: uploadPopup
    readonly property alias saveFileDialog: savePicker
    readonly property alias box: messageBox
    readonly property alias askDialog: ask3
    readonly property alias promptDialog: promptBox
    readonly property alias permissionsDialog: permDialog
    readonly property alias openDialog: openPicker
    readonly property alias folderDialog: folderPicker

    // QML's way to the clipboard (QGuiApplication.clipboard().setText()).
    TextEdit {
        id: clipboard

        visible: false
    }

    FilesHelper {
        id: helper
    }

    FileMenu {
        id: fileMenuTable
    }

    function copyText(text) {
        clipboard.text = text;
        clipboard.selectAll();
        clipboard.copy();
    }

    function inform(text) {
        messageBox.text = text;
        messageBox.open();
    }

    // A question: the `yesText` button runs `yes()`, the other one is Cancel.
    function confirm(text, yesText, yes) {
        askDialog.mode = "yesno";
        askDialog.yesText = yesText;
        askDialog.onAnswer = answer => {
            if (answer === "yes")
                yes();
        };
        askDialog.text = text;
        askDialog.open();
    }

    // The name-clash question: Overwrite (Yes), Skip (No), Cancel = do nothing. `go(skipClashes)`.
    function resolveClashes(question, go) {
        if (question === "") {
            go(false);
            return;
        }
        askDialog.mode = "yesnocancel";
        askDialog.yesText = "";
        askDialog.buttonTexts = {
            [MessageDialog.Yes]: qsTr("Overwrite"),
            [MessageDialog.No]: qsTr("Skip")
        };
        askDialog.onAnswer = answer => {
            if (answer === "yes")
                go(false);
            else if (answer === "no")
                go(true);
        };
        askDialog.text = question;
        askDialog.open();
    }

    // Row numbers do not outlive a dialog: an upload that ends or the followed folder lists again
    // under it. Returns a function that calls `act` with where these entries of `core` are by then;
    // in another folder, or with one of them gone, it does nothing and says so.
    function held(core, rows, act) {
        const payload = core.dragPayload(JSON.stringify(rows));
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

    // Local files / folders into the folder of `row` (-1: the current one).
    // An upload into another folder looked at it first; same question as for this one.
    function uploadPaths(core, paths, row) {
        const json = JSON.stringify(paths);
        const into = row >= 0 && JSON.parse(core.rowInfo(row)).kind === "entry";
        const shown = core.dragPayload("[]"); // the target and folder the question is about
        const go = into ? held(core, [row], (now, skip) => core.uploadPaths(json, now[0], skip)) : skip => {
            if (core.dragPayload("[]") === shown)
                core.uploadPaths(json, row, skip);
            else
                inform(qsTr("The folder changed in the meantime. Nothing was done; please try again."));
        };
        resolveClashes(core.uploadClashes(json, row), go);
    }

    function permissions(core, rows) {
        const json = JSON.stringify(rows);
        const i = JSON.parse(core.permissionsInfo(json));
        permissionsDialog.ask(i.what, i.mode, i.anyDir, held(core, rows, (now, mode, recursive) => core.chmod(JSON.stringify(now), mode, recursive)));
    }

    function downloadEntry(core, row) {
        const name = JSON.parse(core.rowInfo(row)).name;
        saveFileDialog.row = row;
        saveFileDialog.download = held(core, [row], (now, path) => core.downloadEntry(now[0], path));
        saveFileDialog.title = qsTr("Download %1").arg(name);
        saveFileDialog.currentFile = panel.pathToUrl(helper.homeDir() + "/" + name);
        saveFileDialog.open();
    }

    // The file list's context menu: [{text, keys, fn}] and "-" for separators.
    // `c` describes the view: kind ("files" | "commander"), local (this computer), hasTarget,
    // canUpload, row, info (rowInfo(row) or null), multi (rows to act on together, or []), and
    // `fn` keyed by the action ids of FileMenu.qml. Order, texts and shortcuts come from there.
    function fileMenu(c) {
        if (!c.local && !c.hasTarget)
            return [];
        const out = [];
        const f = c.fn || {};
        const commander = c.kind === "commander";
        for (const e of fileMenuTable.entries) {
            if (!e.when(c))
                continue;
            if (e.sep && out.length > 0)
                out.push("-");
            const item = {
                "text": e.text(c),
                "fn": f[e.id]
            };
            const keys = commander ? e.commander : e.files;
            if (keys)
                item.keys = keys;
            out.push(item);
        }
        return out;
    }

    function fillBookmarks(navigateFn) {
        const menu = bookmarkMenu;
        while (menu.count > 0)
            menu.takeItem(0).destroy();
        const s = JSON.parse(panel.files.bookmarkState());
        const add = (text, fn, enabled) => {
            menu.addItem(menuItemRef.createObject(menu.contentItem, {
                "text": text,
                "run": fn,
                "enabled": enabled
            }));
        };
        add(qsTr("Bookmark this folder"), () => panel.files.addBookmark(), s.canAdd);
        add(qsTr("Remove bookmark"), () => panel.files.removeBookmark(), s.canRemove);
        if (s.marks.length > 0)
            menu.addItem(separatorRef.createObject(menu.contentItem));
        for (const m of s.marks)
            add(m, () => navigateFn(m), true);
    }

    // Compare / sync a local folder with the current remote one. `direction` for the Commander
    // card ("upload" | "download" | "both"); the Files panel keeps the dialog's default.
    function synchronize(localDir, direction) {
        if (panel.containerMode || !panel.files.hasTarget || panel.files.cwd === "")
            return null;
        const dlg = syncComponent.createObject(panel, {
            "localDir": localDir || panel.twoPaneDir(),
            "binding": panel.files.bindingJson(),
            "initialDirection": direction || "upload"
        });
        // qmllint disable missing-property
        dlg.open();
        return dlg;
    }

    function askPassword() {
        promptDialog.ask(qsTr("Password"), qsTr("Password for %1:").arg(dialogs.panel.files.label), "", null, 0, pw => dialogs.panel.files.submitPassword(pw), true);
    }

    // The password was typed in the terminal and is not saved: ask for it here (kept in memory
    // for this session). Meanwhile the panel retries, since the terminal's own login usually
    // makes a connection Files can share within moments (not on Windows: no shared connection).
    Timer {
        interval: 2000
        repeat: true
        running: dialogs.panel.files.authRequired && dialogs.panel.authRetries < 30 && Qt.platform.os !== "windows"
        onTriggered: {
            dialogs.panel.authRetries++;
            dialogs.panel.files.refresh();
        }
    }

    Connections {
        target: dialogs.panel.files

        function onAuthRequiredChanged() {
            if (!dialogs.panel.files.authRequired)
                dialogs.panel.authRetries = 0;
        }
    }

    QQC2.Menu {
        id: uploadPopup

        QQC2.MenuItem {
            text: qsTr("Upload files…")
            onTriggered: dialogs.panel.uploadFiles()
        }
        QQC2.MenuItem {
            text: qsTr("Upload folder…")
            onTriggered: dialogs.panel.uploadFolder()
        }
    }

    QQC2.Menu {
        id: bookmarkPopup
    }

    MessageBox {
        id: messageBox

        title: "Termigator"
        buttons: MessageDialog.Ok
    }

    // Yes / No (/ Cancel); `onAnswer("yes" | "no")`.
    MessageBox {
        id: ask3

        property string mode: "yesno"
        property var onAnswer: null

        title: "Termigator"
        buttons: mode === "yesnocancel" ? (MessageDialog.Yes | MessageDialog.No | MessageDialog.Cancel) : (MessageDialog.Yes | MessageDialog.No)
        onButtonClicked: (button, role) => {
            const fn = onAnswer;
            onAnswer = null;
            if (fn)
                fn(button === MessageDialog.Yes ? "yes" : (button === MessageDialog.No ? "no" : "cancel"));
        }
    }

    PromptDialog {
        id: promptBox
    }

    PermissionsDialog {
        id: permDialog
    }

    FileDialog {
        id: openPicker

        title: qsTr("Upload files to remote host")
        fileMode: FileDialog.OpenFiles
        onAccepted: dialogs.panel.uploadPaths(selectedFiles.map(u => dialogs.panel.urlToPath(u)), -1)
    }

    FileDialog {
        id: savePicker

        property int row: -1
        property var download: null

        fileMode: FileDialog.SaveFile
        onAccepted: savePicker.download(dialogs.panel.urlToPath(selectedFile))
    }

    FolderDialog {
        id: folderPicker

        property var download: null
        property string mode: "download"

        onAccepted: {
            const dir = dialogs.panel.urlToPath(selectedFolder).replace(/\/+$/, "");
            if (folderPicker.mode === "upload")
                dialogs.panel.uploadPaths([dir], -1);
            else
                folderPicker.download(dir);
        }
    }

    Component {
        id: syncComponent

        SyncDialog {
            // qmllint disable unqualified
            filesPanel: dialogs.panel
            onClosed: destroy()
        }
    }

    readonly property alias syncComponentRef: syncComponent

    Component {
        id: menuItem

        QQC2.MenuItem {
            property var run: null

            onTriggered: {
                if (run)
                    run();
            }
        }
    }

    readonly property alias menuItemRef: menuItem

    Component {
        id: separator

        QQC2.MenuSeparator {}
    }

    readonly property alias separatorRef: separator
}
