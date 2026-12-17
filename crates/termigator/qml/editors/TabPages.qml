import QtQuick
import QtQuick.Layouts

// The pages of a tabbed editor, all laid out on top of each other: the size is the largest
// page's from the start. A StackLayout leaves hidden pages unpolished, so its size followed the
// shown tab.
Item {
    id: pages

    property int currentIndex: 0

    // What a StackLayout also offers to its callers: how many pages there are and the one at an
    // index (PreferencesDialog and its smoke use both).
    readonly property int count: children.length

    function itemAt(i) {
        return children[i] ?? null;
    }

    function largest(prop) {
        let m = 0;
        for (const page of children)
            m = Math.max(m, prop(page));
        return m;
    }

    implicitWidth: largest(p => p.implicitWidth)
    implicitHeight: largest(p => p.implicitHeight)
    Layout.minimumWidth: largest(p => p.Layout.minimumWidth)

    function apply() {
        for (let i = 0; i < children.length; i++) {
            children[i].anchors.fill = pages;
            children[i].opacity = i === currentIndex ? 1 : 0;
            children[i].enabled = i === currentIndex;
        }
    }

    onCurrentIndexChanged: apply()
    Component.onCompleted: apply()
}
