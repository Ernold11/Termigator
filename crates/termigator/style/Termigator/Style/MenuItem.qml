import QtQuick
import QtQuick.Controls.impl
import QtQuick.Layouts
import QtQuick.Templates as T
import org.kde.kirigami as Kirigami
import Termigator.Look

T.MenuItem {
    id: control

    // Room for a tick or an icon in every entry of a menu where one has it, so the texts line up.
    readonly property Menu inMenu: menu as Menu
    readonly property bool hasIcon: icon.name !== "" || icon.source.toString() !== ""

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: visible ? Math.max(implicitContentHeight + topPadding + bottomPadding, 32) : 0
    padding: 6
    horizontalPadding: 10
    spacing: 10
    opacity: enabled ? 1 : 0.45
    icon.width: 16
    icon.height: 16

    // "&&" in a text is an ampersand, "&" marks the key after it.
    contentItem: RowLayout {
        spacing: 0

        Item {
            implicitWidth: control.checkable || control.inMenu?.hasCheckables ? 24 : 0
        }
        // Not tinted: the icons of hosts have colours of their own.
        Kirigami.Icon {
            visible: control.hasIcon || (control.inMenu?.hasIcons ?? false)
            source: control.icon.name !== "" ? control.icon.name : control.icon.source
            Layout.preferredWidth: 16
            Layout.preferredHeight: 16
            Layout.rightMargin: control.spacing
        }
        MnemonicLabel {
            text: control.text
            font: control.font
            color: Look.text
            elide: Text.ElideRight
            Layout.fillWidth: true
        }
        Text {
            // The keys of an action; an AppMenuItem draws its own.
            visible: text !== ""
            text: keys.nativeText
            font: control.font
            color: Look.muted
            Layout.leftMargin: 24

            Shortcut {
                id: keys

                enabled: false
                // Not a StandardKey (Kirigami's Copy): one with two bindings only logs a warning.
                sequence: typeof control.action?.shortcut === "string" ? control.action.shortcut : ""
            }
        }
        Item {
            visible: control.subMenu !== null
            implicitWidth: 24
        }
    }

    // `x` follows the image's own width, which changes once more after a closing menu's entry is gone.
    indicator: ColorImage {
        x: !control ? 0 : control.mirrored ? control.width - width - control.rightPadding : control.leftPadding
        y: (control.height - height) / 2
        visible: control.checkable && control.checked
        source: "images/check.svg"
        color: Look.text
    }

    arrow: ColorImage {
        x: !control ? 0 : control.mirrored ? control.leftPadding : control.width - width - 8
        y: (control.height - height) / 2
        visible: control.subMenu !== null
        mirror: control.mirrored
        source: "images/right.svg"
        color: Look.text
    }

    background: Rectangle {
        radius: Look.windows ? 4 : 6
        visible: control.highlighted
        color: Look.windows ? Look.hover : Look.selectedSoft
        border.width: Look.windows ? 0 : 1
        border.color: Look.accent
    }
}
