import QtQuick
import QtQuick.Controls.impl
import QtQuick.Templates as T
import Termigator.Look

T.MenuBarItem {
    id: control

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    padding: 5
    horizontalPadding: 10
    opacity: enabled ? 1 : 0.45

    contentItem: IconLabel {
        display: control.display
        icon: control.icon
        text: control.text
        font: control.font
        color: Look.text
    }

    background: Rectangle {
        radius: Look.radius
        color: control.down ? Look.press : control.highlighted ? Look.hover : "transparent"
    }
}
