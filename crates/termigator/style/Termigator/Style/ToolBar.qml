import QtQuick
import QtQuick.Templates as T
import Termigator.Look

T.ToolBar {
    id: control

    readonly property bool foot: position === T.ToolBar.Footer

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    horizontalPadding: 10
    verticalPadding: foot ? 5 : 9

    background: Rectangle {
        color: control.foot ? Look.side : Look.bar

        Rectangle {
            width: parent.width
            height: 1
            y: control.foot ? 0 : parent.height - 1
            color: Look.line
        }
    }
}
