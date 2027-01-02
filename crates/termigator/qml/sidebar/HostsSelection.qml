import QtQuick
import Termigator.Look

// The host list's row lookup, selection and the small open / focus flows that go with it.
// HostsPanel keeps the state (selection, currentRow, anchorRow, editingRow) and forwards here.
Item {
    id: sel

    required property var panel

    visible: false

    // A folder folding under the user's hand: its header row, the last row below it and how much
    // of those rows shows. The model resets at once on expanding, only at the end on collapsing.
    property int foldHeader: -1
    property int foldLast: -1
    property real fold: 1
    property bool collapsing: false
    // Longer folders change at once.
    readonly property int foldLimit: 60

    NumberAnimation {
        id: foldAnim

        target: sel
        property: "fold"
        duration: Look.ms(120)
        easing.type: Easing.OutCubic
        onFinished: sel.finishFold(-1)
    }

    // The model is about to change under a fold: forget it.
    function dropFold() {
        foldAnim.stop();
        collapsing = false;
        foldHeader = foldLast = -1;
        fold = 1;
    }

    // Brings a running fold to its end; returns where `row` is afterwards (-1: gone).
    function finishFold(row) {
        const header = foldHeader;
        if (header < 0)
            return row;
        const collapse = collapsing;
        dropFold();
        if (collapse)
            return applyExpanded(header, false, row);
        if (panel.currentRow >= 0)
            panel.list.positionViewAtIndex(panel.currentRow, ListView.Contain);
        return row;
    }

    function applyExpanded(header, open, row) {
        const kept = panel.hosts.setExpanded(header, open, [row, panel.currentRow].concat(panel.selection));
        panel.currentRow = kept[1];
        panel.selection = kept.slice(2).filter(r => r >= 0);
        return kept[0];
    }

    function lastChild(header) {
        const depth = info(header).depth;
        let last = header;
        while (last + 1 < panel.list.count && last - header <= foldLimit && info(last + 1).depth > depth)
            ++last;
        return last;
    }

    function startFold(header, last, open) {
        foldHeader = header;
        foldLast = last;
        collapsing = !open;
        fold = open ? 0 : 1;
        foldAnim.from = fold;
        foldAnim.to = open ? 1 : 0;
        foldAnim.restart();
    }

    // A press on a row while a folder folds: end that first, then select the row it was on.
    function pressDuringFold(row, button, modifiers, point) {
        row = finishFold(row);
        if (row < 0)
            return;
        if (modifiers & Qt.ShiftModifier && panel.anchorRow >= 0) {
            panel.currentRow = row;
            selectRange(panel.anchorRow, row);
        } else if (modifiers & Qt.ControlModifier) {
            panel.currentRow = row;
            toggleSelected(row);
        } else if (button !== Qt.RightButton || !panel.selection.includes(row)) {
            setCurrent(row, true);
        }
        if (button === Qt.RightButton)
            panel.openContextMenu(row, point.x, point.y);
    }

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

    // The user's own expand / collapse (mouse or keys): the only one that is animated.
    function toggle(row) {
        row = finishFold(row);
        const i = info(row);
        if (!i || (i.kind !== "group" && i.kind !== "recent"))
            return;
        if (Look.motion > 0 && i.expanded) {
            const last = lastChild(row);
            if (last > row && last - row <= foldLimit) {
                startFold(row, last, false);
                return;
            }
        }
        applyExpanded(row, !i.expanded, row);
        if (Look.motion > 0 && !i.expanded) {
            const last = lastChild(row);
            if (last > row && last - row <= foldLimit)
                startFold(row, last, true);
        }
    }

    function reveal(kind, index) {
        finishFold(-1);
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
