import QtQuick
import QtQuick.Templates as T
import Termigator.Look

T.Popup {
    id: control

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    padding: 10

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

    background: PopupFrame {}

    T.Overlay.modal: Shade {}
}
