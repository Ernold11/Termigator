import QtQuick
import QtQuick.Controls.impl
import QtQuick.Templates as T
import Termigator.Look

T.Button {
    id: control

    // The button Enter presses in a dialog. By its role: the box itself clears `highlighted` (Qt 6.12).
    readonly property int role: T.DialogButtonBox.buttonRole
    readonly property bool primary: highlighted || role === T.DialogButtonBox.AcceptRole
    readonly property color ink: primary ? Look.accentText : Look.text

    implicitWidth: Math.max(implicitContentWidth + leftPadding + rightPadding, implicitHeight)
    implicitHeight: Math.max(implicitContentHeight + topPadding + bottomPadding, Look.controlHeight)
    padding: 6
    horizontalPadding: display === T.AbstractButton.IconOnly || (text === "" && contentItem.visible) ? 8 : 14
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
    display: role === T.DialogButtonBox.InvalidRole ? T.AbstractButton.TextBesideIcon : T.AbstractButton.TextOnly
    opacity: enabled ? 1 : 0.45
    icon.width: 16
    icon.height: 16
    icon.color: ink
    font.weight: Look.windows ? Font.Normal : primary ? Font.DemiBold : Font.Medium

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
        visible: !control.flat || control.hoverMix > 0 || control.down || control.checked
        color: {
            if (control.primary)
                return Qt.darker(Look.accent, control.down ? 1.15 : 1 + 0.07 * control.hoverMix);
            return control.flat ? "transparent" : Look.box;
        }
        border.width: control.flat || control.primary ? 0 : 1
        border.color: Look.boxLine

        Rectangle {
            anchors.fill: parent
            radius: parent.radius
            visible: !control.primary
            color: control.checked ? Qt.alpha(Look.accent, 0.3) : control.down ? Look.press : Qt.alpha(Look.hover, Look.hover.a * control.hoverMix)
        }
        FocusRing {
            owner: control
            outside: true
        }
    }
}
