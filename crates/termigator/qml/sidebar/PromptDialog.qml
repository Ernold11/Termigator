import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import Termigator

// QInputDialog.getText / getItem (editable) for the host list: open with `ask()`; `done(text)`
// runs after OK (or Enter in the field), which a text field allows once something is typed.
QQC2.Dialog {
    id: dlg

    property string label
    // null: a text field; an array: an editable combo box with these choices.
    property var choices: null
    property var done: null
    // A password: the field shows dots and is emptied afterwards.
    property bool secret: false
    // An empty answer is an answer too.
    property bool optional: false
    // Spaces are no name, but they can be a password.
    readonly property bool canAccept: choices !== null || optional || (secret ? fieldInput.text : fieldInput.text.trim()) !== ""
    readonly property alias field: fieldInput
    readonly property alias combo: comboInput

    function ask(title, label, text, choices, current, done, secret, optional) {
        dlg.secret = secret === true;
        dlg.optional = optional === true;
        dlg.title = title;
        dlg.label = label;
        dlg.choices = choices;
        dlg.done = done;
        fieldInput.text = text;
        if (choices !== null) {
            comboInput.model = choices;
            comboInput.currentIndex = current;
            comboInput.editText = choices[current] ?? "";
        }
        open();
    }

    parent: QQC2.Overlay.overlay
    anchors.centerIn: parent
    modal: true
    standardButtons: QQC2.Dialog.Ok | QQC2.Dialog.Cancel
    width: Math.min(Math.max(implicitWidth, 360), parent ? parent.width - 40 : 360)

    Component.onCompleted: standardButton(QQC2.Dialog.Ok).enabled = Qt.binding(() => dlg.canAccept)
    onOpened: {
        // The combo box passes the keyboard on to its text only for Tab, not for a focus set here.
        const input = choices === null ? fieldInput : comboInput.contentItem;
        input.forceActiveFocus();
        if (choices === null)
            fieldInput.selectAll();
        else
            comboInput.contentItem.selectAll();
    }
    onAccepted: {
        const fn = done;
        done = null;
        const value = choices === null ? fieldInput.text : comboInput.editText;
        if (secret)
            fieldInput.text = "";
        if (fn)
            fn(value);
    }
    onRejected: done = null

    // Grows with its content up to the window, then scrolls; the buttons stay below (R11).
    contentWidth: body.implicitWidth
    contentHeight: body.implicitHeight
    height: Math.min(implicitHeight, parent ? parent.height - 40 : implicitHeight)

    DialogBody {
        id: body

        anchors.fill: parent
        column.spacing: 6

        QQC2.Label {
            Layout.fillWidth: true
            text: dlg.label
            wrapMode: Text.Wrap
        }

        QQC2.TextField {
            id: fieldInput

            Layout.fillWidth: true
            visible: dlg.choices === null
            echoMode: dlg.secret ? TextInput.Password : TextInput.Normal
            Accessible.name: dlg.label
            onAccepted: {
                if (dlg.canAccept)
                    dlg.accept();
            }
        }

        QQC2.ComboBox {
            id: comboInput

            Layout.fillWidth: true
            visible: dlg.choices !== null
            editable: true
            Accessible.name: dlg.label
            onAccepted: dlg.accept()
        }
    }
}
