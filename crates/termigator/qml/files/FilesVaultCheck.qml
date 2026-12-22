import QtQuick

// Smoke-only, offscreen: Files pointed at a host whose saved password is sealed while the vault
// is locked. The listing cannot start; the panel must offer a vault banner with Unlock…, and the
// button must ask for the master password.
Item {
    id: check

    required property var shell
    property var panel: null
    property int step: 0
    property int waited: 0

    function find(name, item) {
        if (item.objectName === name)
            return item;
        for (const c of item.children) {
            const f = find(name, c);
            if (f)
                return f;
        }
        return null;
    }
    function bail(why) {
        console.error("files vault check: FAILED at step " + step + ": " + why);
        Qt.exit(1);
    }
    readonly property var entry: ({
            "label": "box",
            "host": "h",
            "user": "u",
            "password": "enc:v2:AAAA"
        })

    readonly property var steps: [
        () => {
            shell.sideTabBar.currentIndex = 1;
            panel = find("filesPanel", shell.contentItem);
            if (!panel)
                return bail("no Files panel");
            panel.files.setTarget(JSON.stringify(entry), "box");
        },
        () => {
            if (panel.files.busy || !panel.files.vaultLocked)
                return false;
            const banner = find("filesVaultBanner", panel);
            if (!banner || !banner.visible)
                return bail("no vault banner (vaultLocked " + panel.files.vaultLocked + ")");
            const text = find("filesVaultText", panel);
            if (!text || !text.visible)
                return bail("no vault text");
            const unlock = find("filesUnlockButton", panel);
            if (!unlock || !unlock.visible)
                return bail("no Unlock button");
            unlock.click();
        },
        () => {
            const prompt = check.shell.vaultHost ? check.shell.vaultHost.lastPrompt : null;
            if (!prompt || !prompt.visible)
                return bail("Unlock did not ask for the master password");
            console.log("files vault check: done");
            Qt.exit(0);
        }
    ]

    Timer {
        interval: 200
        repeat: true
        running: true
        onTriggered: {
            if (check.waited % 25 === 5)
                console.log("files vault check: step", check.step, "busy", check.panel ? check.panel.files.busy : "-", "locked", check.panel ? check.panel.files.vaultLocked : "-", "status:", check.panel ? check.panel.files.status : "-");
            if (++check.waited > 200)
                return check.bail("timeout, status: " + panel.files.status);
            let result;
            try {
                result = check.steps[check.step]();
            } catch (e) {
                check.bail("step " + check.step + " threw: " + e);
                return;
            }
            if (result !== false) {
                check.step++;
                check.waited = 0;
            }
        }
    }
}
