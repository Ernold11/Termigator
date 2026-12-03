pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator
import "keys.js" as KeyNames

// Settings → Configure Keyboard Shortcuts…: the action table
// (core actions::shortcut_rows) grouped by menu, with a search over action and keys. The
// selected action's keys and mouse gestures can be removed, recorded and put back to the
// defaults; conflicts show on the rows and under the editor. Nothing is stored before OK
// (AppController.saveShortcuts, which rebinds the windows). Host-list and Files keys are fixed.
Window {
    id: dialog

    // AppController: shortcutConflicts, shortcutProblem, saveShortcuts.
    required property var controller
    // [{menu, text, id, keys, defaults}]
    required property var rows
    readonly property alias shownCount: shown.count
    readonly property alias recorder: recorder
    readonly property alias list: list
    // {id: [keys]}: the edited bindings of every editable row.
    property var draft: ({})
    property var conflicts: []
    property string selectedId: ""
    readonly property var selectedRow: rows.find(r => r.id !== "" && r.id === selectedId) || null
    property string recordingFor: ""
    // The last refused key: {error} or a side effect worth knowing: {note}.
    property var problem: null
    property string needle: ""
    property bool showAll: false
    property bool refreshing: false

    onShowAllChanged: refresh()

    function keysOf(row) {
        return row.id === "" ? row.keys : (draft[row.id] || []);
    }

    function filter(text) {
        needle = text.trim().toLowerCase();
        refresh();
    }

    function refresh() {
        refreshing = true; // rebuilding the rows moves the current row: the edited action stays
        shown.clear();
        for (const r of rows) {
            const keys = KeyNames.text(keysOf(r).join(", "));
            // Actions without keys only on request (most menu entries have none); a row being
            // edited stays even when its last key goes.
            const listed = showAll || keys !== "" || r.keys.length > 0 || (r.id !== "" && r.id === selectedId);
            if (listed && (needle === "" || `${r.text} ${keys}`.toLowerCase().includes(needle)))
                shown.append({
                    menu: r.menu,
                    actionText: r.text,
                    keys,
                    actionId: r.id,
                    clash: conflicts.some(c => c.first === r.id || c.second === r.id)
                });
        }
        let at = -1;
        for (let i = 0; i < shown.count && selectedId !== ""; i++) {
            if (shown.get(i).actionId === selectedId)
                at = i;
        }
        list.currentIndex = at;
        refreshing = false;
    }

    // The row at `i` (a click or the arrow keys) becomes the edited action.
    function select(i) {
        if (refreshing)
            return;
        const id = i >= 0 && i < shown.count ? shown.get(i).actionId : "";
        if (id === selectedId)
            return;
        selectedId = id;
        problem = null;
    }

    function setKeys(id, keys) {
        const d = Object.assign({}, draft);
        d[id] = keys;
        draft = d;
        conflicts = JSON.parse(controller.shortcutConflicts(JSON.stringify(draft)));
        refresh();
    }

    function startRecording() {
        problem = null;
        recordingFor = selectedId;
    }

    // A key or gesture from the recorder: Esc cancels, a refused key says why.
    function recorded(seq) {
        const id = recordingFor;
        recordingFor = "";
        if (seq === "Esc" || id === "")
            return;
        const p = JSON.parse(controller.shortcutProblem(seq));
        if (p.error !== "") {
            problem = { seq, error: p.error };
            return;
        }
        problem = p.note !== "" ? { seq, note: p.note } : null;
        if (!draft[id].includes(seq))
            setKeys(id, draft[id].concat([seq]));
    }

    // The selected action's conflicts as text.
    function clashText() {
        const own = conflicts.filter(c => c.first === selectedId || c.second === selectedId);
        return own.map(c => qsTr("%1 is also bound to “%2”").arg(KeyNames.text(c.first === selectedId ? c.firstKey : c.secondKey)).arg(c.first === selectedId ? c.secondText : c.firstText)).join("\n");
    }

    // The selected action keeps its keys; the actions it clashes with lose them. Fixed keys (host
    // list, Files: not in the draft) cannot be taken over.
    function takeKeys() {
        for (const c of conflicts) {
            if (c.first === selectedId && c.second in draft)
                setKeys(c.second, draft[c.second].filter(k => k !== c.secondKey));
            else if (c.second === selectedId && c.first in draft)
                setKeys(c.first, draft[c.first].filter(k => k !== c.firstKey));
        }
    }

    // The other way out of a conflict: the selected action gives up the clashing keys.
    function keepExisting() {
        const mine = conflicts.filter(c => c.first === selectedId || c.second === selectedId).map(c => c.first === selectedId ? c.firstKey : c.secondKey);
        setKeys(selectedId, draft[selectedId].filter(k => !mine.includes(k)));
    }

    function canTakeKeys() {
        return conflicts.some(c => (c.first === selectedId && c.second in draft) || (c.second === selectedId && c.first in draft));
    }

    function restoreDefaults() {
        const d = {};
        for (const r of rows) {
            if (r.id !== "")
                d[r.id] = r.defaults.slice();
        }
        draft = d;
        conflicts = JSON.parse(controller.shortcutConflicts(JSON.stringify(draft)));
        problem = null;
        refresh();
    }

    function accept() {
        if (controller.saveShortcuts(JSON.stringify(draft)))
            close();
    }

    title: qsTr("Configure Keyboard Shortcuts")
    width: 640
    height: 600
    minimumWidth: 480 // the list scrolls; the editor and the buttons stay (R11)
    minimumHeight: 420
    flags: Qt.Dialog
    modality: Qt.ApplicationModal
    color: Kirigami.Theme.backgroundColor

    ListModel {
        id: shown
    }

    // While recording: the next key anywhere, or a mouse gesture over this window.
    InputBindings {
        id: recorder

        window: dialog
        recording: dialog.recordingFor !== ""
        onRecorded: seq => dialog.recorded(seq)
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Kirigami.Units.largeSpacing

        Kirigami.SearchField {
            id: search

            Layout.fillWidth: true
            focus: true
            placeholderText: qsTr("Search shortcuts…")
            placeholderTextColor: Qt.alpha(Kirigami.Theme.textColor, 0.65)
            onTextChanged: dialog.filter(text)
        }

        QQC2.CheckBox {
            text: qsTr("Show all actions (also those without a shortcut)")
            checked: dialog.showAll
            onToggled: dialog.showAll = checked
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing

            Kirigami.Heading {
                level: 5
                text: qsTr("Action")
                Layout.fillWidth: true
            }
            Kirigami.Heading {
                level: 5
                text: qsTr("Shortcut")
            }
        }

        QQC2.ScrollView {
            Layout.fillWidth: true
            Layout.fillHeight: true

            ListView {
                id: list

                Kirigami.WheelHandler {
                    target: list
                }

                clip: true
                model: shown
                // One stop for Tab; the arrows pick the action, Enter records a key for it.
                activeFocusOnTab: true
                keyNavigationEnabled: true
                currentIndex: -1
                onCurrentIndexChanged: dialog.select(currentIndex)
                Keys.onReturnPressed: {
                    if (dialog.selectedRow !== null)
                        dialog.startRecording();
                }
                Keys.onEnterPressed: {
                    if (dialog.selectedRow !== null)
                        dialog.startRecording();
                }
                Accessible.role: Accessible.List
                Accessible.name: qsTr("Actions and their shortcuts")
                section.property: "menu"
                section.delegate: Kirigami.ListSectionHeader {
                    required property string section

                    width: ListView.view.width
                    text: section
                }
                delegate: QQC2.ItemDelegate {
                    id: entry

                    required property string actionText
                    required property string keys
                    required property string actionId
                    required property bool clash

                    required property int index

                    width: ListView.view.width
                    highlighted: ListView.isCurrentItem
                    focusPolicy: Qt.NoFocus
                    onClicked: {
                        list.currentIndex = index;
                        list.forceActiveFocus(Qt.MouseFocusReason);
                    }
                    Accessible.name: actionText + ", " + (keys !== "" ? keys : qsTr("no shortcut")) + (clash ? ", " + qsTr("conflict") : "") + (actionId === "" ? ", " + qsTr("fixed") : "")
                    contentItem: RowLayout {
                        QQC2.Label {
                            text: entry.actionText
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                            opacity: entry.actionId === "" ? 0.7 : 1
                        }
                        Kirigami.Icon {
                            visible: entry.clash
                            source: "dialog-warning"
                            Layout.preferredWidth: Kirigami.Units.iconSizes.small
                            Layout.preferredHeight: Kirigami.Units.iconSizes.small
                        }
                        QQC2.Label {
                            text: entry.keys
                        }
                    }
                }
            }
        }

        // The selected action's keys.
        ColumnLayout {
            Layout.fillWidth: true

            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                opacity: 0.7
                visible: dialog.selectedRow === null
                text: qsTr("Select an action to change its keys or mouse buttons. The host list and Files keys are fixed.")
            }

            Flow {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                visible: dialog.selectedRow !== null

                Kirigami.Heading {
                    level: 5
                    text: dialog.selectedRow ? dialog.selectedRow.text + ":" : ""
                    height: addButton.height
                    verticalAlignment: Text.AlignVCenter
                }

                Repeater {
                    model: dialog.selectedRow ? dialog.draft[dialog.selectedId] : []

                    QQC2.Button {
                        required property string modelData

                        text: KeyNames.text(modelData)
                        icon.name: "list-remove"
                        flat: false
                        Accessible.name: qsTr("Remove %1").arg(KeyNames.text(modelData))
                        QQC2.ToolTip.text: qsTr("Remove")
                        QQC2.ToolTip.visible: hovered
                        onClicked: dialog.setKeys(dialog.selectedId, dialog.draft[dialog.selectedId].filter(k => k !== modelData))
                    }
                }

                QQC2.Button {
                    id: addButton

                    text: dialog.recordingFor !== "" ? qsTr("Press a key or mouse button… (Esc cancels)") : qsTr("Add…")
                    icon.name: "media-record"
                    checkable: true
                    checked: dialog.recordingFor !== ""
                    onClicked: dialog.recordingFor !== "" ? dialog.recordingFor = "" : dialog.startRecording()
                }

                QQC2.Button {
                    text: qsTr("Default")
                    icon.name: "edit-undo"
                    enabled: dialog.selectedRow !== null && JSON.stringify(dialog.draft[dialog.selectedId]) !== JSON.stringify(dialog.selectedRow.defaults)
                    onClicked: dialog.setKeys(dialog.selectedId, dialog.selectedRow.defaults.slice())
                }
            }

            Kirigami.InlineMessage {
                id: clashMessage

                Layout.fillWidth: true
                type: Kirigami.MessageType.Warning
                text: dialog.selectedRow ? dialog.clashText() : ""
                visible: text !== ""
                actions: [
                    Kirigami.Action {
                        text: qsTr("Reassign")
                        icon.name: "edit-cut"
                        visible: dialog.canTakeKeys()
                        onTriggered: dialog.takeKeys()
                    },
                    Kirigami.Action {
                        text: qsTr("Keep Existing")
                        icon.name: "edit-undo"
                        tooltip: qsTr("Remove the clashing key from this action")
                        onTriggered: dialog.keepExisting()
                    }
                ]
            }

            Kirigami.InlineMessage {
                Layout.fillWidth: true
                type: dialog.problem && dialog.problem.error ? Kirigami.MessageType.Error : Kirigami.MessageType.Information
                text: !dialog.problem ? "" : KeyNames.text(dialog.problem.seq) + ": " + (dialog.problem.error || dialog.problem.note)
                visible: text !== ""
            }

            Kirigami.InlineMessage {
                Layout.fillWidth: true
                type: Kirigami.MessageType.Error
                text: dialog.conflicts.length > 0 && !clashMessage.visible ? (dialog.conflicts.length === 1 ? qsTr("One conflict: the rows marked with a warning share a key.") : qsTr("%1 conflicts: the rows marked with a warning share keys.").arg(dialog.conflicts.length)) : ""
                visible: text !== ""
            }
        }

        QQC2.DialogButtonBox {
            Layout.fillWidth: true
            standardButtons: QQC2.DialogButtonBox.Ok | QQC2.DialogButtonBox.Cancel | QQC2.DialogButtonBox.RestoreDefaults
            onAccepted: dialog.accept()
            onRejected: dialog.close()
            onClicked: button => {
                if (button === standardButton(QQC2.DialogButtonBox.RestoreDefaults))
                    dialog.restoreDefaults();
            }
            Component.onCompleted: standardButton(QQC2.DialogButtonBox.Ok).enabled = Qt.binding(() => dialog.conflicts.length === 0)
        }
    }

    Shortcut {
        sequences: [StandardKey.Cancel]
        onActivated: dialog.close()
    }

    Component.onCompleted: {
        const d = {};
        for (const r of rows) {
            if (r.id !== "")
                d[r.id] = r.keys.slice();
        }
        draft = d;
        conflicts = JSON.parse(controller.shortcutConflicts(JSON.stringify(draft)));
        refresh();
    }

    AppPalette {
        target: dialog
    }
}
