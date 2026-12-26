import QtQuick
import QtQuick.Dialogs
import Termigator

// The host list's outcome helpers (save, report, select) and its message boxes / prompts.
// HostsPanel keeps one-line forwarders and aliases for everything the rest of the app reads.
Item {
    id: dialogs

    required property var panel

    visible: false

    readonly property alias messageBox: messageBoxObj
    readonly property alias saveQuestionBox: saveQuestionObj
    readonly property alias promptDialog: promptObj
    readonly property alias deleteFolder: deleteFolderObj
    readonly property alias connectionTestDialog: connectionTestObj

    // QML's way to the clipboard (QGuiApplication.clipboard().setText()).
    TextEdit {
        id: clipboard

        visible: false
    }

    function copy(text) {
        clipboard.text = text;
        clipboard.selectAll();
        clipboard.copy();
    }

    // A mutation's outcome (sidebar_qobj.rs `Outcome`): save, report, select.
    function finish(o, title) {
        // A failed save emits no configChanged: the list still shows the change.
        if (o.changed && !panel.shell.controller.persist())
            panel.hosts.refresh();
        if (o.copy)
            copy(o.copy);
        if (o.notice)
            panel.shell.notify(o.notice);
        if (o.select)
            panel.reveal(o.select[0], o.select[1]);
        else if (o.folder)
            panel.setCurrent(panel.hosts.groupRow(o.folder), true);
        if (o.warning)
            inform(o.warning, title, "warning");
        else if (o.info)
            inform(o.info, title);
    }

    function inform(text, title, icon) {
        messageBoxObj.onYes = null;
        messageBoxObj.title = title || "Termigator";
        messageBoxObj.buttons = MessageDialog.Ok;
        messageBoxObj.yesText = "";
        messageBoxObj.icon = icon || "information";
        messageBoxObj.text = text;
        messageBoxObj.open();
    }

    function ask(text, yesText, onYes) {
        messageBoxObj.onYes = onYes;
        messageBoxObj.title = "Termigator";
        messageBoxObj.buttons = MessageDialog.Yes | MessageDialog.No;
        messageBoxObj.yesText = yesText;
        messageBoxObj.icon = "auto";
        messageBoxObj.text = text;
        messageBoxObj.open();
    }

    MessageBox {
        id: messageBoxObj

        property var onYes: null

        title: "Termigator"
        onButtonClicked: (button, role) => {
            const fn = onYes;
            onYes = null;
            if (button === MessageDialog.Yes && fn)
                fn();
        }
    }

    // "Add to Hosts…" when the connection is saved already: update (Yes), add (No) or Cancel.
    MessageBox {
        id: saveQuestionObj

        property var onYes: null
        property var onNo: null

        title: qsTr("Add to Hosts")
        buttons: MessageDialog.Yes | MessageDialog.No | MessageDialog.Cancel
        buttonTexts: ({
                [MessageDialog.Yes]: qsTr("Update Entry"),
                [MessageDialog.No]: qsTr("Add New")
            })
        icon: "question"
        onButtonClicked: (button, role) => {
            const fn = button === MessageDialog.Yes ? onYes : button === MessageDialog.No ? onNo : null;
            onYes = null;
            onNo = null;
            if (fn)
                fn();
        }
    }

    PromptDialog {
        id: promptObj
    }

    DeleteFolderDialog {
        id: deleteFolderObj
    }

    ConnectionTestDialog {
        id: connectionTestObj

        hosts: dialogs.panel.hosts
    }
}
