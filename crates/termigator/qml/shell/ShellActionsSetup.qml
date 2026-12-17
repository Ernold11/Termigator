import QtQuick
import QtQuick.Window

// The window's menu / toolbar / help actions (ShellActions.qml holds the table and the keys).
// ShellWindow calls setup() from its Component.onCompleted.
Item {
    id: host

    required property var shell

    visible: false

    function setup() {
        const a = shell.shellActions;
        a.populate(shell.menuBar);
        a.handle("file.quit", () => shell.requestQuit());
        a.handle("settings.configure", () => shell.openPreferences());
        a.handle("settings.setup", () => shell.openSetup());
        a.handle("file.open_config_folder", () => {
            const url = shell.controller.configFolderUrl();
            if (url.toString() !== "")
                shell.openUrl(url);
        });
        a.handle("view.toolbar", checked => {
            shell.toolbarVisible = checked;
            shell.controller.setWindowBool("toolbar", checked);
            if (!checked && !shell.menubarVisible) {
                shell.menubarVisible = true; // the ☰ goes with the toolbar
                shell.controller.setWindowBool("menubar", true);
            }
            shell.controller.persist();
        }, () => shell.toolbarVisible);
        a.handle("view.menubar", checked => {
            shell.menubarVisible = checked;
            shell.controller.setWindowBool("menubar", checked);
            if (!checked && !shell.toolbarVisible) {
                shell.toolbarVisible = true; // for its ☰
                shell.controller.setWindowBool("toolbar", true);
            }
            shell.controller.persist();
        }, () => shell.menuBar.visible);
        a.handle("view.sidebar", () => shell.sidebarVisible = !shell.sidebarVisible, () => shell.sidebarVisible);
        a.handle("view.fullscreen", () => {
            if (shell.visibility === Window.FullScreen)
                shell.showNormal();
            else
                shell.showFullScreen();
        }, () => shell.visibility === Window.FullScreen);
        const openShortcuts = () => {
            if (!shell.shortcutsWindow)
                shell.shortcutsWindow = shell.shortcutsComponent.createObject(shell, {
                    "transientParent": shell,
                    "controller": shell.controller,
                    "rows": Qt.binding(() => shell.shortcuts.rows)
                });
            shell.shortcutsWindow.show();
            shell.shortcutsWindow.raise();
        };
        a.handle("settings.shortcuts", openShortcuts);
        a.handle("help.host_list_tips", () => shell.openTips());
        a.handle("help.check_updates", () => shell.updateWindow().checkNow());
        a.handle("help.about", () => shell.controller.aboutTermigator(qsTr("About Termigator")));
        a.handle("help.about_qt", () => shell.controller.aboutQt());
    }
}
