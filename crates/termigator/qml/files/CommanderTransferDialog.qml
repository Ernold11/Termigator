import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import Termigator

// The Copy / Move destination window of the Commander card (F5 / F6): an editable destination
// folder (default: the other side's folder) and a file mask ("*" = every file; folders always
// pass). `ask(title, heading, path, done)`; `done(path, mask)` runs after OK. Enter in either
// field accepts, Escape cancels; OK is off while the path or the mask is blank.
QQC2.Dialog {
    id: dlg

    property string heading: ""
    property var done: null
    readonly property alias pathField: pathInput
    readonly property alias maskField: maskInput
    readonly property bool canAccept: pathInput.text.trim() !== "" && maskInput.text.trim() !== ""

    function ask(title, heading, path, done) {
        dlg.title = title;
        dlg.heading = heading;
        dlg.done = done;
        pathInput.text = path;
        maskInput.text = "*";
        open();
        refreshOk();
        Qt.callLater(refreshOk);
    }

    function refreshOk() {
        const ok = standardButton(QQC2.Dialog.Ok);
        if (ok)
            ok.enabled = dlg.canAccept;
    }

    function tryAccept() {
        if (dlg.canAccept)
            dlg.accept();
    }

    parent: QQC2.Overlay.overlay
    anchors.centerIn: parent
    modal: true
    // Enter on a focused button presses it (Qt Quick buttons take only Space by themselves).
    footer: QQC2.DialogButtonBox {
        standardButtons: QQC2.DialogButtonBox.Ok | QQC2.DialogButtonBox.Cancel
        Keys.priority: Keys.BeforeItem // the Windows style's own button would take Enter first
        Keys.onReturnPressed: event => pressFocused(event)
        Keys.onEnterPressed: event => pressFocused(event)

        function pressFocused(event) {
            for (const which of [QQC2.DialogButtonBox.Ok, QQC2.DialogButtonBox.Cancel]) {
                const b = standardButton(which);
                if (b && b.activeFocus && b.enabled) {
                    b.click();
                    event.accepted = true;
                    return;
                }
            }
        }
    }
    width: Math.min(Math.max(implicitWidth, 420), parent ? parent.width - 40 : 420)

    onCanAcceptChanged: refreshOk()
    // The header's close button (the style's): Tab goes fields → OK → Cancel → close → fields.
    function findClose(item) {
        if (!item)
            return null;
        if (item.text === "Close" && item.checkable !== undefined)
            return item;
        for (const child of item.children) {
            const found = findClose(child);
            if (found)
                return found;
        }
        return null;
    }

    function fixTabOrder() {
        const ok = standardButton(QQC2.Dialog.Ok);
        const cancel = standardButton(QQC2.Dialog.Cancel);
        const close = findClose(dlg.header) || findClose(dlg.contentItem ? dlg.contentItem.parent : null);
        maskInput.KeyNavigation.tab = ok;
        if (ok)
            ok.KeyNavigation.backtab = maskInput;
        if (cancel)
            cancel.KeyNavigation.tab = close || pathInput;
        if (close) {
            close.KeyNavigation.tab = pathInput;
            close.KeyNavigation.backtab = cancel;
        }
        pathInput.KeyNavigation.backtab = close || cancel;
    }

    onAboutToShow: Qt.callLater(fixTabOrder)
    onOpened: {
        fixTabOrder();
        // On Windows the style's buttons and close button may not exist yet at this point.
        Qt.callLater(fixTabOrder);
        refreshOk();
        pathInput.forceActiveFocus();
        pathInput.selectAll();
    }
    onAccepted: {
        if (!dlg.canAccept)
            return;
        const fn = dlg.done;
        dlg.done = null;
        if (fn)
            fn(pathInput.text.trim(), maskInput.text.trim());
    }
    onRejected: dlg.done = null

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
            text: dlg.heading
            wrapMode: Text.Wrap
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 6

            QQC2.Label {
                text: qsTr("Path:")
            }
            QQC2.TextField {
                id: pathInput

                objectName: "commanderTransferPath"
                Layout.fillWidth: true
                Accessible.name: qsTr("Destination path")
                onAccepted: dlg.tryAccept()
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: 6

            QQC2.Label {
                text: qsTr("Mask:")
            }
            QQC2.TextField {
                id: maskInput

                objectName: "commanderTransferMask"
                Layout.fillWidth: true
                Accessible.name: qsTr("File mask")
                onAccepted: dlg.tryAccept()
            }
        }
    }
}
