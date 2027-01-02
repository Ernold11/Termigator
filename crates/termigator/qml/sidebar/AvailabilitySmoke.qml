import QtQuick

Item {
    id: check

    required property var shell
    property int attempts: 0
    readonly property bool optedIn: Qt.application.arguments.includes("--availability-opt-in")

    function find(name, item) {
        if (item.objectName === name)
            return item;
        for (const child of item.children) {
            const found = find(name, child);
            if (found)
                return found;
        }
        return null;
    }

    function finish(ok, message) {
        if (!ok)
            console.error("termigator availability smoke: " + message);
        else
            console.info("termigator availability smoke: ok");
        Qt.exit(ok ? 0 : 1);
    }

    Timer {
        interval: 100
        repeat: true
        running: true
        onTriggered: {
            ++check.attempts;
            const panel = check.find("hostsPanel", check.shell.contentItem);
            if (!panel || panel.list.count < 2) {
                if (check.attempts >= 80)
                    check.finish(false, "host panel did not load");
                return;
            }
            if (!check.optedIn) {
                if (panel.availabilityEnabled)
                    check.finish(false, "availability was enabled by default");
                else if (check.attempts >= 12)
                    check.finish(true, "");
                return;
            }
            const direct = panel.availabilityByHost[0];
            const routed = panel.availabilityByHost[1];
            if (!direct || !routed) {
                if (check.attempts >= 80)
                    check.finish(false, "no worker result");
                return;
            }
            const row = panel.list.itemAtIndex(0);
            const dot = row ? check.find("availabilityMark", row) : null;
            if (!panel.availabilityEnabled || typeof direct.millis !== "number" || routed.reason !== "route" || !dot || !dot.visible) {
                check.finish(false, "missing TCP result, marker or route exclusion");
                return;
            }
            row.sessionOpen = true;
            if (dot.visible) {
                check.finish(false, "availability marker obscured the session mark");
                return;
            }
            panel.hosts.watchAvailability(false, "[]");
            check.finish(!panel.availabilityEnabled && !dot.visible && Object.keys(panel.availabilityByHost).length === 0,
                "disabling the worker retained the marker");
        }
    }
}
