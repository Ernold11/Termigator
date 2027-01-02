import QtQuick
import QtQuick.Window

Item {
    id: discovery

    required property var sidebar
    visible: false

    readonly property bool canPoll: sidebar.visible && sidebar.shell.sidebarVisible
        && sidebar.shell.sideTabBar.currentIndex === 0 && !!sidebar.Window.window?.active
    readonly property var candidates: {
        const hosts = Object.create(null);
        for (const tab of sidebar.shell.panesArea?.tabList ?? []) {
            if (!tab.live || tab.closingByUser || tab.workloadHost === "" || !tab.conn)
                continue;
            const key = tab.workloadHost;
            if (!hosts[key])
                hosts[key] = [];
            hosts[key].push(tab);
        }
        return hosts;
    }
    readonly property var replies: {
        const hosts = Object.create(null);
        for (const key of Object.keys(candidates)) {
            for (const tab of candidates[key]) {
                const result = tab.workloadResult;
                if (result && (!hosts[key] || result.ticket > hosts[key].ticket))
                    hosts[key] = result;
            }
        }
        return hosts;
    }
    property var owners: Object.create(null)
    property var deferred: Object.create(null)
    property var tickets: Object.create(null)
    property var manualAfter: Object.create(null)
    property var results: Object.create(null)
    property var hostKeys: Object.create(null)
    property var choices: Object.create(null)
    readonly property string needle: sidebar.search.text.trim().toLowerCase()

    onCandidatesChanged: Qt.callLater(sync)
    onRepliesChanged: Qt.callLater(sync)

    Timer {
        interval: 15000
        repeat: true
        running: discovery.canPoll
        onTriggered: discovery.refreshVisible()
    }

    Timer {
        id: retry
        interval: 250
        onTriggered: {
            for (const key of Object.keys(discovery.deferred))
                discovery.refresh(key, true);
        }
    }

    function merge(previous, result) {
        const failed = new Set(result.issues.map(issue => issue.source));
        const key = row => row.id || JSON.stringify([row.kind, row.node, row.vmid]);
        const rows = [];
        const seen = new Set();
        const add = row => {
            const id = key(row);
            if (seen.has(id))
                return false;
            seen.add(id);
            rows.push(row);
            return true;
        };
        for (const row of result.rows)
            add(row);
        let stale = false;
        if (failed.size > 0) {
            for (const row of previous?.rows ?? []) {
                if ((failed.has("") || failed.has(row.runtime || "proxmox")) && add(row))
                    stale = true;
            }
        }
        const defaultExpanded = previous?.defaultExpanded ?? (rows.length === 0 ? null : rows.length <= 8);
        return {rows, issues: result.issues, stale, defaultExpanded};
    }

    function sync() {
        const indices = Object.create(null);
        const active = Object.create(null);
        const start = [];
        for (const key of Object.keys(candidates)) {
            const tabs = candidates[key];
            for (const tab of tabs) {
                const matched = sidebar.hosts.openHostIndices(JSON.stringify([tab.conn]));
                if (matched.length > 0)
                    indices[matched[0]] = key;
            }
            active[key] = tabs.includes(owners[key]) ? owners[key] : tabs[0];
            if (active[key] !== owners[key] && (owners[key] || !replies[key]))
                start.push(key);
        }
        owners = active;
        if (JSON.stringify(indices) !== JSON.stringify(hostKeys))
            hostKeys = indices;
        let changed = false;
        const next = Object.assign(Object.create(null), results);
        for (const key of Object.keys(next)) {
            if (!active[key]) {
                delete next[key];
                changed = true;
            }
        }
        for (const key of Object.keys(tickets)) {
            if (!active[key])
                delete tickets[key];
        }
        for (const key of Object.keys(manualAfter)) {
            if (!active[key])
                delete manualAfter[key];
        }
        for (const key of Object.keys(replies)) {
            const result = replies[key];
            if (result.ticket <= (tickets[key] ?? 0))
                continue;
            tickets[key] = result.ticket;
            if (key in manualAfter && result.ticket > manualAfter[key]) {
                delete manualAfter[key];
                if (result.issues.some(issue => issue.code === "no_connection"))
                    explainMissingConnection();
                else if (result.rows.length === 0 && result.issues.length === 0)
                    sidebar.inform(qsTr("No containers or virtual machines found on this host."));
            }
            const updated = merge(next[key], result);
            if (JSON.stringify(updated) !== JSON.stringify(next[key])) {
                next[key] = updated;
                changed = true;
            }
        }
        if (changed)
            results = next;
        const names = {};
        for (const index of Object.keys(hostKeys))
            names[index] = (results[hostKeys[index]]?.rows ?? []).map(row => row.name).join("\n");
        // With a search active new names rebuild the list.
        if (needle !== "")
            sidebar.finishFold();
        sidebar.hosts.setWorkloadNames(JSON.stringify(names));
        for (const key of start)
            refresh(key, true);
    }

    function refresh(key, retryAfterHandover) {
        const tab = owners[key];
        if (!tab || !candidates[key]?.includes(tab) || !tab.session) {
            delete deferred[key];
            return;
        }
        if (tab.session.core.refreshWorkloads(false))
            delete deferred[key];
        else if (retryAfterHandover) {
            deferred[key] = true;
            retry.start();
        }
    }

    function explainMissingConnection() {
        sidebar.inform(qsTr("Containers are listed over the resource footer's connection. Turn the footer on in Settings > Appearance, or save the host's password."));
    }

    function refreshManually(index) {
        sync();
        const key = hostKeys[index];
        const tab = owners[key];
        if (!tab?.session || !tab.session.core.refreshWorkloads(true)) {
            // No shell of this host has reported its folder: nothing says the login is over.
            sidebar.inform(qsTr("Containers are listed once a terminal on this host is signed in and reports its folder. Wait for the prompt, or turn on “Track the folder of SSH sessions” in Settings > Terminal."));
            return;
        }
        manualAfter[key] = replies[key]?.ticket ?? 0;
    }

    function expanded(key) {
        return choices[key] ?? results[key]?.defaultExpanded ?? true;
    }

    // The running containers and guests of the connected hosts, for the connection picker.
    function targets() {
        const list = [];
        for (const key of Object.keys(results)) {
            const tab = owners[key];
            if (!tab?.conn)
                continue;
            const host = tab.conn.label || tab.conn.host;
            for (const row of results[key].rows) {
                if (row.available)
                    list.push({text: qsTr("%1 on %2").arg(row.name).arg(host), host, conn: tab.conn, workload: row});
            }
        }
        return list;
    }

    // For a log's window: the machine an entry is on, and the container as last listed there (null
    // when that is not known any more).
    function keyOf(conn) {
        return hostKeys[sidebar.hosts.openHostIndices(JSON.stringify([conn]))[0]] ?? "";
    }

    function rowOf(conn, workload) {
        const info = results[keyOf(conn)];
        return !info || info.stale ? null : info.rows.find(row => row.runtime === workload.runtime
            && [row.id, row.name].includes(workload.id)) ?? null;
    }

    function setExpanded(key, open) {
        choices = Object.assign(Object.create(null), choices, {[key]: open});
        if (open)
            refresh(key, false);
    }

    function refreshVisible() {
        if (!canPoll)
            return;
        const keys = new Set();
        for (let i = 0; i < sidebar.list.count; ++i) {
            const row = sidebar.hosts.row(i);
            const key = row?.kind === "connection" && !row.shortcut ? hostKeys[row.index] : "";
            if (key && expanded(key))
                keys.add(key);
        }
        for (const key of keys)
            refresh(key, false);
    }
}
