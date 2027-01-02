import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator

PrefPage {
    title: qsTr("Connections")

    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Timeouts")
    }
    PrefCheck {
        id: keepalive

        key: "ssh_keepalive"
        text: qsTr("Detect a silently dead SSH connection")
    }
    PrefSpin {
        key: "ssh_keepalive_seconds"
        from: 3
        to: 300
        suffix: qsTr(" s")
        enabled: keepalive.checked
        Layout.maximumWidth: 160
        tip: qsTr("How long a silent connection (cable pulled, laptop suspended, a firewall\nthat eats the flow) can go unanswered before the tab shows “Session stopped”.")
        Kirigami.FormData.label: qsTr("Give up after:")
    }
    PrefSpin {
        key: "probe_timeout"
        from: 1
        to: 60
        suffix: qsTr(" s")
        Layout.maximumWidth: 160
        tip: qsTr("How long Test connection waits for DNS, ping and the TCP connect.")
        Kirigami.FormData.label: qsTr("Test connection waits:")
    }
    PrefCheck {
        id: hostAvailability

        key: "host_status_poll"
        text: qsTr("Check host availability while the Hosts panel is open")
    }
    PrefSpin {
        key: "host_status_interval"
        from: 60
        to: 3600
        suffix: qsTr(" s")
        enabled: hostAvailability.checked
        Layout.maximumWidth: 160
        Kirigami.FormData.label: qsTr("Check availability every:")
    }
    PrefHint {
        text: qsTr("Checks up to 64 listed hosts by opening and closing their TCP ports. No login is attempted. Hosts behind a gateway and hosts with custom connection arguments are skipped. The server may log the connection.")
    }
    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Programs")
    }
    PrefCombo {
        key: "rdp_resolution"
        freeText: true
        model: ["pane", "screen", "fullscreen", "1920x1080", "2560x1440", "1600x900", "1366x768", "1280x720"]
        placeholder: qsTr("client default")
        Kirigami.FormData.label: qsTr("RDP window size:")
    }
    PrefHint {
        text: qsTr("pane: the pane the tab opens in · screen: the whole screen · fullscreen: full screen · or WIDTHxHEIGHT, e.g. 1920x1080. A host's own size (its RDP editor) wins.") + (Qt.platform.os === "windows" ? " " + qsTr("An RDP tab then follows its pane.") : "")
    }
    PrefField {
        id: rdpClient

        key: "rdp_client"
        visible: Qt.platform.os !== "windows" // Windows always opens RDP with mstsc
        placeholderText: qsTr("automatic")
        Kirigami.FormData.label: qsTr("RDP client:")
    }
    PrefHint {
        visible: rdpClient.visible
        text: Qt.platform.os === "osx" ? qsTr("Empty: the first found of sdl-freerdp, xfreerdp.") : qsTr("Empty: the first found of xfreerdp3, xfreerdp, wlfreerdp.")
    }
    PrefCombo {
        id: vncClient

        // [{program, label, …}] from EditorBackend.detectVncViewers; null while it looks.
        property var viewers: null

        key: "vnc_client"
        freeText: true
        model: (viewers || []).map(v => v.program)
        placeholder: qsTr("automatic")
        Kirigami.FormData.label: qsTr("VNC viewer:")
        Component.onCompleted: vncBackend.detectVncViewers("")
    }
    PrefHint {
        text: vncClient.viewers === null ? qsTr("Looking for VNC viewers…") : vncClient.viewers.length === 0 ? qsTr("No VNC viewer found: install TigerVNC, or type the program's path.") : qsTr("Empty: the first found — %1. A host's own viewer (its VNC editor) wins.").arg(vncClient.viewers[0].label)
    }
    EditorBackend {
        id: vncBackend

        onVncViewersReady: json => vncClient.viewers = JSON.parse(json)
    }
    PrefField {
        key: "editor"
        placeholderText: Qt.platform.os === "windows" ? qsTr("the default application") : qsTr("the desktop's default application")
        Kirigami.FormData.label: qsTr("Editor for remote files:")
    }
    PrefHint {
        text: qsTr("Files panel → Edit opens the downloaded copy here; every save is uploaded back. Any command works, e.g. %1.").arg(Qt.platform.os === "windows" ? "notepad, code --wait" : "kate, code --wait")
    }
}
