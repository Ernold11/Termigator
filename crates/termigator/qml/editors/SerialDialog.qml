pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

GroupedDialog {
    id: dlg

    kind: "serial"
    page: contentPage
    connectionForm: connection
    initialFocus: label
    loadForm: load
    collectForm: collect
    foldGroups: [lineSettings]
    sizeName: "SerialConnectionDialog"
    testable: false
    minWidth: 440

    function load() {
        const f = ctx.form;
        label.text = f.label;
        device.items = ctx.devices;
        device.setText(f.device);
        baud.items = ctx.baudRates.map(String);
        baud.setText(f.baud);
        dataBits.setValue(f.dataBits);
        parity.setValue(f.parity);
        stopBits.setValue(f.stopBits);
        flow.setValue(f.flow);
        group.items = ["", ...ctx.groups];
        group.setText(f.group);
        terminal.setValue(f.terminal);
    }

    function collect() {
        return {
            "label": label.text,
            "device": device.text,
            "baud": baud.text,
            "dataBits": dataBits.currentValue,
            "parity": parity.currentValue,
            "stopBits": stopBits.currentValue,
            "flow": flow.currentValue,
            "group": group.text,
            "terminal": terminal.currentValue
        };
    }

    function choices(values) {
        return values.map(v => ({"text": v, "value": v}));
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
                placeholderText: qsTr("e.g. Router console")
            }
            EdCombo {
                id: device

                Kirigami.FormData.label: qsTr("Device:")
                tip: qsTr("/dev/serial/by-id/… names stay the same when the adapter is re-plugged.")
                wheelEnabled: false
                Component.onCompleted: {
                    if (contentItem && "placeholderText" in contentItem)
                        contentItem.placeholderText = "/dev/ttyUSB0";
                }
                GroupedDialog.PageWheel {}
            }
            GroupedDialog.FieldWarning {
                text: dlg.backend ? dlg.backend.serialProblem(device.text) : ""
            }
            EdCombo {
                id: baud

                Kirigami.FormData.label: qsTr("Speed (baud):")
                wheelEnabled: false
                GroupedDialog.PageWheel {}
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

        ColumnLayout {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            spacing: 0

            FoldGroup {
                id: lineSettings

                title: qsTr("Line settings")
                fields: ({dataBits, parity, stopBits, flow})
                summaries: ({
                    dataBits: qsTr("%1 data bits").arg(dataBits.currentText),
                    parity: qsTr("Parity %1").arg(parity.currentText),
                    stopBits: stopBits.currentValue === "1" ? qsTr("1 stop bit") : qsTr("%1 stop bits").arg(stopBits.currentText),
                    flow: qsTr("Flow control %1").arg(flow.currentText)
                })

                GroupedDialog.Form {
                    RowLayout {
                        Kirigami.FormData.label: qsTr("Line:")
                        Kirigami.FormData.buddyFor: dataBits
                        Layout.fillWidth: true

                        QQC2.Label { text: qsTr("Data") }
                        DataCombo {
                            id: dataBits

                            model: dlg.choices(["8", "7", "6", "5"])
                            Accessible.name: qsTr("Data")
                            wheelEnabled: false
                            GroupedDialog.PageWheel {}
                        }
                        QQC2.Label { text: qsTr("Parity") }
                        DataCombo {
                            id: parity

                            model: dlg.choices(["none", "even", "odd"])
                            Accessible.name: qsTr("Parity")
                            wheelEnabled: false
                            GroupedDialog.PageWheel {}
                        }
                        QQC2.Label { text: qsTr("Stop") }
                        DataCombo {
                            id: stopBits

                            model: dlg.choices(["1", "2"])
                            Accessible.name: qsTr("Stop")
                            wheelEnabled: false
                            GroupedDialog.PageWheel {}
                        }
                    }
                    DataCombo {
                        id: flow

                        Kirigami.FormData.label: qsTr("Flow control:")
                        model: dlg.choices(["none", "hardware", "software"])
                        wheelEnabled: false
                        GroupedDialog.PageWheel {}
                    }
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }
        }
    }
}
