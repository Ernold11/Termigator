pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator
import Termigator.Look

// The list of one side of Files, the rows of a `FilesCore` (a host or this computer):
// five columns (Permissions and Owner opt-in through the header's context menu), sorted like a
// file manager (".." first, folders before files either way — FilesCore does the ordering),
// multi-selection, keys, the context menu, drag out and drop in. What differs between the sides
// is set from outside: the texts, `menu`, `dragMime`, `acceptsDrop` and `dropped`
// (RemoteList.qml); what the actions do is `panel`'s: activate(row), deleteRows(rows),
// rename(row) and mkdir().
FocusScope {
    id: fl

    // A tooltip has no textFormat: markup in a server's name is shown, never rendered.
    function plainTip(s) {
        return "<span style='white-space:pre-wrap'>" + s.replace(/&/g, "&amp;").replace(/</g, "&lt;") + "</span>";
    }

    required property var panel
    required property var files
    // Object names start with it ("remote": remoteListView, remoteHBar, …).
    required property string side
    property string accessibleName: ""
    // Shown over the list while there is nothing to list.
    property string emptyText: ""
    // A key hook of the view that uses this list (the Commander card): fn(key, mods) -> bool;
    // true means handled. Null in the plain Files lists.
    property var extraKey: null
    // The context menu: row (-1 = empty space) → [{text, keys, fn}], "-" for separators.
    property var menu: row => []
    // The drag payload of rows, as Drag.mimeData.
    property var dragMime: rows => ({})
    // (DragEvent) → taken here? (DropEvent, y in the list) → done?
    property var acceptsDrop: drag => false
    property var dropped: (drop, y) => false
    // A listing of the same folder keeps the selection (found again by name).
    property bool keepSelection: false
    // The Commander card (as in Midnight / Total Commander): the cursor is not the selection —
    // the arrows and a plain click move only the cursor, Insert / Space toggle the row under it,
    // and ".." is never selected.
    property bool commanderKeys: false
    readonly property color commanderAccent: commanderKeys
        ? Look.readableAccent(Look.styled ? Look.accent : Kirigami.Theme.highlightColor, Look.styled ? Look.side : Kirigami.Theme.backgroundColor)
        : "transparent"
    // Commander quick search: typing printable keys moves the cursor (not the selection) to the
    // first row whose name starts with the text, else contains it. `searchFailed` colours the
    // indicator the negative way and leaves the cursor where it was.
    property string searchText: ""
    property bool searchActive: false
    property bool searchFailed: false
    // Selected rows (sorted), the current row (the keyboard's / last click) and the shift anchor.
    property var selection: []
    property int currentRow: -1
    property int anchorRow: -1
    property bool showPermissions: false
    property bool showOwner: false
    // Whether the Permissions / Owner columns and their header-menu switches exist at all.
    property bool optionalColumns: true
    property QQC2.Menu contextMenu: null
    readonly property alias list: listView
    // Column widths, dragged by the header's grips and remembered in launch.files_column_widths
    // (next to files_columns). A width set by hand is a MINIMUM: Name takes whatever room the
    // other columns leave, so the last column always meets the panel's edge; once the panel is
    // narrower than the minimums the list scrolls sideways with its header. A double click on a
    // grip fits the column to its widest cell (as in a spreadsheet). The header menu's "Reset
    // column widths" forgets them.
    readonly property var defaultWidths: ({
            "size": Look.styled ? Math.max(40, Math.min(64, Math.floor(width * 0.18))) : 74,
            "modified": Look.styled ? Math.ceil(dateMetrics.advanceWidth) + columnPadding : 132,
            "permissions": 92,
            "owner": 112
        })
    property var widths: ({})
    // A narrow list shows the day only, the time is in the row's tooltip; a width the user chose
    // keeps the whole date. From `width`: what follows from the columns would loop.
    readonly property bool shortDate: Look.styled && width < 340 && !(widths.modified >= 40)
    readonly property int leftInset: Look.styled ? 10 : 4
    readonly property int rightInset: Look.styled ? 12 : 4
    readonly property int columnPadding: Look.styled ? 6 : 0
    readonly property int rowHeight: Math.max(Look.styled ? 26 : 22, Math.ceil(metrics.height) + 4)

    // Name's own minimum: the default one, or what a grip drag / double click set.
    property int nameMinimumWidth: 80
    readonly property real nameMin: typeof widths.name === "number" ? Math.max(nameMinimumWidth, widths.name) : nameMinimumWidth
    // Name fills the room the fixed columns leave (a binding, so it can never lag a layout change).
    readonly property real nameWidth: Math.max(nameMin, Math.floor(columnsRoom - fixedWidth()))
    // The list's scroll bars float over it: the rows use the width left of the vertical one, like
    // a QTreeView's viewport, so no row runs under it.
    // Only as much as the handle covers: Breeze reports 21 px for a handle drawn ~8 px wide.
    readonly property real barWidth: Math.min(vbar.width, 10)
    // Both bars' need comes from what neither bar changes (not vbar.visible, not the list's own
    // height): otherwise viewWidth → hbar → list height → vbar → viewWidth loops (org.kde.breeze).
    readonly property real listRoom: listColumn.height - (headerBox.visible ? headerBox.height : 0)
    readonly property real minimumRowWidth: nameMin + fixedWidth() + leftInset + rightInset
    readonly property bool columnsOverflow: minimumRowWidth > listView.width - (listView.contentHeight > listRoom ? barWidth : 0) + 1
    readonly property real scrollBarWidth: listView.contentHeight > listRoom - (columnsOverflow ? hbar.implicitHeight : 0) ? barWidth : 0
    readonly property real viewWidth: listView.width - scrollBarWidth
    // Room for the columns inside a row's margins without scrolling.
    readonly property real columnsRoom: viewWidth - leftInset - rightInset
    // A row's width: the view's, or more when the columns are wider, and then the list scrolls
    // sideways with its header.
    readonly property real rowWidth: Math.max(viewWidth, minimumRowWidth)
    // The rightmost column shown: Name's room ends at the panel's edge, so does this one.
    readonly property int lastColumn: optionalColumns && showOwner ? 4 : (optionalColumns && showPermissions ? 3 : 2)
    readonly property string lastKey: optionalColumns && showOwner ? "owner" : (optionalColumns && showPermissions ? "permissions" : "modified")

    function widthFor(key) {
        const w = widths[key];
        return (typeof w === "number" && w >= 40) ? w : defaultWidths[key];
    }

    function fixedWidth() {
        let w = 0;
        for (const k of ["size", "modified", "permissions", "owner"]) {
            if (k === "size" || k === "modified" || (k === "permissions" && optionalColumns && showPermissions) || (k === "owner" && optionalColumns && showOwner))
                w += widthFor(k);
        }
        return w;
    }

    function setWidth(key, w) {
        const next = Object.assign({}, widths);
        next[key] = Math.max(key === "name" ? nameMinimumWidth : 40, Math.round(w));
        widths = next;
    }

    signal widthsStored

    function saveWidths() {
        for (const k of Object.keys(widths))
            files.setColumnWidth(k, widths[k]);
        widthsStored();
    }

    // "Reset column widths".
    function resetWidths() {
        files.resetColumnWidths();
        widths = ({});
        widthsStored();
    }

    // The width that shows the widest cell of a column (and its header) whole: a double click on
    // the column's grip. Candidates are the longest texts of the column (the model picks them by
    // length), measured with the labels' font; icon, margins and a gap are added.
    function fitWidth(column) {
        const labels = [qsTr("Name"), qsTr("Size"), qsTr("Modified"), qsTr("Permissions"), qsTr("Owner")];
        metrics.text = labels[column];
        let w = metrics.advanceWidth + 24; // the sort arrow
        for (const text of JSON.parse(files.columnTexts(column))) {
            metrics.text = text;
            w = Math.max(w, metrics.advanceWidth + (column === 0 ? 20 : 0) + 12);
        }
        return Math.ceil(w);
    }

    TextMetrics {
        id: metrics

        font: Kirigami.Theme.defaultFont
    }

    TextMetrics {
        id: dateMetrics

        font: metrics.font
        text: fl.shortDate ? "0000-00-00" : "0000-00-00 00:00"
    }

    function loadWidths() {
        widths = JSON.parse(files.columnWidths());
    }

    Component.onCompleted: loadWidths()

    function applyColumns() {
        const shown = JSON.parse(files.shownColumns());
        showPermissions = shown.includes("permissions");
        showOwner = shown.includes("owner");
    }

    function setColumn(key, on) {
        if (!optionalColumns)
            return;
        files.setColumn(key, on); // kept in launch.files_columns, saved with it
        applyColumns();
    }

    function info(row) {
        return JSON.parse(files.rowInfo(row));
    }

    // A folder's computed size (Commander's Space on the folder) fills its Size cell until
    // the list is refreshed; the role text is empty for folders, files keep their own size.
    function sizeText(row, roleText) {
        if (roleText !== "")
            return roleText;
        if (files.dirSizeVersion < 0)
            return roleText;
        const i = info(row);
        return i.kind === "entry" && i.isDir ? String(i.sizeText || "") : roleText;
    }

    // The selected rows that are files or folders (not "..").
    function entryRows() {
        return files ? selection.filter(r => info(r).kind === "entry") : [];
    }

    function setCurrent(row, select) {
        currentRow = row;
        if (select && !fl.commanderKeys) {
            selection = row >= 0 ? [row] : [];
            anchorRow = row;
        } else if (select) {
            anchorRow = row;
        }
        if (row >= 0)
            listView.positionViewAtIndex(row, ListView.Contain);
    }

    function selectRange(from, to) {
        const out = [];
        for (let r = Math.min(from, to); r <= Math.max(from, to); ++r) {
            if (!fl.commanderKeys || info(r).kind === "entry")
                out.push(r);
        }
        selection = out;
    }

    function toggleSelected(row) {
        if (row < 0 || row >= listView.count)
            return;
        if (fl.commanderKeys && info(row).kind !== "entry")
            return;
        selection = selection.includes(row) ? selection.filter(r => r !== row) : selection.concat([row]).sort((a, b) => a - b);
        anchorRow = row;
    }

    // Insert moves the current row without changing the selection the toggle just made.
    function focusRow(row) {
        if (listView.count === 0)
            return;
        const at = Math.max(0, Math.min(listView.count - 1, row));
        currentRow = at;
        listView.positionViewAtIndex(at, ListView.Contain);
    }

    function toggleCommanderRow(row) {
        if (row < 0 || row >= listView.count)
            return;
        if (info(row).kind !== "entry")
            return;
        toggleSelected(row);
    }

    function move(to, mods) {
        if (listView.count === 0)
            return;
        const row = Math.max(0, Math.min(listView.count - 1, to));
        if (mods & Qt.ShiftModifier) {
            selectRange(anchorRow < 0 ? row : anchorRow, row);
            currentRow = row;
            listView.positionViewAtIndex(row, ListView.Contain);
        } else if (mods & Qt.ControlModifier) {
            setCurrent(row, false);
        } else {
            setCurrent(row, true);
        }
    }

    function endSearch() {
        searchActive = false;
        searchText = "";
        searchFailed = false;
    }

    // Printable text of a key event (never control characters such as Enter, Tab or Delete).
    function isSearchText(text) {
        if (typeof text !== "string" || text.length === 0)
            return false;
        for (let i = 0; i < text.length; ++i) {
            const c = text.charCodeAt(i);
            if (c < 0x20 || c === 0x7f)
                return false;
        }
        return true;
    }

    // The first entry row whose name starts with the text (case-insensitive), else the first
    // one containing it; without a match the cursor stays and `searchFailed` is set.
    function applySearch() {
        const q = searchText.toLowerCase();
        if (q === "") {
            endSearch();
            return;
        }
        let contains = -1;
        for (let r = 0; r < listView.count; ++r) {
            const i = info(r);
            if (i.kind !== "entry")
                continue;
            const name = String(i.name).toLowerCase();
            if (name.startsWith(q)) {
                searchFailed = false;
                focusRow(r);
                return;
            }
            if (contains < 0 && name.includes(q))
                contains = r;
        }
        if (contains >= 0) {
            searchFailed = false;
            focusRow(contains);
            return;
        }
        searchFailed = true;
    }

    function searchBackspace() {
        if (!searchActive)
            return false;
        if (searchText.length <= 1) {
            endSearch();
            return true;
        }
        searchText = searchText.slice(0, -1);
        applySearch();
        return true;
    }

    // The rows Delete acts on: the selection when the current row is in it, else the current row.
    function keyRows() {
        if (fl.commanderKeys && entryRows().length > 0)
            return entryRows();
        if (selection.includes(currentRow))
            return entryRows();
        return currentRow >= 0 && info(currentRow).kind === "entry" ? [currentRow] : [];
    }

    // Enter: a folder or link opens, a file is downloaded (as a double click); ".." goes up.
    function activateKey() {
        if (currentRow >= 0)
            panel.activate(currentRow);
    }

    // Shift+F10 / Menu: at the current row, else at the top-left corner.
    function menuKey() {
        const item = currentRow >= 0 ? listView.itemAtIndex(currentRow) : null;
        const p = item ? item.mapToItem(listView, item.width / 4, item.height / 2) : Qt.point(0, 0);
        openContextMenu(currentRow, p.x, p.y);
    }

    // Only for the list itself, never for a field or a dialog over it.
    function listKey(event) {
        // `activeFocus`, not the item itself: the list may hand the focus on to its current row.
        if (!listView.activeFocus) {
            event.accepted = false;
            return;
        }
        const key = event.key, mods = event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier);
        if (fl.commanderKeys) {
            if (mods === 0 && key === Qt.Key_Backspace && fl.searchActive) {
                fl.searchBackspace();
                event.accepted = true;
                return;
            }
            if (mods === 0 && key === Qt.Key_Escape && fl.searchActive) {
                fl.endSearch();
                event.accepted = true;
                return;
            }
            // Space toggles the row, so it does not start or extend the search; Shift gives "_",
            // capitals and the like.
            if ((mods === 0 || mods === Qt.ShiftModifier) && key !== Qt.Key_Space && fl.isSearchText(event.text)) {
                fl.searchActive = true;
                fl.searchText += event.text;
                fl.applySearch();
                event.accepted = true;
                return;
            }
            // Any other key ends the quick search and then acts normally.
            if (fl.searchActive)
                fl.endSearch();
        }
        if (extraKey && extraKey(key, mods)) {
            event.accepted = true;
            return;
        }
        const page = Math.max(1, Math.floor(listView.height / rowHeight) - 1);
        const busy = !files.hasTarget || files.busy;
        if (fl.commanderKeys && mods === 0 && key === Qt.Key_Insert) {
            const row = currentRow >= 0 ? currentRow : 0;
            toggleCommanderRow(row);
            focusRow(row + 1);
            anchorRow = currentRow;
        } else if (fl.commanderKeys && mods === 0 && key === Qt.Key_Space) {
            const row = currentRow >= 0 ? currentRow : 0;
            toggleCommanderRow(row);
            if (panel && typeof panel.sizeFolder === "function")
                panel.sizeFolder(row);
            if (currentRow < 0)
                currentRow = row;
        } else if (key === Qt.Key_A && mods === Qt.ControlModifier)
            selectRange(0, listView.count - 1);
        else if ((key === Qt.Key_Return || key === Qt.Key_Enter) && mods === 0)
            activateKey();
        else if ((key === Qt.Key_Backspace && mods === 0) || (key === Qt.Key_Up && mods === Qt.AltModifier))
            panel.goUp();
        else if (key === Qt.Key_Delete && mods === 0)
            panel.deleteRows(keyRows());
        else if (key === Qt.Key_F2 && mods === 0) {
            if (currentRow >= 0 && info(currentRow).kind === "entry")
                panel.rename(currentRow);
        } else if (key === Qt.Key_F5 && mods === 0) {
            if (!busy)
                files.refresh();
        } else if (key === Qt.Key_N && mods === Qt.ControlModifier)
            panel.mkdir();
        else if ((key === Qt.Key_F10 && mods === Qt.ShiftModifier) || (key === Qt.Key_Menu && mods === 0))
            menuKey();
        else if (key === Qt.Key_Escape && mods === 0 && selection.length > 0)
            selection = [];
        else if (key === Qt.Key_Up)
            move(currentRow < 0 ? 0 : currentRow - 1, mods);
        else if (key === Qt.Key_Down)
            move(currentRow + 1, mods);
        else if (key === Qt.Key_Home)
            move(0, mods);
        else if (key === Qt.Key_End)
            move(listView.count - 1, mods);
        else if (key === Qt.Key_PageUp)
            move(currentRow - page, mods);
        else if (key === Qt.Key_PageDown)
            move(currentRow + page, mods);
        else {
            event.accepted = false;
            return;
        }
        event.accepted = true;
    }

    // Tab reaches Keys.onTabPressed, not onPressed: give the view's hook the chance to take it
    // (the Commander card switches sides). Without a hook the focus chain moves on normally.
    function tabKey(event) {
        if (!listView.activeFocus) {
            event.accepted = false;
            return;
        }
        if (fl.commanderKeys && fl.searchActive)
            fl.endSearch();
        if (extraKey && extraKey(Qt.Key_Tab, 0)) {
            event.accepted = true;
            return;
        }
        event.accepted = false;
    }

    // ---- the context menu

    function menuTexts(row) {
        return menu(row).map(e => e === "-" ? "-" : e.text).join("|");
    }

    function openContextMenu(row, x, y) {
        const entries = menu(row);
        if (entries.length === 0)
            return;
        if (contextMenu)
            contextMenu.destroy();
        contextMenu = menuComponent.createObject(fl);
        for (const e of entries) {
            if (e === "-")
                contextMenu.addItem(separatorComponent.createObject(contextMenu.contentItem));
            else {
                const item = itemComponent.createObject(contextMenu.contentItem, {
                    "text": e.text,
                    "run": e.fn,
                    "shortcutText": e.keys || ""
                });
                contextMenu.addItem(item);
            }
        }
        contextMenu.popup(listView, x, y);
    }

    function openHeaderMenu() {
        headerMenu.popup();
    }

    // ---- drag and drop

    function rowAt(y) {
        return listView.indexAt(10, y + listView.contentY);
    }

    function dragRows(row) {
        // The pinned ".." row (and any non-entry row) is never dragged.
        if (!(row >= 0) || info(row).kind !== "entry")
            return [];
        return selection.includes(row) ? entryRows() : [row];
    }

    // The rows on screen before a reset, and how far the first one was scrolled out.
    property var shownRows: []
    property real cut: 0
    // Where to scroll once the view has taken the reset in (it goes to the top then); -1: nowhere.
    property int placeRow: -1

    // The same folder read again stays where it was scrolled, also with entries added above.
    function findPlace() {
        placeRow = -1;
        for (const r of shownRows) {
            const now = JSON.parse(fl.files.carriedRows(JSON.stringify([r])));
            if (now.length === 0)
                continue; // deleted, or another folder
            placeRow = now[0];
            if (r !== shownRows[0])
                cut = 0;
            Qt.callLater(fl.keepPlace);
            return;
        }
    }

    function keepPlace() {
        if (placeRow < 0)
            return;
        const row = placeRow;
        placeRow = -1;
        listView.forceLayout();
        listView.positionViewAtIndex(row, ListView.Beginning);
        listView.contentY = Math.min(listView.contentY + cut, Math.max(listView.originY, listView.originY + listView.contentHeight - listView.height));
    }

    Connections {
        target: fl.files

        function onModelAboutToBeReset() {
            fl.keepPlace(); // two resets in a row
            fl.shownRows = [];
            const top = listView.indexAt(10, listView.contentY + 1);
            if (top < 0 || listView.contentY <= listView.originY)
                return;
            fl.cut = listView.contentY - listView.itemAtIndex(top).y;
            const last = listView.indexAt(10, listView.contentY + listView.height - 1);
            for (let r = top; r <= (last < 0 ? listView.count - 1 : last); ++r)
                fl.shownRows.push(r);
        }

        function onModelReset() {
            fl.endSearch();
            fl.findPlace();
            const kept = rows => fl.keepSelection ? JSON.parse(fl.files.carriedRows(JSON.stringify(rows.filter(r => r >= 0)))) : [];
            fl.selection = kept(fl.selection);
            fl.currentRow = kept([fl.currentRow])[0] ?? -1;
            fl.anchorRow = kept([fl.anchorRow])[0] ?? -1;
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 2

        QQC2.Frame {
            Layout.fillWidth: true
            Layout.fillHeight: true
            padding: Look.styled ? 0 : 1

            ColumnLayout {
                id: listColumn

                anchors.fill: parent
                spacing: 0

                // The header, inside the view's frame as in a QTreeView: click sorts, right-click
                // chooses the optional columns. One header section spans the strip behind the
                // cells, so the edges outside the columns look like the rest of the header.
                Item {
                    id: headerBox

                    Layout.fillWidth: true
                    // The cells' own widths must not push the panel wider than the dock.
                    Layout.minimumWidth: 0
                    implicitHeight: header.implicitHeight
                    visible: fl.files !== null && fl.files.hasTarget
                    clip: true

                    HeaderCell {
                        anchors.fill: parent
                        position: "only"
                        visible: !Look.styled
                    }

                    Rectangle {
                        anchors.fill: parent
                        visible: Look.styled
                        color: Look.hover
                    }

                    Rectangle {
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        height: 1
                        visible: Look.styled
                        color: Look.line
                    }

                    RowLayout {
                        id: header

                        // Lined up with the rows' columns and scrolled with the list.
                        x: fl.leftInset - listView.contentX
                        width: fl.rowWidth - fl.leftInset - fl.rightInset
                        height: parent.height
                        spacing: 0

                        Repeater {
                            model: [
                                {
                                    "text": qsTr("Name"),
                                    "column": 0,
                                    "key": ""
                                },
                                {
                                    "text": qsTr("Size"),
                                    "column": 1,
                                    "key": "size"
                                },
                                {
                                    "text": qsTr("Modified"),
                                    "column": 2,
                                    "key": "modified"
                                },
                                {
                                    "text": qsTr("Permissions"),
                                    "column": 3,
                                    "key": "permissions"
                                },
                                {
                                    "text": qsTr("Owner"),
                                    "column": 4,
                                    "key": "owner"
                                }
                            ]

                            HeaderCell {
                                id: headerLabel

                                required property var modelData

                                readonly property int column: modelData.column
                                readonly property string widthKey: modelData.key

                                objectName: "listHeader" + column
                                // A grip sits on its cell's right edge, over the next cell: earlier cells stack higher.
                                z: 10 - column
                                Layout.preferredWidth: column === 0 ? fl.nameWidth : fl.widthFor(widthKey)
                                Layout.minimumWidth: column === 0 ? fl.nameWidth : fl.widthFor(widthKey)
                                visible: column < 3 || (fl.optionalColumns && (column === 3 ? fl.showPermissions : fl.showOwner))
                                text: modelData.text
                                leftInset: column === 0 ? 0 : fl.columnPadding
                                rightInset: fl.columnPadding
                                alignRight: column === 1
                                sortState: fl.files !== null && fl.files.sortColumn === column ? (fl.files.ascending ? 1 : 2) : 0
                                // The last one shown is the "end" section: no separator of its own next to
                                // the frame's border.
                                readonly property bool last: column === fl.lastColumn
                                position: column === 0 ? "beginning" : (last ? "end" : "middle")
                                extendLeft: column === 0 ? fl.leftInset : 0
                                // The last one also covers the strip above the vertical scroll bar.
                                extendRight: last ? fl.rightInset + fl.scrollBarWidth : 0

                                MouseArea {
                                    anchors.fill: parent
                                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                                    onClicked: mouse => {
                                        if (mouse.button === Qt.RightButton)
                                            fl.openHeaderMenu();
                                        else {
                                            fl.files.sortBy(headerLabel.column);
                                            fl.placeRow = -1; // a new order starts at the top
                                        }
                                    }
                                }

                                // Drag the right edge of a column: it sets that column's (minimum) width,
                                // Name gives or takes the difference, the list scrolls when the minimums
                                // outgrow it. Saved on release; a double click fits the column.
                                ColumnGrip {
                                    objectName: "grip" + headerLabel.column
                                    headerItem: header
                                    // The last one's grip sits inside the frame.
                                    x: headerLabel.last ? parent.width - width : parent.width - width / 2
                                    width: 8
                                    anchors.top: parent.top
                                    anchors.bottom: parent.bottom
                                    minimum: headerLabel.column === 0 ? fl.nameMinimumWidth : 40
                                    value: headerLabel.column === 0 ? fl.nameWidth : fl.widthFor(headerLabel.widthKey)
                                    onResized: width => fl.setWidth(headerLabel.column === 0 ? "name" : headerLabel.widthKey, width)
                                    onCommitted: fl.saveWidths()
                                    onDoubleClicked: {
                                        fl.setWidth(headerLabel.column === 0 ? "name" : headerLabel.widthKey, fl.fitWidth(headerLabel.column));
                                        fl.saveWidths();
                                    }
                                }
                            }
                        }
                    }
                }

                ListView {
                    id: listView

                    Kirigami.WheelHandler {
                        target: listView
                    }

                    objectName: fl.side + "ListView"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    contentWidth: fl.rowWidth
                    // Room after the rows for the floating scroll bars, so the last row and the
                    // last column can be scrolled out from under them.
                    rightMargin: fl.scrollBarWidth
                    flickableDirection: Flickable.AutoFlickIfNeeded
                    clip: true
                    focus: true
                    activeFocusOnTab: true
                    model: fl.files
                    boundsBehavior: Flickable.StopAtBounds
                    // The wheel scrolls this list (a ListView outside a ScrollView ignores the wheel
                    // when interactive is false). A mouse drag on a row is the row's DnD, not a flick.
                    interactive: true
                    Accessible.role: Accessible.List
                    Accessible.name: fl.accessibleName
                    QQC2.ScrollBar.vertical: QQC2.ScrollBar {
                        id: vbar
                    }
                    // Commander's Alt+I: KDE's style gives every named button an Alt+letter of its own,
                    // and a shortcut wins over a key the list does not claim.
                    Keys.onShortcutOverride: event => event.accepted = fl.commanderKeys && event.key === Qt.Key_I && event.modifiers === Qt.AltModifier
                    Keys.onPressed: event => fl.listKey(event)
                    Keys.onTabPressed: event => fl.tabKey(event)

                    // Clicks below the last row: clear the selection; right-click: the empty-space menu.
                    MouseArea {
                        parent: listView
                        z: -1
                        anchors.fill: parent
                        acceptedButtons: Qt.LeftButton | Qt.RightButton
                        onPressed: mouse => {
                            listView.forceActiveFocus(Qt.MouseFocusReason);
                            if (!(mouse.modifiers & (Qt.ControlModifier | Qt.ShiftModifier)))
                                fl.setCurrent(-1, true);
                            if (mouse.button === Qt.RightButton)
                                fl.openContextMenu(-1, mouse.x, mouse.y);
                        }
                    }

                    delegate: Rectangle {
                        id: item

                        required property int index
                        required property string kind
                        required property string name
                        required property bool isDir
                        required property bool isLink
                        required property string iconName
                        required property string sizeText
                        required property string mtime
                        required property string mode
                        required property string owner
                        required property string tooltip

                        readonly property bool selected: fl.selection.includes(index)
                        readonly property bool current: index === fl.currentRow
                        readonly property bool cursor: current && listView.activeFocus
                        readonly property bool marked: fl.commanderKeys && selected
                        readonly property color textColor: marked ? fl.commanderAccent : selected
                            ? (Look.styled ? Look.selectedText : Kirigami.Theme.highlightedTextColor)
                            : Kirigami.Theme.textColor
                        readonly property color metadataColor: Look.styled && !selected ? Look.muted : textColor

                        width: fl.rowWidth
                        height: fl.rowHeight
                        radius: Look.styled ? Look.radius : 0
                        color: {
                            if (selected && !fl.commanderKeys)
                                return Look.styled ? Look.selected : Kirigami.Theme.highlightColor;
                            const fill = Look.styled && area.containsMouse ? Look.hover
                                : index % 2 === 1 ? (Look.styled ? Look.stripe : Kirigami.Theme.alternateBackgroundColor) : "transparent";
                            return fl.commanderKeys && cursor ? Qt.tint(fill, Qt.alpha(Kirigami.Theme.textColor, 0.08)) : fill;
                        }
                        border.width: (fl.commanderKeys ? current : cursor && !Look.styled) ? 1 : 0
                        border.color: fl.commanderKeys ? Qt.alpha(Kirigami.Theme.textColor, cursor ? 1 : 0.4)
                            : selected ? textColor : Kirigami.Theme.highlightColor

                        // Dragged out as `dragMime` says.
                        Item {
                            id: dragProxy

                            width: 1
                            height: 1
                            Drag.active: area.drag.active
                            Drag.dragType: Drag.Automatic
                            Drag.supportedActions: Qt.CopyAction
                            Drag.mimeData: fl.dragMime(fl.dragRows(item.index))
                        }

                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: fl.leftInset
                            anchors.rightMargin: fl.rightInset
                            spacing: 0

                            Kirigami.Icon {
                                Layout.preferredWidth: 16
                                Layout.preferredHeight: 16
                                source: item.iconName
                            }
                            QQC2.Label {
                                Layout.preferredWidth: Math.max(0, fl.nameWidth - 20)
                                Layout.minimumWidth: Math.max(0, fl.nameWidth - 20)
                                Layout.leftMargin: 4
                                objectName: fl.commanderKeys ? "commanderRowName" : ""
                                text: item.name
                                textFormat: Text.PlainText // a server's name is no markup
                                elide: Text.ElideMiddle
                                color: item.textColor
                                Binding on font.bold {
                                    when: fl.commanderKeys
                                    value: item.marked
                                }
                            }
                            QQC2.Label {
                                Layout.preferredWidth: fl.widthFor("size")
                                Layout.minimumWidth: fl.widthFor("size")
                                text: fl.sizeText(item.index, item.sizeText)
                                rightPadding: fl.columnPadding
                                horizontalAlignment: Look.styled ? Text.AlignRight : Text.AlignLeft
                                elide: Text.ElideRight
                                color: item.metadataColor
                            }
                            QQC2.Label {
                                Layout.preferredWidth: fl.widthFor("modified")
                                Layout.minimumWidth: fl.widthFor("modified")
                                // `ls` listings have "Dec 28 19:55": shown whole.
                                text: fl.shortDate && /^\d{4}-\d\d-\d\d /.test(item.mtime) ? item.mtime.slice(0, 10) : item.mtime
                                leftPadding: fl.columnPadding
                                elide: Text.ElideRight
                                color: item.metadataColor
                            }
                            QQC2.Label {
                                Layout.preferredWidth: fl.widthFor("permissions")
                                Layout.minimumWidth: fl.widthFor("permissions")
                                visible: fl.optionalColumns && fl.showPermissions
                                text: item.mode
                                leftPadding: fl.columnPadding
                                elide: Text.ElideRight
                                color: item.metadataColor
                            }
                            QQC2.Label {
                                Layout.preferredWidth: fl.widthFor("owner")
                                Layout.minimumWidth: fl.widthFor("owner")
                                visible: fl.optionalColumns && fl.showOwner
                                text: item.owner
                                leftPadding: fl.columnPadding
                                elide: Text.ElideRight
                                color: item.metadataColor
                            }
                            Item {
                                Layout.fillWidth: true
                            }
                        }

                        MouseArea {
                            id: area

                            anchors.fill: parent
                            acceptedButtons: Qt.LeftButton | Qt.RightButton
                            hoverEnabled: true
                            drag.target: item.kind === "entry" ? dragProxy : null
                            drag.threshold: Application.styleHints.startDragDistance
                            QQC2.ToolTip.visible: containsMouse && item.tooltip !== ""
                            QQC2.ToolTip.text: fl.plainTip(item.tooltip + (fl.shortDate && item.mtime !== "" ? "\n" + item.mtime : ""))
                            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                            onPressed: mouse => {
                                listView.forceActiveFocus(Qt.MouseFocusReason);
                                const ctrl = mouse.modifiers & Qt.ControlModifier;
                                const shift = mouse.modifiers & Qt.ShiftModifier;
                                if (shift && fl.anchorRow >= 0) {
                                    fl.currentRow = item.index;
                                    fl.selectRange(fl.anchorRow, item.index);
                                } else if (ctrl) {
                                    fl.currentRow = item.index;
                                    fl.toggleSelected(item.index);
                                } else if (item.selected) {
                                    fl.currentRow = item.index; // kept for a drag of the whole selection or the menu
                                } else {
                                    fl.setCurrent(item.index, true);
                                }
                                if (mouse.button === Qt.RightButton) {
                                    const p = mapToItem(listView, mouse.x, mouse.y);
                                    fl.openContextMenu(item.index, p.x, p.y);
                                }
                            }
                            onClicked: mouse => {
                                if (mouse.button === Qt.LeftButton && !(mouse.modifiers & (Qt.ControlModifier | Qt.ShiftModifier)))
                                    fl.setCurrent(item.index, true);
                            }
                            onDoubleClicked: mouse => {
                                if (mouse.button === Qt.LeftButton)
                                    fl.panel.activate(item.index);
                            }
                        }
                    }
                }

                // The horizontal bar sits below the view, not over the last row (and no longer
                // crosses the vertical bar in the corner).
                QQC2.ScrollBar {
                    id: hbar

                    objectName: fl.side + "HBar"
                    orientation: Qt.Horizontal
                    // org.kde.breeze hides an as-needed handle until it is used.
                    policy: QQC2.ScrollBar.AlwaysOn
                    Layout.fillWidth: true
                    Layout.preferredHeight: implicitHeight
                    // Not against rowWidth or contentWidth, which lag behind viewWidth for a moment.
                    visible: fl.columnsOverflow
                    // The scrollable width is the content plus the margin kept for the vertical bar
                    // (list.rightMargin): a bar over `contentWidth` alone stops that margin short,
                    // and the last column stays under the vertical bar.
                    readonly property real span: Math.max(1, listView.contentWidth + listView.rightMargin)
                    size: Math.min(1, listView.width / span)
                    position: listView.contentX / span
                    onPositionChanged: listView.contentX = position * span
                }
            }

            DropArea {
                objectName: fl.side + "Drop"
                anchors.fill: parent
                onEntered: drag => {
                    drag.accepted = fl.acceptsDrop(drag);
                }
                onDropped: drop => {
                    // The area spans the header too: the row is looked up in the list's coordinates.
                    drop.accepted = fl.dropped(drop, mapToItem(listView, 0, drop.y).y);
                }
            }

            // Commander quick search: "Search: <text>" over the column's bottom edge; the negative
            // colours say that no row matches (the cursor stays where it was).
            QQC2.Label {
                objectName: fl.side + "Search"
                anchors.left: parent.left
                anchors.bottom: parent.bottom
                anchors.leftMargin: 4
                anchors.bottomMargin: 4 + (hbar.visible ? hbar.height : 0)
                z: 5
                visible: fl.searchActive
                text: qsTr("Search: %1").arg(fl.searchText)
                color: fl.searchFailed ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
                font: Kirigami.Theme.defaultFont
                padding: 3
                background: Rectangle {
                    color: fl.searchFailed ? Look.notice(Kirigami.Theme.negativeTextColor) : Kirigami.Theme.alternateBackgroundColor
                    border.color: fl.searchFailed ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.highlightColor
                    border.width: 1
                    radius: 3
                }
            }

            // No session → a hint over the list instead of empty column headers.
            QQC2.Label {
                objectName: fl.side + "Empty"
                anchors.centerIn: parent
                width: parent.width - 24
                visible: fl.files === null || !fl.files.hasTarget
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                opacity: 0.6
                text: fl.emptyText
            }
        }
    }

    QQC2.Menu {
        id: headerMenu
        objectName: "fileHeaderMenu"

        QQC2.MenuItem {
            objectName: "colPermissions"
            text: qsTr("Permissions")
            visible: fl.optionalColumns
            checkable: true
            checked: fl.showPermissions
            onToggled: fl.setColumn("permissions", checked)
        }
        QQC2.MenuItem {
            objectName: "colOwner"
            text: qsTr("Owner")
            visible: fl.optionalColumns
            checkable: true
            checked: fl.showOwner
            onToggled: fl.setColumn("owner", checked)
        }
        QQC2.MenuSeparator {
            visible: fl.optionalColumns
        }
        QQC2.MenuItem {
            objectName: "colReset"
            text: qsTr("Reset column widths")
            enabled: Object.keys(fl.widths).length > 0
            onTriggered: fl.resetWidths()
        }
    }

    Component {
        id: menuComponent

        AppMenu {}
    }

    Component {
        id: itemComponent

        AppMenuItem {}
    }

    Component {
        id: separatorComponent

        QQC2.MenuSeparator {}
    }
}
