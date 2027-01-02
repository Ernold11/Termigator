pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Telnet is clear text; the device prompts for a password in the tab.
GroupedDialog {
    id: dlg

    kind: "telnet"
    page: contentPage
    connectionForm: connection
    initialFocus: label
    loadForm: load
    collectForm: collect
    sizeName: "TelnetConnectionDialog"
    minWidth: 440

    function load() {
        const f = ctx.form;
        label.text = f.label;
        host.text = f.host;
        port.value = f.port;
        user.text = f.user;
        group.items = ["", ...ctx.groups];
        group.setText(f.group);
        terminal.setValue(f.terminal);
    }

    function collect() {
        return {
            "label": label.text,
            "host": host.text,
            "port": port.value,
            "user": user.text,
            "group": group.text,
            "terminal": terminal.currentValue
        };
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
                placeholderText: qsTr("e.g. Core switch")
            }
            RowLayout {
                Kirigami.FormData.label: qsTr("Host:")
                Kirigami.FormData.buddyFor: host
                Layout.fillWidth: true

                EdField {
                    id: host

                    placeholderText: qsTr("e.g. 192.168.1.1")
                }
                QQC2.Label { text: qsTr("Port:") }
                GroupedDialog.PagePort {
                    id: port

                    value: 23
                }
            }
            EdField {
                id: user

                Kirigami.FormData.label: qsTr("User:")
                placeholderText: qsTr("optional — most devices ask anyway")
            }
            TerminalCombo {
                id: terminal

                Kirigami.FormData.label: qsTr("Terminal:")
                wheelEnabled: false
                GroupedDialog.PageWheel {}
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

        GroupedDialog.FieldWarning {
            Layout.topMargin: Kirigami.Units.smallSpacing
            text: qsTr("Telnet is not encrypted — use it only on trusted networks.")
        }
    }
}
