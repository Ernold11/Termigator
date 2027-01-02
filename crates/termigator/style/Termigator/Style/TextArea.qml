import QtQuick
import QtQuick.Controls.impl
import QtQuick.Templates as T
import Termigator.Look

T.TextArea {
    id: control

    implicitWidth: Math.max(contentWidth + leftPadding + rightPadding, placeholder.implicitWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(contentHeight + topPadding + bottomPadding, placeholder.implicitHeight + topPadding + bottomPadding, Look.controlHeight)
    padding: 7
    leftPadding: 11
    rightPadding: 11
    color: Look.text
    selectionColor: Look.accent
    selectedTextColor: Look.accentText
    placeholderTextColor: Qt.alpha(Look.text, Look.hintAlpha)
    font.weight: Look.weight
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
        wrapMode: control.wrapMode
        elide: Text.ElideRight
        renderType: control.renderType
    }

    background: FieldFrame {
        focused: control.activeFocus
        hovered: control.hovered
    }
}
