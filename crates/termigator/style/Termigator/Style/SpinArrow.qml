import QtQuick
import QtQuick.Controls.impl
import Termigator.Look

// One of the two buttons of a SpinBox.
Rectangle {
    id: arrow

    property alias source: image.source
    property bool pressed: false
    property bool hovered: false
    // Only the pointer coming and going fades.
    property real hoverMix: hovered ? 1 : 0
    Behavior on hoverMix {
        enabled: Look.motion > 0
        NumberAnimation {
            duration: Look.ms(80)
        }
    }

    implicitWidth: 24
    implicitHeight: 16
    radius: Look.radius - 2
    color: pressed ? Look.press : Qt.alpha(Look.hover, Look.hover.a * hoverMix)
    opacity: enabled ? 1 : 0.4

    ColorImage {
        id: image

        anchors.centerIn: parent
        sourceSize: Qt.size(14, 14)
        color: Look.text
    }
}
