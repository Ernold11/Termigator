pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import QtQuick.Window
import Qt.labs.platform as Platform
import org.kde.kirigami as Kirigami
import Termigator
import "keys.js" as KeyNames

// Main window.
//
// Where the other areas plug in:
//   hostsPanel / filesPanel      side-tab contents (host sidebar, Files) — placeholders below
//   panesComponent               the terminal panes (qml/panes/PanesArea.qml)
//   shellActions.handle(id, fn)  menu, toolbar and window-shortcut actions (ShellActions.qml)
//   quickConnectHandler          set by panes/terminal: fn(text) -> error text, "" once a tab opened
//   Opening tabs — panes/terminal set these, the sidebar (and others) call them:
//   openConnection               fn(entryJson): a connection or favorite entry
//                                (_open_connection_at / _open_favorite_at)
//   openInner                    fn(inner, title, mode, extraEnvJson): a command (_open_inner;
//                                extraEnvJson "" or a JSON object of strings)
//   newLocalShell                fn(shellPath): "" = the default shell (_new_local_shell)
//   newLocalShellAt              fn(shellPath, cwd): the local shell starting in folder `cwd`
//   openFilesTab                 Files sets: fn(entryJson) the Files panel for an entry (_open_files_tab)
//   openCommanderTab             Files sets: fn(entryJson?) a Commander tab (two columns, one
//                                transfer queue); with an entry the right side starts at that host
//   scpTransfer                  Files sets, sidebar calls: fn(entryJson, upload) the host menu's one-shot scp
//   panesArea                    the loaded panesComponent (PanesArea): Files follows its activeTab
//   sideTabBar / filesHost       the side dock's tab bar (Files switches Hosts / Files) and the FilesHost
//   openEditor                   editors set, sidebar calls: fn(kind, entryJson, defaultGroup, onAccepted, storedJson)
//                                kind: ssh|rdp|vnc|telnet|serial|favorite; entryJson: the entry
//                                (Value::to_json) or "" for a new one; onAccepted(dataJson) after
//                                OK — the sidebar validates, stores and persists
//   saveToHosts                  sidebar sets, panes call: fn(conn) the tab menu's "Add to Hosts…"
//                                (conn: PaneTab.conn)
//   openBulkEdit                 tools set, sidebar calls: fn(count, groups, done) — "Edit N entries…"; done(changes)
//                                after OK when something was ticked
//   panes                        panes set: the PanesArea (tools hang disconnectNotice / testConnection on it)
//   unlockVault                  vault sets: fn(retry, cancelled) asks for the master password when the vault is
//                                locked; retry() once unlocked, else
//                                cancelled() (optional). PanesArea.unlockVault follows it; Files (scp)
//                                and tunnels call it before they reveal a saved password.
//   liveSessions, activeTransfers, runningTunnels   panes / Files / tools, for the close question
//   multiexecTargets             terminal: the number of MultiExec targets while it is on, else -1
//   listSummary                  sidebar: the status-bar summary of the host list
//   shuttingDown()               the window is closing for good: snapshot, stop jobs
//   notify(text)                 a success message in the status bar for 6 s
//   terminalBackground           {opacity, blur} of Settings → Appearance; seeThrough: below 100 %,
//                                the window is transparent and only the terminals let it show (they
//                                also ask KWin for the blur, for whichever window they are in)
QQC2.ApplicationWindow {
    id: root

    readonly property alias controller: appController
    readonly property alias shellActions: appActions
    readonly property alias followTimer: followTimer
    readonly property alias closeBox: dialogs.closeMessageBox
    readonly property alias closeChoiceBox: dialogs.closeChoice
    readonly property alias restartBox: dialogs.restartMessageBox
    readonly property alias sessionEnd: sessionEndWatch
    readonly property alias contentArea: split
    readonly property alias tray: trayCtl
    readonly property alias trayQuitItem: trayCtl.quitItem
    readonly property alias trayShowItem: trayCtl.showItem
    readonly property alias trayHideItem: trayCtl.hideItem
    readonly property alias side: side
    readonly property alias tools: tools
    readonly property alias sideTabBar: sideTabs
    readonly property alias sideTabMenu: sideTabMenu
    readonly property alias filesHost: filesHost
    readonly property var panesArea: panesLoader.item
    // The update banner (tests read its version).
    readonly property var updates: updateBanner

    // The host list (qml/sidebar); it binds listSummary itself.
    property Component hostsPanel: Component {
        HostsPanel {
            shell: root
        }
    }
    // The Files side tab (qml/files); FilesHost sets openFilesTab / openCommanderTab / scpTransfer.
    property Component filesPanel: FilesSidePanel {
        shell: root
    }
    property Component panesComponent: PanesArea {
        shell: root
        unlockVault: root.unlockVault ? ((retry, cancelled) => root.unlockVault(retry, cancelled)) : null
    }
    property var quickConnectHandler: null
    property var openConnection: null
    property var openUrl: url => Qt.openUrlExternally(url) // the smoke check replaces it (no xdg-open)
    property var openInner: null
    property var newLocalShell: null
    property var newLocalShellAt: null
    property var openFilesTab: null
    property var openCommanderTab: null
    property var commanderQuestion: null
    property var scpTransfer: null
    property var openEditor: null
    property var openBulkEdit: null
    property var saveToHosts: null
    property var panes: null
    property var unlockVault: null
    property int liveSessions: 0
    property int activeTransfers: 0
    property int runningTunnels: 0
    property int multiexecTargets: -1
    property string multiexecNames // the targets' labels for the banners
    property string listSummary: ""

    property bool toolbarVisible: appController.windowBool("toolbar", true)
    // window.menubar: hidden by default, the toolbar's ☰ holds the menus (KDE's KHamburgerMenu).
    // One of the two always shows, or the menus could not be reached.
    property bool menubarVisible: appController.windowBool("menubar", false)
    // Windows: a lone Alt (installAltTapMenu in shell_native) shows the hidden menu bar with its first
    // menu open, as Windows applications do; the bar hides again once its menus are closed.
    property bool menubarPeek: false
    property bool sidebarVisible: true
    // A tab with its own side-panel state (a Commander tab: hidden when it opens) is a key here,
    // tabId → visible; the other tabs share sharedSidebarVisible. sidebarTab: whose state shows now.
    property var tabSidebar: ({})
    property bool sharedSidebarVisible: true
    property string sidebarTab: ""
    onSidebarVisibleChanged: {
        if (sidebarTab !== "")
            tabSidebar[sidebarTab] = sidebarVisible;
        else
            sharedSidebarVisible = sidebarVisible;
    }
    function syncSidebar() {
        const t = panesArea ? panesArea.activeTab : null;
        const id = t && tabSidebar[String(t.tabId)] !== undefined ? String(t.tabId) : "";
        if (id === sidebarTab)
            return;
        sidebarTab = id; // first, so the change below is stored where it belongs
        sidebarVisible = id !== "" ? tabSidebar[id] : sharedSidebarVisible;
    }
    function ownSidebar(tab, visible) {
        tabSidebar[String(tab.tabId)] = visible;
        syncSidebar();
    }
    function dropSidebar(tab) {
        const id = String(tab.tabId);
        delete tabSidebar[id];
        if (sidebarTab === id) {
            sidebarTab = "";
            sidebarVisible = sharedSidebarVisible;
        }
        syncSidebar();
    }
    Connections {
        target: root.panesArea

        function onActiveTabChanged() {
            root.syncSidebar();
        }
    }
    // window.sidebar_side: the side dock right of the terminals, re-read after every save.
    property bool sidebarRight: appController.sidebarOnRight()
    onSidebarRightChanged: split.placeSide()
    // window.sidebar_keep_tab: sessions never switch the dock between Hosts and Files
    // (FilesSidePanel); re-read after every save.
    property bool sidebarKeepTab: appController.windowBool("sidebar_keep_tab", false)
    // window.commander_experimental: show "Open in Commander"; the toolbar button and File → New
    // Commander Tab are always there and ask first. Re-read after every save.
    property bool commanderOn: appController.windowBool("commander_experimental", false)
    // termigator_core::terminal_background, re-read after every save. While the terminals are
    // see-through the window is transparent: everything else paints its own background.
    property var terminalBackground: appController.terminalBackground()
    readonly property bool seeThrough: terminalBackground.opacity < 1
    // The side dock can narrow far (the Files toolbar hides icons behind its » button), and the
    // window still leaves the panes their 360 px minimum plus the splitter handle.
    readonly property real sideMinimumWidth: Math.max(140, filesLoader.item ? filesLoader.item.minimumPanelWidth : 0)
    readonly property real contentMinimumWidth: 360
    property string statusMessage: ""
    property Window shortcutsWindow: null
    // {rows, keys, mouse, detachedMouse} with the user's bindings (AppController.shortcuts()).
    property var shortcuts: appController.shortcuts()

    signal shuttingDown

    function openMenuBarMenus() {
        const open = [];
        for (let i = 0; i < menuBar.count; ++i) {
            const m = menuBar.menuAt(i);
            if (m && m.visible)
                open.push(m);
        }
        return open;
    }

    function altTapped() {
        const open = openMenuBarMenus();
        if (open.length > 0) {
            open.forEach(m => m.close());
            return;
        }
        if (menuBar.count === 0)
            return;
        if (!menuBar.visible)
            menubarPeek = true;
        // Once the bar is laid out, so the menu opens under its item.
        Qt.callLater(() => menuBar.itemAt(0).triggered());
    }

    function notify(text) {
        statusMessage = text;
        statusTimer.restart();
    }

    // A balloon from the tray icon; nothing when there is no tray.
    function trayMessage(title, text) {
        if (tray.visible && tray.supportsMessages)
            tray.showMessage(title, text, Platform.SystemTrayIcon.Warning, 5000);
    }

    function toggleVisible() { return closeFlow.toggleVisible(); }

    // window.close_action (termigator_core::close_action): what the close button, Alt+F4 and any
    // other window-manager close do — "ask" (closeChoice), "tray" (hide) or "exit" (requestQuit).
    // Without a tray icon to bring the window back it is always "exit". The smoke checks call
    // it (and set trayReady by hand: no tray offscreen).
    property bool trayReady: tray.visible
    function closeAction() { return closeFlow.closeAction(); }
    // Set by finishClose(): the window is closing for good, later close requests do nothing.
    property bool closedForGood: false
    // Whether the window was maximized when it was hidden: showNormal() would drop that.
    property bool hiddenMaximized: false
    property bool trayHintShown: false

    function hideWindow() { return closeFlow.hideWindow(); }

    // Back from the tray (or from minimized) as it was: maximized, or at its last normal geometry.
    function restoreWindow() { return closeFlow.restoreWindow(); }
    // File → Quit, the tray's Quit and the close button: the confirmation, then finishClose().
    // Not through close(): a window hidden in the tray gets no closing signal.
    // Preferences → Restart now (a new interface style): the same quit, then a new process that
    // reopens the tabs. A "No" to the confirmation cancels the restart too.
    property bool restarting: false
    // Preferences → Colours as this process started (PreferencesDialog notes it on first open).
    property string runningTheme: ""
    // The style / colours choice the restart question was last asked for (asked once per choice).
    property string restartAskedFor: ""

    function askRestart() { return dialogs.openRestart(); }
    function warn(text) { return dialogs.warn(text); }
    function openTips() { return dialogs.openTips(); }
    readonly property alias shortcutsComponent: dialogs.shortcutsComponent

    function restart() {
        restarting = true;
        requestQuit();
    }

    // The one way in for a close request on the window (onClosing): ShellClose.requestClose().
    function requestClose() { return closeFlow.requestClose(); }
    // The close dialog's "Don't ask again": window.close_action, saved at once.
    function rememberCloseAction(action) { return closeFlow.rememberCloseAction(action); }
    // Hidden in the tray: sessions, transfers, tunnels and the tabs' layout stay as they are.
    function hideToTray() { return closeFlow.hideToTray(); }

    function requestQuit() { return closeFlow.requestQuit(); }

    // The geometry of the last normal (not maximized / full screen) state: what is saved, so a
    // maximized window comes back maximized over its own normal size, not as a screen-sized one.
    property rect normalGeometry: Qt.rect(0, 0, 0, 0)
    readonly property bool onWindows: Qt.platform.os === "windows"

    function noteGeometry() { return closeFlow.noteGeometry(); }
    function finishClose() { return closeFlow.finishClose(); }

    title: "Termigator"
    color: seeThrough ? "transparent" : palette.window
    // While the terminals are see-through the window is transparent; the bars keep an opaque base
    // whatever the style draws (FluentWinUI3's tool bars are see-through, over Mica on Windows).
    background: Item {
        visible: root.seeThrough

        Rectangle {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            height: (root.menuBar && root.menuBar.visible ? root.menuBar.height : 0) + (root.header && root.header.visible ? root.header.height : 0)
            color: root.palette.window
        }
        Rectangle {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            height: root.footer && root.footer.visible ? root.footer.height : 0
            color: root.palette.window
        }
    }
    onXChanged: noteGeometry()
    onYChanged: noteGeometry()
    onWidthChanged: noteGeometry()
    onHeightChanged: noteGeometry()
    width: appController.windowInt("width", 900)
    height: {
        const h = appController.windowInt("height", 0);
        return h > 0 ? h : appController.windowInt("min_height", 560);
    }
    minimumWidth: Math.ceil((sidebarVisible ? sideMinimumWidth : 0) + contentMinimumWidth + 8)
    minimumHeight: 360
    flags: appController.windowBool("always_on_top", false) ? (Qt.Window | Qt.WindowStaysOnTopHint) : Qt.Window

    menuBar: QQC2.MenuBar {
        id: menuBar

        visible: root.menubarVisible || !root.toolbarVisible || root.menubarPeek
    }

    Timer {
        interval: 200
        repeat: true
        running: root.menubarPeek
        onTriggered: root.menubarPeek = root.openMenuBarMenus().length > 0
    }

    header: ShellToolBar {
        visible: root.toolbarVisible
        menuButtonShown: !menuBar.visible
        shellActions: appActions
        controller: appController
        commanderOn: root.commanderOn
        quickConnectHandler: root.quickConnectHandler
        onQuickConnectFailed: message => root.notify(message)
    }

    // The status bar: the summary of the side dock's tab in front (the host list, or the Files
    // panel's status line) and, in the corner, this version against the latest release the last
    // check found (a click opens its page). It goes with the side panel.
    readonly property string sideStatus: sideTabs.currentIndex === 1 ? (filesLoader.item && filesLoader.item.panel ? filesLoader.item.panel.statusText : "") : listSummary
    property var updateStatus: appController.updateStatus()

    footer: QQC2.ToolBar {
        position: QQC2.ToolBar.Footer
        visible: root.sidebarVisible
        // The text's height, not the style's toolbar height (a status bar, not a toolbar).
        implicitHeight: contentItem.implicitHeight + topPadding + bottomPadding
        topPadding: 1
        bottomPadding: 1
        leftPadding: Kirigami.Units.smallSpacing
        rightPadding: Kirigami.Units.smallSpacing

        contentItem: RowLayout {
            spacing: Kirigami.Units.largeSpacing

            QQC2.Label {
                id: statusLabel

                Layout.fillWidth: true
                text: root.statusMessage !== "" ? root.statusMessage : root.sideStatus
                elide: Text.ElideRight
                Accessible.name: qsTr("Status")
                // An elided error still reads in full.
                QQC2.ToolTip.visible: truncated && summaryHover.hovered
                QQC2.ToolTip.text: text

                HoverHandler {
                    id: summaryHover
                }
            }

            QQC2.Label {
                id: versionStatus

                readonly property var st: root.updateStatus
                readonly property bool linked: st.url !== ""

                objectName: "updateStatus"
                text: st.newer ? qsTr("Termigator %1 is available").arg(st.latest) : st.latest !== "" ? qsTr("Termigator %1 · up to date").arg(st.current) : qsTr("Termigator %1").arg(st.current)
                color: st.newer ? Kirigami.Theme.linkColor : Kirigami.Theme.disabledTextColor
                font.underline: linked && versionHover.hovered
                Accessible.role: linked ? Accessible.Link : Accessible.StaticText
                Accessible.name: text
                QQC2.ToolTip.visible: linked && versionHover.hovered
                QQC2.ToolTip.text: qsTr("Open the release page")
                QQC2.ToolTip.delay: 700

                HoverHandler {
                    id: versionHover

                    cursorShape: versionStatus.linked ? Qt.PointingHandCursor : Qt.ArrowCursor
                }
                TapHandler {
                    enabled: versionStatus.linked
                    onTapped: Qt.openUrlExternally(versionStatus.st.url)
                }
            }
        }
    }

    // Right click on the Hosts / Files tabs.
    QQC2.Menu {
        id: sideTabMenu

        objectName: "sideTabMenu"
        onAboutToShow: keepTabItem.checked = root.sidebarKeepTab

        QQC2.MenuItem {
            id: keepTabItem

            checkable: true
            text: qsTr("Stay on the chosen tab")
            onTriggered: {
                root.sidebarKeepTab = checked;
                appController.setWindowBool("sidebar_keep_tab", checked);
                appController.persist();
            }
        }
    }

    AppController {
        id: appController
    }

    // Updates: the dialog's side (download folder, signature check, handing over to the installer).
    UpdateController {
        id: updateController
    }

    // Help → Check for Updates and the banner's "Update…" (ShellUpdates.qml).
    function updateWindow() { return updateHost.updateWindow(); }

    // The update dialog's "Skip This Version".
    function skipUpdate(version) { return updateHost.skipUpdate(version); }

    // The update dialog's "Install and Restart": quit as for a restart, so the tabs come back in
    // the new version; the installer starts once the app is gone.
    function installUpdate() { return updateHost.installUpdate(); }

    function reportUpdateOutcome() { return updateHost.reportUpdateOutcome(); }

    ShellActions {
        id: appActions

        table: appController.actionsTable
        keyMap: root.shortcuts.keys
        menuWindows: Qt.platform.pluginName !== "wayland" || appController.waylandMenusFlip()
    }

    // Mouse gestures bound to actions (Ctrl+wheel zooms, as in Konsole).
    InputBindings {
        window: root
        bindings: root.shortcuts.mouse
        onTriggered: id => {
            const a = appActions.actions[id];
            if (a && a.enabled)
                a.trigger();
        }
    }

    QQC2.SplitView {
        id: split

        anchors.fill: parent
        orientation: Qt.Horizontal

        handle: SplitGrip {}

        // Reorders the two items in place: the dock and the terminals keep their content and the
        // dock its dragged width (no reload, no second layout system).
        function placeSide() {
            const at = root.sidebarRight ? 0 : 1;
            if (itemAt(at) === side)
                moveItem(at, 1 - at);
        }

        Component.onCompleted: placeSide()

        // Hosts (session tree) and Files (remote browser of the active SSH tab).
        // Its own background: the window is transparent while the terminals are see-through.
        Rectangle {
            id: side

            visible: root.sidebarVisible
            color: Kirigami.Theme.backgroundColor
            QQC2.SplitView.minimumWidth: root.sideMinimumWidth
            QQC2.SplitView.preferredWidth: {
                const lw = appController.windowInt("list_width", 0);
                return lw > 0 ? lw : 280;
            }

            ColumnLayout {
                anchors.fill: parent
                spacing: 0

                QQC2.TabBar {
                    id: sideTabs

                    Layout.fillWidth: true
                    implicitWidth: 0 // the tabs take their width from the bar, not the other way round

                    // The two tabs share the dock's width equally.
                    QQC2.TabButton {
                        width: sideTabs.width / 2
                        text: qsTr("Hosts")

                        // Not a TapHandler: with one, Qt 6.10 leaves this tab checked after a right click.
                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.RightButton
                            onClicked: sideTabMenu.popup()
                        }
                    }
                    QQC2.TabButton {
                        width: sideTabs.width / 2
                        text: qsTr("Files")

                        // Not a TapHandler: with one, Qt 6.10 leaves this tab checked after a right click.
                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.RightButton
                            onClicked: sideTabMenu.popup()
                        }
                    }
                }

                StackLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    currentIndex: sideTabs.currentIndex

                    Loader {
                        sourceComponent: root.hostsPanel
                    }
                    Loader {
                        id: filesLoader

                        sourceComponent: root.filesPanel
                    }
                }
            }
        }

        Item {
            QQC2.SplitView.fillWidth: true
            QQC2.SplitView.minimumWidth: root.contentMinimumWidth

            // Behind the banners, which are tinted, not opaque.
            Rectangle {
                width: parent.width
                height: panesLoader.y
                color: Kirigami.Theme.backgroundColor
            }

            ColumnLayout {
                anchors.fill: parent
                spacing: 0

                // A newer release on GitHub (window.check_updates).
                UpdateBanner {
                    id: updateBanner

                    Layout.fillWidth: true
                    updater: updateController
                    onChecked: root.updateStatus = appController.updateStatus()
                    onDetails: offer => {
                        root.updateWindow().present(offer);
                        version = "";
                    }
                }

                // Once after updating from a version without the setup window; any answer ends it.
                Kirigami.InlineMessage {
                    id: setupBanner

                    Layout.fillWidth: true
                    visible: root.setupOffer
                    type: Kirigami.MessageType.Information
                    showCloseButton: true
                    text: qsTr("New: import the sessions found on this computer and review the basics.")
                    Accessible.role: Accessible.AlertMessage
                    Accessible.name: text
                    actions: Kirigami.Action {
                        text: qsTr("Set Up…")
                        icon.name: "configure"
                        onTriggered: root.openSetup()
                    }
                    // The close button.
                    onVisibleChanged: {
                        if (visible || !root.setupOffer || root.closedForGood)
                            return;
                        root.setupOffer = false;
                        appController.setWindowBool("setup_done", true);
                        appController.persist();
                    }
                }

                // MultiExec banner above the terminals while it is on.
                MultiExecBanner {
                    Layout.fillWidth: true
                    shell: root
                }

                Loader {
                    id: panesLoader

                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    sourceComponent: root.panesComponent
                }
            }
        }
    }

    // Files tabs, the host menu's scp and the transfer count.
    FilesHost {
        id: filesHost

        shell: root
    }

    Timer {
        id: statusTimer

        interval: 6000
        onTriggered: root.statusMessage = ""
    }

    // window.follow_konsole: the window follows the external terminal;
    // decided once at start.
    Timer {
        id: followTimer

        interval: appController.followPollMs()
        running: appController.followEnabled()
        repeat: true
        onTriggered: appController.followTick(root.width)
    }

    Connections {
        function onFollowMove(x, y) {
            root.x = x;
            root.y = y;
        }

        target: appController
    }

    // shortcut: polls the control socket every 100 ms (a non-blocking try_recv); a queued
    // signal from the accept thread would need the server moved off this object.
    Timer {
        interval: 100
        running: true
        repeat: true
        onTriggered: appController.pollControl()
    }

    Connections {
        target: appController

        function onShortcutsChanged() {
            root.shortcuts = appController.shortcuts();
        }

        function onConfigChanged() {
            root.terminalBackground = appController.terminalBackground();
            root.updateStatus = appController.updateStatus();
        }

        function onRemoteCommand(command) {
            if (command === "toggle" && root.visible && root.visibility !== Window.Minimized && root.active)
                root.hideWindow();
            else
                root.restoreWindow();
        }

        function onWarning(text) {
            dialogs.warn(text);
        }
    }

    // The close button, Alt+F4, the taskbar's Close, Windows' close message: all arrive here.
    onClosing: close => {
        close.accepted = false;
        root.requestClose();
    }

    SessionEnd {
        id: sessionEndWatch
    }

    // The session ends with the window hidden in the tray: Qt quits without a closing signal (only
    // visible windows get one), so the shutdown work runs here.
    Connections {
        target: Qt.application

        function onAboutToQuit() {
            if (sessionEndWatch.ending && !root.closedForGood)
                root.finishClose();
        }
    }

    // Settings → Configure Termigator… — created on first use (ShellDialogs.qml).
    readonly property var preferencesDialog: dialogs.preferences

    function openPreferences() { return dialogs.openPreferences(); }
    // The setup window (SetupDialog.qml), null until first opened.
    readonly property var setupWindow: dialogs.setup
    function openSetup() { return dialogs.openSetup(); }
    // The banner that offers the setup to a config from before it existed.
    property bool setupOffer: false
    readonly property alias setupBanner: setupBanner
    readonly property var updateTimer: updateHost.updateTimer

    // Connection editors; sets openEditor and handles File → Quick connect….
    EditorHost {
        id: editors

        shell: root
    }

    // Tunnels, snippets, bulk edit, the disconnect notice.
    ToolsHost {
        id: tools

        shell: root
    }

    // The master password, Tools → Credentials… and Tools → SSH keys…; sets unlockVault.
    readonly property alias vaultHost: vaultHost

    VaultHost {
        id: vaultHost

        shell: root
    }

    // File → Import / Export (qml/import); needs the vault host's message boxes.
    readonly property alias importHost: importHost

    ImportHost {
        id: importHost

        shell: root
    }

    // Smoke-test mode: SmokeCheck.qml (tests/smoke.rs), or an area's check from qml/ given as
    // --smoke-check=<area>/<File>.qml (tests/common/mod.rs).
    Loader {
        active: appController.smokeTestShot !== ""
        Component.onCompleted: {
            const arg = Qt.application.arguments.find(a => a.startsWith("--smoke-check="));
            // --warm-up (lib.rs): quit at the first frame.
            const file = arg ? "../" + arg.slice("--smoke-check=".length) : Qt.application.arguments.includes("--warm-up") ? "StartupCheck.qml" : "SmokeCheck.qml";
            setSource(Qt.resolvedUrl(file), {
                "shell": root
            });
        }
    }

    Component.onCompleted: {
        actionSetup.setup();

        // width / height are the inside of the window: on Windows the title bar and the frame come
        // on top, so leave room for them or the title bar ends up above the screen.
        // Elsewhere the window manager fits and places the window itself.
        const frame = onWindows ? 40 : 0;
        if (onWindows) {
            width = Math.max(minimumWidth, Math.min(width, Screen.desktopAvailableWidth));
            height = Math.max(minimumHeight, Math.min(height, Screen.desktopAvailableHeight - frame));
        }
        const sx = appController.windowInt("x", -1000000);
        const sy = appController.windowInt("y", -1000000);
        const onScreen = sx > Screen.virtualX - width / 2 && sx < Screen.virtualX + Screen.desktopAvailableWidth - 100 && sy >= Screen.virtualY + frame / 2 && sy < Screen.virtualY + Screen.desktopAvailableHeight - 100;
        if (onWindows && onScreen) {
            x = sx;
            y = sy;
        } else {
            x = Screen.virtualX + (Screen.desktopAvailableWidth - width) / 2;
            y = Screen.virtualY + frame + (Screen.desktopAvailableHeight - frame - height) / 2;
        }
        normalGeometry = Qt.rect(x, y, width, height);
        if (appController.windowBool("maximized", false))
            showMaximized();
        else
            visible = true;
        // --warm-up (the Windows installer) waits for this window's first frame and quits.
        const setup = Qt.application.arguments.includes("--warm-up") ? "done" : appController.setupState();
        if (setup === "first")
            openSetup();
        else
            updateHost.startTimer();
        setupOffer = setup === "offer" && appController.smokeTestShot === "";
    }

    ShellTray {
        id: trayCtl
        shell: root
    }

    ShellDialogs {
        id: dialogs
        shell: root
        updateController: updateController
        updateTimer: updateHost.updateTimer
    }

    ShellUpdates {
        id: updateHost
        shell: root
        controller: updateController
        banner: updateBanner
    }

    ShellClose {
        id: closeFlow
        shell: root
    }

    ShellActionsSetup {
        id: actionSetup
        shell: root
    }

    AppPalette {
        target: root
    }
}
