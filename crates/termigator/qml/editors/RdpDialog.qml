pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

GroupedDialog {
    id: dlg

    // mstsc takes no extra arguments, but keep the row if there are saved ones to clear.
    property bool showAdvanced: true

    kind: "rdp"
    page: contentPage
    connectionForm: connection
    initialFocus: label
    loadForm: load
    collectForm: collect
    foldGroups: [display, redirection, gateways, advanced]
    sizeName: "RdpConnectionDialog"
    minWidth: 480

    function load() {
        const f = ctx.form;
        showAdvanced = !windows || String(f.extra || "") !== "";
        label.text = f.label;
        host.text = f.host;
        userEdit.text = f.user;
        passwordEdit.text = f.password;
        domainEdit.text = f.domain;
        port.value = f.port;
        sshGateway.reload(ctx.gateways, f.sshGateway);
        group.items = ["", ...ctx.groups];
        group.setText(f.group);
        terminal.setValue(f.terminal);
        resolution.setText(f.resolution);
        fullscreen.checked = f.fullscreen;
        multimon.checked = f.multimon;
        inTab.checked = f.inTab;
        dynamicRes.checked = f.dynamicRes;
        clipboard.checked = f.clipboard;
        sound.checked = f.sound;
        microphone.checked = f.microphone;
        homeDrive.checked = f.homeDrive;
        folders.text = f.folders;
        gateway.text = f.gateway;
        gwUser.text = f.gwUser;
        gwDomain.text = f.gwDomain;
        extra.text = f.extra;
        picker.reload(ctx.credentials, f.credential);
        picker.remember();
    }

    function collect() {
        return {
            "label": label.text,
            "host": host.text,
            "user": userEdit.text,
            "password": passwordEdit.text,
            "forgetPassword": forget.visible && forget.checked,
            "credential": picker.name,
            "domain": domainEdit.text,
            "port": port.value,
            "sshGateway": sshGateway.currentValue,
            "group": group.text,
            "terminal": terminal.currentValue,
            "resolution": resolution.text,
            "fullscreen": fullscreen.checked,
            "multimon": multimon.checked,
            "inTab": inTab.checked,
            "dynamicRes": dynamicRes.checked,
            "clipboard": clipboard.checked,
            "sound": sound.checked,
            "microphone": microphone.checked,
            "homeDrive": homeDrive.checked,
            "folders": folders.text,
            "gateway": gateway.text,
            "gwUser": gwUser.text,
            "gwDomain": gwDomain.text,
            "extra": extra.text
        };
    }

    CredentialSync {
        id: picker

        combo: credential
        user: userEdit
        password: passwordEdit
        domain: domainEdit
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
                placeholderText: dlg.ctx.isNew ? qsTr("e.g. Windows jump box") : ""
            }
            RowLayout {
                Kirigami.FormData.label: qsTr("Host:")
                Kirigami.FormData.buddyFor: host
                Layout.fillWidth: true

                EdField {
                    id: host

                    placeholderText: dlg.ctx.isNew ? qsTr("e.g. 192.168.1.20") : ""
                }
                QQC2.Label { text: qsTr("Port:") }
                GroupedDialog.PagePort {
                    id: port

                    value: 3389
                }
            }
            EdField {
                id: userEdit

                Kirigami.FormData.label: qsTr("User:")
                placeholderText: dlg.ctx.isNew ? qsTr("e.g. Administrator") : ""
            }
        }

        GroupedDialog.Heading {
            title: qsTr("Sign-in")
        }
        GroupedDialog.Form {
            DataCombo {
                id: credential

                Kirigami.FormData.label: qsTr("Credential:")
                tip: qsTr("Tools → Credentials… — one login shared by many entries.")
                wheelEnabled: false
                onCurrentIndexChanged: if (dlg.ready)
                    picker.sync()
                GroupedDialog.PageWheel {}
            }
            EdField {
                id: passwordEdit

                Kirigami.FormData.label: qsTr("Password:")
                echoMode: TextInput.Password
                placeholderText: picker.shared ? qsTr("from credential “%1”").arg(picker.name) : dlg.ctx.form.passwordSealed ? qsTr("saved (encrypted) — leave empty to keep") : qsTr("optional")
                tip: qsTr("Saved in session.yaml — in plain text unless a master password is set\n(Tools → Master password…), then encrypted.")
            }
            GroupedDialog.FieldWarning {
                objectName: "plainPassword"
                visible: passwordEdit.text !== "" && !dlg.vaultOn && !picker.shared
                text: qsTr("Saved as plain text. Set a master password (Tools → Master password…) to encrypt saved passwords.")
            }
            EdCheck {
                id: forget

                visible: dlg.ctx.form.passwordSealed && !picker.shared
                text: qsTr("Remove the saved (encrypted) password")
            }
            EdField {
                id: domainEdit

                Kirigami.FormData.label: qsTr("Domain:")
                placeholderText: qsTr("optional")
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
                id: display

                title: qsTr("Display")
                fields: dlg.windows ? ({resolution, fullscreen, multimon, inTab, dynamicRes}) : ({resolution, fullscreen, multimon, dynamicRes})
                summaries: ({
                    resolution: resolution.text,
                    fullscreen: qsTr("Full screen"),
                    multimon: qsTr("All monitors"),
                    inTab: qsTr("Own window"),
                    dynamicRes: qsTr("Fixed desktop size")
                })

                GroupedDialog.Form {
                    EdCombo {
                        id: resolution

                        Kirigami.FormData.label: qsTr("Resolution:")
                        items: ["", "1280x720", "1366x768", "1600x900", "1920x1080", "2560x1440"]
                        enabled: !fullscreen.checked
                        tip: qsTr("WIDTHxHEIGHT, e.g. 1920x1080. Leave empty to use the size set in Settings → Connections (by default the screen the window is on).")
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
                    }
                    EdCheck {
                        id: fullscreen

                        text: qsTr("Full screen")
                    }
                    EdCheck {
                        id: multimon

                        text: qsTr("Use all monitors")
                    }
                    EdCheck {
                        id: inTab

                        // Elsewhere RDP always opens in the FreeRDP client's own window.
                        visible: dlg.windows
                        text: qsTr("Open in a tab")
                        tip: qsTr("Off: the session opens in its own Remote Desktop Connection window (mstsc). Full screen, all monitors and shared drives always do.")
                    }
                    EdCheck {
                        id: dynamicRes

                        text: qsTr("Resize the desktop with the window")
                        tip: qsTr("+dynamic-resolution — the remote desktop follows the window size (not in full screen).")
                    }
                }
            }

            FoldGroup {
                id: redirection

                readonly property int folderCount: folders.text.split(/[\r\n]/).filter(line => line.trim() !== "").length
                title: qsTr("Redirection")
                fields: ({clipboard, sound, microphone, homeDrive, folders})
                summaries: ({
                    clipboard: qsTr("Clipboard off"),
                    sound: qsTr("Sound"),
                    microphone: qsTr("Microphone"),
                    homeDrive: qsTr("Home folder"),
                    folders: folderCount === 1 ? qsTr("1 shared folder") : qsTr("%1 shared folders").arg(folderCount)
                })

                GroupedDialog.Form {
                    EdCheck {
                        id: clipboard

                        text: qsTr("Clipboard")
                    }
                    EdCheck {
                        id: sound

                        text: qsTr("Sound")
                    }
                    EdCheck {
                        id: microphone

                        text: qsTr("Microphone")
                    }
                    EdCheck {
                        id: homeDrive

                        text: qsTr("Home folder as a drive")
                    }
                    EdArea {
                        id: folders

                        Kirigami.FormData.label: qsTr("Shared folders:")
                        lines: 4
                        placeholderText: dlg.windows ? qsTr("One local folder per line, shared as a drive, e.g.\nC:\\Users\\me\\Downloads") : qsTr("One local folder per line, shared as a drive, e.g.\n~/Downloads")
                    }
                }
            }

            FoldGroup {
                id: gateways

                title: qsTr("Gateway")
                fields: ({sshGateway, gateway, gwUser, gwDomain})
                summaries: ({sshGateway: qsTr("via %1").arg(sshGateway.currentValue), gateway: gateway.text, gwUser: qsTr("Gateway user"), gwDomain: qsTr("Gateway domain")})
                problems: [gatewayWarning.text !== "" ? qsTr("SSH gateway not found") : "", gatewayUnsupported.text !== "" ? qsTr("SSH gateway not supported") : ""]

                GroupedDialog.Form {
                    GatewayField {
                        id: sshGateway

                        Kirigami.FormData.label: qsTr("SSH gateway:")
                    }
                    GroupedDialog.GatewayWarning {
                        id: gatewayWarning

                        gateway: sshGateway
                    }
                    GroupedDialog.FieldWarning {
                        id: gatewayUnsupported

                        text: dlg.windows && sshGateway.currentValue !== "" && !sshGateway.missing ? qsTr("RDP through an SSH gateway does not work on Windows yet. Clear this field to connect.") : ""
                    }
                    EdField {
                        id: gateway

                        Kirigami.FormData.label: qsTr("RD Gateway:")
                        placeholderText: qsTr("gateway.example.com[:443] — empty = direct")
                    }
                    EdField {
                        id: gwUser

                        Kirigami.FormData.label: qsTr("Gateway user:")
                        placeholderText: qsTr("(empty = same login as the desktop)")
                    }
                    EdField {
                        id: gwDomain

                        Kirigami.FormData.label: qsTr("Gateway domain:")
                    }
                }
            }

            FoldGroup {
                id: advanced

                title: qsTr("Advanced")
                fields: ({terminal, extra})
                summaries: ({terminal: terminal.currentText, extra: qsTr("Extra arguments")})
                problems: [extraWarning.text !== "" ? qsTr("Extra arguments not supported") : ""]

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
                        visible: dlg.showAdvanced
                        // The certificate flag differs by version — FreeRDP 3: /cert:ignore, 2.x: /cert-ignore.
                        placeholderText: dlg.windows ? "" : qsTr("e.g. +clipboard /sound /cert:ignore (FreeRDP 2: /cert-ignore)")
                        tip: dlg.windows ? "" : qsTr("Extra xfreerdp arguments, space-separated.")
                    }
                    GroupedDialog.FieldWarning {
                        id: extraWarning

                        text: dlg.windows && extra.text.trim() !== "" ? qsTr("Windows opens RDP with mstsc, which takes no extra arguments. Clear this field to connect.") : ""
                    }
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }
        }
    }
}
