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

    function copyText(text) {
        clipboard.text = text;
        clipboard.selectAll();
        clipboard.copy();
    }

    function inform(text) {
        messageBox.text = text;
        messageBox.open();
    }

    // Compare / sync a local folder with the current remote one.
    function synchronize(localDir) {
        if (!panel.files.hasTarget || panel.files.cwd === "")
            return null;
        const dlg = syncComponent.createObject(panel, {
            "localDir": localDir || panel.twoPaneDir(),
            "binding": panel.files.bindingJson()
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

        fileMode: FileDialog.SaveFile
        onAccepted: dialogs.panel.files.downloadEntry(row, dialogs.panel.urlToPath(selectedFile))
    }

    FolderDialog {
        id: folderPicker

        property var rows: []
        property string mode: "download"

        onAccepted: {
            const dir = dialogs.panel.urlToPath(selectedFolder).replace(/\/+$/, "");
            if (folderPicker.mode === "upload")
                dialogs.panel.uploadPaths([dir], -1);
            else
                dialogs.panel.downloadInto(folderPicker.rows, dir);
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
