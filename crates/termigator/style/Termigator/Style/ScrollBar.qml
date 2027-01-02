import QtQuick
import QtQuick.Templates as T
import Termigator.Look

T.ScrollBar {
    id: control

    // A terminal is dark in a light window too (TerminalView.qml).
    property color ink: Look.text

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    padding: 2
    // Only the pointer coming and going fades.
    property real hoverMix: hovered ? 1 : 0
    Behavior on hoverMix {
        enabled: Look.motion > 0
        NumberAnimation {
            duration: Look.ms(80)
        }
    }
    minimumSize: orientation === Qt.Horizontal ? height / width : width / height
    visible: policy !== T.ScrollBar.AlwaysOff && (policy === T.ScrollBar.AlwaysOn || size < 1)

    contentItem: Rectangle {
        implicitWidth: 6
        implicitHeight: 6
        radius: 3
        color: Qt.alpha(control.ink, control.pressed ? 0.6 : 0.36 + 0.14 * control.hoverMix)
    }
}
