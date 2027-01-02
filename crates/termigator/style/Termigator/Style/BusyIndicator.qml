import QtQuick
import QtQuick.Templates as T
import Termigator.Look

// A turning arc in the accent on a faint ring. It turns with animations off too, like the
// progress bar: it says that something is going on.
T.BusyIndicator {
    id: control

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    padding: 4

    contentItem: Item {
        implicitWidth: 32
        implicitHeight: 32
        visible: control.running

        Canvas {
            id: ring

            readonly property color ink: Look.readableAccent(Look.accent, Look.side)
            readonly property color track: Look.press

            anchors.centerIn: parent
            width: Math.min(parent.width, parent.height)
            height: width
            onInkChanged: requestPaint()
            onTrackChanged: requestPaint()
            onPaint: {
                const ctx = getContext("2d");
                const middle = width / 2;
                ctx.reset();
                ctx.lineWidth = 3;
                ctx.lineCap = "round";
                ctx.strokeStyle = track;
                ctx.beginPath();
                ctx.arc(middle, middle, middle - 2, 0, 2 * Math.PI);
                ctx.stroke();
                ctx.strokeStyle = ink;
                ctx.beginPath();
                ctx.arc(middle, middle, middle - 2, -Math.PI / 2, Math.PI / 6);
                ctx.stroke();
            }

            RotationAnimator on rotation {
                running: control.running && control.visible
                from: 0
                to: 360
                duration: 1000
                loops: Animation.Infinite
            }
        }
    }
}
