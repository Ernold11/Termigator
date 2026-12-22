import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator

// The host list's menus: the row / empty-space context menu, Add ▾ and the local-shell menu.
// HostsPanel builds them through its forwarders and pops them up itself (it owns the buttons).
Item {
    id: menus

    required property var panel

    visible: false

    // ---- building blocks

    function newMenu(title) {
        return menuComponent.createObject(panel, {
            "title": title || "",
            "menuIconName": title ? panel.hosts.menuIcon(title) : ""
        });
    }

    function add(menu, text, fn, enabled, iconName, iconColor) {
        const item = itemComponent.createObject(null, {
            "text": text,
            "run": fn,
            "enabled": enabled === undefined ? true : enabled,
            "iconName": iconName === undefined ? panel.hosts.menuIcon(text) : iconName,
            "iconTint": iconColor || "transparent"
        });
        menu.addItem(item);
        return item;
    }

    // A menu entry with a filled dot in the category's colour. Icon tinting depends on the icon
    // theme (Breeze's media-record is a fixed red picture), so draw the dot ourselves.
    function addDot(menu, text, fn, color) {
        const item = add(menu, text, fn, true, "");
        const content = envItemContentComponent.createObject(item, {
            "label": text,
            "dotColor": color,
            "menuItem": item
        });
        item.contentItem = content;
        return item;
    }

    // The key of an entry beside its text (KeyedMenuContent).
    function keyed(item, keys) {
        item.shortcutText = keys;
        item.contentItem = keyedContentComponent.createObject(item, {
            "menuItem": item
        });
        return item;
    }

    // Cut / Copy / Paste of the row's menu (the same calls as Ctrl+X / Ctrl+C / Ctrl+V).
    function clipItems(menu, row) {
        keyed(add(menu, qsTr("Cut"), () => panel.copyRows(true)), "Ctrl+X");
        keyed(add(menu, qsTr("Copy"), () => panel.copyRows(false)), "Ctrl+C");
        keyed(add(menu, qsTr("Paste"), () => panel.pasteAt(row), panel.hosts.hasClip()), "Ctrl+V");
    }

    function sep(menu) {
        menu.addItem(separatorComponent.createObject(null));
    }

    function sub(menu, title) {
        const s = newMenu(title);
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

    // Manual / A–Z / Z–A of the list's context menu.
    function sortMenu(menu) {
        const s = sub(menu, qsTr("Sort"));
        const now = panel.hosts.sortMode();
        for (const [mode, text] of [["manual", qsTr("Manual (drag to reorder)")], ["az", qsTr("Name A–Z")], ["za", qsTr("Name Z–A")]]) {
            const item = add(s, text, () => panel.finish(panel.hosts.setSortMode(mode)), true, "");
            item.checkable = true;
            item.checked = now === mode;
        }
    }

    function copyLabel(protocol) {
        switch (protocol) {
        case "rdp":
            return qsTr("Copy RDP command");
        case "vnc":
            return qsTr("Copy VNC command");
        case "telnet":
            return qsTr("Copy Telnet command");
        case "serial":
            return qsTr("Copy serial command");
        }
        return qsTr("Copy SSH command");
    }

    // ---- the list's context menu

    function buildContextMenu(row) {
        const m = newMenu("");
        const i = panel.info(row);
        const editor = panel.shell.openEditor !== null;
        const toggleText = i && i.expanded ? qsTr("Collapse") : qsTr("Expand");
        const manual = panel.hosts.sortMode() === "manual";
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
            sortMenu(m);
        } else if (i.kind === "group") {
            const g = i.path;
            keyed(add(m, toggleText, () => panel.toggle(row)), "Space");
            sep(m);
            keyed(addKind(m, qsTr("Add SSH connection here…"), "ssh", g, editor), "Ctrl+Shift+N");
            addKind(m, qsTr("Add RDP connection here…"), "rdp", g, editor);
            addKind(m, qsTr("Add VNC connection here…"), "vnc", g, editor);
            addKind(m, qsTr("Add Telnet connection here…"), "telnet", g, editor);
            addKind(m, qsTr("Add serial connection here…"), "serial", g, editor);
            addKind(m, qsTr("Add favorite command here…"), "favorite", g, editor);
            sep(m);
            keyed(add(m, qsTr("New subfolder…"), () => panel.addGroup(g)), "Ctrl+N");
            envMenu(m, g);
            keyed(add(m, qsTr("Rename folder"), () => panel.startRename(row)), "F2");
            add(m, qsTr("Move folder to…"), () => panel.moveFolder(g));
            sep(m);
            clipItems(m, row);
            sep(m);
            keyed(add(m, qsTr("Move up"), () => panel.finish(panel.hosts.moveFolderBy(g, -1)), manual), "Alt+Up");
            keyed(add(m, qsTr("Move down"), () => panel.finish(panel.hosts.moveFolderBy(g, 1)), manual), "Alt+Down");
            sortMenu(m); // also here: a full list has no empty space to right-click
            sep(m);
            keyed(add(m, qsTr("Delete folder…"), () => panel.deleteGroup(g)), "Del");
        } else {
            const conn = i.kind === "connection";
            keyed(add(m, qsTr("Connect / Run"), () => panel.openEntry(i), panel.shell.openConnection !== null), "Enter");
            if (conn) {
                add(m, qsTr("Test connection…"), () => panel.testConnection(i.index));
                if (i.protocol !== "serial") {
                    const net = sub(m, qsTr("Network tools"));
                    for (const t of panel.tools)
                        add(net, t[1], () => panel.runNettool(t[0], i.index), panel.shell.openInner !== null);
                }
                add(m, copyLabel(i.protocol), () => panel.copyCommand(i.index));
                add(m, qsTr("Copy address"), () => panel.copyAddress(i.index));
                if (i.protocol === "ssh") {
                    sep(m);
                    add(m, qsTr("Open files (SFTP)"), () => panel.shell.openFilesTab(panel.hosts.entryJson("connection", i.index)), panel.shell.openFilesTab !== null);
                    if (panel.shell.commanderOn)
                        add(m, qsTr("Open in Commander"), () => panel.shell.openCommanderTab(panel.hosts.entryJson("connection", i.index)), panel.shell.openCommanderTab !== null);
                    add(m, qsTr("Upload file to host…"), () => panel.shell.scpTransfer(panel.hosts.entryJson("connection", i.index), true), panel.shell.scpTransfer !== null);
                    add(m, qsTr("Download file from host…"), () => panel.shell.scpTransfer(panel.hosts.entryJson("connection", i.index), false), panel.shell.scpTransfer !== null);
                }
            }
            sep(m);
            add(m, qsTr("Edit…"), () => panel.editEntry(i), editor);
            keyed(add(m, qsTr("Rename"), () => panel.startRename(row)), "F2");
            add(m, qsTr("Duplicate entry"), () => panel.duplicate(i));
            add(m, qsTr("Move to folder…"), () => panel.moveToGroup(i));
            if (conn) {
                entryEnvMenu(m, i);
                iconMenu(m, [i.index]);
            }
            sep(m);
            clipItems(m, row);
            sep(m);
            keyed(add(m, qsTr("Move up"), () => panel.moveBy(i, -1), manual), "Alt+Up");
            keyed(add(m, qsTr("Move down"), () => panel.moveBy(i, 1), manual), "Alt+Down");
            sortMenu(m); // also here: a full list has no empty space to right-click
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

        // A submenu's entry takes its icon size from the Menu: unset, Fusion and FluentWinUI3 draw
        // the theme icon at its natural size, larger than the other entries' 16 px.
        QQC2.Menu {
            property string menuIconName: ""

            icon.name: menuIconName
            icon.width: Kirigami.Units.iconSizes.small
            icon.height: Kirigami.Units.iconSizes.small
        }
    }

    Component {
        id: envItemContentComponent

        Item {
            id: envContent

            property string label: ""
            property color dotColor: "transparent"
            property var menuItem: null

            implicitWidth: envRow.implicitWidth
            implicitHeight: envRow.implicitHeight
            RowLayout {
                id: envRow

                anchors.fill: parent
                anchors.leftMargin: Kirigami.Units.smallSpacing
                anchors.rightMargin: Kirigami.Units.smallSpacing
                spacing: Kirigami.Units.largeSpacing

                // The style draws its check indicator outside contentItem; reserve the same space
                // so the dot does not sit inside the checkbox.
                Item {
                    Layout.preferredWidth: envContent.menuItem && envContent.menuItem.checkable ? envContent.menuItem.indicator.width : 0
                }
                Rectangle {
                    implicitWidth: Math.round(Kirigami.Units.gridUnit * 0.8)
                    implicitHeight: implicitWidth
                    radius: Kirigami.Units.smallSpacing * 0.75
                    color: envContent.dotColor
                    border.width: 0
                    Layout.alignment: Qt.AlignVCenter
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    text: envContent.label
                    elide: Text.ElideRight
                    verticalAlignment: Text.AlignVCenter
                    color: envContent.menuItem
                        ? (envContent.menuItem.highlighted ? envContent.menuItem.palette.highlightedText : envContent.menuItem.palette.windowText)
                        : Kirigami.Theme.textColor
                }
            }
        }
    }

    Component {
        id: keyedContentComponent

        KeyedMenuContent {}
    }

    Component {
        id: itemComponent

        QQC2.MenuItem {
            property var run: null
            // The entry's key, drawn by KeyedMenuContent ("" = none).
            property string shortcutText: ""
            property string iconName: ""
            property color iconTint: "transparent"

            icon.name: iconName
            icon.color: iconTint
            onTriggered: {
                if (run)
                    run();
            }
        }
    }

    Component {
        id: separatorComponent

        QQC2.MenuSeparator {}
    }
}
