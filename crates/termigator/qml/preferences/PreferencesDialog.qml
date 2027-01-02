import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import Termigator
import Termigator.Look

// Settings → Configure Termigator…: a KConfigDialog-like window with
// a list of pages and OK / Apply / Cancel / Restore Defaults.
//
// `draft` is the edited copy of the page values (flat JSON keyed like the config keys, see
// preferences_qobj.rs). The editors write it through edit(); Apply puts it into the shared config
// and emits `applied`, after which the owner saves it (`controller.persist()`, which emits
// `configChanged`) and applies what concerns the shell. Terminal tabs re-read the `launch`
// keys on `configChanged`. The dialog registers its own action handler on creation.
// draft, dirty, edit() and ok() come from PrefWindow, the type the pages and controls see.
PrefWindow {
    id: dlg

    // The main window (ShellWindow.qml): `controller`, `shellActions`.
    required property var shell
    property var fonts: []
    property var schemes: []
    property var styles: []
    property var themes: []
    property string runningStyle
    property bool runningAlpha: true
    readonly property alias applyButton: applyButton
    readonly property alias okButton: okButton
    readonly property alias restoreButton: restoreButton
    readonly property alias pageList: pageListView
    readonly property alias pageStack: pageStack

    signal applied

    function reload() {
        draft = JSON.parse(prefs.load());
        dirty = false;
    }

    // Puts every page back to the defaults; nothing is stored until OK or Apply.
    function restoreDefaults() {
        // Not the interface style: which one is the default depends on when Termigator was installed.
        draft = Object.assign(JSON.parse(prefs.defaults()), {
            "quick_style": draft.quick_style
        });
        dirty = true;
    }

    function apply() {
        prefs.apply(JSON.stringify(draft));
        dirty = false;
        applied();
        // A new interface style (or Colours with another style): offer the restart, once per choice.
        const choice = draft.quick_style + "/" + draft.ui_theme + "/" + ((draft.background_opacity ?? 100) < 100);
        if (appearancePage.needsRestart && shell.restartAskedFor !== choice) {
            shell.restartAskedFor = choice;
            Qt.callLater(shell.askRestart);
        }
    }

    // Fit once after the first frame, when text has wrapped at the actual width.
    property bool fitPending: false
    // The width follows the widest page: a wider font or style needs more than the minimum.
    readonly property real widest: {
        let need = 0;
        for (const p of pageStack.children)
            if (p.neededWidth !== undefined)
                need = Math.max(need, p.neededWidth);
        return need;
    }

    function fitPage() {
        if (!visible)
            return;
        // Left of the pages (the list) plus the right margin, whatever the window's width is now.
        const wide = Math.ceil(widest + pageStack.mapToItem(contentItem, 0, 0).x + Kirigami.Units.largeSpacing);
        if (wide > minimumWidth)
            minimumWidth = Screen.width > 0 ? Math.min(wide, Screen.width) : wide;
        if (width < minimumWidth)
            width = minimumWidth;
        const chrome = 2 * Kirigami.Units.largeSpacing + buttonBox.implicitHeight + mainColumn.spacing;
        const want = Math.ceil(appearancePage.neededHeight + chrome);
        height = Math.max(height, Math.min(want, Math.max(screenRoom, minimumHeight)));
        appearancePage.viewport.contentY = appearancePage.viewport.originY;
        // Move up after growing so the buttons stay on screen (Wayland ignores this).
        const bottom = Screen.virtualY + Screen.desktopAvailableHeight;
        if (Screen.desktopAvailableHeight > 0 && y + height > bottom)
            y = Math.max(Screen.virtualY, bottom - height);
    }

    // The screen's height for a window with its frame.
    readonly property real screenRoom: Screen.desktopAvailableHeight > 0 ? Screen.desktopAvailableHeight - 80 : Infinity

    function open() {
        if (!visible) {
            // A little below what Appearance needs: fitPage only grows the window, downwards, and
            // from the minimum height that put the buttons below a 1080p screen.
            height = Math.max(minimumHeight, Math.min(Kirigami.Units.gridUnit * 36, screenRoom));
            // Windows puts a dialog in the screen's corner if it is too tall to centre.
            if (Qt.platform.os === "windows" && Screen.desktopAvailableHeight > 0)
                height = Math.min(height, Math.floor(Screen.desktopAvailableHeight * 8 / 9) - 1);
        }
        show();
        raise();
        requestActivate();
    }

    controller: prefs
    // The Appearance page's form: every page twins its form to it, so the label and field
    // columns line up on all pages (EnvironmentsPage reads it through PrefWindow).
    sharedForm: appearancePage.form
    title: qsTr("Configure Termigator")
    onOkRequested: {
        if (dirty)
            apply();
        close();
    }
    width: minimumWidth
    height: 480
    minimumWidth: Kirigami.Units.gridUnit * (Look.styled ? 44 : 43) // room for Windows' wider font
    minimumHeight: 480
    flags: Qt.Dialog
    modality: Qt.ApplicationModal
    transientParent: shell
    color: Kirigami.Theme.backgroundColor

    onVisibleChanged: {
        if (!visible) {
            fitPending = false;
            fitTimer.stop();
            return;
        }
        if (fonts.length === 0)
            fonts = prefs.monospaceFonts();
        schemes = prefs.colorSchemes();
        styles = prefs.quickStyles();
        themes = JSON.parse(prefs.themes());
        runningStyle = prefs.runningStyle();
        runningAlpha = prefs.alphaWindows();
        reload();
        if (shell.runningTheme === "")
            shell.runningTheme = draft.ui_theme;
        pageListView.currentIndex = 0;
        pageListView.forceActiveFocus();
        fitPending = true;
    }

    PreferencesController {
        id: prefs
    }

    DialogSize {
        window: dlg
        name: "PreferencesDialog"
        controller: dlg.shell.controller
    }

    ColumnLayout {
        id: mainColumn

        anchors.fill: parent
        anchors.margins: Kirigami.Units.largeSpacing

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: Kirigami.Units.largeSpacing

            ListView {
                id: pageListView

                Kirigami.WheelHandler {
                    target: pageListView
                }

                Layout.preferredWidth: 180
                Layout.fillHeight: true
                clip: true
                keyNavigationEnabled: true
                activeFocusOnTab: true
                currentIndex: 0
                Accessible.name: qsTr("Pages")
                // Other styles tint every icon one colour, which turns Breeze's coloured app icons
                // into filled squares: their monochrome ones there.
                model: [
                    {
                        "title": qsTr("Appearance"),
                        "icon": "preferences-desktop-theme",
                        "mono": "preferences-desktop-theme-global-symbolic"
                    },
                    {
                        "title": qsTr("Terminal"),
                        "icon": "utilities-terminal",
                        "mono": "utilities-terminal-symbolic"
                    },
                    {
                        "title": qsTr("Clipboard"),
                        "icon": "edit-paste",
                        "mono": "edit-paste-symbolic"
                    },
                    {
                        "title": qsTr("Logging"),
                        "icon": "document-save",
                        "mono": "document-save-symbolic"
                    },
                    {
                        "title": qsTr("Connections"),
                        "icon": "network-connect",
                        "mono": "network-connect-symbolic"
                    },
                    {
                        "title": qsTr("Labels"),
                        "icon": "preferences-desktop-color",
                        "mono": "color-management-symbolic"
                    },
                    {
                        "title": qsTr("Application"),
                        "icon": "preferences-system",
                        "mono": "preferences-system-symbolic"
                    }
                ].map(p => ({
                        "title": p.title,
                        "icon": dlg.runningStyle.toLowerCase() === "org.kde.desktop" ? p.icon : p.mono
                    }))
                delegate: QQC2.ItemDelegate {
                    required property var modelData
                    required property int index

                    width: ListView.view.width
                    text: modelData.title
                    icon.name: modelData.icon
                    icon.width: 22
                    icon.height: 22
                    highlighted: ListView.isCurrentItem
                    onClicked: ListView.view.currentIndex = index
                }
            }

            Kirigami.Separator {
                Layout.fillHeight: true
            }

            // Keep hidden forms laid out so their shared field column does not shift on page changes.
            TabPages {
                id: pageStack

                Layout.fillWidth: true
                Layout.fillHeight: true
                currentIndex: pageListView.currentIndex

                AppearancePage {
                    id: appearancePage

                    fonts: dlg.fonts
                    schemes: dlg.schemes
                    styles: dlg.styles
                    themes: dlg.themes
                    runningStyle: dlg.runningStyle
                    runningTheme: dlg.shell.runningTheme
                    runningAlpha: dlg.runningAlpha
                    dialog: dlg
                }
                TerminalPage {
                    sharedForm: dlg.sharedForm
                }
                ClipboardPage {
                    sharedForm: dlg.sharedForm
                }
                LoggingPage {
                    sharedForm: dlg.sharedForm
                }
                ConnectionsPage {
                    sharedForm: dlg.sharedForm
                }
                EnvironmentsPage {
                    // Kirigami centres the shared field columns within each form's width.
                    anchors.rightMargin: appearancePage.gutter
                }
                ApplicationPage {
                    sharedForm: dlg.sharedForm
                }
            }
        }

        QQC2.DialogButtonBox {
            id: buttonBox

            Layout.fillWidth: true

            QQC2.Button {
                id: restoreButton

                text: qsTr("Restore Defaults")
                icon.name: "document-revert"
                QQC2.DialogButtonBox.buttonRole: QQC2.DialogButtonBox.ResetRole
                QQC2.ToolTip.text: qsTr("Put every page back to Termigator's defaults (nothing is saved until OK or Apply)")
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                onClicked: dlg.restoreDefaults()
            }
            QQC2.Button {
                id: okButton

                text: qsTr("OK")
                icon.name: "dialog-ok"
                QQC2.DialogButtonBox.buttonRole: QQC2.DialogButtonBox.AcceptRole
                onClicked: dlg.ok()
            }
            QQC2.Button {
                id: applyButton

                text: qsTr("Apply")
                icon.name: "dialog-ok-apply"
                enabled: dlg.dirty
                QQC2.DialogButtonBox.buttonRole: QQC2.DialogButtonBox.ApplyRole
                onClicked: dlg.apply()
            }
            QQC2.Button {
                text: qsTr("Cancel")
                icon.name: "dialog-cancel"
                QQC2.DialogButtonBox.buttonRole: QQC2.DialogButtonBox.RejectRole
                onClicked: dlg.close()
            }
        }
    }

    Connections {
        target: dlg
        enabled: dlg.fitPending

        function onFrameSwapped() {
            dlg.fitPending = false;
            fitTimer.start();
        }
    }

    Timer {
        id: fitTimer

        interval: 0
        onTriggered: dlg.fitPage()
    }

    Shortcut {
        sequences: [StandardKey.Cancel]
        onActivated: dlg.close()
    }

    Component.onCompleted: shell.shellActions.handle("settings.configure", () => dlg.open())

    AppPalette {
        target: dlg
    }
}
