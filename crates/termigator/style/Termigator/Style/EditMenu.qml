import QtQuick

// Right click in a text field. Qt's own (TextEditingContextMenu) is private to its styles and the
// name moved between 6.10 and 6.11.
Menu {
    id: edit

    // TextInput or TextEdit; `echoMode` only a TextInput has.
    required property var editor
    readonly property bool secret: (editor.echoMode ?? TextInput.Normal) !== TextInput.Normal
    readonly property bool chosen: editor.selectedText !== ""

    MenuItem {
        text: qsTr("Undo")
        icon.name: "edit-undo"
        enabled: edit.editor.canUndo && !edit.editor.readOnly
        onTriggered: edit.editor.undo()
    }
    MenuItem {
        text: qsTr("Redo")
        icon.name: "edit-redo"
        enabled: edit.editor.canRedo && !edit.editor.readOnly
        onTriggered: edit.editor.redo()
    }
    MenuSeparator {}
    MenuItem {
        text: qsTr("Cut")
        icon.name: "edit-cut"
        enabled: edit.chosen && !edit.secret && !edit.editor.readOnly
        onTriggered: edit.editor.cut()
    }
    MenuItem {
        text: qsTr("Copy")
        icon.name: "edit-copy"
        enabled: edit.chosen && !edit.secret
        onTriggered: edit.editor.copy()
    }
    MenuItem {
        text: qsTr("Paste")
        icon.name: "edit-paste"
        enabled: edit.editor.canPaste && !edit.editor.readOnly
        onTriggered: edit.editor.paste()
    }
    MenuSeparator {}
    MenuItem {
        text: qsTr("Select All")
        icon.name: "edit-select-all"
        enabled: edit.editor.length > 0
        onTriggered: edit.editor.selectAll()
    }
}
