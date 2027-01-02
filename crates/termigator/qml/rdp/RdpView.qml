import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import Termigator

// The view of an RDP tab (RdpHost.viewComponent): the remote desktop's native window
// (`tab.session.window`, the Remote Desktop control) embedded with WindowContainer, so it is
// clipped to the tab and moves and resizes with it (split, detach, maximise, another screen).
// Made per place the tab is shown; the session stays in the tab.
//
// Size: the tab's area in device pixels goes to the session after it has settled (resizeDelay)
// as PanesController.rdpGeometry; hidden (another tab current) or minimised sends nothing, and
// the newest size follows when it is shown again. A DPI change (another screen, a new scale)
// sends the new scale with the size. The first size starts the connection.
//
// A native window is always above the scene, so the remote desktop steps aside while a QML
// popup (menu, dialog) overlaps the tab or a tab is dragged, and the status shows instead.
FocusScope {
    id: view

    required property var tab
    required property var rdpHost
    readonly property var session: tab ? tab.session : null
    readonly property var area: rdpHost.panes
    readonly property real ratio: Screen.devicePixelRatio
    readonly property bool minimized: Window.window !== null && Window.window.visibility === Window.Minimized
    readonly property int rdpState: session ? session.state : RdpSession.Idle
    readonly property int resizeDelay: 300
    property bool covered: false
    readonly property bool showRemote: visible && !minimized && !covered && area.tabDrag === null && rdpState === RdpSession.Connected
    readonly property bool nativeInFront: container.visible && container.window !== null
    onShowRemoteChanged: if (session)
        session.setShown(showRemote)
    // The window stays opaque all the time the tab is on screen, menus over it included.
    readonly property bool onScreen: visible && !minimized && rdpState === RdpSession.Connected
    onOnScreenChanged: if (session)
        session.setOpaque(onScreen)

    // The session's geometry for this view's size now, or null when there is nothing to show.
    function geometry() {
        const g = JSON.parse(area.controller.rdpGeometry(width * ratio, height * ratio, ratio));
        return g.width ? g : null;
    }

    function pushGeometry() {
        if (!session || !visible || minimized)
            return;
        const g = geometry();
        if (!g)
            return;
        if (rdpState === RdpSession.Idle)
            rdpHost.connectTab(tab, g);
        else
            session.resize(g);
    }

    function reconnect() {
        const g = geometry();
        if (g)
            rdpHost.connectTab(tab, g);
    }

    // Whether a visible popup of the overlay overlaps this view.
    function updateCovered() {
        const o = QQC2.Overlay.overlay;
        if (!o || !visible) {
            covered = false;
            return;
        }
        const me = view.mapToItem(o, 0, 0, view.width, view.height);
        covered = o.children.some(c => c.visible && c.width > 0 && c.height > 0 && c.x < me.x + me.width && me.x < c.x + c.width && c.y < me.y + me.height && me.y < c.y + c.height);
    }

    onWidthChanged: resizeTimer.restart()
    onHeightChanged: resizeTimer.restart()
    onRatioChanged: resizeTimer.restart()
    onVisibleChanged: {
        resizeTimer.restart();
        updateCovered();
    }
    onMinimizedChanged: resizeTimer.restart()
    Component.onCompleted: resizeTimer.restart()

    Timer {
        id: resizeTimer

        interval: view.resizeDelay
        onTriggered: view.pushGeometry()
    }

    // Popups open, move and animate: checked all the time a remote desktop can be on screen (the
    // native window would hide a popup of the scene, so it is hidden instead).
    Timer {
        interval: 150
        repeat: true
        running: view.visible && view.rdpState === RdpSession.Connected
        onTriggered: view.updateCovered()
        onRunningChanged: view.updateCovered()
    }

    Connections {
        target: view.session

        // A click into the remote desktop: this pane becomes the active one, the QML focus here.
        function onActivated() {
            const pv = view.area.viewOf(view.tab);
            if (pv && pv.paneId >= 0)
                view.area.setActive(pv.paneId);
            container.forceActiveFocus();
        }
        // Tab out of the remote desktop: on to the next control of the window.
        function onFocusReleased() {
            view.nextItemInFocusChain(true).forceActiveFocus();
        }
    }

    WindowContainer {
        id: container

        anchors.fill: parent
        window: view.session ? view.session.window : null
        visible: view.showRemote
        focus: true
        // The keyboard goes where the QML focus is: into the remote desktop, or back to the
        // window (a click elsewhere must not leave the keys with the control).
        onActiveFocusChanged: view.session.setFocused(activeFocus && visible)
        onVisibleChanged: view.session.setFocused(activeFocus && visible)
    }

    // Opaque under the status: a see-through window (Background opacity < 100 %) would show the desktop.
    Rectangle {
        anchors.fill: parent
        visible: !container.visible
        color: Kirigami.Theme.backgroundColor
    }

    ColumnLayout {
        anchors.centerIn: parent
        width: Math.min(implicitWidth, parent.width - 2 * Kirigami.Units.largeSpacing)
        visible: !container.visible
        spacing: Kirigami.Units.largeSpacing

        Kirigami.Heading {
            Layout.fillWidth: true
            level: 3
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            text: view.tab ? view.tab.title : ""
        }
        QQC2.BusyIndicator {
            Layout.alignment: Qt.AlignHCenter
            visible: view.rdpState === RdpSession.Connecting
            running: visible
        }
        QQC2.Label {
            Layout.fillWidth: true
            Layout.maximumWidth: Kirigami.Units.gridUnit * 30
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: {
                if (!view.session || !view.session.available)
                    return qsTr("RDP in a tab needs Windows.");
                switch (view.rdpState) {
                case RdpSession.Idle:
                case RdpSession.Connecting:
                    return qsTr("Connecting…");
                case RdpSession.Disconnected:
                    return view.session.message !== "" ? view.session.message : qsTr("Disconnected.");
                default:
                    return view.covered ? qsTr("The remote desktop is back when the menu or dialog closes.") : "";
                }
            }
        }
        QQC2.Button {
            Layout.alignment: Qt.AlignHCenter
            visible: view.rdpState === RdpSession.Disconnected && view.session.available
            text: qsTr("Reconnect")
            icon.name: "view-refresh"
            onClicked: view.reconnect()
        }
    }
}
