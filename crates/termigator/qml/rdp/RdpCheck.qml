import QtQuick
import QtQuick.Controls as QQC2
import Termigator
import Termigator.Terminal.Probe

// Smoke-only check (tests/rdp_smoke.rs): an RDP tab from its opening to its closing, on every system
// and with no server. Windows: the real control is sent to a closed local port, so it ends
// disconnected with a reason (offscreen it has no window to start in: the reason says that, and there
// is no connection to wait for); elsewhere the tab says that it needs Windows. A resize, another tab in
// front, a menu over it, a click into it and Reconnect go through the same view.
Item {
    id: check

    required property var shell
    readonly property var area: shell.panesArea
    readonly property bool windows: Qt.platform.os === "windows"
    readonly property var entry: ({
            "protocol": "rdp",
            "label": "desk",
            "host": "127.0.0.1",
            "port": 1,
            "user": "u",
            "password": "p"
        })
    readonly property var plan: ({
            "title": "desk",
            "rdp": {
                "server": "127.0.0.1",
                "port": 1,
                "user": "u",
                "domain": "",
                "fixedWidth": 0,
                "fixedHeight": 0,
                "clipboard": false,
                "sound": false,
                "microphone": false,
                "gateway": "",
                "gatewayUser": "",
                "gatewayDomain": ""
            }
        })
    property int step: 0
    property int ticks: 0
    property int closed: 0
    property int tabs: 0
    property var seenStates: []
    property var tab: null
    property var session: null
    property var view: null
    // Windows without a real window: the control cannot be created at all.
    property bool connects: false

    function fail(what) {
        clock.stop();
        console.error("termigator rdp: FAILED at step " + step + ": " + what);
        Qt.exit(1);
    }

    function find(item, matches) {
        if (matches(item))
            return item;
        for (const c of item.children) {
            const f = find(c, matches);
            if (f)
                return f;
        }
        return null;
    }

    function button() {
        return find(view, i => i instanceof QQC2.Button && i.visible);
    }

    function says(text) {
        return find(view, i => i instanceof QQC2.Label && i.visible && i.text === text) !== null;
    }

    Connections {
        target: check.session

        function onStateChanged() {
            check.seenStates.push(check.session.state);
        }
        function onClosed() {
            check.closed++;
        }
    }

    QQC2.Menu {
        id: menu

        QQC2.MenuItem {
            text: "over the tab"
        }
    }

    // Each returns false to run again on the next tick.
    readonly property var steps: [() => {
            area.newLocalShell("");
            tabs = area.tabList.length;
            tab = area.rdpHost.openTab(plan, JSON.stringify(entry));
            session = tab.session;
            return tab.title === "desk" && session.state === RdpSession.Idle;
        }, () => {
            // The first settled size connects.
            view = area.viewOf(tab)?.views[tab.tabId] ?? null;
            if (view?.session !== session)
                view = find(area, i => i.rdpHost !== undefined && i.session === session);
            return view !== null && session.state === RdpSession.Disconnected;
        }, () => {
            if (session.message === "" || !says(windows ? session.message : qsTr("RDP in a tab needs Windows.")))
                fail("no reason shown: '" + session.message + "'");
            if (tab.live || tab.connecting || !tab.connectionFailed || tab.toolTip !== session.message || tab.closeQuestion() !== "")
                fail("the tab does not show the end");
            const connecting = seenStates.indexOf(RdpSession.Connecting) >= 0;
            connects = windows && !session.message.startsWith(qsTr("The Remote Desktop control did not start"));
            if (connecting !== connects || (button() !== null) !== windows)
                fail("connecting " + seenStates + ", Reconnect " + button() + ", message " + session.message);
            shell.width += 60;
            return true;
        }, () => {
            // A new size reaches the session, but does not connect an ended one again.
            const g = view.geometry();
            return g !== null && g.width > 0 && ticks > 10;
        }, () => {
            if (session.state !== RdpSession.Disconnected)
                fail("a resize connected again");
            area.reveal(area.tabList.find(t => t !== tab));
            return true;
        }, () => {
            if (view.visible)
                return false;
            view.updateCovered();
            if (view.covered)
                fail("a hidden tab counts as covered");
            area.reveal(tab);
            return true;
        }, () => {
            if (!view.visible)
                return false;
            const p = view.mapToItem(null, view.width / 2, view.height / 2);
            menu.popup(shell.contentItem, p.x, p.y);
            return true;
        }, () => {
            // The menu is over the remote desktop, which has to step aside; gone, it is back.
            view.updateCovered();
            if (!view.covered)
                return false;
            menu.close();
            return true;
        }, () => {
            view.updateCovered();
            if (view.covered)
                return false;
            // The control reports a click and Tab; its own window is not in this scene.
            session.activated();
            if (area.activeTab !== tab)
                fail("a click did not make the pane active");
            session.focusReleased();
            if (!shell.activeFocusItem)
                fail("Tab left the remote desktop for nowhere");
            seenStates = [];
            if (!windows)
                return true;
            const b = button();
            const p = b.mapToItem(null, b.width / 2, b.height / 2);
            Probe.click(b.Window.window, p.x, p.y, Qt.LeftButton, 1, 0); // qmllint disable unqualified
            return true;
        }, () => {
            return !connects || seenStates.indexOf(RdpSession.Connecting) >= 0 && session.state === RdpSession.Disconnected;
        }, () => {
            area.closeTab(tab);
            return true;
        }, () => {
            return closed === 1 && area.tabList.length === tabs && Object.keys(area.rdpHost.plans).length === 0;
        }]

    Timer {
        id: clock

        interval: 50
        running: true
        repeat: true
        onTriggered: {
            if (check.steps[check.step]()) {
                check.ticks = 0;
                if (++check.step === check.steps.length) {
                    stop();
                    console.info("termigator rdp: ok");
                    Qt.exit(0);
                }
            } else if (++check.ticks > 800) {
                check.fail("timed out, state " + check.session?.state + " '" + check.session?.message + "'");
            }
        }
    }
}
