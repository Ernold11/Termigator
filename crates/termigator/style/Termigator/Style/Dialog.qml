import QtQuick
import QtQuick.Templates as T
import Termigator.Look

T.Dialog {
    id: control

    implicitWidth: Math.max(implicitContentWidth + leftPadding + rightPadding, implicitHeaderWidth, implicitFooterWidth)
    implicitHeight: implicitContentHeight + topPadding + bottomPadding + (implicitHeaderHeight > 0 ? implicitHeaderHeight + spacing : 0) + (implicitFooterHeight > 0 ? implicitFooterHeight + spacing : 0)
    padding: 14

    // No exit: it would delay closing and race a menu destroyed on close.
    enter: Transition {
        enabled: Look.motion > 0 && control.popupType !== T.Popup.Window
        NumberAnimation {
            property: "opacity"
            from: 0
            to: 1
            duration: Look.ms(100)
        }
    }

    header: Text {
        visible: control.title !== "" && control.popupType !== T.Popup.Window
        text: control.title
        elide: Text.ElideRight
        color: Look.text
        font.family: control.font.family
        font.pointSize: control.font.pointSize * 1.15
        font.weight: Font.DemiBold
        padding: 14
        bottomPadding: 0
    }

    footer: DialogButtonBox {
        visible: count > 0
    }

    background: Rectangle {
        radius: Look.windows ? 8 : 12
        color: Look.side
        border.width: 1
        border.color: Qt.alpha(Look.text, 0.2)
    }

    T.Overlay.modal: Shade {}
}
