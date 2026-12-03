import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Add / Edit VNC connection. No password field on
// purpose — the viewer prompts in its own window.
// Display options follow the chosen viewer: one it does not take is greyed out and keeps its value.
EditorDialog {
    id: dlg

    // EditorBackend.prepare("vnc", …)
    required property var ctx
    // EditorBackend.vncViewersReady: [{program, label, kind, options, colors}]; null = still looking.
    property var viewers: null
    // The Viewer text the last detection was asked for.
    property string detectedFor: ""
    // The viewer this entry runs with: its own, else Settings', else the first one found.
    readonly property var viewerInfo: {
        if (viewers === null)
            return null;
        const wanted = viewer.text.trim() || ctx.form.settingsViewer;
        return viewers.find(v => v.program === wanted) || (wanted === "" ? viewers[0] : null) || null;
    }
    readonly property var options: viewerInfo ? viewerInfo.options : []

    function load() {
        const f = ctx.form;
        label.text = f.label;
        host.text = f.host;
        port.value = f.port;
        sshGateway.reload(ctx.gateways, f.sshGateway);
        extra.text = f.extra;
        group.items = ["", ...ctx.groups];
        group.setText(f.group);
        terminal.setValue(f.terminal);
        viewer.setText(f.viewer);
        quality.value = f.quality;
        compression.value = f.compression;
        colors.setValue(f.colors);
        fullscreen.checked = f.fullscreen;
        viewOnly.checked = f.viewOnly;
        keepRemoteSize.checked = f.keepRemoteSize;
        detect();
        label.forceActiveFocus();
    }

    function detect() {
        detectedFor = viewer.text.trim();
        if (backend)
            backend.detectVncViewers(viewer.text.trim() || ctx.form.settingsViewer);
    }

    function applyViewers(json) {
        const list = JSON.parse(json);
        const typed = viewer.text;
        viewers = list;
        viewer.items = ["", ...list.map(v => v.program)];
        viewer.setText(typed); // a new model clears the edit text
    }

    function supports(option) {
        return options.indexOf(option) >= 0;
    }

    function collect() {
        return {
            "label": label.text,
            "host": host.text,
            "port": port.value,
            "sshGateway": sshGateway.currentValue,
            "extra": extra.text,
            "group": group.text,
            "terminal": terminal.currentValue,
            "viewer": viewer.text,
            "quality": quality.value,
            "compression": compression.value,
            "colors": colors.currentValue,
            "fullscreen": fullscreen.checked,
            "viewOnly": viewOnly.checked,
            "keepRemoteSize": keepRemoteSize.checked
        };
    }

    title: ctx.title
    sizeName: "VncConnectionDialog"
    testable: true
    minWidth: 460
    Component.onCompleted: load()

    Connections {
        function onVncViewersReady(json) {
            dlg.applyViewers(json);
        }

        target: dlg.backend
        ignoreUnknownSignals: true
    }

    Kirigami.FormLayout {
        Layout.fillWidth: true

        EdField {
            id: label

            Kirigami.FormData.label: qsTr("Name:")
            placeholderText: dlg.ctx.isNew ? qsTr("e.g. Lab desktop") : ""
        }
        EdField {
            id: host

            Kirigami.FormData.label: qsTr("Host:")
            placeholderText: dlg.ctx.isNew ? qsTr("e.g. 192.168.1.30") : ""
        }
        PortSpin {
            id: port

            Kirigami.FormData.label: qsTr("Port:")
            value: 5900
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.text: qsTr("Raw TCP port (5900 + display number).")
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }
        GatewayCombo {
            id: sshGateway

            Kirigami.FormData.label: qsTr("SSH gateway:")
        }
        EdCombo {
            id: viewer

            Kirigami.FormData.label: qsTr("Viewer:")
            tip: qsTr("Empty: the viewer set in Settings → Connections, else the first one found. Or type a program or path.")
            onEditTextChanged: {
                if (text.trim() !== dlg.detectedFor)
                    detectLater.restart();
            }
        }
        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            opacity: 0.7
            text: dlg.viewers === null ? qsTr("Detecting viewers…") : dlg.viewerInfo ? dlg.viewerInfo.label : dlg.viewers.length === 0 && viewer.text.trim() === "" ? qsTr("No VNC viewer found.") : qsTr("Unknown viewer: display options are off; use Extra arguments.")
        }
        EdField {
            id: extra

            Kirigami.FormData.label: qsTr("Extra arguments:")
            placeholderText: qsTr("e.g. -Shared")
            tip: qsTr("Extra viewer arguments, space-separated. They come after the options below.")
        }
        EdCombo {
            id: group

            Kirigami.FormData.label: qsTr("Folder:")
            tip: qsTr("Folder/group for the connection list. Leave empty for top level.")
        }
        TerminalCombo {
            id: terminal

            Kirigami.FormData.label: qsTr("Terminal:")
        }

        Kirigami.Separator {
            Kirigami.FormData.isSection: true
            Kirigami.FormData.label: qsTr("Display")
        }
        QQC2.SpinBox {
            id: quality

            Kirigami.FormData.label: qsTr("Image quality:")
            enabled: dlg.supports("quality")
            from: -1
            to: 9
            editable: true
            textFromValue: value => value < 0 ? qsTr("(viewer default)") : String(value)
            valueFromText: text => /^\d$/.test(text.trim()) ? Number(text.trim()) : -1
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.text: enabled ? qsTr("JPEG quality, 0 (smallest) to 9 (best).") : qsTr("This viewer does not support it.")
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }
        QQC2.SpinBox {
            id: compression

            Kirigami.FormData.label: qsTr("Compression:")
            enabled: dlg.supports("compression")
            from: -1
            to: 9
            editable: true
            textFromValue: value => value < 0 ? qsTr("(viewer default)") : String(value)
            valueFromText: text => /^\d$/.test(text.trim()) ? Number(text.trim()) : -1
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.text: enabled ? qsTr("Compression level, 0 (fast) to 9 (smallest).") : qsTr("This viewer does not support it.")
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }
        DataCombo {
            id: colors

            readonly property var all: [
                {
                    "text": qsTr("(viewer default)"),
                    "value": ""
                },
                {
                    "text": qsTr("Full colour"),
                    "value": "full"
                },
                {
                    "text": qsTr("256 colours"),
                    "value": "256"
                },
                {
                    "text": qsTr("64 colours"),
                    "value": "64"
                },
                {
                    "text": qsTr("8 colours"),
                    "value": "8"
                }
            ]

            Kirigami.FormData.label: qsTr("Colours:")
            enabled: dlg.supports("colors")
            // One list for every viewer (a value it does not take is left out of its command line).
            model: all
            tip: enabled ? qsTr("This viewer takes: %1.").arg(dlg.viewerInfo.colors.join(", ")) : qsTr("This viewer does not support it.")
        }
        EdCheck {
            id: fullscreen

            text: qsTr("Full screen")
            enabled: dlg.supports("fullscreen")
            tip: enabled ? "" : qsTr("This viewer does not support it.")
        }
        EdCheck {
            id: viewOnly

            text: qsTr("View only")
            enabled: dlg.supports("viewOnly")
            tip: enabled ? qsTr("Send no keyboard or mouse input.") : qsTr("This viewer does not support it.")
        }
        EdCheck {
            id: keepRemoteSize

            text: qsTr("Keep the remote desktop size")
            enabled: dlg.supports("keepRemoteSize")
            tip: enabled ? qsTr("Do not resize the server's desktop to the window.") : qsTr("This viewer does not support it.")
        }
    }

    Timer {
        id: detectLater

        interval: 400
        onTriggered: dlg.detect()
    }
}
