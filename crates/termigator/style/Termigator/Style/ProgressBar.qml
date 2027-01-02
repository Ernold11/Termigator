import QtQuick
import QtQuick.Templates as T
import Termigator.Look

T.ProgressBar {
    id: control

    implicitWidth: 200
    implicitHeight: 6

    contentItem: Item {
        clip: true

        Rectangle {
            id: bar

            readonly property real part: control.indeterminate ? 0.3 : control.position
            property real run: 0

            width: parent.width * part
            height: parent.height
            radius: height / 2
            x: control.indeterminate ? parent.width * run - width : control.mirrored ? parent.width - width : 0
            color: Look.accent

            NumberAnimation on run {
                running: control.indeterminate && control.visible
                from: 0
                to: 1.3
                duration: 1400
                loops: Animation.Infinite
            }
        }
    }

    background: Rectangle {
        radius: height / 2
        color: Look.press
    }
}
