import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import "keys.js" as KeyNames

// An entry of an AppMenu. The style draws icon and text, so they line up with every other entry in
// any style; only the key is ours, at the right edge. Not an Action shortcut: that one would be
// live while the menu is open (Enter, Delete) and how it is drawn depends on the style.
QQC2.MenuItem {
    id: entry

    property var run: null
    property string shortcutText: ""

    onTriggered: {
        if (run)
            run();
    }

    // The styles count rightPadding in the entry's width: the menu grows and the text ends before the key.
    Binding on rightPadding {
        when: entry.shortcutText !== ""
        value: key.width + 3 * Kirigami.Units.largeSpacing
    }

    QQC2.Label {
        id: key

        anchors.right: parent.right
        anchors.rightMargin: Kirigami.Units.largeSpacing
        anchors.verticalCenter: parent.verticalCenter
        visible: entry.shortcutText !== ""
        text: KeyNames.text(entry.shortcutText)
        font: entry.font
    }
}
