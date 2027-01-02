import QtQuick
import Termigator

// Check of RDP tabs with a real server (tests/live_rdp_tab.rs, Windows): the shared login "ops" is
// alice, her tab connects; a second one (`--rdp-late=<port>`) finds no server, then "ops" becomes bob
// and Reconnect has to log in as bob with bob's password. The server knows both users, so a name
// sent with the other's password would not get in. Passwords are never printed.
Item {
    id: check

    required property var shell
    readonly property var area: shell.panesArea
    readonly property var backend: shell.vaultHost.backend
    property int step: 0
    property int ticks: 0
    property int closed: 0
    property var tab: null

    function arg(name) {
        return Qt.application.arguments.filter(a => a.startsWith(name + "=")).map(a => a.slice(name.length + 1))[0] || "";
    }

    function fail(what) {
        clock.stop();
        console.error("termigator rdp live: FAILED at step " + step + ": " + what);
        Qt.exit(1);
    }

    function open(host, port) {
        const count = area.tabList.length;
        area.openConnection(JSON.stringify({
            "protocol": "rdp",
            "label": "desk " + port,
            "host": host,
            "port": Number(port),
            "credential": "ops"
        }));
        if (area.tabList.length !== count + 1)
            fail("no RDP tab");
        tab = area.activeTab;
        if (!tab.session)
            fail("not a tab with a remote desktop");
        tab.session.closed.connect(() => closed++);
    }

    function view() {
        return area.viewOf(tab)?.views[tab.tabId] ?? null;
    }

    function connected() {
        if (tab.session.state === RdpSession.Disconnected)
            fail("disconnected: " + tab.session.message);
        // The native desktop is in the tab, in place of the status.
        return tab.session.state === RdpSession.Connected && view()?.nativeInFront;
    }

    // Each returns false to run again on the next tick.
    readonly property var steps: [() => {
            open(arg("--rdp-host"), arg("--rdp-port"));
            return true;
        }, () => connected(), () => ticks > 20 && connected(), () => {
            area.closeTab(tab);
            return true;
        }, () => closed === 1, () => {
            open("127.0.0.2", arg("--rdp-late"));
            return true;
        }, () => tab.session.state === RdpSession.Disconnected, () => {
            if (tab.session.message === "")
                fail("no reason for the end");
            const creds = JSON.parse(backend.credentialsJson());
            creds[0].user = "bob";
            creds[0].password = "bob-test-pw";
            backend.applyCredentials(JSON.stringify(creds), "[]");
            console.info("termigator rdp live: server on");
            return true;
        }, () => {
            if (ticks < 10)
                return false;
            view().reconnect();
            return true;
        }, () => connected(), () => {
            if (area.rdpHost.plans[tab.tabId].user !== "bob")
                fail("not the new user");
            area.closeTab(tab);
            return true;
        }, () => closed === 2]

    Timer {
        id: clock

        interval: 100
        running: true
        repeat: true
        onTriggered: {
            if (check.steps[check.step]()) {
                check.ticks = 0;
                if (++check.step === check.steps.length) {
                    stop();
                    console.info("termigator rdp live: ok");
                    Qt.exit(0);
                }
            } else if (++check.ticks > 400) {
                check.fail("timed out, state " + check.tab?.session?.state + " '" + check.tab?.session?.message + "'");
            }
        }
    }
}
