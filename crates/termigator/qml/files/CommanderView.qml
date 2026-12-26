pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Termigator

// The content of a Commander tab: two columns side by side (each this computer or a host),
// one shared transfer queue under them and the active side's status line below it.
FocusScope {
    id: view

    required property var session
    readonly property var host: session.host
    // The host-to-host transfer in flight: when the source side's busy falls back to false,
    // the destination side (another panel on the same host) refreshes too.
    property var hostRefreshFrom: null
    property var hostRefreshTo: null
    property bool hostRefreshArmed: false
    // The request counter of `namesListed` answers (one listing at a time is answered by `req`).
    property int namesSeq: 0
    readonly property alias leftSide: left
    readonly property alias rightSide: right
    readonly property alias transferDialog: transferDialog
    readonly property var activeSide: left.active ? left : right
    readonly property bool activeBusy: !activeSide || !activeSide.files.hasTarget || activeSide.files.busy
    // The Synchronize dialog opened from this card (the Files panel has its own).
    property var syncDialog: null
    // One column on this computer and the other on a host is the only pair `sync.rs` compares.
    readonly property string syncBlock: syncReason()
    readonly property bool canSyncFolders: syncBlock === ""
    readonly property string copyTip: activeSide === left ? qsTr("Copy to the right side") : qsTr("Copy to the left side")
    readonly property string moveTip: activeSide === left ? qsTr("Move to the right side") : qsTr("Move to the left side")
    // Show hidden files, per column; persisted as launch.files_commander_hide_hidden_left /
    // _right (false = hidden shown, the default).
    property bool showHiddenLeft: true
    property bool showHiddenRight: true
    // With more than one row selected the status line counts them and sums the files' sizes
    // (folders count as 0): "N selected, <size>".
    readonly property string statusText: {
        const side = view.activeSide;
        if (!side)
            return "";
        if (side.files.dirSizeVersion < 0)
            return "";
        let count = 0;
        let bytes = 0;
        for (const r of side.selection) {
            if (r < 0 || r >= side.model)
                continue;
            const i = side.rowInfo(r);
            if (i.kind !== "entry")
                continue;
            ++count;
            bytes += Number(i.size || 0);
        }
        const base = count > 1 ? qsTr("%1 selected, %2").arg(count).arg(helper.humanSize(bytes)) : side.files.status;
        const free = Number(side.files.freeSpace);
        if (free >= 0)
            return qsTr("%1 · %2 free").arg(base).arg(helper.humanSize(free));
        return base;
    }

    // The tab sits on the panes' dark terminal background: paint a window background of its own.
    Rectangle {
        anchors.fill: parent
        Kirigami.Theme.colorSet: Kirigami.Theme.Window
        Kirigami.Theme.inherit: false
        color: Kirigami.Theme.backgroundColor
    }

    objectName: "commanderView"

    function showSide(side) {
        left.active = side === left;
        right.active = side === right;
    }

    // Tab on either list: the other side becomes active and takes the keyboard.
    function switchSide() {
        const next = left.active ? right : left;
        showSide(next);
        if (next.list)
            next.list.forceActiveFocus(Qt.TabFocusReason);
    }

    // Both columns show the same place: this computer, or the same host.
    function samePlace(a, b) {
        if (!a || !b || a.localTarget !== b.localTarget)
            return false;
        if (a.localTarget)
            return true;
        const ja = sideJson(a), jb = sideJson(b);
        return ja.key !== "" && ja.key === jb.key;
    }

    // Alt+I: the other column opens the active one's folder when both show the same place.
    function openSameFolder() {
        const from = activeSide;
        const to = from === left ? right : left;
        if (!from || !to)
            return;
        if (!samePlace(from, to)) {
            from.inform(qsTr("The other side is a different computer or host."));
            return;
        }
        const dir = from.files.cwd;
        if (dir === "" || to.files.busy)
            return;
        to.goTo(dir);
    }

    // Ctrl+U: the two columns trade places and folders; the keyboard stays on this column.
    function swapSides() {
        if (left.files.busy || right.files.busy)
            return;
        const l = left.placeState();
        const r = right.placeState();
        if (!l || !r)
            return;
        left.openPlaceState(r);
        right.openPlaceState(l);
    }

    // Why Synchronize is unavailable for the current two columns; "" when it can run.
    function syncReason() {
        if (!left || !right)
            return qsTr("Synchronize needs both columns.");
        if (left.localTarget && right.localTarget)
            return qsTr("Synchronize needs one column on this computer and the other on an SSH host.");
        if (!left.localTarget && !right.localTarget)
            return qsTr("Synchronize works between this computer and an SSH host, not between two hosts.");
        const host = left.localTarget ? right : left;
        if (!host.files.hasTarget || host.files.cwd === "")
            return qsTr("Open a folder on the SSH host side first.");
        const local = left.localTarget ? left : right;
        if (local.files.cwd === "")
            return qsTr("Open a local folder first.");
        return "";
    }

    // Ctrl+Shift+S / the Synchronize… button: the active side is the source, the other the
    // destination; the dialog can still change the direction. Only local ↔ host is supported.
    function synchronizeFolders() {
        if (view.syncBlock !== "") {
            const side = activeSide || left;
            if (side)
                side.inform(view.syncBlock);
            return null;
        }
        const host = left.localTarget ? right : left;
        const direction = activeSide === host ? "download" : "upload";
        const dlg = host.synchronizeFolders(direction);
        if (!dlg)
            return null;
        view.syncDialog = dlg;
        dlg.closed.connect(function () {
            if (view.syncDialog === dlg)
                view.syncDialog = null;
        });
        return dlg;
    }

    function renameActive() {
        const side = activeSide;
        if (side)
            side.renameCurrent();
    }

    function copyAsActive() {
        const side = activeSide;
        if (side)
            side.copyAsCurrent();
    }

    function mkdirActive() {
        const side = activeSide;
        if (side)
            side.mkdir();
    }

    function deleteActive() {
        const side = activeSide;
        if (side)
            side.deleteSelected();
    }

    function viewActive() {
        const side = activeSide;
        if (side)
            side.viewCurrent();
    }

    function editActive() {
        const side = activeSide;
        if (side)
            side.editCurrent();
    }

    function setShowHidden(side, on) {
        if (side === left)
            view.showHiddenLeft = on;
        else
            view.showHiddenRight = on;
        if (left.files)
            left.files.setTwoPane("files_commander_hide_hidden_" + side.side, !on);
    }

    function sideJson(side) {
        if (side.localTarget)
            return { place: "computer", key: "", dir: side.files.cwd };
        let key = "";
        try {
            key = String(JSON.parse(side.files.bindingJson()).machine || "");
        } catch (e) {
            key = "";
        }
        return { place: "host", key: key, dir: side.files.cwd };
    }

    function baseName(path) {
        const text = String(path);
        const i = Math.max(text.lastIndexOf("/"), text.lastIndexOf("\\"));
        return i >= 0 ? text.slice(i + 1) : text;
    }

    function entriesOf(side) {
        const out = [];
        if (!side || !side.files)
            return out;
        for (let r = 0; r < side.model; ++r) {
            const i = side.rowInfo(r);
            if (i.kind === "entry")
                out.push(i);
        }
        return out;
    }

    // Lists `target` on `lister` (hidden names included) before a transfer's collision
    // check: connects `namesListed` first (a local folder answers synchronously), filters
    // by the request counter, disconnects on the answer and refuses when either side changed
    // its host meanwhile or the listing failed. `cb` gets a Map of `{name, isDir, isLink}` (keyed by
    // `nameKey`, `ignoreCase`: names differing only by case are one file there) and
    // `unchanged()`, to ask again after the questions, right before the transfer starts.
    function withExisting(lister, from, to, target, cb) {
        if (!lister || !to || target === "") {
            from.inform(qsTr("Cannot list %1. Nothing was copied.").arg(target));
            return;
        }
        const req = ++view.namesSeq;
        const place = side => {
            const s = sideJson(side);
            return s.place + " " + s.key;
        };
        const places = [place(from), place(to)];
        const unchanged = () => {
            if (place(from) === places[0] && place(to) === places[1])
                return true;
            from.inform(qsTr("One of the sides changed its host; nothing was copied."));
            return false;
        };
        const handler = (request, json) => {
            if (request !== req)
                return;
            lister.namesListed.disconnect(handler);
            if (!unchanged())
                return;
            let data = null;
            try {
                data = JSON.parse(json);
            } catch (e) {
                data = null;
            }
            if (!data || data.error || !Array.isArray(data.names)) {
                from.inform(qsTr("Cannot list %1. Nothing was copied.").arg(target));
                return;
            }
            const byName = new Map(data.names.map(n => [nameKey(n.name, data.ignoreCase), { name: n.name, isDir: !!n.isDir, isLink: !!n.isLink }]));
            byName.ignoreCase = !!data.ignoreCase;
            cb(byName, unchanged);
        };
        lister.namesListed.connect(handler);
        lister.listNames(req, target);
    }

    function moveQuestion(count, target) {
        return qsTr("Move %1 item(s) to %2? The originals are deleted once they are copied without errors.").arg(count).arg(target);
    }

    function stripTrailingSlashes(path) {
        const s = String(path);
        if (s === "/" || /^[A-Za-z]:[\\/]$/.test(s))
            return s;
        return s.replace(/[\\/]+$/, "");
    }

    function joinPath(base, rel) {
        const b = stripTrailingSlashes(String(base));
        const r = String(rel).replace(/^[\\/]+/, "");
        if (b === "/")
            return "/" + r;
        if (/^[A-Za-z]:[\\/]$/.test(b))
            return b + r;
        return b + "/" + r;
    }

    // The destination folder: an absolute path as typed, a relative one from the other side's
    // folder; a local `~` is expanded first. "" when a relative path has no folder to start in.
    function resolveDestination(to, raw) {
        let text = String(raw === undefined || raw === null ? "" : raw).trim();
        if (text === "")
            return "";
        if (to.localTarget)
            text = helper.expandUser(text);
        const absolute = text.startsWith("/") || /^[A-Za-z]:[\\/]/.test(text);
        if (!absolute) {
            const base = to.files ? String(to.files.cwd || "") : "";
            if (base === "")
                return "";
            text = joinPath(base, text);
        }
        return stripTrailingSlashes(text);
    }

    // A top-level name against a TC-style mask (`*` and `?`, `;`-separated alternatives).
    function maskMatches(name, mask) {
        const masks = String(mask).split(";").map(m => m.trim()).filter(m => m !== "");
        if (masks.length === 0)
            return false;
        const insensitive = Qt.platform.os === "windows";
        const text = insensitive ? String(name).toLowerCase() : String(name);
        for (const raw of masks) {
            const pattern = insensitive ? raw.toLowerCase() : raw;
            const escaped = pattern.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*").replace(/\?/g, ".");
            if (new RegExp("^" + escaped + "$").test(text))
                return true;
        }
        return false;
    }

    function openTransferDialog(move) {
        const from = activeSide;
        const to = from === left ? right : left;
        if (!from || !to)
            return;
        const rows = from.selectedRows();
        if (rows.length === 0) {
            from.inform(qsTr("Select files or folders first."));
            return;
        }
        const items = rows.map(r => {
            const i = from.rowInfo(r);
            return { name: i.name, isDir: !!i.isDir };
        });
        const verb = move ? qsTr("Move") : qsTr("Copy");
        const heading = items.length === 1 ? qsTr("%1 \"%2\" to:").arg(verb).arg(items[0].name) : qsTr("%1 %2 items to:").arg(verb).arg(items.length);
        // The names mean nothing in another folder: OK after the source moved on does nothing.
        const go = from.held(from.files, rows, (now, destination, mask) => runOperation(move, items, destination, mask, from, to));
        transferDialog.ask(verb, heading, to.files.cwd, go);
    }

    function runOperation(move, itemsArg, destination, mask, fromArg, toArg) {
        const from = fromArg || activeSide;
        const to = toArg || (from === left ? right : left);
        if (!from || !to)
            return;
        let items = Array.isArray(itemsArg) ? itemsArg.slice() : null;
        if (!items) {
            const rows = from.selectedRows();
            if (rows.length === 0) {
                from.inform(qsTr("Select files or folders first."));
                return;
            }
            items = rows.map(r => {
                const i = from.rowInfo(r);
                return { name: i.name, isDir: !!i.isDir };
            });
        }
        // The mask filters the selected names at the top level; folders always pass.
        if (mask !== undefined && mask !== null) {
            items = items.filter(i => !!i.isDir || maskMatches(i.name, mask));
            if (items.length === 0) {
                from.inform(qsTr("No files match the mask \"%1\".").arg(String(mask)));
                return;
            }
        }
        if (items.length === 0) {
            from.inform(qsTr("Select files or folders first."));
            return;
        }
        const target = destination === undefined || destination === null || destination === "" ? to.files.cwd : resolveDestination(to, destination);
        if (target === "") {
            from.inform(qsTr("The other side has not opened a folder yet."));
            return;
        }
        const fromSide = sideJson(from);
        const toSide = sideJson(to);
        toSide.dir = target;
        let route = {};
        try {
            route = JSON.parse(helper.commanderRoute(JSON.stringify(fromSide), JSON.stringify(toSide), move ? "move" : "copy", JSON.stringify(items)));
        } catch (e) {
            from.inform(String(e));
            return;
        }
        if (route.error) {
            from.inform(route.error);
            return;
        }
        if (route.route === "computer")
            runOnComputer(from, route, move);
        else if (route.route === "upload" || route.route === "download")
            runOnHost(from, to, route, move, target);
        else if (route.route === "host")
            runOnSameHost(from, to, route);
        else if (route.route === "relay")
            runOnRelay(from, to, route, target);
    }

    // Drop from the other column: the same route as F5 / F6 for the dragged rows into `dir`
    // (the folder row under the drop, else the destination side's current folder), without
    // the F5 / F6 target-folder dialog.
    function dropOperation(fromSide, rows, move, dir) {
        if (fromSide !== left && fromSide !== right)
            return;
        const items = [];
        for (const r of rows) {
            if (!(r >= 0 && r < fromSide.model))
                continue;
            const i = fromSide.rowInfo(r);
            if (i.kind === "entry" && !items.some(x => x.name === i.name))
                items.push({ name: i.name, isDir: !!i.isDir });
        }
        if (items.length > 0)
            runOperation(move, items, dir ? String(dir) : "", null, fromSide, fromSide === left ? right : left);
    }

    function nameKey(name, ignoreCase) {
        return ignoreCase ? String(name).toLowerCase() : String(name);
    }

    // Existing-name collisions for `names`: `collisions` keeps the source order; `refusal` says
    // why nothing may start ("" when it may): a file and a folder share the name (a folder onto
    // a folder asks for copy and move alike), the existing name is a link (the copy would be
    // written through it, wherever it points), or two of `names` would become one file. A move
    // refuses the latter everywhere: only Windows hosts are known to ignore case, and the
    // originals would be gone.
    function collisionsOf(names, byName, isDirOf, moving) {
        const collisions = [];
        const folderNames = [];
        const links = [];
        const twins = [];
        const seen = new Map();
        for (const name of names) {
            const key = nameKey(name, moving || byName.ignoreCase);
            if (seen.has(key))
                twins.push(seen.get(key), name);
            seen.set(key, name);
        }
        if (twins.length > 0)
            return { collisions, refusal: qsTr("These names differ only by letter case and could overwrite each other: %1").arg(twins.join(", ")) };
        for (let i = 0; i < names.length; ++i) {
            const name = names[i];
            const existing = byName.get(nameKey(name, byName.ignoreCase));
            if (!existing)
                continue;
            collisions.push(name);
            if (existing.isLink) {
                links.push(name);
                continue;
            }
            // A file against a folder of the same name (or the other way round) is refused;
            // a folder onto a folder asks (merge or skip) for copy and move alike.
            const srcDir = !!isDirOf(name, i);
            const refused = !!existing.isDir !== srcDir;
            if (refused && !folderNames.includes(name))
                folderNames.push(name);
        }
        if (links.length > 0)
            return { collisions, refusal: qsTr("The other side has a link with this name; delete it first: %1").arg(links.join(", ")) };
        return { collisions, refusal: folderNames.length > 0 ? qsTr("A folder with this name already exists on the other side: %1").arg(folderNames.join(", ")) : "" };
    }

    // Copy / move between two folders on the same host: one cp / mv ordered on the source
    // side's connection; the destination side refreshes when the source finishes.
    function runOnSameHost(from, to, route) {
        const sources = Array.isArray(route.sources) ? route.sources : [];
        if (sources.length === 0)
            return;
        const moving = !!route.moving;
        const target = route.target || to.files.cwd;
        withExisting(from.files, from, to, target, (byName, unchanged) => {
            const fromByName = new Map(entriesOf(from).map(e => [e.name, e]));
            const found = collisionsOf(sources.map(source => baseName(source)), byName, name => {
                const item = fromByName.get(name);
                return !!(item && item.isDir);
            }, moving);
            const collisions = found.collisions;
            if (found.refusal !== "") {
                from.inform(found.refusal);
                return;
            }
            const start = chosen => {
                if (chosen.length === 0 || !unchanged())
                    return;
                // Said in a box: with a selection the status line shows its count instead.
                if (from.files.busy) {
                    from.inform(qsTr("Busy — try again in a moment."));
                    return;
                }
                view.hostRefreshFrom = from;
                view.hostRefreshTo = to;
                view.hostRefreshArmed = false;
                from.files.copyOnHost(moving, JSON.stringify(chosen), target);
            };
            const proceed = chosen => {
                if (chosen.length === 0)
                    return;
                if (moving)
                    from.confirm(moveQuestion(chosen.length, target), qsTr("Move"), () => start(chosen));
                else
                    start(chosen);
            };
            if (collisions.length === 0) {
                proceed(sources);
                return;
            }
            const question = helper.clashQuestion(JSON.stringify(collisions), target);
            from.resolveClashes(question, skip => {
                proceed(skip ? sources.filter(s => !collisions.includes(baseName(s))) : sources);
            });
        });
    }

    function runOnComputer(from, route, move) {
        const owner = from.side;
        const sources = JSON.stringify(route.sources || []);
        const target = route.target || "";
        const start = existing => {
            const asked = view.session.transfers.copyOnComputer(sources, target, move, existing, owner);
            if (existing === "" && asked !== "") {
                let names = [];
                try {
                    names = JSON.parse(asked);
                } catch (e) {
                    names = [];
                }
                if (Array.isArray(names) && names.length > 0) {
                    const question = helper.clashQuestion(JSON.stringify(names), target);
                    from.resolveClashes(question, skip => start(skip ? "skip" : "overwrite"));
                }
            }
        };
        if (move) {
            const count = Array.isArray(route.sources) ? route.sources.length : 0;
            from.confirm(moveQuestion(count, target), qsTr("Move"), () => start(""));
        } else {
            start("");
        }
    }

    function runOnHost(from, to, route, move, destination) {
        const upload = route.route === "upload";
        const target = destination || to.files.cwd;
        const host = upload ? to : from;
        const steps = Array.isArray(route.steps) ? route.steps : [];
        if (steps.length === 0)
            return;
        withExisting(to.files, from, to, target, (byName, unchanged) => {
            const found = collisionsOf(steps.map(step => baseName(step.target)), byName, (name, i) => !!steps[i].isDir, !!route.moving);
            const collisions = found.collisions;
            if (found.refusal !== "") {
                from.inform(found.refusal);
                return;
            }
            const queue = chosen => {
                if (chosen.length === 0)
                    return;
                const proceed = () => {
                    if (unchanged())
                        host.files.queueSteps(upload, JSON.stringify(chosen), !!route.moving);
                };
                if (move)
                    from.confirm(moveQuestion(chosen.length, target), qsTr("Move"), proceed);
                else
                    proceed();
            };
            if (collisions.length === 0) {
                queue(steps);
                return;
            }
            const question = helper.clashQuestion(JSON.stringify(collisions), target);
            from.resolveClashes(question, skip => {
                queue(skip ? steps.filter(step => !collisions.includes(baseName(step.target))) : steps);
            });
        });
    }

    // Copy / move between two different hosts: each step goes through a private folder on
    // this computer; collisions and the move confirmation ask the same questions as an upload.
    function runOnRelay(from, to, route, destination) {
        const steps = Array.isArray(route.steps) ? route.steps : [];
        if (steps.length === 0)
            return;
        const moving = !!route.moving;
        const target = destination || to.files.cwd;
        // The hosts the route was planned for; the queue refuses if a side changed since.
        const keys = { fromKey: sideJson(from).key, toKey: sideJson(to).key };
        withExisting(to.files, from, to, target, (byName, unchanged) => {
            const found = collisionsOf(steps.map(step => baseName(step.target)), byName, (name, i) => !!steps[i].isDir, !!route.moving);
            const collisions = found.collisions;
            if (found.refusal !== "") {
                from.inform(found.refusal);
                return;
            }
            const queue = chosen => {
                if (chosen.length === 0)
                    return;
                const proceed = () => {
                    if (unchanged())
                        from.files.queueRelay(JSON.stringify(chosen.map(s => Object.assign({}, s, keys))), moving);
                };
                if (moving)
                    from.confirm(moveQuestion(chosen.length, target), qsTr("Move"), proceed);
                else
                    proceed();
            };
            if (collisions.length === 0) {
                queue(steps);
                return;
            }
            const question = helper.clashQuestion(JSON.stringify(collisions), target);
            from.resolveClashes(question, skip => {
                queue(skip ? steps.filter(step => !collisions.includes(baseName(step.target))) : steps);
            });
        });
    }

    function copySelected() {
        openTransferDialog(false);
    }

    function moveSelected() {
        openTransferDialog(true);
    }

    FilesHelper {
        id: helper
    }

    CommanderTransferDialog {
        id: transferDialog

        objectName: "commanderTransferDialog"
    }

    Connections {
        target: view.hostRefreshFrom ? view.hostRefreshFrom.files : null

        function onBusyChanged() {
            if (!view.hostRefreshFrom || !view.hostRefreshTo)
                return;
            if (view.hostRefreshFrom.files.busy) {
                view.hostRefreshArmed = true;
            } else if (view.hostRefreshArmed) {
                const dest = view.hostRefreshTo;
                view.hostRefreshArmed = false;
                view.hostRefreshTo = null;
                if (dest && dest.files)
                    dest.files.refresh();
            }
        }
    }

    Connections {
        target: left

        function onWidthsStored() {
            right.loadWidths();
        }
    }

    Connections {
        target: right

        function onWidthsStored() {
            left.loadWidths();
        }
    }

    // Focus given to the card (the pane's focusCurrent) goes on to the active side's list.
    onActiveFocusChanged: if (activeFocus && activeSide && !activeSide.list.activeFocus)
        activeSide.list.forceActiveFocus()

    Component.onCompleted: {
        session.attachSides(left, right);
        showHiddenLeft = !left.files.twoPane("files_commander_hide_hidden_left");
        showHiddenRight = !left.files.twoPane("files_commander_hide_hidden_right");
        // The left side starts where the Files local pane last was; the right one at the host
        // "Open in Commander" asked for, else at home.
        left.showComputer(left.files.localDir());
        if (view.session.openEntry !== "")
            right.showHost(view.session.openEntry, view.session.openLabel);
        else
            right.showComputer("");
        showSide(left);
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 8
        spacing: 6

        QQC2.SplitView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            orientation: Qt.Horizontal

            CommanderSide {
                id: left

                objectName: "commanderLeft"
                side: "left"
                transfersId: view.session.key
                commanderView: view
                host: view.host
                rememberDir: true
                showHidden: view.showHiddenLeft
                QQC2.SplitView.preferredWidth: parent.width / 2
                QQC2.SplitView.minimumWidth: 120
                onListFocused: view.showSide(left)
            }
            CommanderSide {
                id: right

                objectName: "commanderRight"
                side: "right"
                transfersId: view.session.key
                commanderView: view
                host: view.host
                rememberDir: false
                showHidden: view.showHiddenRight
                QQC2.SplitView.preferredWidth: parent.width / 2
                QQC2.SplitView.minimumWidth: 120
                QQC2.SplitView.fillWidth: true
                onListFocused: view.showSide(right)
            }
        }

        // The function-key bar under the lists: the same actions as the Commander keys, for the
        // active side (disabled while it is busy or has nothing listed).
        RowLayout {
            Layout.fillWidth: true
            spacing: 6

            QQC2.Button {
                objectName: "commanderF2"
                text: qsTr("F2 Rename")
                flat: true
                enabled: !view.activeBusy
                onClicked: view.renameActive()
            }
            QQC2.Button {
                objectName: "commanderF3"
                text: qsTr("F3 View")
                flat: true
                enabled: !view.activeBusy
                onClicked: view.viewActive()
            }
            QQC2.Button {
                objectName: "commanderF4"
                text: qsTr("F4 Edit")
                flat: true
                enabled: !view.activeBusy
                onClicked: view.editActive()
            }
            QQC2.Button {
                objectName: "commanderCopy"
                text: qsTr("F5 Copy")
                flat: true
                enabled: !view.activeBusy
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.text: view.copyTip
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                onClicked: view.copySelected()
            }
            QQC2.Button {
                objectName: "commanderCopyAs"
                text: qsTr("Shift+F5 Copy as")
                flat: true
                enabled: !view.activeBusy
                onClicked: view.copyAsActive()
            }
            QQC2.Button {
                objectName: "commanderMove"
                text: qsTr("F6 Move")
                flat: true
                enabled: !view.activeBusy
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.text: view.moveTip
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                onClicked: view.moveSelected()
            }
            QQC2.Button {
                objectName: "commanderF7"
                text: qsTr("F7 New Folder")
                flat: true
                enabled: !view.activeBusy
                onClicked: view.mkdirActive()
            }
            QQC2.Button {
                objectName: "commanderF8"
                text: qsTr("F8 Delete")
                flat: true
                enabled: !view.activeBusy
                onClicked: view.deleteActive()
            }
            QQC2.Button {
                objectName: "commanderSync"
                text: qsTr("Synchronize…")
                flat: true
                enabled: view.canSyncFolders
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.text: view.canSyncFolders ? qsTr("Compare and synchronize the two columns (preview first, never deletes)") : view.syncBlock
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                onClicked: view.synchronizeFolders()
            }
        }

        // One queue for both sides: progress, speed, cancel; browsing stays available.
        TransfersView {
            Layout.fillWidth: true
            transfers: view.session.transfers
            host: view.host
        }

        TextEdit {
            id: statusLabel

            objectName: "commanderStatus"
            Layout.fillWidth: true
            readOnly: true
            selectByMouse: true
            wrapMode: Text.Wrap
            color: Kirigami.Theme.textColor
            selectedTextColor: Kirigami.Theme.highlightedTextColor
            selectionColor: Kirigami.Theme.highlightColor
            font: Kirigami.Theme.defaultFont
            text: view.statusText
        }
    }
}
