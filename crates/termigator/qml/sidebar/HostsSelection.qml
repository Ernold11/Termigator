import QtQuick

// The host list's row lookup, selection and the small open / focus flows that go with it.
// HostsPanel keeps the state (selection, currentRow, anchorRow, editingRow) and forwards here.
Item {
    id: sel

    required property var panel

    visible: false

    function info(row) {
        const i = row >= 0 ? panel.hosts.row(row) : null;
        return i || null;
    }

    function setCurrent(row, select) {
        panel.currentRow = row;
        if (select) {
            panel.selection = row >= 0 ? [row] : [];
            panel.anchorRow = row;
        }
        if (row >= 0)
            panel.list.positionViewAtIndex(row, ListView.Contain);
    }

    function selectRange(from, to) {
        const out = [];
        for (let r = Math.min(from, to); r <= Math.max(from, to); ++r)
            out.push(r);
        panel.selection = out;
    }

    function toggleSelected(row) {
        panel.selection = panel.selection.includes(row) ? panel.selection.filter(r => r !== row) : panel.selection.concat([row]).sort((a, b) => a - b);
        panel.anchorRow = row;
    }

    function selectAll() {
        selectRange(0, panel.list.count - 1);
    }

    function toggle(row) {
        const i = info(row);
        if (!i || (i.kind !== "group" && i.kind !== "recent"))
            return;
        const kept = panel.hosts.setExpanded(row, !i.expanded, [panel.currentRow].concat(panel.selection));
        panel.currentRow = kept[0];
        panel.selection = kept.slice(1).filter(r => r >= 0);
    }

    function reveal(kind, index) {
        setCurrent(panel.hosts.reveal(kind, index), true);
    }

    // After a delete the row that took the deleted one's place (else the last row) is current.
    function keepRow(row) {
        if (panel.currentRow < 0 && row >= 0 && panel.list.count > 0)
            setCurrent(Math.min(row, panel.list.count - 1), true);
        panel.list.forceActiveFocus();
    }

    // Where New folder / New connection go from the list: the folder of `row`.
    function folderAt(row) {
        const i = info(row);
        if (!i || i.kind === "recent")
            return "";
        return i.kind === "group" ? i.path : i.group;
    }

    function openEntry(i) {
        if (panel.shell.openConnection)
            panel.shell.openConnection(panel.hosts.openJson(i.kind, i.index)); // with the folder's environment
    }

    function activate(row) {
        const i = info(row);
        if (!i)
            return;
        if (i.kind === "group" || i.kind === "recent")
            toggle(row);
        else
            openEntry(i);
    }

    function focusFilter() {
        panel.search.forceActiveFocus(Qt.ShortcutFocusReason);
        panel.search.selectAll();
    }

    // No saved connection or folder yet (favorites do not count): the list shows how to start.
    function updateEmpty() {
        for (let r = 0; r < panel.list.count; r++) {
            const i = info(r);
            if (i && (i.kind === "connection" || i.kind === "group")) {
                panel.noConnections = false;
                return;
            }
        }
        panel.noConnections = true;
    }
}
