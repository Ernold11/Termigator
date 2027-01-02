import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// Smoke-only check (tests/theme_smoke.rs): the busy ring stands out from the window. Saves it to
// TERMIGATOR_SMOKE_TEST's file and prints how many of its pixels have a contrast of 3:1 or more.
Item {
    id: check

    required property var shell
    property var shot: null

    function luminance(r: real, g: real, b: real): real {
        const lin = v => v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
        return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
    }

    parent: shell.contentItem
    anchors.fill: parent
    z: 100

    Rectangle {
        id: field

        color: Kirigami.Theme.backgroundColor
        width: ring.width
        height: ring.height

        QQC2.BusyIndicator {
            id: ring

            running: true
        }
    }

    Canvas {
        id: reader

        property string url: ""

        width: field.width
        height: field.height
        opacity: 0.01
        onImageLoaded: requestPaint()
        onPaint: {
            if (url === "" || !isImageLoaded(url))
                return;
            const ctx = getContext("2d");
            ctx.drawImage(url, 0, 0, width, height);
            const back = check.luminance(field.color.r, field.color.g, field.color.b);
            const data = ctx.getImageData(0, 0, width, height).data;
            let seen = 0;
            for (let p = 0; p < data.length; p += 4) {
                const l = check.luminance(data[p] / 255, data[p + 1] / 255, data[p + 2] / 255);
                if ((Math.max(l, back) + 0.05) / (Math.min(l, back) + 0.05) >= 3)
                    seen++;
            }
            console.log("termigator smoke: busy " + seen);
            Qt.exit(0);
        }
    }

    Timer {
        interval: 1000
        running: true
        onTriggered: field.grabToImage(r => {
            r.saveToFile(check.shell.controller.smokeTestShot);
            check.shot = r; // its url lives as long as the result
            reader.url = r.url;
            reader.loadImage(r.url);
            reader.requestPaint(); // a grab can be loaded at once, without the signal
        })
    }

    Timer {
        interval: 20000
        running: true
        onTriggered: Qt.exit(4)
    }
}
