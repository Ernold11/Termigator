pragma ComponentBehavior: Bound
import QtQuick
import Termigator

// RDP inside a tab (Windows): PanesArea instantiates one and calls openTab for a `{rdp}` plan
// (PanesController.connectionPlan); the rest happens here and in RdpView.qml.
//
//   viewComponent        the content of an RDP tab (an RdpView for `tab.session`)
//   openTab(plan, entryJson)   a tab whose session connects as soon as its view has a size
//   connectTab(tab, geometry)  connects (again) at `geometry` (PanesController.rdpGeometry)
//
// The session (RdpSession, rdp_native.h) belongs to the tab (`tab.session`) and outlives its
// views (split, detach, attach). The settings stay here per tab; Reconnect reads them
// and the password again from the entry.
Item {
    id: rhost

    required property var panes
    readonly property alias viewComponent: viewDelegate
    property var plans: ({}) // tab id -> the session's settings

    visible: false

    function openTab(plan, entryJson) {
        const session = sessionComponent.createObject(rhost);
        const tab = panes.addTab({
            "title": plan.title,
            "embedded": false,
            "live": false,
            "conn": JSON.parse(entryJson),
            "content": viewDelegate,
            "session": session
        });
        plans[tab.tabId] = plan.rdp;
        tab.live = Qt.binding(() => session.state === RdpSession.Connecting || session.state === RdpSession.Connected);
        tab.connecting = Qt.binding(() => session.state === RdpSession.Connecting);
        tab.connectionFailed = Qt.binding(() => session.state === RdpSession.Disconnected && session.message !== "");
        tab.iconName = Qt.binding(() => session.state === RdpSession.Disconnected ? "network-disconnect" : "");
        tab.toolTip = Qt.binding(() => {
            switch (session.state) {
            case RdpSession.Connecting:
                return qsTr("%1 — connecting…").arg(plan.title);
            case RdpSession.Disconnected:
                return session.message !== "" ? session.message : qsTr("%1 — disconnected").arg(plan.title);
            default:
                return qsTr("%1 — remote desktop").arg(plan.title);
            }
        });
        tab.closeQuestion = () => tab.live && panes.shell.controller.windowBool("confirm_close_tab", true) ? qsTr("This remote desktop is still connected. Close the tab?") : "";
        tab.closing.connect(() => {
            delete plans[tab.tabId];
            session.closed.connect(() => session.destroy());
            session.close();
        });
        return tab;
    }

    function connectTab(tab, geometry) {
        const p = plans[tab.tabId];
        if (!p || !tab.session)
            return;
        const login = panes.controller.tabLogin(JSON.stringify(tab.conn), "", "");
        if (login.locked && panes.unlockVault)
            panes.unlockVault(() => connectTab(tab, geometry));
        else if (login.stop !== undefined)
            panes.message(login.stop);
        else {
            // The fresh settings with the fresh password: never one user's password for another.
            plans[tab.tabId] = login.rdp || p;
            tab.session.connectTo(plans[tab.tabId], login.password || "", geometry);
        }
    }

    Component {
        id: sessionComponent

        RdpSession {}
    }

    Component {
        id: viewDelegate

        RdpView {
            rdpHost: rhost
        }
    }
}
