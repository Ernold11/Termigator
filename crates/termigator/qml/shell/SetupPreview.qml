pragma ComponentBehavior: Bound
import QtQuick
import org.kde.kirigami as Kirigami

// The setup window's picture of the main window: light or dark, the accent and the side of the
// Hosts / Files panel. The terminal stays dark: its colours are a setting of their own.
Rectangle {
    id: preview

    required property bool dark
    required property color accent
    required property bool panelRight
    // {window, text, terminal} of the Termigator style's theme (PreferencesController.themes), null
    // with another style: Breeze Dark / Breeze Light.
    property var own: null
    readonly property color base: own ? own.window : dark ? "#202326" : "#eff0f1"
    readonly property color ink: own ? own.text : dark ? "#fcfcfc" : "#232629"

    implicitWidth: Kirigami.Units.gridUnit * 9
    implicitHeight: Kirigami.Units.gridUnit * 6
    color: base
    border.width: 1
    border.color: Qt.alpha(Kirigami.Theme.textColor, 0.4)
    Accessible.role: Accessible.Graphic
    Accessible.name: qsTr("Preview of the main window")

    Column {
        id: panel

        x: preview.panelRight ? preview.width - width - 1 : 1
        width: Math.round(preview.width * 0.34)
        padding: Kirigami.Units.smallSpacing
        topPadding: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.smallSpacing + 1

        Repeater {
            model: [1, 0.8, 0.6, 0.75]

            delegate: Rectangle {
                required property real modelData
                required property int index

                width: (panel.width - 2 * panel.padding) * modelData
                height: index === 0 ? 10 : 5
                radius: 2
                color: index === 0 ? preview.accent : Qt.alpha(preview.ink, 0.35)
            }
        }
    }
    Rectangle {
        x: preview.panelRight ? 1 : panel.width + 1
        y: 14
        width: preview.width - panel.width - 2
        height: preview.height - y - 1
        color: preview.own ? preview.own.terminal : "#232627"

        // The active tab: its line, filled in the Termigator style.
        Rectangle {
            y: preview.own ? -12 : -14
            width: parent.width / 2
            height: preview.own ? 10 : 3
            radius: preview.own ? 3 : 0
            color: preview.accent
        }
        Text {
            x: Kirigami.Units.smallSpacing * 2
            y: Kirigami.Units.smallSpacing * 2
            text: "$ ssh web"
            textFormat: Text.PlainText
            color: "#fcfcfc"
            font.family: "monospace"
            font.pixelSize: 11
            Accessible.ignored: true
        }
    }
}
