import QtQuick
import QtQuick.Layouts

// One file column shared by the Files panel, a Commander side and the local pane:
// the path bar, the vault banner, the list, the password prompt and the file actions, around
// the page's own FilesCore (`core`) and dialogs (`dialogs`). The page keeps its own hooks
// (`panel`: activate, goUp, deleteRows, rename, mkdir) that the list calls.
ColumnLayout {
    id: root

    required property var core
    required property var dialogs
    required property var panel
    // Object names start with it ("remote": remoteListView, …).
    required property string side
    property bool localTarget: false
    // A terminal for this target is visible beside the files (the side dock): its footer
    // already shows the metrics, so the file footer is hidden.
    property bool hasVisibleTerminal: false
    property var host: null
    readonly property string remoteMime: "application/x-termigator-remote-entries"

    // PathBar
    required property string upName
    required property string homeName
    required property string pathName
    required property string bookmarksName
    property bool showBookmarks: true
    required property string cwd
    required property string placeholder
    property string bookmarksTip: qsTr("Bookmarked folders")
    property Component leading
    property Component middle
    property Component trailing
    property real middleMaximumWidth: Infinity
    required property var goUp
    required property var goHome
    required property var goTo
    required property var bookmarks

    // AuthRow (the vault banner)
    required property string bannerName
    required property string vaultTextName
    required property string unlockButtonName
    property bool bannerVisible: false
    required property var unlock

    // PasswordRow
    required property string buttonName
    property bool passwordVisible: false
    required property var askPassword

    // FileList
    property string accessibleName: ""
    property string emptyText: ""
    property var extraKey: null
    property var menu: row => []
    property var dragMime: rows => ({})
    property var acceptsDrop: drag => false
    property var dropped: (drop, y) => false
    property bool keepSelection: false
    property bool commanderKeys: false
    property bool optionalColumns: true
    property alias selection: sideList.selection
    property alias currentRow: sideList.currentRow
    property alias anchorRow: sideList.anchorRow
    property alias searchText: sideList.searchText
    property alias searchActive: sideList.searchActive
    property alias searchFailed: sideList.searchFailed
    property alias showPermissions: sideList.showPermissions
    property alias showOwner: sideList.showOwner
    property alias widths: sideList.widths
    property alias nameMinimumWidth: sideList.nameMinimumWidth
    readonly property alias contextMenu: sideList.contextMenu
    readonly property alias list: sideList.list
    readonly property alias fileList: sideList
    readonly property alias pathField: pathBar.pathField
    readonly property alias bookmarkButton: pathBar.bookmarkButton
    readonly property alias trailingItem: pathBar.trailingItem

    // FileActions
    property var openExternally: url => Qt.openUrlExternally(url)
    property var activate: null
    property var runCopyAs: null
    property var afterBusy: null
    property var openFolder: path => root.core.navigate(path)
    readonly property alias actions: fileActions

    signal focused()
    signal widthsStored()

    spacing: 6

    PathBar {
        id: pathBar

        Layout.fillWidth: true
        upName: root.upName
        homeName: root.homeName
        pathName: root.pathName
        bookmarksName: root.bookmarksName
        showBookmarks: root.showBookmarks
        cwd: root.cwd
        placeholder: root.placeholder
        bookmarksTip: root.bookmarksTip
        leading: root.leading
        middle: root.middle
        trailing: root.trailing
        middleMaximumWidth: root.middleMaximumWidth
        goUp: root.goUp
        goHome: root.goHome
        goTo: root.goTo
        bookmarks: root.bookmarks
    }

    AuthRow {
        bannerName: root.bannerName
        vaultTextName: root.vaultTextName
        unlockButtonName: root.unlockButtonName
        visible: root.bannerVisible
        unlock: root.unlock
    }

    FileList {
        id: sideList

        Layout.fillWidth: true
        Layout.fillHeight: true
        panel: root.panel
        files: root.core
        side: root.side
        // The Files panel's host list keeps the object name RemoteList gave it.
        objectName: root.side === "remote" ? "remoteList" : ""
        accessibleName: root.accessibleName
        emptyText: root.emptyText
        extraKey: root.extraKey
        menu: root.menu
        dragMime: root.dragMime
        acceptsDrop: root.acceptsDrop
        dropped: root.dropped
        keepSelection: root.keepSelection
        commanderKeys: root.commanderKeys
        optionalColumns: root.optionalColumns
        onActiveFocusChanged: if (activeFocus)
            root.focused()
        onWidthsStored: root.widthsStored()

        // The Files panel's list used to expose these through RemoteList.
        function droppedPaths(urls) {
            return root.actions.droppedPaths(urls);
        }

        function dropUrls(urls, y) {
            return root.actions.dropUrls(urls, y);
        }
    }

    ResourceFooter {
        objectName: root.side === "remote" ? "remoteResourceFooter" : ""
        core: root.core
        visible: on && root.core !== null && root.core.hasTarget === true && !root.hasVisibleTerminal
    }

    PasswordRow {
        buttonName: root.buttonName
        visible: root.passwordVisible
        askPassword: root.askPassword
    }

    FileActions {
        id: fileActions

        core: root.core
        fileList: sideList
        dialogs: root.dialogs
        localTarget: root.localTarget
        host: root.host
        openExternally: root.openExternally
        activate: root.activate
        runCopyAs: root.runCopyAs
        afterBusy: root.afterBusy
        openFolder: root.openFolder
    }
}
