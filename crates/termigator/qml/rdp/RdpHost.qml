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
// views (split, detach, attach). The settings and the password stay here per tab for Reconnect:
// never in the tab, the snapshot or the config.
Item {
    id: rhost

    required property var panes
    readonly property alias viewComponent: viewComponent
    property var plans: ({}) // tab id -> {settings, password}

    visible: false

    function openTab(plan, entryJson) {
        const session = sessionComponent.createObject(rhost);
        const tab = panes.addTab({
            "title": plan.title,
            "embedded": false,
            "live": false,
            "conn": JSON.parse(entryJson),
            "content": viewComponent,
            "session": session
        });
        plans[tab.tabId] = {
            "settings": plan.rdp,
            "password": plan.password || ""
        };
        tab.live = Qt.binding(() => session.state === RdpSession.Connecting || session.state === RdpSession.Connected);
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
        if (p && tab.session)
            tab.session.connectTo(p.settings, p.password, geometry);
    }

    Component {
        id: sessionComponent

        RdpSession {}
    }

    Component {
        id: viewComponent

        RdpView {
            rdpHost: rhost
        }
    }
}
