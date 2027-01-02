import QtQuick
import QtQuick.Templates as T
import Termigator.Look

T.SpinBox {
    id: control

    implicitWidth: Math.max(contentItem.implicitWidth + leftPadding + rightPadding, 110)
    implicitHeight: Math.max(implicitContentHeight + topPadding + bottomPadding, Look.controlHeight)
    padding: 6
    leftPadding: mirrored ? 30 : 11
    rightPadding: mirrored ? 11 : 30
    hoverEnabled: true
    font.weight: Look.weight
    opacity: enabled ? 1 : 0.5

    validator: IntValidator {
        locale: control.locale.name
        bottom: Math.min(control.from, control.to)
        top: Math.max(control.from, control.to)
    }

    contentItem: TextInput {
        text: control.displayText
        clip: width < implicitWidth
        font: control.font
        color: Look.text
        selectionColor: Look.accent
        selectedTextColor: Look.accentText
        verticalAlignment: Qt.AlignVCenter
        readOnly: !control.editable
        validator: control.validator
        inputMethodHints: control.inputMethodHints
    }

    up.indicator: SpinArrow {
        x: control.mirrored ? 1 : control.width - width - 1
        y: 1
        height: control.height / 2 - 1
        source: "images/up.svg"
        pressed: control.up.pressed
        hovered: control.up.hovered
    }

    down.indicator: SpinArrow {
        x: control.mirrored ? 1 : control.width - width - 1
        y: control.height / 2
        height: control.height / 2 - 1
        source: "images/down.svg"
        pressed: control.down.pressed
        hovered: control.down.hovered
    }

    background: FieldFrame {
        focused: control.activeFocus
        hovered: control.hovered
    }
}
