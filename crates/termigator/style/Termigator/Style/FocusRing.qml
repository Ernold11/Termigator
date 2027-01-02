import QtQuick
import QtQuick.Templates as T
import Termigator.Look

// The frame of the control that has the keyboard focus, drawn over the parent's edge or (a filled
// button, where an accent line would vanish) around it.
Rectangle {
    required property T.Control owner
    property bool outside: false

    anchors.fill: parent
    anchors.margins: outside ? -3 : 0
    radius: (parent as Rectangle)?.radius + (outside ? 3 : 0)
    visible: owner.visualFocus
    color: "transparent"
    border.width: 2
    border.color: Look.windows ? Look.text : Look.accent
}
