import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// Smoke-only check (tests/theme_smoke.rs): a chosen radio button and a ticked checkbox are filled
// with the selection colour. Prints the share of such pixels in each indicator.
Item {
    id: check

    required property var shell
    readonly property var controls: [radio, box]
    property int next: 0

    anchors.fill: parent

    Rectangle {
        anchors.fill: parent
        color: Kirigami.Theme.backgroundColor
    }

    QQC2.RadioButton {
        id: radio

        checked: true
        text: "radio"
    }

    QQC2.CheckBox {
        id: box

        y: 60
        checked: true
        text: "checkbox"
    }

    Canvas {
        id: canvas

        property string url

        y: 120
        width: 40
        height: 40
        onImageLoaded: requestPaint()
        onPaint: {
            if (url === "" || !isImageLoaded(url))
                return;
            const ctx = getContext("2d"), want = Kirigami.Theme.highlightColor;
            ctx.clearRect(0, 0, width, height);
            ctx.drawImage(url, 0, 0);
            const px = ctx.getImageData(0, 0, width, height).data;
            let seen = 0, filled = 0;
            for (let i = 0; i < px.length; i += 4) {
                if (px[i + 3] < 128)
                    continue;
                ++seen;
                if (Math.abs(px[i] - want.r * 255) + Math.abs(px[i + 1] - want.g * 255) + Math.abs(px[i + 2] - want.b * 255) < 30)
                    ++filled;
            }
            console.log("termigator smoke: " + check.controls[check.next].text + " filled " + Math.round(100 * filled / Math.max(1, seen)) + "% of " + seen);
            url = "";
            if (++check.next === check.controls.length)
                Qt.exit(0);
            else
                check.grab();
        }
    }

    function grab() {
        controls[next].indicator.grabToImage(result => {
            check.shot = result;
            canvas.url = result.url;
            canvas.loadImage(result.url);
            canvas.requestPaint(); // a grab can be loaded at once, without the signal
        });
    }

    property var shot: null

    Timer {
        interval: 1500
        running: true
        onTriggered: check.grab()
    }

    Timer {
        interval: 30000
        running: true
        onTriggered: Qt.exit(4)
    }
}
