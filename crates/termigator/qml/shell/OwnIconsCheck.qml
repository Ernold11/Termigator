import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import Termigator.Look

// Smoke-only check (tests/theme_smoke.rs): our own icons (style/icons, in the binary) are found by
// name and drawn in the text's colour in the running style. Saves the row to TERMIGATOR_SMOKE_TEST's
// file and prints how many pixels of each icon stand out from the window.
Item {
    id: check

    required property var shell
    property var shot: null
    readonly property var names: ["tg-split", "tg-panel-left", "tg-panel-right", "tg-commander", "tg-tunnel", "tg-multiexec", "tg-unplugged"]

    function isMain(button: var): bool {
        return button.primary;
    }

    parent: shell.contentItem
    anchors.fill: parent
    z: 100

    Rectangle {
        id: row

        color: Kirigami.Theme.backgroundColor
        width: buttons.width
        height: buttons.height

        Row {
            id: buttons

            Repeater {
                model: check.names

                QQC2.ToolButton {
                    required property string modelData

                    icon.name: Look.ownIcon(modelData)
                    display: QQC2.AbstractButton.IconOnly
                }
            }
        }
    }

    Text {
        id: probeText
    }
    QQC2.DialogButtonBox {
        id: box

        visible: false

        QQC2.Button {
            text: "OK"
            QQC2.DialogButtonBox.buttonRole: QQC2.DialogButtonBox.AcceptRole
        }
        QQC2.Button {
            text: "Cancel"
            QQC2.DialogButtonBox.buttonRole: QQC2.DialogButtonBox.RejectRole
        }
    }

    Canvas {
        id: reader

        property string url: ""

        width: row.width
        height: row.height
        opacity: 0.01
        onImageLoaded: requestPaint()
        onPaint: {
            if (url === "" || !isImageLoaded(url))
                return;
            const ctx = getContext("2d");
            ctx.drawImage(url, 0, 0, width, height);
            const text = Kirigami.Theme.textColor;
            for (let i = 0; i < check.names.length; i++) {
                const button = buttons.children[i];
                const data = ctx.getImageData(button.x, 0, button.width, height).data;
                let drawn = 0;
                for (let p = 0; p < data.length; p += 4)
                    if (Math.abs(data[p] - text.r * 255) + Math.abs(data[p + 1] - text.g * 255) + Math.abs(data[p + 2] - text.b * 255) < 90)
                        drawn++;
                console.log("termigator smoke: icon " + check.names[i] + " " + drawn);
            }
            Qt.exit(0);
        }
    }

    Timer {
        interval: 1500
        running: true
        onTriggered: {
            const file = check.shell.controller.smokeTestShot;
            console.log("termigator smoke: style " + Kirigami.Settings.style);
            if (Look.styled)
                console.log("termigator smoke: text " + (probeText.renderType === Text.NativeRendering ? "native" : "blurred") + ", main " + [0, 1].filter(i => check.isMain(box.itemAt(i))).map(i => ["OK", "Cancel"][i]));
            row.grabToImage(r => {
                r.saveToFile(file);
                check.shot = r; // its url lives as long as the result
                reader.url = r.url;
                reader.loadImage(r.url);
                reader.requestPaint(); // a grab can be loaded at once, without the signal
            });
        }
    }

    Timer {
        interval: 20000
        running: true
        onTriggered: Qt.exit(4)
    }
}
