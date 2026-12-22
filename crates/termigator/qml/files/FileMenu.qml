pragma ComponentBehavior: Bound
import QtQuick

// The Files / Commander list context menu as data (E4g): FilesDialogs.fileMenu(c) keeps the
// entries whose `when(c)` holds, takes `text(c)` and the callback from `c.fn[id]`, and shows the
// shortcut of the current side (`files` or `commander`). `sep` puts a separator before an entry
// (never at the top). The shortcuts mirror the canonical tables in core actions.rs; the
// FileMenuCheck smoke compares them.
QtObject {
    id: root

    function isCommander(c) {
        return c.kind === "commander";
    }
    function isLocal(c) {
        return !!c.local;
    }
    function isEntry(c) {
        return !!c.info && c.info.kind === "entry";
    }
    function isUp(c) {
        return !isCommander(c) && !isLocal(c) && !!c.info && c.info.kind === "up";
    }
    function isMulti(c) {
        return isEntry(c) && (c.multi || []).length > 1;
    }
    function isSingle(c) {
        return isEntry(c) && !isMulti(c);
    }
    function isDir(c) {
        return !!c.info && !!c.info.isDir;
    }
    function isLink(c) {
        return !!c.info && !!c.info.isLink;
    }
    function canUpload(c) {
        return !!c.canUpload;
    }
    function count(c) {
        return (c.multi || []).length;
    }

    readonly property var entries: [
        // Files remote ".." row: only the parent folder.
        {
            id: "files.go_up",
            text: c => qsTr("Open parent folder"),
            files: "Backspace",
            commander: null,
            when: c => root.isUp(c),
            sep: false
        },
        // ---- multi-row actions
        {
            id: "commander.copy_other",
            text: c => qsTr("Copy to the other side…"),
            files: null,
            commander: "F5",
            when: c => root.isCommander(c) && root.isMulti(c),
            sep: false
        },
        {
            id: "commander.move",
            text: c => qsTr("Move to the other side…"),
            files: null,
            commander: "F6",
            when: c => root.isCommander(c) && root.isMulti(c),
            sep: false
        },
        {
            id: "files.permissions",
            text: c => qsTr("Permissions of %1 items…").arg(root.count(c)),
            files: null,
            commander: null,
            when: c => root.isCommander(c) && root.isMulti(c) && !root.isLocal(c),
            sep: false
        },
        {
            id: "files.delete",
            text: c => qsTr("Delete %1 items…").arg(root.count(c)),
            files: "Del",
            commander: "F8, Del",
            when: c => root.isCommander(c) && root.isMulti(c),
            sep: true
        },
        {
            id: "files.download_many",
            text: c => qsTr("Download %1 items…").arg(root.count(c)),
            files: null,
            commander: null,
            when: c => !root.isCommander(c) && !root.isLocal(c) && root.isMulti(c),
            sep: false
        },
        {
            id: "files.delete",
            text: c => qsTr("Delete %1 items…").arg(root.count(c)),
            files: "Del",
            commander: "F8, Del",
            when: c => !root.isCommander(c) && !root.isLocal(c) && root.isMulti(c),
            sep: false
        },
        {
            id: "files.permissions",
            text: c => qsTr("Permissions of %1 items…").arg(root.count(c)),
            files: null,
            commander: null,
            when: c => !root.isCommander(c) && !root.isLocal(c) && root.isMulti(c),
            sep: false
        },
        {
            id: "files.upload_rows",
            text: c => qsTr("Upload %1 items").arg(root.count(c)),
            files: null,
            commander: null,
            when: c => !root.isCommander(c) && root.isLocal(c) && root.isMulti(c) && root.canUpload(c),
            sep: false
        },
        {
            id: "files.delete",
            text: c => qsTr("Delete %1 items…").arg(root.count(c)),
            files: "Del",
            commander: "F8, Del",
            when: c => !root.isCommander(c) && root.isLocal(c) && root.isMulti(c),
            sep: false
        },
        // ---- single-row actions
        {
            id: "files.open",
            text: c => qsTr("Open"),
            files: "Enter",
            commander: "Enter",
            when: c => root.isSingle(c) && (root.isLocal(c) ? root.isDir(c) : (root.isDir(c) || root.isLink(c))),
            sep: false
        },
        {
            id: "files.open_with_default",
            text: c => qsTr("Open with the default application"),
            files: "Enter",
            commander: "Enter",
            when: c => root.isSingle(c) && root.isLocal(c) && !root.isDir(c),
            sep: false
        },
        {
            id: "files.view",
            text: c => qsTr("View"),
            files: null,
            commander: "F3",
            when: c => root.isCommander(c) && root.isSingle(c) && !root.isDir(c),
            sep: false
        },
        {
            id: "files.edit",
            text: c => root.isCommander(c) ? qsTr("Edit") : qsTr("Edit (auto-upload on save)"),
            files: null,
            commander: "F4",
            when: c => root.isSingle(c) && !root.isDir(c) && (root.isCommander(c) || !root.isLocal(c)),
            sep: false
        },
        {
            id: "files.download_many",
            text: c => qsTr("Download folder…"),
            files: null,
            commander: null,
            when: c => !root.isCommander(c) && !root.isLocal(c) && root.isSingle(c) && root.isDir(c),
            sep: false
        },
        {
            id: "files.download",
            text: c => qsTr("Download…"),
            files: null,
            commander: null,
            when: c => root.isSingle(c) && !root.isLocal(c) && !root.isDir(c),
            sep: false
        },
        {
            id: "commander.copy_other",
            text: c => qsTr("Copy to the other side…"),
            files: null,
            commander: "F5",
            when: c => root.isCommander(c) && root.isSingle(c),
            sep: false
        },
        {
            id: "commander.copy_as",
            text: c => qsTr("Copy under a new name…"),
            files: null,
            commander: "Shift+F5",
            when: c => root.isCommander(c) && root.isSingle(c),
            sep: false
        },
        {
            id: "commander.move",
            text: c => qsTr("Move to the other side…"),
            files: null,
            commander: "F6",
            when: c => root.isCommander(c) && root.isSingle(c),
            sep: false
        },
        {
            id: "files.upload_row",
            text: c => qsTr("Upload to the remote folder"),
            files: null,
            commander: null,
            when: c => !root.isCommander(c) && root.isLocal(c) && root.isSingle(c) && root.canUpload(c),
            sep: false
        },
        {
            id: "files.rename",
            text: c => qsTr("Rename…"),
            files: "F2",
            commander: "F2",
            when: c => root.isCommander(c) && root.isSingle(c),
            sep: true
        },
        {
            id: "files.rename",
            text: c => qsTr("Rename…"),
            files: "F2",
            commander: "F2",
            when: c => !root.isCommander(c) && root.isSingle(c),
            sep: false
        },
        {
            id: "files.permissions",
            text: c => qsTr("Permissions…"),
            files: null,
            commander: null,
            when: c => root.isSingle(c) && !root.isLocal(c),
            sep: false
        },
        {
            id: "files.delete",
            text: c => qsTr("Delete…"),
            files: "Del",
            commander: "F8, Del",
            when: c => root.isSingle(c),
            sep: false
        },
        {
            id: "files.copy_path",
            text: c => c.local ? qsTr("Copy path") : qsTr("Copy remote path"),
            files: null,
            commander: null,
            when: c => root.isSingle(c),
            sep: true
        },
        {
            id: "files.show_in_manager",
            text: c => qsTr("Show in the file manager"),
            files: null,
            commander: null,
            when: c => root.isSingle(c) && root.isLocal(c),
            sep: false
        },
        // ---- entries below a row (or in the empty space)
        {
            id: "files.open_terminal",
            text: c => qsTr("Open terminal here"),
            files: null,
            commander: "Ctrl+T",
            when: c => root.isCommander(c),
            sep: true
        },
        {
            id: "files.upload_files",
            text: c => qsTr("Upload files here…"),
            files: null,
            commander: null,
            when: c => !root.isCommander(c) && !root.isLocal(c) && !root.isUp(c),
            sep: true
        },
        {
            id: "files.upload_folder",
            text: c => qsTr("Upload folder here…"),
            files: null,
            commander: null,
            when: c => !root.isCommander(c) && !root.isLocal(c) && !root.isUp(c),
            sep: false
        },
        {
            id: "files.mkdir",
            text: c => qsTr("New folder…"),
            files: "Ctrl+N",
            commander: "F7",
            when: c => !root.isCommander(c) && root.isLocal(c),
            sep: true
        },
        {
            id: "files.mkdir",
            text: c => qsTr("New folder…"),
            files: "Ctrl+N",
            commander: "F7",
            when: c => !root.isCommander(c) && !root.isLocal(c) && !root.isUp(c),
            sep: false
        },
        {
            id: "files.mkdir",
            text: c => qsTr("New folder…"),
            files: "Ctrl+N",
            commander: "F7",
            when: c => root.isCommander(c),
            sep: false
        },
        {
            id: "files.refresh",
            text: c => qsTr("Refresh"),
            files: "F5",
            commander: "Ctrl+R",
            when: c => !root.isUp(c),
            sep: false
        }
    ]
}
