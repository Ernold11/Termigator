import QtQuick
import Termigator.Look

// What a menu, a list of choices or a small popup lies on.
Rectangle {
    radius: Look.windows ? 8 : 10
    color: Look.popup
    border.width: 1
    border.color: Qt.alpha(Look.text, 0.2)
}
