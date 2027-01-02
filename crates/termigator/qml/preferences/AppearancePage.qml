import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami

PrefPage {
    id: page

    title: qsTr("Appearance")

    // Windows has no Konsole profile: an empty font / size / scheme means Termigator's own defaults.
    // The settings window these controls live in, typed so qmllint checks draft / edit() / ok().
    readonly property PrefWindow prefsWindow: Window.window as PrefWindow
    readonly property bool windows: Qt.platform.os === "windows"
    // Colors was changed in this visit of the dialog (the Automatic note shows only then).
    property bool themePicked: false

    // Fixed-pitch families and colour scheme names, listed by the dialog.
    required property var fonts
    required property var schemes
    // Installed Qt Quick Controls styles and the one this process started with.
    required property var styles
    // The themes of the Termigator style (PreferencesController.themes).
    required property var themes
    required property string runningStyle
    required property string runningTheme
    // The windows have an alpha channel now (PreferencesController.alphaWindows).
    required property bool runningAlpha
    // The PreferencesDialog (Restart now applies and closes it).
    required property var dialog
    readonly property string chosenStyle: prefsWindow?.draft?.quick_style ?? ""
    readonly property bool ownStyle: chosenStyle === "Termigator.Style"
    // The chosen theme while that style is chosen, else null.
    readonly property var theme: ownStyle ? themes.find(t => t.id === prefsWindow.draft.theme) ?? null : null
    // An installed style other than the running one (a configured one that is not offered any
    // more falls back to the default at start: nothing to restart for).
    readonly property bool styleChanged: page.styles.indexOf(page.chosenStyle) >= 0 && page.chosenStyle.toLowerCase() !== page.runningStyle.toLowerCase()
    // Other styles show Qt's own icons, which keep the old icon theme until a restart.
    // Apply / OK then asks whether to restart now (ShellWindow.askRestart).
    readonly property bool needsRestart: styleChanged || themeNeedsRestart || opacityNeedsRestart
    // Windows: see-through needs alpha windows, which are only made when it is on at start (an
    // alpha window lets the desktop show through a remote desktop in a tab).
    readonly property bool opacityNeedsRestart: page.windows && ((page.prefsWindow?.draft?.background_opacity ?? 100) < 100) !== page.runningAlpha
    // KDE's two styles and ours follow the palette live.
    readonly property bool themeNeedsRestart: !["org.kde.desktop", "org.kde.breeze", "Termigator.Style"].includes(page.runningStyle) && page.runningTheme !== "" && (page.dialog.draft?.ui_theme ?? page.runningTheme) !== page.runningTheme

    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Terminal")
    }
    PrefCombo {
        key: "font_family"
        freeText: true
        placeholder: page.windows ? qsTr("Automatic (Cascadia Code, Consolas, …)") : qsTr("Konsole's default profile")
        model: page.fonts
        Kirigami.FormData.label: qsTr("Font:")
    }
    PrefSpin {
        key: "font_size"
        from: 0
        to: 72
        suffix: qsTr(" pt")
        special: page.windows ? qsTr("Default (11 pt)") : qsTr("Konsole's default")
        Layout.maximumWidth: 160
        Kirigami.FormData.label: qsTr("Font size:")
    }
    PrefCombo {
        key: "color_scheme"
        freeText: true
        placeholder: page.ownStyle ? qsTr("The theme's") : page.windows ? qsTr("Breeze (default)") : qsTr("Konsole's default profile")
        model: [""].concat(page.schemes)
        Kirigami.FormData.label: qsTr("Color scheme:")
    }
    // launch.background_opacity / background_blur (termigator_core::terminal_background); unset,
    // the Konsole colour scheme's Opacity / Blur. Only the default background, as in Konsole.
    PrefSpin {
        key: "background_opacity"
        from: 30
        to: 100
        stepSize: 5
        suffix: " %"
        Layout.maximumWidth: 160
        tip: qsTr("How much of the terminal's background covers what is behind the window; the text and colored cells stay solid.")
        Kirigami.FormData.label: qsTr("Background opacity:")
    }
    PrefCheck {
        key: "background_blur"
        visible: !page.windows
        enabled: (page.prefsWindow?.draft?.background_opacity ?? 100) < 100
        text: qsTr("Blur what shows through (KDE)")
    }
    PrefCheck {
        key: "blinking_cursor"
        text: qsTr("Blinking cursor")
    }
    PrefHint {
        text: qsTr("An SSH entry's own font or color scheme (in its Appearance group) still wins.")
    }
    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Window")
    }
    // window.sidebar_side: the Hosts / Files dock left or right of the terminals.
    PrefCombo {
        key: "sidebar_side"
        model: [
            {
                "text": qsTr("Left of the terminals (default)"),
                "value": "left"
            },
            {
                "text": qsTr("Right of the terminals"),
                "value": "right"
            }
        ]
        Kirigami.FormData.label: qsTr("Hosts / Files panel:")
    }
    PrefCheck {
        key: "sidebar_keep_tab"
        text: qsTr("Stay on the chosen tab when a session opens")
        tip: qsTr("Off: an SSH session or a local shell brings Files to the front, other tabs bring Hosts back.\nAlso in the right-click menu of the Hosts and Files tabs.")
    }
    PrefCombo {
        key: "quick_style"
        // The configured style stays listed even if it is not installed (it then falls back).
        model: (page.styles.indexOf(page.chosenStyle) < 0 && page.chosenStyle !== "" ? [page.chosenStyle] : []).concat(page.styles).map(s => ({
            text: s === "Termigator.Style" ? "Termigator" : s === (page.windows ? "org.kde.breeze" : "org.kde.desktop") ? qsTr("Breeze (KDE)") : s,
            value: s
        }))
        Kirigami.FormData.label: qsTr("Interface style:")
    }
    PrefCombo {
        key: "theme"
        visible: page.ownStyle
        model: page.themes.map(t => ({
                    "text": t.name,
                    "value": t.id
                }))
        Kirigami.FormData.label: qsTr("Theme:")
    }
    PrefCombo {
        id: themeCombo

        key: "ui_theme"
        enabled: page.theme === null || page.theme.light !== null // else always dark
        model: [
            {
                "text": qsTr("Automatic (follow the desktop)"),
                "value": "auto"
            },
            {
                "text": qsTr("Light"),
                "value": "light"
            },
            {
                "text": qsTr("Dark"),
                "value": "dark"
            }
        ]
        Kirigami.FormData.label: qsTr("Colors:")
    }
    // The accent: the theme's, the desktop's (KDE's accent colour, the macOS / Windows one) or one chosen here.
    RowLayout {
        id: accentRow

        readonly property string current: page.prefsWindow?.draft?.accent_color ?? ""
        readonly property bool themed: !!page.theme?.dark.accent
        readonly property bool custom: current.startsWith("#")
        readonly property int index: custom ? (themed ? 2 : 1) : themed && current === "desktop" ? 1 : 0

        Kirigami.FormData.label: qsTr("Accent color:")
        Layout.fillWidth: true

        QQC2.ComboBox {
            id: accentMode

            objectName: "accent_color"
            Layout.fillWidth: true
            model: accentRow.themed ? [qsTr("The theme's"), qsTr("Follow the desktop"), qsTr("Custom…")] : [qsTr("Follow the desktop"), qsTr("Custom…")]
            currentIndex: accentRow.index
            // A new model resets the index without running the binding again.
            onModelChanged: currentIndex = Qt.binding(() => accentRow.index)
            onActivated: index => {
                if (index === count - 1)
                    accentRow.choose();
                else if (accentRow.themed)
                    page.prefsWindow.edit("accent_color", index === 0 ? "" : "desktop");
                else if (accentRow.current !== "desktop")
                    page.prefsWindow.edit("accent_color", "");
                // A cancelled choice shows the stored state again.
                currentIndex = Qt.binding(() => accentRow.index);
            }
            Accessible.name: qsTr("Accent color")
        }
        QQC2.Button {
            visible: accentRow.custom
            // org.kde.desktop leaves a custom contentItem's padding at 0, so the swatch would
            // cover the frame; other styles have their own margins.
            padding: Kirigami.Units.smallSpacing
            onClicked: accentRow.choose()
            Accessible.name: qsTr("Choose the accent color")
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.text: accentRow.current
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

            contentItem: Rectangle {
                implicitWidth: Kirigami.Units.iconSizes.smallMedium * 2
                implicitHeight: Kirigami.Units.iconSizes.smallMedium
                radius: Kirigami.Units.cornerRadius
                color: accentRow.custom ? accentRow.current : "transparent"
                border.color: Kirigami.Theme.textColor
                border.width: 1
            }
        }

        function choose() {
            accentDialog.selectedColor = accentRow.custom ? accentRow.current : Kirigami.Theme.highlightColor;
            accentDialog.open();
        }

        ColorDialog {
            id: accentDialog

            title: qsTr("Accent color")
            onAccepted: page.prefsWindow.edit("accent_color", String(selectedColor))
        }
    }
    PrefHint {
        objectName: "style_restart_hint"
        visible: page.needsRestart
        text: qsTr("This takes effect after Termigator is restarted; Apply or OK offers to restart now. The open tabs are reopened (local shells start afresh, remote sessions connect again).")
    }
    PrefCheck {
        key: "host_list_detailed"
        text: qsTr("Two-line host list (user@host under each name)")
    }
    PrefCheck {
        key: "active_pane_line"
        text: qsTr("Line over the active pane when the window is split")
    }
    PrefCheck {
        key: "animations"
        text: qsTr("Animations")
        tip: qsTr("Short ones: the side panel, folders, menus and windows.\nWith animations turned off in the system there are none here either.")
    }
    PrefCheck {
        key: "resource_footer"
        text: qsTr("Resource footer (CPU, RAM, disk, network)")
        tip: qsTr("Off: nothing is read, and no extra connection is opened to a host for it.")
    }
    PrefCombo {
        key: "resource_footer_place"
        enabled: page.prefsWindow?.draft?.resource_footer ?? true
        model: [
            {
                "text": qsTr("Once, for the active pane"),
                "value": "one"
            },
            {
                "text": qsTr("In every pane"),
                "value": "panes"
            }
        ]
        Kirigami.FormData.label: qsTr("Footer shown:")
    }
    PrefCombo {
        key: "resource_footer_style"
        enabled: page.prefsWindow?.draft?.resource_footer ?? true
        model: [
            {
                "text": qsTr("Colorful"),
                "value": "color"
            },
            {
                "text": qsTr("Quiet (color only on warnings)"),
                "value": "quiet"
            }
        ]
        Kirigami.FormData.label: qsTr("Footer style:")
    }
    // Shown only once Automatic is picked here: Light and Dark apply at once and need no note.
    PrefHint {
        objectName: "auto_theme_hint"
        visible: page.themePicked && !page.ownStyle && (page.prefsWindow?.draft?.ui_theme ?? "") === "auto"
        text: page.windows ? qsTr("Automatic follows Windows' app mode.") : qsTr("Automatic takes effect after Termigator is restarted: in a KDE Plasma session it follows Plasma, on other desktops Termigator uses its own Breeze look.")
    }

    Connections {
        target: themeCombo

        function onActivated() {
            page.themePicked = true;
        }
    }
    Connections {
        target: page.dialog

        function onVisibleChanged() {
            page.themePicked = false;
        }
    }
}
