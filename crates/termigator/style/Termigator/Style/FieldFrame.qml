import QtQuick
import Termigator.Look

// The box of a control that takes text: a frame on every side, or, in the Windows 11 shape, a quiet
// one with a strong lower edge.
Rectangle {
    id: frame

    required property bool focused
    property bool hovered: false
    // Only the pointer coming and going fades.
    property real hoverMix: hovered ? 1 : 0
    Behavior on hoverMix {
        enabled: Look.motion > 0
        NumberAnimation {
            duration: Look.ms(80)
        }
    }

    radius: Look.radius
    color: Look.field
    border.width: focused && !Look.windows ? 2 : 1
    border.color: Look.windows ? Look.line : focused ? Look.accent : Qt.alpha(Look.text, Look.frame.a + (Look.muted.a - Look.frame.a) * hoverMix)

    Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.leftMargin: 2
        anchors.rightMargin: 2
        visible: Look.windows
        height: frame.focused ? 2 : 1
        color: frame.focused ? Look.accent : Look.frame
    }
}
