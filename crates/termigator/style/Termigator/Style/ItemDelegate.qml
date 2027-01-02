import QtQuick
import QtQuick.Controls.impl
import QtQuick.Templates as T
import Termigator.Look

T.ItemDelegate {
    id: control

    readonly property color ink: highlighted ? Look.selectedText : Look.text

    implicitWidth: Math.max(implicitContentWidth + leftPadding + rightPadding, 100)
    implicitHeight: Math.max(implicitContentHeight + topPadding + bottomPadding, 32)
    padding: 6
    horizontalPadding: 10
    spacing: 8
    hoverEnabled: true
    // Only the pointer coming and going fades.
    property real hoverMix: hovered ? 1 : 0
    Behavior on hoverMix {
        enabled: Look.motion > 0
        NumberAnimation {
            duration: Look.ms(80)
        }
    }
    opacity: enabled ? 1 : 0.45
    icon.width: 16
    icon.height: 16
    icon.color: ink

    contentItem: IconLabel {
        spacing: control.spacing
        mirrored: control.mirrored
        display: control.display
        alignment: control.display === IconLabel.IconOnly || control.display === IconLabel.TextUnderIcon ? Qt.AlignCenter : Qt.AlignLeft
        icon: control.icon
        text: control.text
        font: control.font
        color: control.ink
    }

    background: Rectangle {
        radius: Look.windows ? 4 : 6
        color: control.highlighted ? Look.selected : control.down ? Look.press : Qt.alpha(Look.hover, Look.hover.a * control.hoverMix)

        FocusRing {
            owner: control
        }
    }
}
