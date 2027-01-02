import QtQuick
import QtQuick.Templates as T

// No line: the lists stand on the window's own colour.
T.Frame {
    implicitWidth: contentWidth + leftPadding + rightPadding
    implicitHeight: contentHeight + topPadding + bottomPadding
    padding: 1
    background: Item {}
}
