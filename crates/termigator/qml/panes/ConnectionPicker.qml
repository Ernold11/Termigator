pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator

// File → Connect to… (and File → New tab under window.new_tab_picker, issue #6): pick where
// the tab goes; centred over its parent, the terminal panes. "Local shell" is the first row,
// so Ctrl+Shift+T, Enter still opens the shell; typing filters the saved entries and the
// quick-connect history (the toolbar field's list); Enter with no row picked connects to the
// typed user@host[:port] (picked for a typed "@" unless a row is exactly that). Up/Down pick, a click connects, Escape closes.
QQC2.Popup {
    id: picker

    required property var controller // AppController: quickCompletions(), quickLabel()
    // fn(text) -> "" once a tab opened, else the error (PanesArea.quickConnect).
    required property var connect
    required property var localShell
    property alias text: field.text
    property string error: ""
    property var completions: []
    // The first row; callers that pick files (Commander) name this computer instead of a shell.
    property string localLabel: qsTr("Local shell")
    // The rows: {text, local}.
    readonly property var rows: {
        const needle = field.text.trim().toLowerCase();
        const out = [];
        if (localLabel.toLowerCase().includes(needle))
            out.push({
                "text": localLabel,
                "local": true
            });
        for (const c of completions) {
            if (c.toLowerCase().includes(needle))
                out.push({
                    "text": c,
                    "local": false
                });
        }
        return out;
    }
    readonly property alias list: rowList

    function start() {
        completions = controller.quickCompletions();
        field.clear();
        error = "";
        open();
        pickDefault();
        field.forceActiveFocus();
    }

    function pickDefault() {
        const t = field.text.trim();
        rowList.currentIndex = t.includes("@") && !rows.some(r => r.text === t) ? -1 : 0;
    }

    // The picked row, or the typed target when no row matches.
    function accept() {
        const row = rows[rowList.currentIndex];
        if (row && row.local) {
            close();
            localShell();
            return;
        }
        const target = row ? row.text : field.text.trim();
        if (target === "")
            return;
        const err = connect(target);
        if (err)
            error = err;
        else
            close();
    }

    // A native window on Windows covers an RDP tab's window, which an in-scene popup cannot.
    // Elsewhere in the scene: a Wayland popup window ignores x / y (lands at the panes' corner).
    popupType: Qt.platform.os === "windows" ? QQC2.Popup.Window : QQC2.Popup.Item
    x: Math.round((parent.width - width) / 2)
    y: Math.round(parent.height / 6)
    width: Math.min(parent.width - Kirigami.Units.gridUnit * 2, Kirigami.Units.gridUnit * 30)
    modal: true
    dim: false // org.kde.breeze would darken the whole window
    focus: true
    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside

    SystemPalette {
        id: activePalette

        colorGroup: SystemPalette.Active
    }

    contentItem: ColumnLayout {
        spacing: Kirigami.Units.smallSpacing

        Kirigami.ActionTextField {
            id: field

            objectName: "connectionPickerField"
            Layout.fillWidth: true
            placeholderText: qsTr("A saved name or user@host[:port]")
            leftActions: Kirigami.Action {
                icon.name: "network-connect"
            }
            Accessible.name: qsTr("New tab: connect to")
            onTextChanged: {
                picker.error = "";
                // A typed user@host that is no row as it stands is the target (u@h, not u@host).
                // Later: the list resets its current row when the new rows arrive.
                Qt.callLater(picker.pickDefault);
            }
            onAccepted: picker.accept()
            Keys.onDownPressed: rowList.incrementCurrentIndex()
            Keys.onUpPressed: rowList.decrementCurrentIndex()
        }

        QQC2.Label {
            Layout.fillWidth: true
            visible: picker.error !== ""
            text: picker.error
            color: Kirigami.Theme.negativeTextColor
            wrapMode: Text.Wrap
        }

        ListView {
            id: rowList

            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(contentHeight, Kirigami.Units.gridUnit * 16)
            clip: true
            model: picker.rows
            highlightMoveDuration: 0
            Accessible.role: Accessible.List
            Accessible.name: qsTr("Connections")
            delegate: QQC2.ItemDelegate {
                id: row

                required property int index
                required property var modelData
                // The label of the host, as its tab and its row in Hosts show it.
                readonly property var label: modelData.local ? null : picker.controller.quickLabel(modelData.text)

                width: ListView.view.width
                text: modelData.text
                icon.name: modelData.local ? "utilities-terminal" : "network-connect"
                highlighted: ListView.isCurrentItem
                focusPolicy: Qt.NoFocus
                Accessible.description: label ? label.name : ""
                // The picker is its own window, so the main window (and the style's selection
                // colour) goes inactive: on Windows that is near the background under white text.
                background: Rectangle {
                    color: row.highlighted ? activePalette.highlight : row.hovered ? Qt.alpha(activePalette.highlight, 0.2) : "transparent"
                    radius: Kirigami.Units.cornerRadius

                    EnvMark {
                        objectName: "envMark"
                        environment: ""
                        // Resolved here: on Windows the popup's window has no controller to ask.
                        colorHint: row.label ? row.label.color : ""
                        anchors.left: parent.left
                        anchors.verticalCenter: parent.verticalCenter
                        width: 4
                        height: parent.height - 8
                        radius: 2
                    }
                }
                onClicked: {
                    rowList.currentIndex = index;
                    picker.accept();
                }
            }

            Kirigami.WheelHandler {
                target: rowList
            }
        }
    }
}
