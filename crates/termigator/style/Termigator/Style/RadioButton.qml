import QtQuick
import QtQuick.Controls.impl
import QtQuick.Templates as T
import Termigator.Look

T.RadioButton {
    id: control

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: Math.max(implicitContentHeight + topPadding + bottomPadding, implicitIndicatorHeight + topPadding + bottomPadding)
    padding: 4
    horizontalPadding: 0
    spacing: 8
    opacity: enabled ? 1 : 0.5

    indicator: Rectangle {
        implicitWidth: 18
        implicitHeight: 18
        x: control.mirrored ? control.width - width - control.rightPadding : control.leftPadding
        y: (control.height - height) / 2
        radius: 9
        color: control.checked ? Look.accent : Look.field
        border.width: control.checked ? 0 : 1
        border.color: Look.frame

        Rectangle {
            anchors.centerIn: parent
            visible: control.checked
            width: 8
            height: 8
            radius: 4
            color: Look.accentText
        }
        FocusRing {
            owner: control
            outside: true
        }
    }

    contentItem: CheckLabel {
        leftPadding: control.mirrored ? 0 : control.indicator.width + control.spacing
        rightPadding: control.mirrored ? control.indicator.width + control.spacing : 0
        text: control.text
        font: control.font
        color: Look.text
    }
}
