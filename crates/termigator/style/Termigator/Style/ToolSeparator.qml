import QtQuick
import QtQuick.Templates as T
import Termigator.Look

T.ToolSeparator {
    id: control

    implicitWidth: vertical ? 13 : 20
    implicitHeight: vertical ? 20 : 13

    contentItem: Item {
        Rectangle {
            anchors.centerIn: parent
            width: control.vertical ? 1 : parent.width
            height: control.vertical ? 18 : 1
            color: Look.line
        }
    }
}
