import QtQuick
import QtQuick.Controls as QQC2

// Smoke-only check (tests/smoke.rs): on a Polish system the standard buttons and key names stay
// English. Runs after the QML modules (and the translations they load) are in.
Item {
    id: check

    required property var shell

    QQC2.DialogButtonBox {
        id: buttons

        standardButtons: QQC2.DialogButtonBox.Yes | QQC2.DialogButtonBox.Cancel | QQC2.DialogButtonBox.RestoreDefaults
    }

    Shortcut {
        id: keys

        sequence: "Ctrl+Shift+Left"
    }

    Timer {
        interval: 1500
        running: true
        onTriggered: {
            const text = b => buttons.standardButton(b).text.replace("&", "");
            console.log("termigator smoke: locale " + Qt.locale().name + " texts " + [text(QQC2.DialogButtonBox.Yes), text(QQC2.DialogButtonBox.Cancel), text(QQC2.DialogButtonBox.RestoreDefaults), keys.nativeText].join(", "));
            Qt.exit(0);
        }
    }
}
