import QtQuick
import QtQuick.Window

// Windows: the detected local shells (local_shell.rs); a value typed into config.yaml by hand
// stays selectable as itself.
PrefCombo {
    // Detected once the control has its window, not on every draft change.
    readonly property var shells: Qt.platform.os === "windows" && prefsWindow ? JSON.parse(prefsWindow.controller.localShells()) : []

    function choices() {
        const out = [{
                "text": qsTr("Automatic (WSL, else Command Prompt)"),
                "value": ""
            }];
        for (const s of shells)
            out.push({
                "text": s.available ? s.label : qsTr("%1 (not installed)").arg(s.label),
                "value": s.id
            });
        if (current !== "" && current !== "auto" && !out.some(o => o.value === current))
            out.push({
                "text": current,
                "value": current
            });
        return out;
    }

    key: "shell"
    visible: Qt.platform.os === "windows"
    model: choices()
    // A new list (a hand-typed value appeared or went) resets the index: select again.
    onModelChanged: Qt.callLater(sync)
}
