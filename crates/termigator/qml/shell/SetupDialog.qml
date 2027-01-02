pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import Termigator
import "keys.js" as KeyNames

// Settings → Set Up Termigator…, and by itself on the first start: the sessions other programs
// keep on this computer, the look, a few habits and the update check. Nothing is stored before
// Finish; every way out sets window.setup_done, so it never opens by itself again. ShellDialogs
// makes a new one for each opening. A PrefWindow, so the settings controls work in it (see
// PrefWindow.qml for why the types of the settings dialog and the main window are not named here).
PrefWindow {
    id: dlg

    // The main window (ShellWindow.qml).
    required property var shell
    readonly property bool firstRun: shell.controller.setupState() === "first"
    // [{id, label, where, found}] (ImportBackend.localSources): nothing is read before Finish;
    // a program not found here cannot be ticked.
    readonly property var sources: JSON.parse(shell.importHost.backend.localSources())
    // The ids to import. Not ticked by default: hundreds of added hosts have no undo.
    property var picked: []
    property string startTheme
    property string startAccent
    // Plasma's own accent colours; one chosen in Preferences is added.
    readonly property var accents: [
        {
            "name": qsTr("Blue"),
            "value": "#3daee9"
        },
        {
            "name": qsTr("Teal"),
            "value": "#00d3b8"
        },
        {
            "name": qsTr("Green"),
            "value": "#3dd425"
        },
        {
            "name": qsTr("Orange"),
            "value": "#e9643a"
        },
        {
            "name": qsTr("Pink"),
            "value": "#e93a9a"
        },
        {
            "name": qsTr("Purple"),
            "value": "#b875dc"
        }
    ]
    // The themes of the Termigator style while it runs, else empty; the chosen one.
    readonly property var themes: prefs.runningStyle() === "Termigator.Style" ? JSON.parse(prefs.themes()) : []
    readonly property var theme: themes.find(t => t.id === draft.theme) ?? null
    property bool answered: false
    readonly property alias updatesBox: updatesCheck
    readonly property int margin: Kirigami.Units.largeSpacing * 2

    signal done

    // One of the visible choices for a key; the buttons of one row exclude each other.
    component Choice: QQC2.Button {
        required property string key
        required property string value

        objectName: key + "-" + value
        checkable: true
        autoExclusive: true
        checked: dlg.draft[key] === value
        onClicked: dlg.edit(key, value)
        Accessible.role: Accessible.RadioButton
        Accessible.name: text

        // Not every style shows a checked button (the Windows one in dark colours does not).
        Rectangle {
            anchors.fill: parent
            visible: parent.checked
            radius: Kirigami.Units.cornerRadius
            color: "transparent"
            border.width: parent.visualFocus ? 3 : 2 // it covers the style's own focus frame
            border.color: Kirigami.Theme.highlightColor
        }
    }

    // The small line under a check box, aligned with its text.
    component Note: QQC2.Label {
        required property QQC2.CheckBox box

        Layout.fillWidth: true
        // org.kde.breeze lays the text out itself (labelRect), other styles pad it.
        readonly property var content: box.contentItem
        leftPadding: content.x + (content.labelRect?.x ?? content.leftPadding ?? 0)
        font: Kirigami.Theme.smallFont
        color: Qt.alpha(Kirigami.Theme.textColor, 0.75)
    }

    component Section: Kirigami.Heading {
        Layout.fillWidth: true
        level: 3
        wrapMode: Text.Wrap
    }

    function open() {
        show();
        raise();
        requestActivate();
    }

    function pick(id, on) {
        picked = picked.filter(p => p !== id).concat(on ? [id] : []);
    }

    function finish() {
        // Only an edited draft: applying one also stores settings nobody touched here.
        if (dirty)
            prefs.apply(JSON.stringify(draft));
        answer(true);
        close();
        const ids = picked;
        const run = () => shell.importHost.finish(shell.importHost.backend.importLocal(JSON.stringify(ids)));
        // Windows: the stores endpoint security watches are read only after one more question.
        const watched = sources.filter(s => ids.includes(s.id) && ["putty", "superputty", "moba"].includes(s.id));
        if (Qt.platform.os === "windows" && watched.length > 0)
            shell.vaultHost.ask(qsTr("Import sessions"), shell.importHost.readNote(watched.map(s => s.label).join(", ")), shell, qsTr("Import"), run, qsTr("Skip Import"), "warning");
        else if (ids.length > 0)
            run();
    }

    // Skip, Esc and the close button keep the update choice as shown on the first run only: it is
    // asked there, elsewhere they cancel.
    function answer(keepUpdates) {
        answered = true;
        if (keepUpdates)
            shell.controller.setWindowBool("check_updates", updatesCheck.checked);
        shell.controller.setWindowBool("setup_done", true);
        done(); // ShellDialogs applies and saves
    }

    controller: prefs
    title: qsTr("Set Up Termigator")
    onOkRequested: finish()
    // Quitting the application with this open is no answer: it comes back at the next start.
    onClosing: {
        if (!answered && !shell.closedForGood)
            answer(firstRun);
    }
    width: Math.max(Kirigami.Units.gridUnit * 32, minimumWidth)
    height: Math.min(layout.implicitHeight + 2 * margin, body.screenHeight)
    minimumWidth: layout.Layout.minimumWidth + 2 * margin
    minimumHeight: layout.Layout.minimumHeight + 2 * margin
    flags: Qt.Dialog
    modality: Qt.ApplicationModal
    transientParent: shell
    color: Kirigami.Theme.backgroundColor

    Component.onCompleted: {
        draft = JSON.parse(prefs.load());
        startTheme = draft.ui_theme;
        startAccent = draft.accent_color;
        // What the settings dialog notes on its first opening, before the colours change here.
        if (shell.runningTheme === "")
            shell.runningTheme = startTheme;
        finishButton.forceActiveFocus();
    }

    PreferencesController {
        id: prefs
    }

    Shortcut {
        sequences: [StandardKey.Cancel]
        onActivated: dlg.close()
    }

    ColumnLayout {
        id: layout

        anchors.fill: parent
        anchors.margins: dlg.margin
        spacing: Kirigami.Units.largeSpacing

        DialogBody {
            id: body

            window: dlg

            Section {
                text: qsTr("Bring in your sessions")
            }
            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: qsTr("Tick the programs whose sessions to add to Hosts. Only what you tick is read, on Finish; hosts you already have are skipped, passwords are not imported. File → Import also takes an exported file.")
            }
            Repeater {
                model: dlg.sources

                delegate: ColumnLayout {
                    id: source

                    required property var modelData

                    Layout.fillWidth: true
                    spacing: 0

                    QQC2.CheckBox {
                        id: sourceBox

                        objectName: "source-" + source.modelData.id
                        text: source.modelData.label
                        enabled: source.modelData.found
                        checked: dlg.picked.includes(source.modelData.id)
                        onToggled: dlg.pick(source.modelData.id, checked)
                        Accessible.description: source.modelData.where
                    }
                    Note {
                        box: sourceBox
                        text: source.modelData.found ? source.modelData.where : qsTr("Not found on this computer")
                        elide: Text.ElideMiddle
                    }
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }
            Section {
                text: qsTr("Look")
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.largeSpacing * 2

                GridLayout {
                    Layout.fillWidth: true
                    columns: 2
                    columnSpacing: Kirigami.Units.largeSpacing
                    rowSpacing: Kirigami.Units.largeSpacing

                    QQC2.Label {
                        visible: themeBox.visible
                        text: qsTr("Theme:")
                    }
                    PrefCombo {
                        id: themeBox

                        key: "theme"
                        visible: dlg.themes.length > 0
                        model: dlg.themes.map(t => ({
                                    "text": t.name,
                                    "value": t.id
                                }))
                        Accessible.name: qsTr("Theme")
                    }
                    QQC2.Label {
                        text: qsTr("Colors:")
                    }
                    RowLayout {
                        enabled: dlg.theme === null || dlg.theme.light !== null // else always dark

                        Choice {
                            key: "ui_theme"
                            value: "auto"
                            text: qsTr("Automatic")
                        }
                        Choice {
                            key: "ui_theme"
                            value: "light"
                            text: qsTr("Light")
                        }
                        Choice {
                            key: "ui_theme"
                            value: "dark"
                            text: qsTr("Dark")
                        }
                    }
                    QQC2.Label {
                        text: qsTr("Accent color:")
                    }
                    RowLayout {
                        Choice {
                            key: "accent_color"
                            value: ""
                            readonly property bool themes: dlg.theme !== null && dlg.theme.dark.accent !== ""

                            checked: dlg.draft.accent_color === "" || !themes && dlg.draft.accent_color === "desktop"
                            text: themes ? qsTr("Theme's") : qsTr("Desktop's")
                            Accessible.name: themes ? qsTr("The theme's accent color") : qsTr("The desktop's accent color")
                        }
                        Choice {
                            key: "accent_color"
                            value: "desktop"
                            visible: dlg.theme !== null && dlg.theme.dark.accent !== ""
                            text: qsTr("Desktop's")
                            Accessible.name: qsTr("The desktop's accent color")
                        }
                        Repeater {
                            model: !dlg.startAccent.startsWith("#") || dlg.accents.some(a => a.value === dlg.startAccent) ? dlg.accents : dlg.accents.concat([
                                {
                                    "name": dlg.startAccent,
                                    "value": dlg.startAccent
                                }
                            ])

                            delegate: QQC2.AbstractButton {
                                id: swatch

                                required property var modelData

                                objectName: "accent_color-" + modelData.value
                                implicitWidth: Kirigami.Units.iconSizes.smallMedium + 6
                                implicitHeight: implicitWidth
                                checkable: true
                                autoExclusive: true
                                focusPolicy: Qt.StrongFocus
                                checked: dlg.draft.accent_color === modelData.value
                                onClicked: dlg.edit("accent_color", modelData.value)
                                Accessible.role: Accessible.RadioButton
                                Accessible.name: modelData.name
                                QQC2.ToolTip.text: modelData.name
                                QQC2.ToolTip.visible: hovered
                                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

                                background: Rectangle {
                                    radius: width / 2
                                    color: "transparent"
                                    border.width: swatch.visualFocus ? 3 : swatch.checked ? 2 : 0
                                    border.color: Kirigami.Theme.highlightColor

                                    Rectangle {
                                        anchors.fill: parent
                                        anchors.margins: 4
                                        radius: width / 2
                                        color: swatch.modelData.value

                                        // Chosen, also while the ring shows the keyboard focus.
                                        Rectangle {
                                            anchors.centerIn: parent
                                            visible: swatch.checked
                                            width: 6
                                            height: 6
                                            radius: 3
                                            color: "black"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    QQC2.Label {
                        text: qsTr("Hosts / Files panel:")
                    }
                    RowLayout {
                        Choice {
                            key: "sidebar_side"
                            value: "left"
                            text: qsTr("Left")
                        }
                        Choice {
                            key: "sidebar_side"
                            value: "right"
                            text: qsTr("Right")
                        }
                    }
                }
                SetupPreview {
                    readonly property var half: dlg.theme === null ? null : dark ? dlg.theme.dark : dlg.theme.light

                    Layout.alignment: Qt.AlignVCenter
                    // Automatic: as the window is now, the desktop's own choice is not known here.
                    dark: (dlg.theme !== null && dlg.theme.light === null) || dlg.draft.ui_theme === "dark" || (dlg.draft.ui_theme !== "light" && Kirigami.Theme.backgroundColor.hslLightness < 0.5)
                    accent: dlg.draft.accent_color === "desktop" ? Kirigami.Theme.highlightColor : dlg.draft.accent_color || half?.accent || Kirigami.Theme.highlightColor
                    own: half
                    panelRight: dlg.draft.sidebar_side === "right"
                }
            }
            QQC2.Label {
                Layout.fillWidth: true
                // KDE's two styles and ours follow the palette live.
                readonly property bool otherStyle: !["org.kde.desktop", "org.kde.breeze", "Termigator.Style"].includes(prefs.runningStyle())
                // Its line stays reserved where it can show, so the window keeps its height.
                visible: dlg.themes.length === 0 && (otherStyle || Qt.platform.os !== "windows")
                opacity: dlg.draft.ui_theme !== dlg.startTheme && (otherStyle || dlg.draft.ui_theme === "auto") ? 1 : 0
                Accessible.ignored: opacity === 0
                wrapMode: Text.Wrap
                text: qsTr("Takes full effect after Termigator is restarted.")
                font: Kirigami.Theme.smallFont
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }
            Section {
                text: qsTr("Habits")
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0

                PrefCheck {
                    id: pasteBox

                    key: "paste_on_right_click"
                    text: qsTr("Paste with a right-click, as in PuTTY")
                }
                Note {
                    box: pasteBox
                    wrapMode: Text.Wrap
                    text: KeyNames.text(qsTr("The terminal's menu then opens with Ctrl+right-click."))
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0

                PrefCheck {
                    id: pickerBox

                    key: "new_tab_picker"
                    text: qsTr("New tab asks where to connect")
                }
                Note {
                    box: pickerBox
                    wrapMode: Text.Wrap
                    text: qsTr("Off: it opens a local shell right away.")
                }
            }
            PrefCheck {
                key: "session_restore"
                text: qsTr("Reopen the last session's tabs and splits on start")
            }
            RowLayout {
                Layout.fillWidth: true
                visible: Qt.platform.os === "windows"
                spacing: Kirigami.Units.largeSpacing

                QQC2.Label {
                    text: qsTr("Local shell:")
                }
                ShellCombo {
                    Accessible.name: qsTr("Local shell")
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }
            QQC2.CheckBox {
                id: updatesCheck

                Layout.fillWidth: true
                text: qsTr("Check for new versions on GitHub (at startup and every few hours)")
                checked: dlg.shell.controller.windowBool("check_updates", true)
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }
            QQC2.Label {
                Layout.fillWidth: true
                wrapMode: Text.WrapAnywhere
                text: qsTr("Connections and settings are saved in %1").arg(dlg.shell.controller.configDir)
                font: Kirigami.Theme.smallFont
            }
            Kirigami.LinkButton {
                text: qsTr("Restore a backup…")
                // The file picker would open behind this modal window: close it first.
                onClicked: {
                    dlg.close();
                    dlg.shell.importHost.restoreSettings();
                }
            }
        }

        QQC2.DialogButtonBox {
            Layout.fillWidth: true

            QQC2.Button {
                id: finishButton

                text: qsTr("Finish")
                icon.name: "dialog-ok"
                QQC2.DialogButtonBox.buttonRole: QQC2.DialogButtonBox.AcceptRole
                onClicked: dlg.finish()
            }
            QQC2.Button {
                text: dlg.firstRun ? qsTr("Skip") : qsTr("Cancel")
                icon.name: "dialog-cancel"
                QQC2.DialogButtonBox.buttonRole: QQC2.DialogButtonBox.RejectRole
                onClicked: dlg.close()
            }
        }
    }

    AppPalette {
        target: dlg
    }
}
