import QtQuick

// Smoke-only check (tests/theme_smoke.rs): switches Preferences → Colours to the theme named by
// `--switch-theme=<light|dark>` (and the accent colour to `--accent=#rrggbb`, the Termigator style's
// theme to `--theme=<id>`, when given) and applies it, then prints the window's selection colour and
// how often the light / dark scheme changed since, and saves the toolbar (<file>.bar.png) and
// the window content, so a switch without a restart can be inspected.
Item {
    id: check

    required property var shell
    readonly property string target: Qt.application.arguments.filter(a => a.startsWith("--switch-theme=")).map(a => a.slice(15))[0] || "dark"
    readonly property var accent: Qt.application.arguments.filter(a => a.startsWith("--accent=")).map(a => a.slice(9))[0]
    readonly property var theme: Qt.application.arguments.filter(a => a.startsWith("--theme=")).map(a => a.slice(8))[0]
    property int schemeChanges: 0

    Connections {
        target: Application.styleHints

        function onColorSchemeChanged() {
            check.schemeChanges++;
        }
    }

    Timer {
        interval: 1500
        running: true
        onTriggered: {
            check.shell.openPreferences();
            const dlg = check.shell.preferencesDialog;
            const draft = Object.assign({}, dlg.draft);
            draft.ui_theme = check.target;
            if (check.accent !== undefined)
                draft.accent_color = check.accent;
            if (check.theme !== undefined)
                draft.theme = check.theme;
            dlg.draft = draft;
            dlg.apply();
            dlg.close();
            grab.start();
        }
    }

    Timer {
        id: grab

        interval: 1500
        onTriggered: {
            const file = check.shell.controller.smokeTestShot;
            console.log("termigator smoke: highlight " + check.shell.palette.highlight);
            console.log("termigator smoke: scheme changes " + check.schemeChanges);
            check.shell.header.grabToImage(bar => {
                bar.saveToFile(file.replace(/\.png$/, ".bar.png"));
                check.shell.contentArea.grabToImage(r => Qt.exit(r.saveToFile(file) ? 0 : 2));
            });
        }
    }

    Timer {
        interval: 30000
        running: true
        onTriggered: Qt.exit(4)
    }
}
