import QtQuick

// The tab bar's context menu and the detached window's tab menu: the id → action mapping and the
// entry lists. PanesArea forwards menuAction / tabMenuEntries / shellMenuEntries here.
Item {
    id: menus

    required property var area

    visible: false

    // The menu id → the action it triggers (the workflow stays here; the entries, texts and
    // enabled rules come from the controller). `detached` decides the reconnect action.
    function menuAction(id, tab, detached) {
        const fns = {
            "attach": () => area.attachTab(tab),
            "rename": () => area.renameTab(tab),
            "duplicate": () => area.duplicateTab(tab),
            "reconnect": () => detached ? area.restartTab(tab) : area.reconnectTab(tab),
            "test_connection": () => area.testConnection(JSON.stringify(tab.conn)),
            "add_to_hosts": () => area.shell.saveToHosts(tab.conn),
            "multiexec_exclude": () => tab.multiexecExcluded = !tab.multiexecExcluded,
            "log": () => tab.logRequested(),
            "record": () => tab.recordingRequested(),
            "detach": () => area.detachTab(tab),
            "split_left": () => area.split("left"),
            "split_right": () => area.split("right"),
            "split_up": () => area.split("top"),
            "split_down": () => area.split("bottom"),
            "close_pane": () => area.closePane(),
            "close": () => area.closeTab(tab)
        };
        return fns[id] || null;
    }

    function tabMenuEntries(tab, detached) {
        return area.controller.tabMenu({
            "embedded": tab.embedded,
            "hasConn": tab.conn !== null && typeof tab.conn === "object",
            "detached": detached,
            "logActive": tab.logActive,
            "recordingActive": tab.recordingActive,
            "multiexecExcluded": tab.multiexecExcluded,
            "canDetach": area.canDetach(tab),
            "testConnectionAvailable": area.testConnection !== null,
            "saveToHostsAvailable": area.shell.saveToHosts !== null && !tab.workload
        }).map(e => e === "-" ? "-" : {
            "text": e.text,
            "icon": e.icon,
            "enabled": e.enabled,
            "checkable": e.checkable,
            "checked": e.checked,
            "fn": menuAction(e.id, tab, detached)
        });
    }

    // The "+" button's press-and-hold menu (plus menu). The entries come from the controller
    // (`local_shell`, `shell:<id>`); only the theme icon lookup stays here.
    function shellMenuEntries() {
        return area.controller.shellMenu().map(e => e === "-" ? "-" : {
            "text": e.text,
            "enabled": e.enabled,
            "icon": e.icon !== "" ? area.shell.controller.themeIconName(e.icon) : "",
            "fn": e.id === "local_shell" ? () => area.newLocalShell("") : () => area.newLocalShell(e.id.slice(6))
        });
    }
}
