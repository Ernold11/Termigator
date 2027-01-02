import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.qqc2desktopstyle.private as StylePrivate
import Termigator.Look

// One column header painted by the widget style (QStyle CE_Header), like QHeaderView and
// org.kde.desktop's own HorizontalHeaderView: section background and separators, left-aligned
// text, the sort arrow at the section's right edge. Children (a MouseArea, a ColumnGrip) go on top.
Item {
    id: cell

    property string text: ""
    property bool alignRight: false
    property real leftInset: 0
    property real rightInset: 0
    // 0: not the sort column, 1: ascending, 2: descending.
    property int sortState: 0
    // "beginning", "middle", "end" or "only": how the style joins it to its neighbours.
    property string position: "middle"
    // The section is painted this far past the cell's left / right edge: the outer sections cover
    // the view's margins, so the header runs from frame to frame as a QHeaderView does.
    property real extendLeft: 0
    property real extendRight: 0
    // Without the Breeze widget style the section is the system's own (Windows 11 puts the arrow
    // above the text), so the arrow is drawn here.
    readonly property bool ownArrow: Qt.platform.os === "windows" && section.styleName.toLowerCase() !== "breeze"

    implicitWidth: Look.styled ? label.implicitWidth : section.implicitWidth
    implicitHeight: Look.styled ? label.implicitHeight + 8 : section.implicitHeight
    // Not fillHeight: a row with a filling cell fills its column too and takes the list's room.
    Layout.preferredHeight: implicitHeight

    StylePrivate.StyleItem {
        id: section

        anchors.fill: parent
        anchors.leftMargin: -cell.extendLeft
        anchors.rightMargin: -cell.extendRight
        visible: !Look.styled
        text: cell.text
        elementType: "header"
        // Ascending shows the down-pointing arrow, as QHeaderView does; StyleItem's "up"
        // control paints that one.
        activeControl: cell.ownArrow ? "" : cell.sortState === 1 ? "up" : (cell.sortState === 2 ? "down" : "")
        properties: {
            "headerpos": cell.position,
            "textalignment": Text.AlignVCenter | Text.AlignLeft,
            "orientation": Qt.Horizontal
        }
    }

    QQC2.Label {
        id: label

        anchors.fill: parent
        visible: Look.styled
        leftPadding: cell.leftInset + (cell.alignRight && sortArrow.visible ? sortArrow.width : 0)
        rightPadding: cell.rightInset + (!cell.alignRight && sortArrow.visible ? sortArrow.width + 4 : 0)
        horizontalAlignment: cell.alignRight ? Text.AlignRight : Text.AlignLeft
        verticalAlignment: Text.AlignVCenter
        text: cell.text
        elide: Text.ElideRight
        color: Look.heading
    }

    Kirigami.Icon {
        id: sortArrow

        x: cell.alignRight ? cell.leftInset : cell.width - width - cell.rightInset - 4
        anchors.verticalCenter: parent.verticalCenter
        width: 12
        height: width
        visible: Look.styled && cell.sortState !== 0
        source: cell.sortState === 1 ? "arrow-down" : "arrow-up"
    }

    Kirigami.Icon {
        anchors.right: parent.right
        anchors.rightMargin: Kirigami.Units.smallSpacing
        anchors.verticalCenter: parent.verticalCenter
        width: Kirigami.Units.iconSizes.small
        height: width
        visible: !Look.styled && cell.ownArrow && cell.sortState !== 0
        source: cell.sortState === 1 ? "arrow-down" : "arrow-up"
    }
}
