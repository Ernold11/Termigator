import QtQuick
import QtQuick.Controls.impl
import QtQuick.Templates as T
import Termigator.Look

T.TextField {
    id: control

    implicitWidth: Math.max(implicitBackgroundWidth, placeholder.implicitWidth + leftPadding + rightPadding, 120)
    implicitHeight: Math.max(contentHeight + topPadding + bottomPadding, Look.controlHeight)
    padding: 6
    leftPadding: 11
    rightPadding: 11
    color: Look.text
    selectionColor: Look.accent
    selectedTextColor: Look.accentText
    placeholderTextColor: Qt.alpha(Look.text, Look.hintAlpha)
    font.weight: Look.weight
    verticalAlignment: TextInput.AlignVCenter
    opacity: enabled ? 1 : 0.5

    T.ContextMenu.menu: EditMenu {
        editor: control
    }

    PlaceholderText {
        id: placeholder

        x: control.leftPadding
        y: control.topPadding
        width: control.width - control.leftPadding - control.rightPadding
        height: control.height - control.topPadding - control.bottomPadding
        text: control.placeholderText
        font: control.font
        color: control.placeholderTextColor
        verticalAlignment: control.verticalAlignment
        visible: !control.length && !control.preeditText
        elide: Text.ElideRight
        renderType: control.renderType
    }

    background: FieldFrame {
        implicitWidth: 200
        focused: control.activeFocus
        hovered: control.hovered
    }
}
