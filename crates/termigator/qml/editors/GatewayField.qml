pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator.Look

// The SSH entry to tunnel through, empty = direct. A field with suggestions rather than a combo
// box: with a couple of thousand SSH entries a ComboBox measured every one of them when the
// editor opened (seconds on Windows); the list here creates only the rows it shows. A click,
// Down or ▾ lists the entries, typing filters them (case-insensitive, contains); Up/Down pick,
// Enter takes the picked row, Escape closes. A name that is no SSH entry is kept and marked.
Kirigami.ActionTextField {
    id: field

    property var names: []
    property string tip: qsTr("Reach this desktop through an SSH host (ssh -L in the background, for the\nsession's lifetime) — for machines only visible behind a bastion.")
    readonly property string currentValue: text.trim()
    readonly property bool missing: currentValue !== "" && !names.includes(currentValue)
    readonly property var matches: {
        const needle = currentValue.toLowerCase();
        return needle === "" ? names : names.filter(n => n.toLowerCase().includes(needle));
    }
    readonly property alias popup: listPopup
    readonly property alias list: entryList

    function reload(entries, value) {
        names = entries;
        text = value;
    }

    // Shows the rows for the current text; closes when there are none.
    function showList() {
        if (matches.length === 0) {
            listPopup.close();
            return;
        }
        entryList.currentIndex = -1;
        listPopup.open();
    }

    // Enter takes a picked row; otherwise it goes on to the dialog (OK).
    function enterPressed(event) {
        if (listPopup.visible && entryList.currentIndex >= 0)
            choose(entryList.currentIndex);
        else
            event.accepted = false;
    }

    function choose(index) {
        text = matches[index];
        listPopup.close();
    }

    objectName: "sshGateway"
    Layout.fillWidth: true
    placeholderText: qsTr("(direct — no SSH gateway)")
    placeholderTextColor: Qt.alpha(Kirigami.Theme.textColor, Look.hintAlpha)
    Accessible.name: qsTr("SSH gateway")
    QQC2.ToolTip.visible: hovered && !listPopup.visible && tip !== ""
    QQC2.ToolTip.text: tip
    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
    // Laid out from the right: ▾ at the edge, as on a combo box.
    rightActions: [
        Kirigami.Action {
            icon.name: "go-down"
            text: qsTr("SSH entries")
            tooltip: qsTr("Saved SSH entries")
            enabled: field.matches.length > 0
            onTriggered: {
                field.forceActiveFocus();
                if (listPopup.visible)
                    listPopup.close();
                else
                    field.showList();
            }
        },
        Kirigami.Action {
            icon.name: "edit-clear"
            visible: field.text !== ""
            text: qsTr("Direct (no SSH gateway)")
            tooltip: qsTr("Direct (no SSH gateway)")
            onTriggered: field.clear()
        },
        Kirigami.Action {
            icon.name: "dialog-warning"
            visible: field.missing && !field.activeFocus
            text: qsTr("Not a saved SSH entry")
            tooltip: qsTr("“%1” is not a saved SSH entry").arg(field.currentValue)
        }
    ]

    onPressed: {
        if (!listPopup.visible)
            showList();
    }
    onTextEdited: showList()
    Keys.onReturnPressed: event => enterPressed(event)
    Keys.onEnterPressed: event => enterPressed(event)
    Keys.onDownPressed: event => {
        if (listPopup.visible)
            entryList.incrementCurrentIndex();
        else if (matches.length > 0) {
            showList();
            entryList.currentIndex = 0;
        } else
            event.accepted = false;
    }
    Keys.onUpPressed: event => {
        if (listPopup.visible)
            entryList.decrementCurrentIndex();
        else
            event.accepted = false;
    }
    Keys.onEscapePressed: event => {
        if (listPopup.visible)
            listPopup.close();
        else
            event.accepted = false;
    }

    QQC2.Popup {
        id: listPopup

        y: field.height
        width: field.width
        height: Math.min(entryList.contentHeight, Kirigami.Units.gridUnit * 14) + topPadding + bottomPadding
        padding: 1
        closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutsideParent
        // No fade: the keys above go by `visible`, which a running exit transition keeps true.
        enter: Transition {}
        exit: Transition {}

        ListView {
            id: entryList

            Kirigami.WheelHandler {
                target: entryList
            }

            anchors.fill: parent
            clip: true
            keyNavigationWraps: true
            model: field.matches
            Accessible.role: Accessible.List
            Accessible.name: qsTr("Saved SSH entries")
            delegate: QQC2.ItemDelegate {
                required property int index
                required property string modelData

                width: ListView.view.width
                text: modelData
                icon.name: "network-server"
                highlighted: ListView.isCurrentItem
                focusPolicy: Qt.NoFocus
                Accessible.name: modelData
                onClicked: field.choose(index)
            }
        }
    }
}
