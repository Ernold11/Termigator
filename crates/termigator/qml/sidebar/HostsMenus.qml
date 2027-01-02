import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import QtQuick.Dialogs
import Termigator

// The host list's menus: the row / empty-space context menu, Add ▾ and the local-shell menu.
// HostsPanel builds them through its forwarders and pops them up itself (it owns the buttons).
Item {
    id: menus

    required property var panel

    visible: false

    // ---- building blocks

    function newMenu(title, owner) {
        return menuComponent.createObject(owner ?? panel, {
            "title": title || "",
            "menuIconName": title ? panel.hosts.menuIcon(title) : ""
        });
    }

    function add(menu, text, fn, enabled, iconName) {
        const item = itemComponent.createObject(menu.contentItem, {
            "text": text,
            "run": fn,
            "enabled": enabled === undefined ? true : enabled,
            "iconName": iconName === undefined ? panel.hosts.menuIcon(text) : iconName
        });
        menu.addItem(item);
        return item;
    }

    // A menu entry with a filled mark in the category's colour. An empty picture makes the style keep
    // the icon's place, the mark is drawn over it: Kirigami.Icon does not tint pictures from a file.
    function addDot(menu, text, fn, color) {
        const item = add(menu, text, fn, true, "");
        item.icon.source = Qt.resolvedUrl("../assets/menu/blank.svg");
        markComponent.createObject(iconOf(item.contentItem), {
            "color": color
        });
        return item;
    }

    // The Kirigami.Icon the style made for an entry.
    function iconOf(part) {
        if ("isMask" in part)
            return part;
        for (const c of part.children) {
            const icon = iconOf(c);
            if (icon)
                return icon;
        }
        return null;
    }

    // The key of an entry at its right edge.
    function keyed(item, keys) {
        item.shortcutText = keys;
        return item;
    }

    // Cut / Copy / Paste of the row's menu (the same calls as Ctrl+X / Ctrl+C / Ctrl+V).
    function clipItems(menu, row, folder) {
        keyed(add(menu, folder ? qsTr("Cut folder") : qsTr("Cut entry"), () => panel.copyRows(true)), "Ctrl+X");
        keyed(add(menu, folder ? qsTr("Copy folder") : qsTr("Copy entry"), () => panel.copyRows(false)), "Ctrl+C");
        keyed(add(menu, folder ? qsTr("Paste into folder") : qsTr("Paste entry"), () => panel.pasteAt(row), panel.hosts.hasClip()), "Ctrl+V");
    }

    function sep(menu) {
        menu.addItem(separatorComponent.createObject(menu.contentItem));
    }

    function sub(menu, title) {
        const s = newMenu(title, menu);
        menu.addMenu(s);
        return s;
    }

    // Read on each menu build so a category edited in Settings shows up without a restart.
    function envCategories() {
        return panel.hosts.environments();
    }

    function envName(id) {
        const e = envCategories().find(c => c.id.toLowerCase() === String(id).toLowerCase());
        return e ? e.name : id;
    }

    // Environment ▸ for a folder; entries inside without their own inherit it.
    function envMenu(menu, path) {
        const st = panel.hosts.groupEnvironment(path);
        const s = sub(menu, qsTr("Label"));
        const inherited = st.inherited !== "" ? envName(st.inherited) : "";
        const inheritText = st.own === "" && inherited !== "" ? qsTr("Inherit from parent (%1)").arg(inherited) : qsTr("Inherit from parent folder (none)");
        const inherit = add(s, inheritText, () => panel.finish(panel.hosts.setGroupEnvironment(path, "")), true, "");
        inherit.checkable = true;
        inherit.checked = st.own === "";
        for (const en of envCategories()) {
            const item = addDot(s, en.name, () => panel.finish(panel.hosts.setGroupEnvironment(path, en.id)), en.color);
            item.checkable = true;
            item.checked = st.own.toLowerCase() === en.id.toLowerCase();
        }
    }

    // The same menu for one entry; "" means "take the folder's".
    function entryEnvMenu(menu, i) {
        const st = panel.hosts.entryEnvironment(i.kind, i.index);
        const s = sub(menu, qsTr("Label"));
        const inherited = st.inherited !== "" ? envName(st.inherited) : "";
        const inheritText = inherited !== "" ? qsTr("Inherit from folder (%1)").arg(inherited) : qsTr("Inherit from folder (none)");
        const inherit = add(s, inheritText, () => panel.finish(panel.hosts.setEntryEnvironment(i.kind, i.index, "")), true, "");
        inherit.checkable = true;
        inherit.checked = st.own === "";
        for (const en of envCategories()) {
            const item = addDot(s, en.name, () => panel.finish(panel.hosts.setEntryEnvironment(i.kind, i.index, en.id)), en.color);
            item.checkable = true;
            item.checked = st.own.toLowerCase() === en.id.toLowerCase();
        }
    }

    function iconMenu(menu, indices) {
        const s = sub(menu, qsTr("Set icon"));
        add(s, qsTr("Default (by protocol / distro)"), () => panel.bulkApply(indices, {
            "icon": ""
        }));
        sep(s);
        for (const c of panel.iconChoices)
            add(s, c[0], () => panel.bulkApply(indices, {
                "icon": c[1]
            }), true, c[2]);
    }

    function fillMulti(menu, indices) {
        const n = indices.length;
        add(menu, qsTr("Connect %1 entries").arg(n), () => panel.connectMany(indices), panel.shell.openConnection !== null);
        add(menu, n <= 4 ? qsTr("Connect side by side") : qsTr("Connect side by side (up to 4)"),
            () => panel.connectSideBySide(indices), n <= 4 && panel.shell.openConnection !== null && panel.shell.panesArea !== null);
        sep(menu);
        add(menu, qsTr("Edit %1 entries…").arg(n), () => panel.bulkEdit(indices), panel.shell.openBulkEdit !== null);
        add(menu, qsTr("Move %1 entries to folder…").arg(n), () => panel.bulkMove(indices));
        iconMenu(menu, indices);
        sep(menu);
        keyed(add(menu, qsTr("Cut"), () => panel.copyRows(true)), "Ctrl+X");
        keyed(add(menu, qsTr("Copy"), () => panel.copyRows(false)), "Ctrl+C");
        sep(menu);
        keyed(add(menu, qsTr("Delete %1 entries…").arg(n), () => panel.bulkDelete(indices)), "Del");
    }

    function sortItems(menu, labels) {
        const now = panel.hosts.sortMode();
        const modes = ["manual", "az", "za"];
        for (const [index, mode] of modes.entries()) {
            const item = add(menu, labels[index], () => panel.finish(panel.hosts.setSortMode(mode)), true, "");
            item.checkable = true;
            item.checked = now === mode;
        }
    }

    function organizeMenu(menu, row, i) {
        const s = sub(menu, qsTr("Organize"));
        const folder = i.kind === "group";
        const manual = panel.hosts.sortMode() === "manual";
        if (i.kind === "connection") {
            const pinned = panel.hosts.isPinned(i.index);
            add(s, pinned ? qsTr("Unpin from top") : qsTr("Pin to top"),
                () => panel.finish(panel.hosts.setPinned(i.index, !pinned)), true, pinned ? "window-unpin" : "pin");
        }
        if (folder) {
            add(s, qsTr("Move folder to…"), () => panel.moveFolder(i.path));
        } else {
            add(s, qsTr("Duplicate entry"), () => panel.duplicate(i));
            add(s, qsTr("Move to folder…"), () => panel.moveToGroup(i));
        }
        sep(s);
        clipItems(s, row, folder);
        sep(s);
        const move = delta => folder ? panel.finish(panel.hosts.moveFolderBy(i.path, delta)) : panel.moveBy(i, delta);
        keyed(add(s, qsTr("Move up"), () => move(-1), manual), "Alt+Up");
        keyed(add(s, qsTr("Move down"), () => move(1), manual), "Alt+Down");
        sep(s);
        sortItems(s, [qsTr("Sort list: manual"), qsTr("Sort list: A–Z"), qsTr("Sort list: Z–A")]);
    }

    function copyLabel(protocol) {
        switch (protocol) {
        case "rdp":
            return qsTr("RDP command");
        case "vnc":
            return qsTr("VNC command");
        case "telnet":
            return qsTr("Telnet command");
        case "serial":
            return qsTr("Serial command");
        }
        return qsTr("SSH command");
    }

    // ---- the list's context menu

    function buildContextMenu(row) {
        const m = newMenu("");
        const i = panel.info(row);
        const editor = panel.shell.openEditor !== null;
        const toggleText = i && i.expanded ? qsTr("Collapse") : qsTr("Expand");
        if (i && i.kind === "recent") {
            keyed(add(m, toggleText, () => panel.toggle(row)), "Space");
            return m;
        }
        const multi = panel.hosts.selectedConnections(panel.selection);
        if (i && multi.length > 1 && panel.selection.includes(row)) {
            fillMulti(m, multi);
            return m;
        }
        if (!i) {
            keyed(addKind(m, qsTr("Add SSH connection…"), "ssh", undefined, editor), "Ctrl+Shift+N");
            addKind(m, qsTr("Add RDP connection…"), "rdp", undefined, editor);
            addKind(m, qsTr("Add VNC connection…"), "vnc", undefined, editor);
            addKind(m, qsTr("Add Telnet connection…"), "telnet", undefined, editor);
            addKind(m, qsTr("Add serial connection…"), "serial", undefined, editor);
            addKind(m, qsTr("Add favorite command…"), "favorite", undefined, editor);
            sep(m);
            keyed(add(m, qsTr("New folder…"), () => panel.addGroup("")), "Ctrl+N");
            keyed(add(m, qsTr("Paste"), () => panel.pasteAt(-1), panel.hosts.hasClip()), "Ctrl+V");
            sep(m);
            sortItems(sub(m, qsTr("Sort")), [qsTr("Manual (drag to reorder)"), qsTr("Name A–Z"), qsTr("Name Z–A")]);
        } else if (i.kind === "group") {
            const g = i.path;
            keyed(add(m, toggleText, () => panel.toggle(row)), "Space");
            sep(m);
            keyed(addKind(m, qsTr("Add SSH connection here…"), "ssh", g, editor), "Ctrl+Shift+N");
            const other = sub(m, qsTr("Add other here"));
            addKind(other, qsTr("Add RDP connection here…"), "rdp", g, editor);
            addKind(other, qsTr("Add VNC connection here…"), "vnc", g, editor);
            addKind(other, qsTr("Add Telnet connection here…"), "telnet", g, editor);
            addKind(other, qsTr("Add serial connection here…"), "serial", g, editor);
            addKind(other, qsTr("Add favorite command here…"), "favorite", g, editor);
            keyed(add(m, qsTr("New subfolder…"), () => panel.addGroup(g)), "Ctrl+N");
            sep(m);
            keyed(add(m, qsTr("Rename folder"), () => panel.startRename(row)), "F2");
            envMenu(m, g);
            organizeMenu(m, row, i);
            sep(m);
            keyed(add(m, qsTr("Delete folder…"), () => panel.deleteGroup(g)), "Del");
        } else {
            const conn = i.kind === "connection";
            keyed(add(m, qsTr("Connect / Run"), () => panel.openEntry(i), panel.shell.openConnection !== null), "Enter");
            if (conn) {
                if (i.protocol === "ssh") {
                    add(m, qsTr("Open files (SFTP)"), () => panel.shell.openFilesTab(panel.hosts.entryJson("connection", i.index)), panel.shell.openFilesTab !== null);
                    add(m, qsTr("Open in Commander"), () => panel.shell.openCommanderTab(panel.hosts.entryJson("connection", i.index)), panel.shell.openCommanderTab !== null);
                    const transfer = sub(m, qsTr("Transfer"));
                    add(transfer, qsTr("Upload file to host…"), () => panel.shell.scpTransfer(panel.hosts.entryJson("connection", i.index), true), panel.shell.scpTransfer !== null);
                    add(transfer, qsTr("Download file from host…"), () => panel.shell.scpTransfer(panel.hosts.entryJson("connection", i.index), false), panel.shell.scpTransfer !== null);
                    sep(m);
                }
                add(m, qsTr("Test connection…"), () => panel.testConnection(i.index));
                if (i.protocol === "ssh" && panel.openHostIndices.includes(i.index))
                    add(m, qsTr("Refresh containers"), () => panel.refreshWorkloads(i.index));
                if (i.protocol !== "serial") {
                    const net = sub(m, qsTr("Network tools"));
                    for (const t of panel.tools)
                        add(net, t[1], () => panel.runNettool(t[0], i.index), panel.shell.openInner !== null);
                }
                const copy = sub(m, qsTr("Copy"));
                add(copy, copyLabel(i.protocol), () => panel.copyCommand(i.index), true, "utilities-terminal");
                add(copy, qsTr("Address"), () => panel.copyAddress(i.index), true, "edit-link");
            }
            sep(m);
            add(m, qsTr("Edit…"), () => panel.editEntry(i), editor);
            keyed(add(m, qsTr("Rename"), () => panel.startRename(row)), "F2");
            if (conn) {
                entryEnvMenu(m, i);
                iconMenu(m, [i.index]);
            }
            organizeMenu(m, row, i);
            sep(m);
            keyed(add(m, qsTr("Delete…"), () => panel.removeEntry(i)), "Del");
        }
        return m;
    }

    function openContextMenu(row, x, y) {
        if (panel.contextMenu)
            panel.contextMenu.destroy();
        panel.contextMenu = buildContextMenu(row);
        panel.contextMenu.popup(panel.list, x, y);
    }

    // ---- Add ▾ and the local-shell menu

    function importAction(id) {
        return panel.shell.shellActions.actions[id] ?? null;
    }

    // Kinds this machine cannot open (Windows: serial, VNC / Telnet without a client): greyed out
    // with a short reason, so no one builds an entry that only fails when connecting.
    function unavailableKinds() {
        return panel.hosts.kindSupport();
    }

    function kindNote(kind) {
        return kind === "serial" ? qsTr("not on Windows yet") : kind === "vnc" ? qsTr("no VNC viewer") : kind === "telnet" ? qsTr("no telnet client") : qsTr("not available");
    }

    function addKind(menu, text, kind, group, editor) {
        const why = unavailableKinds()[kind];
        return add(menu, why ? text + " (" + kindNote(kind) + ")" : text, () => panel.addEntry(kind, group), editor && !why);
    }

    function buildAddMenu() {
        const editor = panel.shell.openEditor !== null;
        const m = newMenu("");
        addKind(m, qsTr("SSH connection…"), "ssh", undefined, editor);
        addKind(m, qsTr("RDP connection…"), "rdp", undefined, editor);
        addKind(m, qsTr("VNC connection…"), "vnc", undefined, editor);
        addKind(m, qsTr("Telnet connection…"), "telnet", undefined, editor);
        addKind(m, qsTr("Serial connection…"), "serial", undefined, editor);
        addKind(m, qsTr("Favorite command…"), "favorite", undefined, editor);
        add(m, qsTr("Folder…"), () => panel.addGroup(""));
        sep(m);
        // The importers: the File → Import actions, live once something handles them.
        for (const [text, id] of [[qsTr("Import MobaXterm sessions…"), "file.import.mobaxterm"], [qsTr("Import PuTTY sessions…"), "file.import.putty"], [qsTr("Import SuperPuTTY sessions…"), "file.import.superputty"], [qsTr("Import ~/.ssh/config hosts…"), "file.import.ssh_config"], [qsTr("Import Remmina profiles…"), "file.import.remmina"]]) {
            const act = importAction(id);
            const linuxOnly = id === "file.import.remmina" && Qt.platform.os !== "linux";
            add(m, linuxOnly ? text + " " + qsTr("(Linux only)") : text, () => act.trigger(), act !== null && act.enabled && !linuxOnly);
        }
        return m;
    }

    function popupShellMenu() {
        if (panel.shellMenu)
            panel.shellMenu.destroy();
        panel.shellMenu = buildShellMenu();
        panel.shellMenu.popup(panel.shellButton, 0, panel.shellButton.height);
    }

    function buildShellMenu() {
        const m = newMenu("");
        const live = panel.shell.newLocalShell !== null;
        add(m, qsTr("Local shell"), () => panel.openShell(""), live);
        // Linux: /etc/shells when there is a choice; Windows: cmd, PowerShell and WSL always, the
        // ones not installed here greyed out.
        const shells = panel.hosts.shells();
        let optional = false;
        for (const sh of shells)
            optional = optional || !sh.available;
        if (shells.length > 1 || optional) {
            sep(m);
            for (const sh of shells)
                add(m, sh.label, () => panel.openShell(sh.id), live && sh.available);
        }
        return m;
    }

    // ---- object factories

    Component {
        id: menuComponent

        AppMenu {
            property string menuIconName: ""

            icon.name: menuIconName
        }
    }

    Component {
        id: markComponent

        Rectangle {
            objectName: "labelMark"
            anchors.fill: parent
            anchors.margins: 1
            radius: Kirigami.Units.cornerRadius / 2
        }
    }

    Component {
        id: itemComponent

        AppMenuItem {
            property string iconName: ""

            icon.name: iconName
        }
    }

    Component {
        id: separatorComponent

        QQC2.MenuSeparator {}
    }
}
