import QtQuick

// "Embedded in Termigator" / "External window (launch.template)" — the entry's `terminal`.
// Hidden on Windows and macOS, which have no external terminal (the entry opens embedded there).
DataCombo {
    visible: Qt.platform.os === "linux"
    model: [
        {
            "text": qsTr("Embedded in Termigator"),
            "value": "embedded"
        },
        {
            "text": qsTr("External window (launch.template)"),
            "value": "external"
        }
    ]
}
