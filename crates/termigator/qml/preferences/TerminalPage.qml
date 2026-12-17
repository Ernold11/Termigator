import QtQuick
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami

PrefPage {
    id: page

    // The settings window these controls live in, typed so qmllint checks draft / edit() / ok().
    readonly property PrefWindow prefsWindow: Window.window as PrefWindow
    readonly property bool windows: Qt.platform.os === "windows"
    // An external terminal (setsid + launch.template) exists on Linux only.
    readonly property bool externalTerminal: Qt.platform.os === "linux"

    title: qsTr("Terminal")

    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Behavior")
    }
    RowLayout {
        Kirigami.FormData.label: qsTr("Scrollback:")
        Kirigami.FormData.buddyFor: history

        PrefSpin {
            id: history

            key: "embedded_pyte_history"
            from: 1000
            to: 2000000
            stepSize: 10000
            suffix: qsTr(" lines")
            enabled: !unlimited.checked
            Layout.fillWidth: true
            Kirigami.FormData.label: qsTr("Scrollback:")
        }
        PrefCheck {
            id: unlimited

            key: "scrollback_unlimited"
            text: qsTr("Unlimited")
            tip: qsTr("Keep the whole output in memory, with no line limit; a very chatty session can use a lot of RAM.")
        }
    }
    PrefCheck {
        key: "bracketed_paste"
        text: qsTr("Bracketed paste — the shell sees a paste as one block")
        tip: qsTr("Turn off only for old systems that show ^[[200~ around pasted text.")
    }
    PrefCheck {
        key: "tab_attention_marks"
        text: qsTr("Mark background tabs on new output or a bell")
    }
    PrefCheck {
        key: "bell_sound"
        text: qsTr("Play a sound on the terminal bell")
        tip: page.windows ? qsTr("The system's bell sound (Sound settings → Default Beep). At most a few times a second.") : qsTr("The system's bell sound (KDE: Notifications → Plasma Workspace → Beep). At most a few times a second.")
    }
    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Files panel")
    }
    PrefCheck {
        key: "track_remote_folder"
        text: qsTr("Track the folder of SSH sessions")
        tip: qsTr("Starts the remote shell through a small bootstrap that reports its folder (bash, zsh, fish, sh; cmd on a Windows host), so the Files panel follows cd. A host that cannot start it gets its plain shell. Nothing is typed into the terminal. Not used for entries with their own remote command. The MOTD and the Last login line are printed by the bootstrap.")
    }
    PrefCombo {
        key: "files_user_switch"
        model: [
            {
                "text": qsTr("Ask to follow its folder"),
                "value": "ask"
            },
            {
                "text": qsTr("Always follow its folder"),
                "value": "always"
            },
            {
                "text": qsTr("Do nothing (no check)"),
                "value": "off"
            }
        ]
        Kirigami.FormData.label: qsTr("User switch:")
    }
    PrefHint {
        text: qsTr("After sudo su or su - in an SSH tab, Files notices the new user (it lists the host's processes through its own connection) and says it still works as the login user — SFTP cannot switch users. Following the folder types a one-line prompt hook into that shell (bash / zsh); Files keeps the login user's rights.")
    }
    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("New sessions")
    }
    // Windows and macOS have no external terminal: sessions always open embedded there.
    PrefCombo {
        key: "default_terminal"
        visible: page.externalTerminal
        model: [
            {
                "text": qsTr("Embedded in Termigator"),
                "value": "embedded"
            },
            {
                "text": qsTr("External terminal window"),
                "value": "external"
            }
        ]
        Kirigami.FormData.label: qsTr("Open sessions:")
    }
    PrefField {
        key: "shell"
        visible: !page.windows
        placeholderText: qsTr("your login shell ($SHELL)")
        Kirigami.FormData.label: qsTr("Local shell:")
    }
    ShellCombo {
        Kirigami.FormData.label: qsTr("Local shell:")
    }
    PrefField {
        key: "template"
        visible: page.externalTerminal
        placeholderText: "konsole -e bash -lc {cmd_quoted}"
        tip: qsTr("{cmd_quoted} is replaced by the session command")
        Kirigami.FormData.label: qsTr("External terminal:")
    }
}
