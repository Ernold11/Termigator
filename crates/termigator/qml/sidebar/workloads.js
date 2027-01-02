.pragma library

// The state of a container or guest in few words, for its row in Hosts and its log's window.
function shortStatus(workload) {
    const status = workload.status;
    switch (workload.state) {
    case "running":
        if (!workload.available)
            return qsTr("No console");
        // Short, so that it fits; the tooltip has the engine's words.
        return workload.runtime ? status.replace(/ \(healthy\)$/, "").replace("Less than a second", "0 s")
            .replace(/About an? /, "1 ").replace(/ seconds?$/, " s").replace(/ minutes?$/, " min").replace(/ hours?$/, " h")
                                : qsTr("Running");
    case "busy":
        if (status.startsWith("Restarting"))
            return qsTr("Restarting");
        if (status.endsWith("(health: starting)"))
            return qsTr("Starting");
        return status === "Removal In Progress" ? qsTr("Removing") : qsTr("Paused");
    case "bad":
        if (status.endsWith("(unhealthy)"))
            return qsTr("Unhealthy");
        return status.startsWith("Exited (") ? status.split(")")[0] + ")" : qsTr("Dead");
    case "stopped": return qsTr("Stopped");
    default: return status || qsTr("Unknown");
    }
}
