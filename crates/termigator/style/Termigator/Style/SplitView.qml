pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import Termigator.Look

T.SplitView {
    id: control

    handle: Rectangle {
        implicitWidth: control.orientation === Qt.Horizontal ? 5 : control.width
        implicitHeight: control.orientation === Qt.Horizontal ? control.height : 5
        color: T.SplitHandle.pressed || T.SplitHandle.hovered ? Look.accent : Look.dark ? Qt.darker(Look.side, 1.35) : Look.line
    }
}
