import QtQuick
import QtQuick.Templates as T
import Termigator.Look

T.TabBar {
    id: control
    readonly property var self: control
    readonly property bool sectionBar: self.sectionTabs === true

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    // 6 px clear around the tabs. At the sides a tab keeps 2 of them itself and a splitter's handle
    // has 4 beside its line; where the bar meets the window's edge instead, its owner adds those 4.
    implicitHeight: 32 + topPadding + bottomPadding
    topPadding: 6
    bottomPadding: 6
    spacing: 2

    contentItem: ListView {
        clip: true
        model: control.contentModel
        currentIndex: control.currentIndex
        spacing: control.spacing
        orientation: ListView.Horizontal
        boundsBehavior: Flickable.StopAtBounds
        flickableDirection: Flickable.AutoFlickIfNeeded
        snapMode: ListView.SnapToItem
        highlightMoveDuration: 0
    }

    background: Rectangle {
        color: control.sectionBar ? "transparent" : Look.side

        Rectangle {
            anchors.fill: parent
            anchors.leftMargin: control.leftPadding - 2
            anchors.rightMargin: control.rightPadding - 2
            anchors.topMargin: control.topPadding - 2
            anchors.bottomMargin: control.bottomPadding - 2
            visible: control.sectionBar
            radius: Look.radius + 2
            color: Look.tabTrack
        }
    }
}
