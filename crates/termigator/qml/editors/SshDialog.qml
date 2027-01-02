pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import QtCore
import org.kde.kirigami as Kirigami
import Termigator.Look

GroupedDialog {
    id: dlg

    property bool moshAtOpen: false
    // The main window (VaultHost for the jump host key); `var`, as a QWindow has no vaultHost.
    readonly property var shellWindow: transientParent

    kind: "ssh"
    page: contentPage
    connectionForm: connection
    initialFocus: label
    loadForm: load
    collectForm: collect
    foldGroups: [network, forwarding, session, appearance, advanced]
    sizeName: "ConnectionDialog"
    minWidth: 620

    function load() {
        const f = ctx.form;
        moshAtOpen = f.useMosh === true;
        label.text = f.label;
        host.text = f.host;
        userEdit.text = f.user;
        passwordEdit.text = f.password;
        identity.text = f.identityFile;
        port.value = f.port;
        extra.text = f.extra;
        terminal.setValue(f.terminal);
        group.items = ["", ...ctx.groups];
        group.setText(f.group);
        tags.text = f.tags;
        environment.categories = ctx.environments || [];
        environment.reload(f.environment || "");
        useMosh.checked = f.useMosh;
        autoReconnect.checked = f.autoReconnect;
        proxyJump.text = f.proxyJump;
        jumpKey.text = f.jumpIdentityFile || "";
        forwardAgent.checked = f.forwardAgent;
        x11.setValue(f.x11);
        localFwd.text = f.localFwd;
        remoteFwd.text = f.remoteFwd;
        dynamic.text = f.dynamic;
        remoteCmd.text = f.remoteCmd;
        strictHost.setValue(f.strictHost);
        filesOnly.checked = f.filesOnly;
        compression.checked = f.compression;
        requestTty.checked = f.requestTty;
        keepalive.setValue(f.keepalive);
        locale.text = f.locale;
        fontFamily.setText(f.fontFamily);
        fontSize.value = f.fontSize;
        colorScheme.text = f.colorScheme;
        startup.text = f.startup;
        filesSwitch.text = f.filesSwitch || "";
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
            "identityFile": identity.text,
            "port": port.value,
            "extra": extra.text,
            "terminal": terminal.currentValue,
            "group": group.text,
            "tags": tags.text,
            "environment": environment.currentValue,
            "useMosh": useMosh.checked,
            "autoReconnect": autoReconnect.checked,
            "proxyJump": proxyJump.text,
            "jumpIdentityFile": jumpKey.text.trim(),
            "forwardAgent": forwardAgent.checked,
            "x11": x11.currentValue,
            "localFwd": localFwd.text,
            "remoteFwd": remoteFwd.text,
            "dynamic": dynamic.text,
            "remoteCmd": remoteCmd.text,
            "strictHost": strictHost.currentValue,
            "filesOnly": filesOnly.checked,
            "compression": compression.checked,
            "requestTty": requestTty.checked,
            "keepalive": keepalive.currentValue,
            "locale": locale.text,
            "fontFamily": fontFamily.text,
            "fontSize": fontSize.value,
            "colorScheme": colorScheme.text,
            "startup": startup.text,
            "filesSwitch": filesSwitch.text.trim()
        };
    }

    function forwardCount(text: string): int {
        return text.split(/[\r\n]/).filter(line => line.trim() !== "").length;
    }

    CredentialSync {
        id: picker

        combo: credential
        user: userEdit
        password: passwordEdit
    }

    FileDialog {
        id: keyPicker

        title: qsTr("SSH private key")
        currentFolder: StandardPaths.writableLocation(StandardPaths.HomeLocation)
        // Windows: file:///C:/k -> C:/k (not /C:/k).
        onAccepted: identity.text = decodeURIComponent(String(selectedFile).replace(/^file:\/\//, "")).replace(/^\/([A-Za-z]:)/, "$1")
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
                placeholderText: dlg.ctx.isNew ? qsTr("e.g. Production server") : ""
            }
            RowLayout {
                Kirigami.FormData.label: qsTr("Host:")
                Kirigami.FormData.buddyFor: host
                Layout.fillWidth: true

                EdField {
                    id: host

                    placeholderText: dlg.ctx.isNew ? qsTr("e.g. 192.168.1.10") : ""
                }
                QQC2.Label { text: qsTr("Port:") }
                GroupedDialog.PagePort {
                    id: port
                }
            }
            EdField {
                id: userEdit

                Kirigami.FormData.label: qsTr("User:")
                placeholderText: dlg.ctx.isNew ? qsTr("e.g. admin") : ""
            }
            GroupedDialog.FieldWarning {
                objectName: "userProblem"
                text: dlg.backend ? dlg.backend.userProblem(userEdit.text) : ""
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
            RowLayout {
                Kirigami.FormData.label: qsTr("SSH key:")
                Kirigami.FormData.buddyFor: identity
                Layout.fillWidth: true

                EdField {
                    id: identity

                    placeholderText: qsTr("optional — private key file (ssh -i)")
                }
                QQC2.Button {
                    text: qsTr("Browse…")
                    icon.name: "document-open"
                    onClicked: keyPicker.open()
                }
            }
            GroupedDialog.FieldWarning {
                objectName: "keyProblem"
                text: dlg.backend ? dlg.backend.keyProblem(identity.text) : ""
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
            EdField {
                id: tags

                Kirigami.FormData.label: qsTr("Tags:")
                placeholderText: qsTr("comma-separated, e.g. prod, db, warsaw")
                tip: qsTr("Free-form tags — the sidebar filter searches them too.")
            }
            EnvironmentCombo {
                id: environment

                objectName: "environment"
                Kirigami.FormData.label: qsTr("Label:")
                tip: qsTr("Any category you like (a project, a customer, prod…), shown in its color in the host list and on the tab. \"Inherit from folder\" takes the folder's (folder or entry menu → Label). Labels and their colors: Settings → Labels.")
                wheelEnabled: false
                GroupedDialog.PageWheel {}
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            spacing: 0

            FoldGroup {
                id: network

                title: qsTr("Jump host and network")
                fields: ({proxyJump, jumpIdentityFile: jumpKey, strictHost, keepalive, compression})
                summaries: ({
                    proxyJump: proxyJump.text,
                    jumpIdentityFile: qsTr("Jump host key"),
                    strictHost: qsTr("Host key checking: %1").arg(strictHost.currentText),
                    keepalive: keepalive.currentValue === "on" ? qsTr("Keepalive on") : qsTr("Keepalive off"),
                    compression: qsTr("Compression")
                })
                problems: [jumpWarning.text ? qsTr("Invalid jump host") : "", jumpKey.problem ? qsTr("Check the jump host key") : ""]

                GroupedDialog.Form {
                    EdField {
                        id: proxyJump

                        Kirigami.FormData.label: qsTr("Jump host:")
                        placeholderText: qsTr("bastion or user@bastion — several hops comma-separated")
                        tip: qsTr("ssh -J (ProxyJump)")
                    }
                    GroupedDialog.FieldWarning {
                        id: jumpWarning

                        objectName: "jumpProblem"
                        text: dlg.backend ? dlg.backend.jumpProblem(proxyJump.text) : ""
                    }
                    KeyPathField {
                        id: jumpKey

                        objectName: "jumpKey"
                        Kirigami.FormData.label: qsTr("Jump host key:")
                        Kirigami.FormData.labelAlignment: Qt.AlignTop
                        enabled: proxyJump.text.trim() !== ""
                        backend: dlg.backend
                        keys: dlg.shellWindow && dlg.shellWindow.vaultHost ? dlg.shellWindow.vaultHost : null
                        title: qsTr("Jump host key")
                        placeholderText: qsTr("optional — the jump hosts' own key")
                        field {
                            Layout.preferredWidth: Kirigami.Units.gridUnit * 13
                        }
                        tip: qsTr("A private key for the jump host(s) only, can differ from the connection's SSH key. Given to ssh through a private config file, not on the command line.")
                        passphraseText: qsTr("This key has a passphrase. An SSH tab asks for it in the terminal; the Files panel, tunnels and RDP/VNC gateways run without one and need the key in the SSH agent.")
                    }
                    DataCombo {
                        id: strictHost

                        Kirigami.FormData.label: qsTr("Host key checking:")
                        model: [
                            {"text": qsTr("OpenSSH default (ask)"), "value": ""},
                            {"text": "accept-new", "value": "accept-new"},
                            {"text": "yes", "value": "yes"},
                            {"text": "no", "value": "no"},
                            {"text": "ask", "value": "ask"},
                            {"text": "off", "value": "off"}
                        ]
                        tip: qsTr("Maps to ssh -o StrictHostKeyChecking=… (CI / lab automation).")
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
                    }
                    DataCombo {
                        id: keepalive

                        Kirigami.FormData.label: qsTr("Keepalive:")
                        model: [
                            {"text": qsTr("(as in Settings)"), "value": ""},
                            {"text": qsTr("On"), "value": "on"},
                            {"text": qsTr("Off"), "value": "off"}
                        ]
                        tip: qsTr("ServerAlive keepalive — off for servers that drop idle-probing clients.")
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
                    }
                    EdCheck {
                        id: compression

                        text: qsTr("Compress traffic")
                        tip: qsTr("Helps on slow links, costs CPU on fast ones (ssh Compression=yes).")
                    }
                }
            }

            FoldGroup {
                id: forwarding

                readonly property int localCount: dlg.forwardCount(localFwd.text)
                readonly property int remoteCount: dlg.forwardCount(remoteFwd.text)
                title: qsTr("Port forwarding")
                fields: ({localFwd, remoteFwd, dynamic, forwardAgent, x11})
                summaries: ({
                    localFwd: forwarding.localCount === 1 ? qsTr("1 local forward") : forwarding.localCount ? qsTr("%1 local forwards").arg(forwarding.localCount) : "",
                    remoteFwd: forwarding.remoteCount === 1 ? qsTr("1 remote forward") : forwarding.remoteCount ? qsTr("%1 remote forwards").arg(forwarding.remoteCount) : "",
                    dynamic: dynamic.text.trim() ? qsTr("SOCKS %1").arg(dynamic.text.trim()) : "",
                    forwardAgent: qsTr("Agent"),
                    x11: qsTr("X11")
                })
                problems: [localWarning.text ? qsTr("Invalid local forward") : "", remoteWarning.text ? qsTr("Invalid remote forward") : "", socksWarning.text ? qsTr("Invalid SOCKS port") : ""]

                GroupedDialog.Form {
                    EdArea {
                        id: localFwd

                        Kirigami.FormData.label: qsTr("Local forwards:")
                        lines: 4
                        placeholderText: qsTr("One local forward per line (ssh -L), e.g.\n8080:127.0.0.1:80\n8443:internal:443")
                        tip: qsTr("ssh -L")
                    }
                    GroupedDialog.FieldWarning {
                        id: localWarning

                        objectName: "localFwdProblem"
                        text: dlg.backend ? dlg.backend.forwardsProblem(localFwd.text) : ""
                    }
                    EdArea {
                        id: remoteFwd

                        Kirigami.FormData.label: qsTr("Remote forwards:")
                        lines: 3
                        placeholderText: qsTr("One remote forward per line (ssh -R), e.g.\n9090:127.0.0.1:9090")
                        tip: qsTr("ssh -R")
                    }
                    GroupedDialog.FieldWarning {
                        id: remoteWarning

                        objectName: "remoteFwdProblem"
                        text: dlg.backend ? dlg.backend.forwardsProblem(remoteFwd.text) : ""
                    }
                    EdField {
                        id: dynamic

                        Kirigami.FormData.label: qsTr("SOCKS proxy:")
                        placeholderText: qsTr("SOCKS port (127.0.0.1:port), e.g. 1080 — empty = off")
                        tip: qsTr("ssh -D: dynamic SOCKS on localhost. Use a port number or bind like 127.0.0.1:1080.")
                    }
                    GroupedDialog.FieldWarning {
                        id: socksWarning

                        objectName: "socksProblem"
                        text: dlg.backend ? dlg.backend.socksProblem(dynamic.text) : ""
                    }
                    EdCheck {
                        id: forwardAgent

                        text: qsTr("Forward SSH agent")
                        tip: qsTr("Expose your local ssh-agent to the remote session (ssh -A, ForwardAgent=yes).")
                    }
                    DataCombo {
                        id: x11

                        Kirigami.FormData.label: qsTr("X11 forwarding:")
                        model: [
                            {"text": qsTr("Off"), "value": ""},
                            {"text": qsTr("Untrusted (-X)"), "value": "x"},
                            {"text": qsTr("Trusted (-Y)"), "value": "y"}
                        ]
                        tip: dlg.windows ? qsTr("Forward X11 for graphical apps over SSH (needs a running X server, e.g. VcXsrv).\nTrusted skips the X SECURITY extension — some apps need it, but the server then\nhas full access to your display.") : qsTr("Forward X11 for graphical apps over SSH (needs a local X server / XWayland).\nTrusted skips the X SECURITY extension — some apps need it, but the server then\nhas full access to your display.")
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
                    }
                }
            }

            FoldGroup {
                id: session

                title: qsTr("Session")
                fields: ({startup, remoteCmd, requestTty, autoReconnect, useMosh, terminal, filesOnly, locale})
                summaries: ({
                    startup: qsTr("Startup commands"),
                    remoteCmd: qsTr("Remote command"),
                    requestTty: qsTr("Terminal requested"),
                    autoReconnect: qsTr("Auto-reconnect"),
                    useMosh: qsTr("Mosh"),
                    terminal: terminal.currentText,
                    filesOnly: qsTr("Files only"),
                    locale: locale.text
                })

                GroupedDialog.Form {
                    EdArea {
                        id: startup

                        Kirigami.FormData.label: qsTr("Startup commands:")
                        lines: 4
                        placeholderText: qsTr("Typed after login, one command per line, e.g.\nsudo -i\ncd /srv/app")
                        tip: qsTr("Sent once the session is quiet after login — never into a password /\npassphrase / host-key prompt. Unlike Remote command, the shell stays interactive.")
                    }
                    EdField {
                        id: remoteCmd

                        Kirigami.FormData.label: qsTr("Remote command:")
                        placeholderText: qsTr("Optional remote command (non-interactive), e.g. journalctl -f -u nginx")
                    }
                    EdCheck {
                        id: requestTty

                        text: qsTr("Always request a terminal")
                        tip: qsTr("ssh -t — for servers / jump setups that start without a TTY. A remote command gets one anyway.")
                    }
                    EdCheck {
                        id: autoReconnect

                        text: qsTr("Auto-reconnect when the session ends")
                        tip: qsTr("Embedded terminal only: when the ssh process exits, reopen the session\nautomatically (short backoff, gives up after a few attempts).")
                    }
                    EdCheck {
                        id: useMosh

                        visible: !dlg.windows || dlg.moshAtOpen
                        text: qsTr("Use mosh (mobile shell) instead of ssh")
                        tip: qsTr("Survives roaming and flaky links. Requires mosh on both ends;\nno saved-password support, and -L/-R/-D forwardings do not stay alive.")
                    }
                    TerminalCombo {
                        id: terminal

                        Kirigami.FormData.label: qsTr("Terminal:")
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
                    }
                    EdCheck {
                        id: filesOnly

                        text: qsTr("Open as a file browser only (SFTP) — no terminal")
                        tip: qsTr("Double-click opens the host's files in a tab of their own (an SFTP-style file session).")
                    }
                    EdField {
                        id: locale

                        Kirigami.FormData.label: qsTr("Remote locale:")
                        placeholderText: qsTr("e.g. en_US.UTF-8 — empty = this machine's")
                        tip: qsTr("Sent as LANG / LC_ALL (ssh SendEnv; the server must AcceptEnv LANG LC_*).\nSets the remote language and charset of programs, not a conversion: the\nterminal itself always speaks UTF-8.")
                    }
                }
            }

            FoldGroup {
                id: appearance

                title: qsTr("Appearance")
                fields: ({fontFamily, fontSize, colorScheme})
                summaries: ({fontFamily: fontFamily.text, fontSize: qsTr("%1 pt").arg(fontSize.value), colorScheme: colorScheme.text})

                GroupedDialog.Form {
                    EdCombo {
                        id: fontFamily

                        Kirigami.FormData.label: qsTr("Terminal font:")
                        // Measuring hundreds of font names upfront makes the editor slow to open.
                        popup.onAboutToShow: {
                            if (items.length === 0) {
                                const typed = text;
                                items = Qt.fontFamilies();
                                setText(typed);
                            }
                        }
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
                    }
                    QQC2.SpinBox {
                        id: fontSize

                        Kirigami.FormData.label: qsTr("Font size:")
                        from: 0
                        to: 72
                        editable: true
                        textFromValue: value => value === 0 ? qsTr("(default)") : String(value)
                        valueFromText: text => Number(text) || 0
                        validator: RegularExpressionValidator {
                            regularExpression: /^(\d{1,2}|\(default\))?$/
                        }
                        Layout.preferredWidth: 160
                        Layout.maximumWidth: 160
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
                    }
                    EdField {
                        id: colorScheme

                        Kirigami.FormData.label: qsTr("Color scheme:")
                        placeholderText: qsTr("(as in Settings) e.g. Breeze, DarkPastels — red for prod?")
                    }
                }
            }

            FoldGroup {
                id: advanced

                title: qsTr("Advanced")
                fields: ({extra, filesSwitch})
                summaries: ({extra: qsTr("Extra arguments"), filesSwitch: qsTr("Files as another user")})

                GroupedDialog.Form {
                    EdField {
                        id: extra

                        Kirigami.FormData.label: qsTr("Extra arguments:")
                    }
                    EdField {
                        id: filesSwitch

                        objectName: "sshFilesSwitch"
                        Kirigami.FormData.label: qsTr("Files as another user:")
                        placeholderText: qsTr("e.g. sudo su - func (empty: off)")
                        tip: qsTr("Experimental. Files offers to browse as the user this command switches to: it runs in a hidden terminal\nof its own, any password is asked in Files and sent once, never saved. For accounts nobody logs in to.")
                    }
                    QQC2.Label {
                        text: qsTr("Experimental")
                        font: Kirigami.Theme.smallFont
                        color: Look.styled ? Look.muted : Qt.alpha(Kirigami.Theme.textColor, 0.75)
                    }
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }
        }
    }
}
