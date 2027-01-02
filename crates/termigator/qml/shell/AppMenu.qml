import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Templates as T
import org.kde.kirigami as Kirigami

// A context menu that shows its scroll bar from the start when it does not fit in the window: the
// styles fade the bar in only once the menu is scrolled, so the entries below looked missing.
QQC2.Menu {
    id: menu

    // From the window, not from the list: the bar changes the list, and the two chased each other.
    readonly property bool cut: implicitHeight > (parent?.Window.height ?? Infinity)

    readonly property T.ScrollBar scrollBar: (contentItem as Flickable).QQC2.ScrollBar.vertical

    // A submenu's entry takes its icon size from the Menu: unset, Fusion and FluentWinUI3 draw
    // the theme icon at its natural size, larger than the other entries' 16 px.
    icon.width: Kirigami.Units.iconSizes.small
    icon.height: Kirigami.Units.iconSizes.small

    Binding {
        target: menu.scrollBar
        property: "policy"
        value: QQC2.ScrollBar.AlwaysOn
        when: menu.cut
    }
    // Room for the bar beside the entries.
    Binding on rightPadding {
        when: menu.cut
        value: menu.scrollBar?.width ?? 0 // Fusion has no bar here
    }
}
