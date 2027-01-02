import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator
import Termigator.Look

// The transfer queue under the file list:
// File · Progress · Speed · State, Cancel / Clear finished, a context menu per job (Resume,
// Retry, Cancel, Remove from list). The queue is `transfers` (TransfersCore, transfers_qobj.rs);
// this view only mirrors its signals into `jobs`, and starts from `jobsJson()` when it is made
// again (a tab that moved gets a new view, the queue stays).
ColumnLayout {
    id: view

    // A tooltip has no textFormat: markup in a server's name is shown, never rendered.
    function plainTip(s) {
        return "<span style='white-space:pre-wrap'>" + s.replace(/&/g, "&amp;").replace(/</g, "&lt;") + "</span>";
    }

    required property var transfers
    required property var host // FilesHost
    readonly property alias jobs: jobs
    readonly property alias list: list
    // Ids of the selected jobs (ExtendedSelection).
    property var selection: []
    property int anchorId: -1
    // The sidebar at its usual width: the file name needs the room of the speed column, and a
    // running job shows its speed as its state.
    readonly property bool narrow: width < 380
    readonly property int barWidth: narrow ? 60 : 80
    readonly property int stateWidth: narrow ? 80 : 110

    // Whole view is hidden while the queue is empty.
    visible: jobs.count > 0
    spacing: 4

    function indexOfJob(id) {
        for (let i = 0; i < jobs.count; ++i)
            if (jobs.get(i).id === id)
                return i;
        return -1;
    }

    function row(json) {
        const j = JSON.parse(json);
        return {
            "id": j.id,
            "label": j.label,
            "tooltip": j.tooltip,
            "jobState": j.state,
            "percent": j.percent,
            "speed": j.speed,
            "stateText": j.stateText,
            "upload": j.upload,
            "resumable": !!j.resumable
        };
    }

    function reload() {
        jobs.clear();
        for (const j of JSON.parse(transfers.jobsJson()))
            jobs.append(row(JSON.stringify(j)));
    }

    function activeCount() {
        let n = 0;
        for (let i = 0; i < jobs.count; ++i)
            if (jobs.get(i).jobState === "running" || jobs.get(i).jobState === "queued")
                ++n;
        return n;
    }

    // With nothing selected the button cancels every active job, so it asks first.
    function cancelSelected(sure) {
        const n = activeCount();
        if (selection.length === 0 && n > 1 && !sure) {
            cancelAllBox.text = qsTr("Cancel all %1 active transfers?").arg(n);
            cancelAllBox.open();
            return;
        }
        transfers.cancelIds(JSON.stringify(selection));
    }

    function select(id, mods) {
        if ((mods & Qt.ShiftModifier) && anchorId >= 0) {
            const a = indexOfJob(anchorId), b = indexOfJob(id);
            const out = [];
            for (let i = Math.min(a, b); i <= Math.max(a, b); ++i)
                out.push(jobs.get(i).id);
            selection = out;
            return;
        }
        if (mods & Qt.ControlModifier)
            selection = selection.includes(id) ? selection.filter(x => x !== id) : selection.concat([id]);
        else
            selection = [id];
        anchorId = id;
    }

    // Resume / Retry: the password is read again, so the saved ones may have to be unlocked first.
    function again(id, resume) {
        const r = resume ? transfers.resume(id) : transfers.retry(id);
        if (r === "locked")
            host.shell.unlockVault(() => again(id, resume));
        else if (r !== "")
            host.warn(r);
    }

    function menu(id) {
        const i = indexOfJob(id);
        if (i < 0)
            return;
        const j = jobs.get(i);
        const finished = j.jobState === "done" || j.jobState === "failed" || j.jobState === "cancelled";
        const interrupted = j.jobState === "failed" || j.jobState === "cancelled";
        while (contextMenu.count > 0)
            contextMenu.takeItem(0).destroy();
        const add = (text, fn) => {
            const it = itemComponent.createObject(contextMenu.contentItem, {
                "text": text,
                "run": fn
            });
            contextMenu.addItem(it);
        };
        if (interrupted && j.resumable)
            add(qsTr("Resume"), () => again(id, true));
        else if (interrupted)
            add(qsTr("Retry"), () => again(id, false));
        if (!finished)
            add(qsTr("Cancel"), () => transfers.cancelIds(JSON.stringify([id])));
        else
            add(qsTr("Remove from list"), () => transfers.remove(id));
        contextMenu.popup();
    }

    Component.onCompleted: reload()

    ListModel {
        id: jobs
    }

    Connections {
        target: view.transfers

        function onJobAdded(json) {
            jobs.append(view.row(json));
        }

        function onJobUpdated(json) {
            const r = view.row(json);
            const i = view.indexOfJob(r.id);
            if (i >= 0)
                jobs.set(i, r);
        }

        function onJobRemoved(id) {
            const i = view.indexOfJob(id);
            if (i >= 0)
                jobs.remove(i);
            view.selection = view.selection.filter(x => x !== id);
        }
    }

    RowLayout {
        Layout.fillWidth: true

        QQC2.Label {
            objectName: "transfersTitle"
            text: {
                if (view.transfers === null)
                    return "";
                void view.transfers.activeCount; // re-read the title when the count changes
                return view.transfers.title();
            }
            font.weight: Font.DemiBold
        }

        Item {
            Layout.fillWidth: true
        }

        QQC2.Button {
            objectName: "transfersCancel"
            text: view.selection.length > 0 ? qsTr("Cancel") : qsTr("Cancel all")
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.text: view.selection.length > 0 ? qsTr("Cancel the selected transfers") : qsTr("Cancel all active transfers")
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            onClicked: view.cancelSelected()
        }

        QQC2.Button {
            objectName: "transfersClear"
            text: view.narrow ? qsTr("Clear") : qsTr("Clear finished")
            Accessible.name: qsTr("Clear finished")
            onClicked: view.transfers.clearFinished()
        }
    }

    // The header: File · Progress · Speed · State.
    RowLayout {
        Layout.fillWidth: true
        spacing: 6

        QQC2.Label {
            Layout.fillWidth: true
            text: qsTr("File")
            opacity: 0.7
        }
        QQC2.Label {
            Layout.preferredWidth: view.barWidth
            text: qsTr("Progress")
            elide: Text.ElideRight
            opacity: 0.7
        }
        QQC2.Label {
            visible: !view.narrow
            Layout.preferredWidth: 70
            text: qsTr("Speed")
            opacity: 0.7
        }
        QQC2.Label {
            Layout.preferredWidth: view.stateWidth
            text: qsTr("State")
            opacity: 0.7
        }
    }

    ListView {
        id: list

        Kirigami.WheelHandler {
            target: list
        }

        objectName: "transfersList"
        Layout.fillWidth: true
        Layout.preferredHeight: Math.min(140, contentHeight)
        clip: true
        model: jobs
        boundsBehavior: Flickable.StopAtBounds
        QQC2.ScrollBar.vertical: QQC2.ScrollBar {}

        delegate: Rectangle {
            id: item

            required property int index
            required property int id
            required property string label
            required property string tooltip
            // Not `state`: that is every Item's own state machine.
            required property string jobState
            required property int percent
            required property string speed
            required property string stateText

            readonly property bool selected: view.selection.includes(id)
            readonly property color ink: Look.styled ? Look.text : selected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor

            width: ListView.view.width
            height: Math.max(22, rowLayout.implicitHeight + 4)
            color: !selected ? "transparent" : Look.styled ? Look.selected : Kirigami.Theme.highlightColor

            RowLayout {
                id: rowLayout

                anchors.fill: parent
                anchors.leftMargin: 4
                anchors.rightMargin: 4
                spacing: 6

                QQC2.Label {
                    objectName: "transferName"
                    Layout.fillWidth: true
                    text: item.label
                    textFormat: Text.PlainText
                    elide: Text.ElideMiddle
                    color: item.ink
                }
                QQC2.ProgressBar {
                    objectName: "transferBar"
                    Layout.preferredWidth: view.barWidth
                    Layout.preferredHeight: 16
                    from: 0
                    to: 100
                    indeterminate: item.percent < 0 && item.jobState === "running"
                    value: Math.max(0, item.percent)
                }
                QQC2.Label {
                    visible: !view.narrow
                    Layout.preferredWidth: 70
                    text: item.speed
                    elide: Text.ElideRight
                    color: item.ink
                }
                QQC2.Label {
                    objectName: "transferState"
                    Layout.preferredWidth: view.stateWidth
                    text: view.narrow && item.jobState === "running" && item.speed ? item.speed : item.stateText
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: item.ink
                }
            }

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton | Qt.RightButton
                hoverEnabled: true
                onPressed: mouse => {
                    if (mouse.button === Qt.RightButton && !item.selected)
                        view.select(item.id, 0);
                    else if (mouse.button === Qt.LeftButton)
                        view.select(item.id, mouse.modifiers);
                    if (mouse.button === Qt.RightButton)
                        view.menu(item.id);
                }
                QQC2.ToolTip.visible: containsMouse
                QQC2.ToolTip.text: view.plainTip(item.tooltip + (item.jobState === "failed" || item.jobState === "cancelled" ? "\n" + item.stateText : ""))
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
        }
    }

    QQC2.Menu {
        id: contextMenu
    }

    Component {
        id: itemComponent

        QQC2.MenuItem {
            property var run: null

            onTriggered: {
                if (run)
                    run();
            }
        }
    }

    MessageBox {
        id: cancelAllBox
        objectName: "cancelAllTransfers"

        buttons: MessageDialog.Yes | MessageDialog.No
        // Not "Cancel" for the button that cancels nothing.
        buttonTexts: ({
                [MessageDialog.Yes]: qsTr("Cancel Transfers"),
                [MessageDialog.No]: qsTr("Keep Them")
            })
        onButtonClicked: button => {
            if (button === MessageDialog.Yes)
                view.cancelSelected(true);
        }
    }
}
