import QtQuick

// The host list's keys (context hostList). HostsPanel forwards its `listKey` here and keeps the
// selection state; everything else is a call back into the panel.
Item {
    id: keys

    required property var panel

    visible: false

    function deleteKey() {
        const multi = panel.hosts.selectedConnections(panel.selection);
        if (multi.length > 1) {
            panel.bulkDelete(multi);
            return;
        }
        const i = panel.info(panel.currentRow);
        if (!i)
            return;
        if (i.kind === "group")
            panel.deleteGroup(i.path);
        else if (i.kind === "connection" || i.kind === "favorite")
            panel.removeEntry(i);
    }

    // Esc: drop a pending cut, else the selection (the current row stays); false: nothing to do.
    function cancelKey() {
        if (panel.hosts.cancelCut()) {
            panel.clipVersion++;
            panel.shell.notify(qsTr("Cut cancelled."));
            return true;
        }
        if (panel.selection.length === 0)
            return false;
        panel.selection = [];
        return true;
    }

    // The folder row above `row`, -1 at the top level.
    function parentRow(row) {
        const i = panel.info(row);
        for (let r = row - 1; i && r >= 0; --r) {
            if (panel.info(r).depth < i.depth)
                return r;
        }
        return -1;
    }

    // QTreeView: Left collapses, else goes to the parent; Right expands, else to the first child.
    function sideKey(right) {
        const i = panel.info(panel.currentRow);
        if (!i)
            return;
        const item = panel.list.itemAtIndex(panel.currentRow);
        if (item?.workloads.length && (right || item.workloadsExpanded)) {
            if (item.workloadsExpanded !== right)
                item.setWorkloadsOpen(right);
            else
                item.focusWorkload(true);
            return;
        }
        const folder = i.kind === "group" || i.kind === "recent";
        if (folder && i.expanded !== right)
            panel.toggle(panel.currentRow);
        else if (!right && parentRow(panel.currentRow) >= 0)
            panel.setCurrent(parentRow(panel.currentRow), true);
        else if (right && folder) {
            const next = panel.info(panel.currentRow + 1);
            if (next && next.depth > i.depth)
                panel.setCurrent(panel.currentRow + 1, true);
        }
    }

    function moveKey(delta) {
        const i = panel.info(panel.currentRow);
        // A sorted list has no order of its own to change.
        if (!i || panel.hosts.sortMode() !== "manual")
            return;
        if (i.kind === "connection" || i.kind === "favorite")
            panel.moveBy(i, delta);
        else if (i.kind === "group")
            panel.finish(panel.hosts.moveFolderBy(i.path, delta));
    }

    // Menu key: at the current row, else at the viewport's top-left corner.
    function menuKey() {
        let row = panel.currentRow;
        if (row < 0)
            row = panel.list.indexAt(0, panel.list.contentY);
        const item = row >= 0 ? panel.list.itemAtIndex(row) : null;
        const p = item ? item.mapToItem(panel.list, item.width / 2, item.height / 2) : Qt.point(0, 0);
        panel.openContextMenu(row, p.x, p.y);
    }

    function navigate(row, modifiers) {
        if (panel.list.count === 0)
            return;
        row = Math.max(0, Math.min(panel.list.count - 1, row));
        if (modifiers & Qt.ShiftModifier) {
            panel.currentRow = row;
            panel.selectRange(panel.anchorRow >= 0 ? panel.anchorRow : row, row);
            panel.list.positionViewAtIndex(row, ListView.Contain);
        } else {
            panel.setCurrent(row, !(modifiers & Qt.ControlModifier));
        }
    }

    // Only for the list itself: a key the rename field (or anything else inside) leaves alone
    // must not delete, rename or move rows.
    function listKey(event) {
        const focused = panel.list.Window.activeFocusItem;
        // The list may hand the focus on to its current row.
        if (focused !== panel.list && (!focused || focused !== panel.list.currentItem)) {
            event.accepted = false;
            return;
        }
        panel.finishFold();
        const mods = event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier);
        const key = event.key;
        const page = Math.max(1, Math.floor(panel.list.height / 48));
        if ((key === Qt.Key_Return || key === Qt.Key_Enter) && mods === 0)
            panel.activate(panel.currentRow); // hostlist.connect
        else if (key === Qt.Key_Up && mods === Qt.AltModifier)
            moveKey(-1); // hostlist.move_up
        else if (key === Qt.Key_Down && mods === Qt.AltModifier)
            moveKey(1); // hostlist.move_down
        else if (key === Qt.Key_Delete && mods === 0)
            deleteKey(); // hostlist.delete
        else if (key === Qt.Key_F2 && mods === 0)
            panel.startRename(panel.currentRow); // hostlist.rename
        else if (key === Qt.Key_Space && mods === 0) {
            const i = panel.info(panel.currentRow); // hostlist.toggle
            if (i && (i.kind === "group" || i.kind === "recent")) {
                panel.toggle(panel.currentRow);
            } else {
                const item = panel.list.itemAtIndex(panel.currentRow);
                if (item?.workloads.length)
                    item.setWorkloadsOpen(!item.workloadsExpanded);
            }
        } else if (key === Qt.Key_C && mods === Qt.ControlModifier)
            panel.copyRows(false); // hostlist.copy
        else if (key === Qt.Key_X && mods === Qt.ControlModifier)
            panel.copyRows(true); // hostlist.cut
        else if (key === Qt.Key_V && mods === Qt.ControlModifier)
            panel.pasteAt(panel.currentRow); // hostlist.paste
        else if (key === Qt.Key_N && mods === Qt.ControlModifier)
            panel.addGroup(panel.folderAt(panel.currentRow)); // hostlist.new_folder
        else if (key === Qt.Key_Escape && mods === 0) {
            if (!cancelKey()) { // hostlist.cancel
                event.accepted = false;
                return;
            }
        }
        else if ((key === Qt.Key_F || key === Qt.Key_L) && mods === Qt.ControlModifier)
            panel.focusFilter(); // hostlist.focus_search
        else if ((key === Qt.Key_F10 && mods === Qt.ShiftModifier) || (key === Qt.Key_Menu && mods === 0))
            menuKey(); // hostlist.context_menu
        else if (key === Qt.Key_A && mods === Qt.ControlModifier)
            panel.selectAll(); // hostlist.select_all
        else if (key === Qt.Key_Up && (mods & ~(Qt.ShiftModifier | Qt.ControlModifier)) === 0) {
            const previous = panel.currentRow;
            navigate(previous < 0 ? 0 : previous - 1, mods);
            if (mods === 0 && panel.currentRow !== previous)
                panel.list.itemAtIndex(panel.currentRow)?.focusWorkload(false);
        } else if (key === Qt.Key_Down && (mods & ~(Qt.ShiftModifier | Qt.ControlModifier)) === 0) {
            if (mods !== 0 || !panel.list.itemAtIndex(panel.currentRow)?.focusWorkload(true))
                navigate(panel.currentRow + 1, mods);
        } else if (key === Qt.Key_Home)
            navigate(0, mods);
        else if (key === Qt.Key_End)
            navigate(panel.list.count - 1, mods);
        else if (key === Qt.Key_PageUp)
            navigate(panel.currentRow - page, mods);
        else if (key === Qt.Key_PageDown)
            navigate(panel.currentRow + page, mods);
        else if ((key === Qt.Key_Left || key === Qt.Key_Right) && mods === 0)
            sideKey(key === Qt.Key_Right);
        else {
            event.accepted = false;
            return;
        }
        event.accepted = true;
    }
}
