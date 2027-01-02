pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import "keys.js" as KeyNames

// Help → Host list tips: short tips under headings. The text scrolls; the window stays small.
Window {
    id: dialog

    readonly property var sections: [
        {
            title: qsTr("Opening"),
            tips: [
                qsTr("Double-click a host or press Enter to connect."),
                qsTr("Quick connect (File menu, Ctrl+Shift+O) connects to user@host[:port] without saving it."),
                // Windows has no external terminal to choose.
                Qt.platform.os !== "linux" ? "" : qsTr("Each entry has its own terminal mode: embedded (inside Termigator) or external (your launch.template, e.g. Konsole). Edit the entry to change it.")
            ]
        },
        {
            title: qsTr("Finding"),
            tips: [
                qsTr("Ctrl+Shift+H (anywhere) or Ctrl+L / Ctrl+F (in the list) goes to the search; Escape clears it."),
                qsTr("The list narrows as you type.")
            ]
        },
        {
            title: qsTr("Keyboard, in the list"),
            tips: [
                qsTr("F2 renames, Delete deletes (it asks first)."),
                qsTr("Ctrl+C / Ctrl+X / Ctrl+V copy, cut and paste entries and folders; Escape cancels a cut."),
                qsTr("Ctrl+N makes a folder and Ctrl+Shift+N an SSH entry in the selected folder."),
                qsTr("Space / Left / Right open and close folders. Alt+Up / Alt+Down move an entry."),
                qsTr("Shift+F10 or the Menu key opens the context menu.")
            ]
        },
        {
            title: qsTr("Folders"),
            tips: [
                qsTr("Right-click empty space → New folder. Nest folders with / in the name (e.g. prod/web)."),
                qsTr("Drag an entry or a folder onto a folder to move it there, or to empty space for the top level. The Organize submenu has the same move action."),
                qsTr("Right-click a folder for New subfolder, Rename, Move folder to… or Delete, which asks where its contents go."),
                qsTr("A folder stays when its last entry leaves it.")
            ]
        },
        {
            title: qsTr("Tabs and panes"),
            tips: [
                qsTr("View → Split right (Ctrl+( ) / Split down (Ctrl+) ) split the focused pane, as often as you like. The current tab moves into the new pane, or the pane starts empty."),
                qsTr("Alt+Shift plus an arrow key moves the keyboard to the pane in that direction."),
                qsTr("Ctrl+Shift+X closes a pane; a pane whose last tab closes goes on its own."),
                qsTr("Double-click a terminal tab to rename it."),
                qsTr("The Session menu logs a tab's output to a file and broadcasts one line to all embedded tabs.")
            ]
        },
        {
            title: qsTr("SSH and import"),
            tips: [
                qsTr("In the SSH editor, Jump host and network has the jump host (-J) and host key checking. Port forwarding has -L / -R / -D tunnels, agent and X11 forwarding. Session has the remote command."),
                qsTr("Edit → Copy connection command copies the exact command line."),
                qsTr("File → Import brings in sessions from MobaXterm, PuTTY and others.")
            ]
        }
    ]

    title: qsTr("Host list tips")
    width: 560
    height: Math.min(480, Screen.desktopAvailableHeight > 0 ? Screen.desktopAvailableHeight - 80 : 480)
    minimumWidth: 360
    minimumHeight: 240
    flags: Qt.Dialog
    color: Kirigami.Theme.backgroundColor

    // The arrows and Page Up / Down scroll.
    function scrollBy(dy) {
        const f = scroll.contentItem as Flickable;
        f.contentY = Math.max(0, Math.min(f.contentHeight - f.height, f.contentY + dy));
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        QQC2.ScrollView {
            id: scroll

            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: availableWidth
            QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff
            focus: true
            Keys.onUpPressed: dialog.scrollBy(-Kirigami.Units.gridUnit * 2)
            Keys.onDownPressed: dialog.scrollBy(Kirigami.Units.gridUnit * 2)
            Keys.onPressed: event => {
                if (event.key !== Qt.Key_PageUp && event.key !== Qt.Key_PageDown)
                    return;
                dialog.scrollBy((event.key === Qt.Key_PageUp ? -0.9 : 0.9) * height);
                event.accepted = true;
            }

            ColumnLayout {
                width: scroll.availableWidth
                spacing: Kirigami.Units.smallSpacing

                Repeater {
                    model: dialog.sections

                    ColumnLayout {
                        id: section

                        required property var modelData
                        required property int index

                        Layout.fillWidth: true
                        Layout.topMargin: index > 0 ? Kirigami.Units.largeSpacing : 0
                        spacing: Kirigami.Units.smallSpacing

                        Kirigami.Heading {
                            Layout.fillWidth: true
                            level: 3
                            text: section.modelData.title
                            wrapMode: Text.Wrap
                        }

                        Repeater {
                            model: section.modelData.tips.filter(t => t !== "")

                            RowLayout {
                                id: tip

                                required property string modelData

                                Layout.fillWidth: true
                                spacing: Kirigami.Units.smallSpacing

                                QQC2.Label {
                                    Layout.alignment: Qt.AlignTop
                                    text: "•"
                                    Accessible.ignored: true
                                }
                                QQC2.Label {
                                    Layout.fillWidth: true
                                    text: KeyNames.text(tip.modelData)
                                    textFormat: Text.PlainText
                                    wrapMode: Text.Wrap
                                }
                            }
                        }
                    }
                }
            }
        }

        QQC2.DialogButtonBox {
            Layout.fillWidth: true
            standardButtons: QQC2.DialogButtonBox.Close
            onRejected: dialog.close()
        }
    }

    Shortcut {
        sequences: [StandardKey.Cancel]
        onActivated: dialog.close()
    }

    AppPalette {
        target: dialog
    }
}
