import QtQuick
import QtQuick.Templates as T
import Termigator.Look

T.MenuSeparator {
    implicitWidth: 100
    implicitHeight: visible ? 11 : 0

    contentItem: Item {
        Rectangle {
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width
            height: 1
            color: Look.line
        }
    }
}
