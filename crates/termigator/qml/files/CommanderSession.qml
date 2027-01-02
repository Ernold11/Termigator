import QtQuick
import Termigator

// What one Commander card keeps: the shared transfer queue (the two sides' FilesCores live in
// the sides themselves and register here) and the timers that drive them. Made by
// FilesHost.ensureCommanderSession().
Item {
    id: s

    required property var host
    // The name the shared queue is registered under (transfers_qobj.rs finds it by it).
    required property string key
    // The two CommanderSides, attached by CommanderView (their FilesCores have the key as
    // transfersId). Not named left/right: Item already has final properties of those names.
    property var leftSide: null
    property var rightSide: null
    // The host "Open in Commander" opened for (JSON, as stored): the right side starts there.
    property string openEntry: ""
    property string openLabel: ""
    readonly property alias transfers: transfersCore

    visible: false

    property var hostRefreshes: ({})

    function refreshOnHost(side, key) {
        if (!side?.commanderView || side.commanderView.sideJson(side).key !== key)
            return;
        if (side.files.busy) {
            hostRefreshes[side.side] = key;
            hostRefreshTimer.start();
        } else {
            delete hostRefreshes[side.side];
            side.files.refresh();
        }
    }

    Timer {
        id: hostRefreshTimer
        interval: 100
        onTriggered: {
            const pending = s.hostRefreshes;
            s.hostRefreshes = {};
            for (const side of [s.leftSide, s.rightSide]) {
                const key = side ? pending[side.side] : "";
                if (key)
                    s.refreshOnHost(side, key);
            }
        }
    }

    function attachSides(left, right) {
        leftSide = left;
        rightSide = right;
    }

    // Window or tab closing: stops both listings in flight and the shared transfers.
    function shutdown() {
        if (leftSide && leftSide.files)
            leftSide.files.shutdown();
        if (rightSide && rightSide.files)
            rightSide.files.shutdown();
        transfersCore.shutdown();
        host.reportTransfers(key, 0);
    }

    TransfersCore {
        id: transfersCore

        onJobFinished: json => {
            let job = {};
            try {
                job = JSON.parse(json) || {};
            } catch (e) {
                job = {};
            }
            const owner = job.owner || "";
            if (owner === "" || owner === "left") {
                if (s.leftSide && s.leftSide.files)
                    s.leftSide.files.transferFinished(json);
            }
            if (owner === "" || owner === "right") {
                if (s.rightSide && s.rightSide.files)
                    s.rightSide.files.transferFinished(json);
            }
            if (job.onHost) {
                s.refreshOnHost(s.leftSide, job.onHostKey);
                s.refreshOnHost(s.rightSide, job.onHostKey);
            }
            // A relay changed both hosts (the source too when moving): refresh both sides.
            if (job.relay) {
                if (s.leftSide && s.leftSide.files)
                    s.leftSide.files.refresh();
                if (s.rightSide && s.rightSide.files)
                    s.rightSide.files.refresh();
            }
            // A Synchronize copy finished: once the queue settles, refresh both columns.
            if (job.purpose === "sync")
                syncRefresh.restart();
        }
        onActiveCountChanged: s.host.reportTransfers(s.key, transfersCore.activeCount)
    }

    Connections {
        target: s.host.shell.vaultHost ?? null

        function onPasswordsLocked() {
            for (const side of [s.leftSide, s.rightSide])
                side?.files?.forgetPasswords();
            transfersCore.forgetPasswords();
            if (s.openEntry !== "")
                s.openEntry = JSON.stringify(s.host.shell.vaultHost.withoutPlainPassword(JSON.parse(s.openEntry)));
        }
    }

    // The queue's events are read, not pushed (transfers_qobj.rs): while something runs.
    Timer {
        interval: 100
        running: transfersCore.busy
        repeat: true
        onTriggered: transfersCore.poll()
    }

    // Synchronize queues several scp jobs; refresh both columns once the last one settles.
    Timer {
        id: syncRefresh

        interval: 250
        repeat: false
        onTriggered: {
            if (s.leftSide && s.leftSide.files)
                s.leftSide.files.refresh();
            if (s.rightSide && s.rightSide.files)
                s.rightSide.files.refresh();
        }
    }

    // The working copies of "Edit" are looked at while either side has any.
    Timer {
        interval: 500
        running: s.leftSide && s.leftSide.files ? s.leftSide.files.editing : false
        repeat: true
        onTriggered: {
            if (s.leftSide && s.leftSide.files)
                s.leftSide.files.pollEdits();
        }
    }
    Timer {
        interval: 500
        running: s.rightSide && s.rightSide.files ? s.rightSide.files.editing : false
        repeat: true
        onTriggered: {
            if (s.rightSide && s.rightSide.files)
                s.rightSide.files.pollEdits();
        }
    }

    Component.onCompleted: transfersCore.registerQueue(key)
}
