import QtQuick
import QtQuick.Controls.impl
import QtQuick.Templates as T
import Termigator.Look

T.CheckBox {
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
        radius: Look.windows ? 4 : 5
        color: control.checkState === Qt.Unchecked ? Look.field : Look.accent
        border.width: control.checkState === Qt.Unchecked ? 1 : 0
        border.color: Look.frame

        ColorImage {
            anchors.centerIn: parent
            visible: control.checkState !== Qt.Unchecked
            source: control.checkState === Qt.PartiallyChecked ? "images/partial.svg" : "images/check.svg"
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
