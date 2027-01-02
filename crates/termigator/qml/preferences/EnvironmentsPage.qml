import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import Termigator.Look

// Settings → Labels: the names and colors of the entry/folder labels. The
// stable id is never shown; entries store it, so renaming a label keeps every mark.
Item {
    id: page

    // The settings window these controls live in, typed so qmllint checks draft / edit() / ok().
    readonly property PrefWindow prefsWindow: Window.window as PrefWindow
    // The form the other pages twin theirs to; this page's check form joins it (see below).
    readonly property Kirigami.FormLayout sharedForm: prefsWindow ? prefsWindow.sharedForm : null
    property var draft: prefsWindow ? prefsWindow.draft : ({})
    readonly property var environments: draft.environments || []
    property int colorIndex: -1
    readonly property alias rowList: rows
    readonly property alias rowModel: rowModel
    // Set while this page itself writes the draft, so the row model is not rebuilt (that would
    // drop the focus of the name field being typed in).
    property bool selfEdit: false

    function copyList(list) {
        return (list || []).map(e => ({
                    "id": e.id,
                    "name": e.name,
                    "color": e.color,
                    "ask_close": e.ask_close
                }));
    }

    function reloadRows() {
        rowModel.clear();
        for (const e of copyList(page.environments))
            rowModel.append(e);
    }

    function snapshot() {
        const out = [];
        for (let i = 0; i < rowModel.count; ++i) {
            const e = rowModel.get(i);
            out.push({
                "id": e.id,
                "name": e.name,
                "color": e.color,
                "ask_close": e.ask_close
            });
        }
        return out;
    }

    function commit() {
        if (!prefsWindow)
            return;
        selfEdit = true;
        prefsWindow.edit("environments", snapshot());
        selfEdit = false;
    }

    onEnvironmentsChanged: {
        if (!selfEdit)
            reloadRows();
    }
    Component.onCompleted: reloadRows()

    function nextId() {
        let n = 1;
        const taken = id => {
            for (let i = 0; i < rowModel.count; ++i)
                if (rowModel.get(i).id === id)
                    return true;
            return false;
        };
        while (taken("custom-" + n))
            ++n;
        return "custom-" + n;
    }

    function addEnvironment() {
        rowModel.append({
            "id": nextId(),
            "name": qsTr("New label"),
            "color": "#9b59b6",
            "ask_close": false
        });
        commit();
    }

    function removeEnvironment(index) {
        rowModel.remove(index);
        commit();
    }

    function pickColor(index, current) {
        page.colorIndex = index;
        colorDialog.selectedColor = current || "#9b59b6";
        colorDialog.open();
    }

    ListModel {
        id: rowModel
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        QQC2.Label {
            text: qsTr("Labels")
            font.bold: true
            font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.25
            Accessible.role: Accessible.Heading
        }

        QQC2.Label {
            Layout.fillWidth: true
            Layout.maximumWidth: Kirigami.Units.gridUnit * 30
            text: qsTr("Labels an entry or folder can be marked with. The color shows in the host list, the Label menu and the tab (and around the terminal when enabled below). Removing a label also clears it from the entries and folders that used it.")
            wrapMode: Text.Wrap
            font: Kirigami.Theme.smallFont
            color: Qt.alpha(Kirigami.Theme.textColor, 0.75)
        }

        ListView {
            id: rows

            Layout.fillWidth: true
            // As high as its rows; it scrolls once they need more than the page has.
            Layout.fillHeight: true
            Layout.preferredHeight: contentHeight
            Layout.maximumHeight: contentHeight
            Layout.minimumHeight: Math.min(contentHeight, Kirigami.Units.gridUnit * 6)
            clip: true
            model: rowModel
            spacing: Kirigami.Units.smallSpacing

            delegate: RowLayout {
                required property var model
                required property int index

                width: rows.width
                spacing: Kirigami.Units.smallSpacing

                QQC2.TextField {
                    Layout.fillWidth: true
                    text: model.name
                    placeholderText: qsTr("Label name")
                    placeholderTextColor: Qt.alpha(Kirigami.Theme.textColor, Look.hintAlpha)
                    Accessible.name: qsTr("Label name")
                    onTextEdited: {
                        rowModel.setProperty(index, "name", text);
                        page.commit();
                    }
                }

                QQC2.Button {
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 7
                    // org.kde.desktop leaves a custom contentItem's padding at 0, so the circle
                    // and the text would sit on the frame; other styles have their own margins.
                    padding: Kirigami.Units.smallSpacing
                    Accessible.name: qsTr("Color of %1").arg(model.name || model.id)
                    onClicked: page.pickColor(index, model.color)
                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing

                        Rectangle {
                            Layout.preferredWidth: Kirigami.Units.gridUnit
                            Layout.preferredHeight: Layout.preferredWidth
                            radius: width / 2
                            color: model.color || "transparent"
                            border.width: 1
                            border.color: Qt.alpha(Kirigami.Theme.textColor, 0.4)
                        }
                        QQC2.Label {
                            Layout.fillWidth: true
                            text: model.color || qsTr("No color")
                            elide: Text.ElideRight
                        }
                    }
                }

                QQC2.CheckBox {
                    text: qsTr("Ask before closing")
                    checked: model.ask_close
                    Accessible.name: qsTr("Ask before closing: %1").arg(model.name || model.id)
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.text: qsTr("Closing a session with this label always asks, even when the general questions are off.")
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    onToggled: {
                        rowModel.setProperty(index, "ask_close", checked);
                        page.commit();
                    }
                }

                QQC2.ToolButton {
                    icon.name: "edit-delete"
                    text: qsTr("Remove")
                    Accessible.name: qsTr("Remove %1").arg(model.name || model.id)
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.text: qsTr("Remove this label")
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    onClicked: page.removeEnvironment(index)
                }
            }
        }

        QQC2.Button {
            text: qsTr("Add label")
            icon.name: "list-add"
            onClicked: page.addEnvironment()
        }

        // The two checks join the other pages' field line: their form twins the dialog's shared
        // form (PrefWindow). Title, description, the label rows and "Add label" stay full width.
        Kirigami.FormLayout {
            id: checkForm

            wideMode: true
            Layout.fillWidth: true
            twinFormLayouts: page.sharedForm ? [page.sharedForm] : []

            Kirigami.Separator {
                Kirigami.FormData.isSection: true
                Kirigami.FormData.label: qsTr("Display")
            }
            PrefCheck {
                key: "environment_frame"
                text: qsTr("Frame the whole terminal in the label color")
                tip: qsTr("Off by default: the color then shows only on the tab. With this on, a connection with a label also gets a border around its terminal panel.")
            }

            PrefCheck {
                key: "environment_badge"
                text: qsTr("Show the label's name in the host list")
                tip: qsTr("On by default: a folder or entry with its own label shows the label's name next to it, so it can be read without telling colors apart. What inherits it from a folder shows only the colored bar, as it does when this is off.")
            }
        }

        Item {
            Layout.fillHeight: true
        }
    }

    ColorDialog {
        id: colorDialog

        title: qsTr("Label color")
        onAccepted: {
            if (page.colorIndex >= 0 && page.colorIndex < rowModel.count) {
                rowModel.setProperty(page.colorIndex, "color", String(selectedColor));
                page.commit();
            }
        }
    }
}
