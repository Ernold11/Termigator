import QtQuick
import QtQuick.Controls.impl
import QtQuick.Templates as T
import Termigator.Look

T.ToolButton {
    id: control

    // A button on a filled row or tab (the tab's close button) takes the ink of what it sits on.
    readonly property var holder: parent
    readonly property color ink: holder?.ink ?? Look.text

    implicitWidth: Math.max(implicitContentWidth + leftPadding + rightPadding, 28)
    implicitHeight: Math.max(implicitContentHeight + topPadding + bottomPadding, 32)
    padding: 6
    horizontalPadding: display === T.AbstractButton.IconOnly ? 8 : 10
    spacing: 7
    hoverEnabled: true
    // Only the pointer coming and going fades.
    property real hoverMix: hovered ? 1 : 0
    Behavior on hoverMix {
        enabled: Look.motion > 0
        NumberAnimation {
            duration: Look.ms(80)
        }
    }
    opacity: enabled ? 1 : 0.4
    icon.width: 16
    icon.height: 16
    icon.color: ink

    contentItem: IconLabel {
        spacing: control.spacing
        mirrored: control.mirrored
        display: control.display
        icon: control.icon
        text: control.text
        font: control.font
        color: control.ink
    }

    background: Rectangle {
        radius: Look.radius
        color: control.checked ? Qt.alpha(Look.accent, 0.3) : control.down ? Look.press : Qt.alpha(Look.hover, Look.hover.a * control.hoverMix)

        FocusRing {
            owner: control
        }
    }
}
