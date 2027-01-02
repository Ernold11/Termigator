import QtQuick
import QtQuick.Controls.impl
import QtQuick.Templates as T
import Termigator.Look

T.Menu {
    id: control

    // Whether an entry has one: then every entry keeps the room (MenuItem.qml).
    readonly property bool hasIcons: any(i => i.icon && (i.icon.name !== "" || i.icon.source.toString() !== ""))
    readonly property bool hasCheckables: any(i => i.checkable ?? false)

    function any(has) {
        for (let i = 0; i < count; i++) {
            const item = itemAt(i);
            if (item?.visible && has(item))
                return true;
        }
        return false;
    }

    implicitWidth: Math.max(implicitContentWidth + leftPadding + rightPadding, 200)
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    padding: Look.windows ? 4 : 6
    margins: 4
    overlap: 1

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

    delegate: MenuItem {}

    contentItem: ListView {
        id: list

        // The widest entry: a ListView has no implicit width of its own.
        implicitWidth: {
            let widest = 0;
            for (let i = 0; i < control.count; i++) {
                const item = control.itemAt(i);
                if (item?.visible)
                    widest = Math.max(widest, item.implicitWidth);
            }
            return widest;
        }
        implicitHeight: contentHeight
        model: control.contentModel
        interactive: Window.window ? contentHeight + control.topPadding + control.bottomPadding > control.height : false
        clip: true
        currentIndex: control.currentIndex
        // Beside the entries: shell/AppMenu.qml makes the room.
        T.ScrollBar.vertical: ScrollBar {
            parent: list.parent
            anchors.top: list.top
            anchors.bottom: list.bottom
            anchors.left: list.right
        }
    }

    background: PopupFrame {}
}
