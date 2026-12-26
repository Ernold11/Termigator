import QtQuick
import org.kde.kirigami as Kirigami
import Termigator

// Smoke-only check (tests/theme_smoke.rs): every submenu entry of the ☰ menu (Session, Tools,
// Settings, Help, More and the ones inside) asks for a small icon. Such an entry takes its whole
// icon from its Menu; with no size set there it asked for 0x0, the theme icon's natural size, which
// depends on the icon engine of the moment (Fusion / FluentWinUI3 drew Session, Tools, ... larger
// than the other entries until an Apply in Preferences reloaded the icon theme).
// Prints "menu icon <title> <w>x<h>" for a wrong one and exits 3, else 0.
Item {
    id: check

    required property var shell

    PreferencesController {
        id: prefs
    }

    function wrong(menu) {
        // org.kde.breeze gives every entry of a menu the size of its text (14 px on Windows).
        const small = prefs.runningStyle() === "org.kde.breeze" ? Kirigami.Units.iconSizes.sizeForLabels : Kirigami.Units.iconSizes.small;
        const bad = [];
        for (let i = 0; i < menu.count; ++i) {
            const sub = menu.menuAt(i);
            if (!sub)
                continue;
            const item = menu.itemAt(i);
            if (item.icon.name !== "" && (item.icon.width !== small || item.icon.height !== small))
                bad.push(`${item.text} ${item.icon.width}x${item.icon.height}`);
            bad.push(...wrong(sub));
        }
        return bad;
    }

    Timer {
        interval: 1000
        running: true
        onTriggered: {
            const menu = check.shell.shellActions.buildHamburger(check.shell, {});
            const bad = check.wrong(menu);
            console.log(`menu icons checked: ${menu.count} entries`);
            for (const b of bad)
                console.log("menu icon " + b);
            Qt.exit(bad.length === 0 ? 0 : 3);
        }
    }

    Timer {
        interval: 30000
        running: true
        onTriggered: Qt.exit(4)
    }
}
