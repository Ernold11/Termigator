pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.impl
import QtQuick.Templates as T
import Termigator.Look

T.ComboBox {
    id: control

    // The window's height, for a long list of choices.
    readonly property real room: Window.height || Infinity

    implicitWidth: Math.max(implicitContentWidth + leftPadding + rightPadding, 120)
    implicitHeight: Math.max(implicitContentHeight + topPadding + bottomPadding, Look.controlHeight)
    padding: 6
    leftPadding: mirrored ? 30 : 11
    rightPadding: mirrored ? 11 : 30
    hoverEnabled: true
    // Only the pointer coming and going fades.
    property real hoverMix: hovered ? 1 : 0
    Behavior on hoverMix {
        enabled: Look.motion > 0
        NumberAnimation {
            duration: Look.ms(80)
        }
    }
    font.weight: Look.weight
    opacity: enabled ? 1 : 0.5

    delegate: ItemDelegate {
        required property var model
        required property int index

        width: ListView.view?.width ?? 0
        text: model[control.textRole] ?? model.modelData ?? ""
        font.weight: control.currentIndex === index ? Font.DemiBold : Font.Normal
        highlighted: control.highlightedIndex === index
        hoverEnabled: control.hoverEnabled
    }

    indicator: ColorImage {
        x: control.mirrored ? 8 : control.width - width - 8
        y: (control.height - height) / 2
        source: "images/down.svg"
        color: Look.muted
    }

    contentItem: T.TextField {
        implicitWidth: contentWidth
        implicitHeight: contentHeight
        text: control.editable ? control.editText : control.displayText
        enabled: control.editable
        autoScroll: control.editable
        readOnly: control.down
        inputMethodHints: control.inputMethodHints
        validator: control.validator
        selectByMouse: control.selectTextByMouse
        font: control.font
        color: Look.text
        selectionColor: Look.accent
        selectedTextColor: Look.accentText
        verticalAlignment: Text.AlignVCenter
        // Not under the arrow: a chosen text longer than the box ends there.
        clip: implicitWidth > width

        T.ContextMenu.menu: EditMenu {
            editor: control.contentItem
        }
    }

    background: Item {
        FieldFrame {
            anchors.fill: parent
            visible: control.editable
            focused: control.activeFocus
            hovered: control.hovered
        }
        Rectangle {
            anchors.fill: parent
            visible: !control.editable && (!control.flat || control.hoverMix > 0 || control.down)
            radius: Look.radius
            color: control.flat ? "transparent" : Look.box
            border.width: control.flat ? 0 : 1
            border.color: Look.boxLine

            Rectangle {
                anchors.fill: parent
                radius: parent.radius
                color: control.down ? Look.press : Qt.alpha(Look.hover, Look.hover.a * control.hoverMix)
            }
            FocusRing {
                owner: control
            }
        }
    }

    popup: T.Popup {
        y: control.height + 2
        width: control.width
        height: Math.min(implicitContentHeight + topPadding + bottomPadding, control.room - topMargin - bottomMargin)
        topMargin: 6
        bottomMargin: 6
        padding: Look.windows ? 4 : 6
        font: control.font

        enter: Transition {
            enabled: Look.motion > 0 && control.popup.popupType !== T.Popup.Window
            NumberAnimation {
                property: "opacity"
                from: 0
                to: 1
                duration: Look.ms(100)
            }
        }

        contentItem: ListView {
            clip: true
            implicitHeight: contentHeight
            model: control.delegateModel
            currentIndex: control.highlightedIndex
            highlightMoveDuration: 0
            boundsBehavior: Flickable.StopAtBounds
            T.ScrollBar.vertical: ScrollBar {}
        }

        background: PopupFrame {}
    }
}
