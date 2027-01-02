pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// The viewer prompts for its own password. Unsupported display options are greyed out and keep their values.
GroupedDialog {
    id: dlg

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

    kind: "vnc"
    page: contentPage
    connectionForm: connection
    initialFocus: label
    loadForm: load
    collectForm: collect
    foldGroups: [gateways, display, advanced]
    sizeName: "VncConnectionDialog"
    minWidth: 460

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
    }

    function detect() {
        detectLater.stop();
        detectedFor = viewer.text.trim();
        if (backend)
            backend.detectVncViewers(viewer.text.trim() || ctx.form.settingsViewer);
    }

    function applyViewers(json) {
        const list = JSON.parse(json);
        const typed = viewer.editText;
        viewers = list;
        viewer.items = ["", ...list.map(v => v.program)];
        viewer.setText(typed);
        // Replacing the model resets the edit text briefly; don't probe again for the same text.
        if (typed.trim() === detectedFor)
            detectLater.stop();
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

    Connections {
        function onVncViewersReady(json) {
            dlg.applyViewers(json);
        }

        target: dlg.backend
        ignoreUnknownSignals: true
    }

    GroupedDialog.Page {
        id: contentPage

        GroupedDialog.Heading {
            title: qsTr("Connection")
            Layout.topMargin: 0
        }
        GroupedDialog.Form {
            id: connection

            EdField {
                id: label

                Kirigami.FormData.label: qsTr("Name:")
                placeholderText: dlg.ctx.isNew ? qsTr("e.g. Lab desktop") : ""
            }
            RowLayout {
                Kirigami.FormData.label: qsTr("Host:")
                Kirigami.FormData.buddyFor: host
                Layout.fillWidth: true

                EdField {
                    id: host

                    placeholderText: dlg.ctx.isNew ? qsTr("e.g. 192.168.1.30") : ""
                }
                QQC2.Label { text: qsTr("Port:") }
                GroupedDialog.PagePort {
                    id: port

                    value: 5900
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.text: qsTr("Raw TCP port (5900 + display number).")
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }
            EdCombo {
                id: viewer

                Kirigami.FormData.label: qsTr("Viewer:")
                tip: qsTr("Empty: the viewer set in Settings → Connections, else the first one found. Or type a program or path.")
                wheelEnabled: false
                onEditTextChanged: {
                    if (editText.trim() !== dlg.detectedFor)
                        detectLater.restart();
                    else
                        detectLater.stop();
                }
                GroupedDialog.PageWheel {}
            }
            QQC2.Label {
                Layout.fillWidth: true
                Layout.preferredWidth: Kirigami.Units.gridUnit * 10
                wrapMode: Text.Wrap
                opacity: 0.7
                text: dlg.viewers === null ? qsTr("Detecting viewers…") : dlg.viewerInfo ? dlg.viewerInfo.label : dlg.viewers.length === 0 && viewer.text.trim() === "" ? qsTr("No VNC viewer found.") : qsTr("Unknown viewer: display options are off; use Extra arguments.")
            }
        }

        GroupedDialog.Heading {
            title: qsTr("Organize")
        }
        GroupedDialog.Form {
            EdCombo {
                id: group

                Kirigami.FormData.label: qsTr("Folder:")
                tip: qsTr("Folder/group for the connection list. Leave empty for top level.")
                wheelEnabled: false
                GroupedDialog.PageWheel {}
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            spacing: 0

            FoldGroup {
                id: gateways

                title: qsTr("Gateway")
                fields: ({sshGateway})
                summaries: ({sshGateway: qsTr("via %1").arg(sshGateway.currentValue)})
                problems: [gatewayWarning.text !== "" ? qsTr("SSH gateway not found") : ""]

                GroupedDialog.Form {
                    GatewayField {
                        id: sshGateway

                        Kirigami.FormData.label: qsTr("SSH gateway:")
                    }
                    GroupedDialog.GatewayWarning {
                        id: gatewayWarning

                        gateway: sshGateway
                    }
                }
            }

            FoldGroup {
                id: display

                title: qsTr("Display")
                fields: ({quality, compression, colors, fullscreen, viewOnly, keepRemoteSize})
                summaries: ({
                    quality: qsTr("Quality %1").arg(quality.value),
                    compression: qsTr("Compression %1").arg(compression.value),
                    colors: colors.currentText,
                    fullscreen: qsTr("Full screen"),
                    viewOnly: qsTr("View only"),
                    keepRemoteSize: qsTr("Keep remote size")
                })

                GroupedDialog.Form {
                    QQC2.SpinBox {
                        id: quality

                        Kirigami.FormData.label: qsTr("Image quality:")
                        Layout.preferredWidth: 160
                        Layout.maximumWidth: 160
                        enabled: dlg.supports("quality")
                        from: -1
                        to: 9
                        editable: true
                        textFromValue: value => value < 0 ? qsTr("(viewer default)") : String(value)
                        valueFromText: text => /^\d$/.test(text.trim()) ? Number(text.trim()) : -1
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.text: enabled ? qsTr("JPEG quality, 0 (smallest) to 9 (best).") : qsTr("This viewer does not support it.")
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
                    }
                    QQC2.SpinBox {
                        id: compression

                        Kirigami.FormData.label: qsTr("Compression:")
                        Layout.preferredWidth: 160
                        Layout.maximumWidth: 160
                        enabled: dlg.supports("compression")
                        from: -1
                        to: 9
                        editable: true
                        textFromValue: value => value < 0 ? qsTr("(viewer default)") : String(value)
                        valueFromText: text => /^\d$/.test(text.trim()) ? Number(text.trim()) : -1
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.text: enabled ? qsTr("Compression level, 0 (fast) to 9 (smallest).") : qsTr("This viewer does not support it.")
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
                    }
                    DataCombo {
                        id: colors

                        Kirigami.FormData.label: qsTr("Colors:")
                        enabled: dlg.supports("colors")
                        // One list for every viewer (a value it does not take is left out of its command line).
                        model: [
                            {"text": qsTr("(viewer default)"), "value": ""},
                            {"text": qsTr("Full color"), "value": "full"},
                            {"text": qsTr("256 colors"), "value": "256"},
                            {"text": qsTr("64 colors"), "value": "64"},
                            {"text": qsTr("8 colors"), "value": "8"}
                        ]
                        tip: enabled ? qsTr("This viewer takes: %1.").arg(dlg.viewerInfo.colors.join(", ")) : qsTr("This viewer does not support it.")
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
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
            }

            FoldGroup {
                id: advanced

                title: qsTr("Advanced")
                fields: ({terminal, extra})
                summaries: ({terminal: terminal.currentText, extra: qsTr("Extra arguments")})

                GroupedDialog.Form {
                    TerminalCombo {
                        id: terminal

                        Kirigami.FormData.label: qsTr("Terminal:")
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
                    }
                    EdField {
                        id: extra

                        Kirigami.FormData.label: qsTr("Extra arguments:")
                        placeholderText: qsTr("e.g. -Shared")
                        tip: qsTr("Extra viewer arguments, space-separated. They come after the display options.")
                    }
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }
        }
    }

    Timer {
        id: detectLater

        interval: 400
        onTriggered: dlg.detect()
    }
}
