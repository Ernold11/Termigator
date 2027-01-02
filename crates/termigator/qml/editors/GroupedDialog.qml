import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T
import QtQuick.Window
import org.kde.kirigami as Kirigami
import Termigator.Look

EditorDialog {
    id: dlg

    required property var ctx
    required property string kind
    required property Item page
    required property Item initialFocus
    required property Item connectionForm
    required property var loadForm
    required property var collectForm
    readonly property bool windows: Qt.platform.os === "windows"
    property var foldGroups: []
    property bool ready: false
    property var defaults: ({})
    readonly property var values: ready && foldGroups.length ? collectForm() : ({})
    readonly property Flickable viewport: scrollBody.contentItem as Flickable

    function scrollTo(y: real) {
        viewport.cancelFlick();
        viewport.contentY = Math.max(0, Math.min(y, viewport.contentHeight - viewport.height));
    }

    function reveal(item: Item, margin: real) {
        const top = item.mapToItem(viewport.contentItem, 0, 0).y - margin;
        const bottom = top + item.height + 2 * margin;
        scrollTo(Math.min(top, Math.max(viewport.contentY, bottom - viewport.height)));
    }

    function revealKeyboardFocus() {
        const focused = activeFocusItem;
        let target = focused;
        let byTab = false;
        for (let item = focused; item; item = item.parent) {
            if (item === page) {
                if (byTab)
                    reveal(target, Kirigami.Units.smallSpacing * 2);
                return;
            }
            if (item instanceof EdArea || item instanceof T.ComboBox || item instanceof T.SpinBox)
                target = item;
            const reason = item instanceof T.Control ? (item as T.Control).focusReason
                : item instanceof T.TextField ? (item as T.TextField).focusReason
                : item instanceof T.TextArea ? (item as T.TextArea).focusReason : Qt.OtherFocusReason;
            byTab = byTab || reason === Qt.TabFocusReason || reason === Qt.BacktabFocusReason;
        }
    }

    title: ctx.title
    testable: true
    onActiveFocusItemChanged: Qt.callLater(revealKeyboardFocus)
    Component.onCompleted: {
        if (foldGroups.length)
            defaults = ctx.isNew ? ctx.form : JSON.parse(backend.prepare(kind, "", "")).form;
        loadForm();
        ready = true;
        initialFocus.forceActiveFocus();
    }

    scrollBody {
        extraHeight: dlg.foldGroups.reduce((height, section) => height + section.extraHeight, 0)
        // Breeze normally makes room only while the bar is shown.
        leftPadding: dlg.scrollBody.mirrored ? dlg.scrollBody.scrollBarWidth : 0
        rightPadding: dlg.scrollBody.mirrored ? 0 : dlg.scrollBody.scrollBarWidth
    }

    component Page: ColumnLayout {
        Layout.fillWidth: true
        Layout.minimumWidth: implicitWidth
        spacing: Kirigami.Units.smallSpacing / 2
    }

    component Heading: ColumnLayout {
        id: heading

        required property string title
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.smallSpacing
        spacing: Kirigami.Units.smallSpacing

        QQC2.Label {
            text: heading.title
            font.bold: true
            color: Look.styled ? Look.heading : Kirigami.Theme.textColor
            Accessible.role: Accessible.Heading
        }
        Kirigami.Separator {
            Layout.fillWidth: true
        }
    }

    component Form: Kirigami.FormLayout {
        id: form

        readonly property Item connection: (Window.window as GroupedDialog)?.connectionForm ?? null
        Layout.minimumWidth: implicitWidth
        twinFormLayouts: connection && form !== connection ? [connection] : []
    }

    component FieldWarning: Kirigami.InlineMessage {
        Layout.fillWidth: true
        Layout.preferredWidth: Kirigami.Units.gridUnit * 10
        visible: text !== ""
        type: Kirigami.MessageType.Warning
    }

    component GatewayWarning: FieldWarning {
        required property GatewayField gateway
        text: gateway.missing && !gateway.activeFocus ? qsTr("“%1” is not a saved SSH entry.").arg(gateway.currentValue) : ""
    }

    // Breeze's ComboBox has a WheelHandler independent of Control.wheelEnabled.
    component PageWheel: MouseArea {
        id: wheelArea

        anchors.fill: parent
        acceptedButtons: Qt.NoButton
        z: 1
        onWheel: wheel => {
            const editor = wheelArea.Window.window as GroupedDialog;
            const delta = wheel.pixelDelta.y || wheel.angleDelta.y / 120 * Kirigami.Units.gridUnit * 3;
            editor.scrollTo(editor.viewport.contentY - delta);
        }
    }

    component PagePort: PortSpin {
        Accessible.name: qsTr("Port")
        Layout.preferredWidth: 94
        Layout.maximumWidth: 94
        wheelEnabled: false
        PageWheel {}
    }
}
