import QtQuick
// qmllint disable import
import Termigator

// Smoke-only, offscreen: Files pointed at a host whose saved password is sealed while the vault
// is locked. The listing cannot start; the panel must offer a vault banner with Unlock…, and the
// button must ask for the master password. The other modes use a stub SSH client to check
// error handling and retries from the sync, transfers, Files, terminal and editor adapters.
Item {
    id: check

    required property var shell
    property var panel: null
    property int step: 0
    property int waited: 0
    readonly property string syncRoot: Qt.application.arguments.find(a => a.startsWith("--sync-root="))?.slice(12) ?? ""
    readonly property bool testJobs: Qt.application.arguments.includes("--jobs-check")
    readonly property bool testTyped: Qt.application.arguments.includes("--typed-password")
    readonly property bool testFileOps: Qt.application.arguments.includes("--file-ops-check")
    readonly property var openHost: ({
        host: "test.invalid",
        user: "u",
        extra_ssh_args: "-o ControlMaster=auto -o ControlPath=/test-socket -o ControlPersist=60"
    })
    property var finished: []
    property string terminalError: ""
    property string expectedTerminalError: ""
    property var probeResult: null

    TerminalCore {
        id: terminal
        onStartFailed: error => check.terminalError = error
    }

    EditorBackend {
        id: editor
        onTestFinished: (token, json) => check.probeResult = {token: token, report: JSON.parse(json)}
    }
    property var syncMessage: []
    property var syncPlan: []
    property bool copiesQueued: false

    FileSyncCore {
        id: holder
    }

    FileSyncCore {
        id: withdrawn
    }

    FileSyncCore {
        id: sync
        onMessage: (level, text) => check.syncMessage = [level, text]
        onPlanReady: json => check.syncPlan = JSON.parse(json).rows
        onQueued: check.copiesQueued = true
    }

    TransfersCore {
        id: transfers
        onJobFinished: json => check.finished.push(JSON.parse(json))
    }

    // qmllint disable unresolved-type
    FilesCore {
        id: files
        transfersId: "jobs"
        transfersOwner: "left"
    }

    function require(ok, text) {
        if (!ok)
            throw new Error(text);
    }

    readonly property var jobSteps: [
        () => {
            transfers.registerQueue("jobs");
            files.setActive(false);
            files.setTarget(JSON.stringify(openHost), "box");
            holder.bind(JSON.stringify({conn: openHost}), "jobs");
            holder.compare(syncRoot, "/hold", "upload");

            const request = {session_id: 777, cwd: "/dev/null/not-a-directory", inner: "exec /bin/true"};
            expectedTerminalError = terminal.start(JSON.stringify(request));
            require(expectedTerminalError !== "", "terminal accepted an invalid working directory");
            request.conn = openHost;
            request.inner = "ssh " + openHost.extra_ssh_args + " u@test.invalid";
            require(terminal.start(JSON.stringify(request)) === "" && terminalError === "",
                    "parked terminal reported a start failure before release");

            require(transfers.copyOnHost("[\"/source\"]", "/job-denied", false, "left") === "", "copy was not queued");
            require(transfers.copyOnHostAs("/source", "/never-run", "left") === "", "copy-as was not queued");
            const jobs = JSON.parse(transfers.jobsJson());
            require(jobs.length === 2 && jobs.every(j => j.state === "running") && !transfers.busy, "jobs did not park without spawning");
            transfers.cancelIds(JSON.stringify([jobs[1].id]));
            require(finished.length === 1 && finished[0].id === jobs[1].id && finished[0].state === "cancelled",
                    "parked job did not finish as cancelled");
        },
        () => {
            transfers.poll();
            if (finished.length < 2 || terminalError === "")
                return false;
            const failed = finished[1];
            require(failed.state === "failed" && failed.error === "copy denied" && failed.owner === "left",
                    "released copy lost its failure or owner: " + JSON.stringify(failed));
            require(transfers.activeCount === 0 && !transfers.busy, "finished jobs still occupy the queue");
            require(terminalError === expectedTerminalError, "released terminal lost its spawn error: " + terminalError);
            holder.shutdown();
            require(transfers.copyOnHost("[\"/source\"]", "/block-active", false, "left") === "", "streamed copy was not queued");
        },
        () => {
            transfers.poll();
            const job = JSON.parse(transfers.jobsJson()).find(j => j.tooltip.endsWith("/block-active"));
            if (job?.percent !== 100)
                return false;
            require(job.state === "running" && transfers.busy, "streamed copy did not hold stdin open");
            transfers.cancelIds(JSON.stringify([job.id]));
        },
        () => {
            transfers.poll();
            if (finished.length < 3)
                return false;
            const cancelled = finished[2];
            require(cancelled.state === "cancelled" && cancelled.note === "The last item may be incomplete.",
                    "running copy lost its cancellation warning: " + JSON.stringify(cancelled));
            console.log("files transfer errors: done");
            Qt.exit(0);
        }
    ]

    readonly property var fileOpsSteps: [
        () => {
            files.setUpRow(false);
            files.setActive(true);
            files.setTarget(JSON.stringify(openHost), "box");
        },
        () => {
            if (files.busy || files.cwd !== "/fixture")
                return false;
            files.editEntry(0);
            require(files.status === "The transfer queue is not available.", "edit failure was not shown: " + files.status);
            files.copyOnHost(false, JSON.stringify(["/fixture/source"]), "/panel-copy-denied");
        },
        () => {
            if (files.busy)
                return false;
            require(files.status === "Could not copy: panel copy denied", "copy failure was lost on refresh: " + files.status);
            files.copyOnHostAs("/fixture/source", "/panel-taken");
        },
        () => {
            if (files.busy)
                return false;
            require(files.status === "Could not copy: name already exists", "copy-as failure was lost on refresh: " + files.status);
            files.setActive(false);
            files.setTarget(JSON.stringify(Object.assign({}, entry, {files_switch_command: "switch-fixture-user"})), "box");
            files.startAsUser();
            const failure = JSON.parse(files.asUser);
            require(failure.state === "failed" && failure.error.includes("locked"),
                    "switching users did not fail before starting with a locked password: " + files.asUser);
            files.stopAsUser();
            require(JSON.parse(files.asUser).state === "off", "stopping a failed switch did not restore the off state");
            files.setTarget(JSON.stringify(Object.assign({}, openHost, {files_switch_command: "switch-fixture-user"})), "box");
            files.startAsUser();
        },
        () => {
            const state = JSON.parse(files.asUser);
            if (state.state === "starting")
                return false;
            require(state.state === "password" && state.prompt.includes("password for guest"),
                    "missing switch prompt: " + files.asUser);
            files.answerAsUser("synthetic-answer");
        },
        () => {
            const state = JSON.parse(files.asUser);
            if (state.state === "starting")
                return false;
            require(state.state === "failed" && state.error.includes("permission denied by fixture"),
                    "shell rejection was not reported: " + files.asUser);
            editor.startTest("missing-host", JSON.stringify({user: "guest"}));
        },
        () => {
            if (probeResult === null)
                return false;
            require(probeResult.token === "missing-host" && !probeResult.report.ok && probeResult.report.summary === "Host is missing.",
                    "editor lost the rejected endpoint or its request token: " + JSON.stringify(probeResult));
            console.log("files operation errors: done");
            Qt.exit(0);
        }
    ]

    function expectMessage(level, text) {
        if (syncMessage[0] !== level || syncMessage[1] !== text)
            throw new Error("expected " + level + ": " + text + ", got " + syncMessage);
    }

    readonly property var syncSteps: [
        () => {
            sync.bind(JSON.stringify({conn: entry, label: "box"}), "missing");
            sync.compare(syncRoot, "", "upload");
            expectMessage("error", "Enter the remote folder.");
            sync.compare(syncRoot, "/dest", "upload");
            require(syncMessage[0] === "error" && syncMessage[1].includes("locked") && !sync.busy,
                    "locked vault started a comparison: " + syncMessage);
            const conn = openHost;
            const binding = JSON.stringify({conn: conn, label: "sync"});
            sync.bind(JSON.stringify({conn: Object.assign({}, conn, {remote_os: "windows"})}), "missing");
            sync.compare(syncRoot, "/dest", "upload");
            expectMessage("error", "Folder sync is not available for Windows hosts yet.");

            sync.bind(JSON.stringify({conn: Object.assign({}, conn, {password: "typed"})}), "missing");
            sync.compare(syncRoot, "/dest", "upload");
            if (sync.busy || syncMessage[0] !== "error" || !syncMessage[1].startsWith("Listing /dest failed:"))
                return bail("a refused spawn did not clear busy and report the listing: " + syncMessage);
            sync.forgetPasswords();

            holder.bind(binding, "missing");
            // Both starts happen in one event turn. The first ssh cannot finish
            // until cancelled; the second waits until the stub's probe answers.
            holder.compare(syncRoot, "/hold", "upload");
            sync.compare(syncRoot, "/list-denied", "upload");
            expectMessage("info", "Waiting for the terminal's login…");
            withdrawn.bind(binding, "missing");
            withdrawn.compare(syncRoot, "/never-run", "upload");
            withdrawn.shutdown();
        },
        () => {
            if (sync.busy)
                return false;
            expectMessage("error", "Listing /list-denied failed: listing denied");
            if (syncPlan.length)
                return bail("a failed comparison returned a plan");
            holder.shutdown();
            sync.compare(syncRoot, "/changed-upload", "upload");
        },
        () => {
            if (sync.busy)
                return false;
            const sub = syncPlan.findIndex(row => row.rel === "sub/file");
            const top = syncPlan.findIndex(row => row.rel === "top.txt");
            require(sub >= 0 && top >= 0, "missing upload actions");
            sync.run(JSON.stringify([sub, top]), syncRoot, "/changed-upload");
        },
        () => {
            if (sync.busy)
                return false;
            expectMessage("warning", "Files changed since the comparison. Review the new plan.");
            require(syncPlan.some(row => row.rel === "sub/file" && row.checked)
                    && syncPlan.some(row => row.rel === "top.txt" && row.replaces && !row.checked)
                    && syncPlan.some(row => row.rel === "sub" && !row.checked)
                    && !copiesQueued, "the fresh plan lost the reviewed ticks or queued copies");
            sync.compare(syncRoot, "/mkdir-denied", "upload");
        },
        () => {
            if (sync.busy)
                return false;
            require(syncPlan.some(row => row.op === "mkdir-remote" && row.rel === "sub")
                    && syncPlan.some(row => row.op === "upload" && row.rel === "sub/file")
                    && syncPlan.some(row => row.op === "upload" && row.rel === "top.txt"),
                    "retry did not return folders and files: " + JSON.stringify(syncPlan));
            const checked = syncPlan.map((row, i) => row.rel === "top.txt" ? -1 : i).filter(i => i >= 0);
            sync.run(JSON.stringify(checked), syncRoot, "/mkdir-denied");
        },
        () => {
            if (sync.busy)
                return false;
            expectMessage("error", "Creating remote folders failed: mkdir denied");
            if (copiesQueued)
                return bail("copies queued even though mkdir failed");
            // Retry just the copy: no remote mkdir and the queue name is missing.
            const top = syncPlan.findIndex(row => row.rel === "top.txt");
            sync.run(JSON.stringify([top]), syncRoot, "/mkdir-denied");
        },
        () => {
            if (sync.busy)
                return false;
            expectMessage("error", "The transfer queue is not available.");
            if (copiesQueued)
                return bail("copies reported as queued without a queue");
            sync.compare(syncRoot, "/download-folders", "download");
        },
        () => {
            if (sync.busy)
                return false;
            require(syncPlan.length === 1 && syncPlan[0].op === "mkdir-local" && syncPlan[0].rel === "blocked",
                    "download comparison did not plan the local folder: " + JSON.stringify(syncPlan));
            sync.run("[0]", syncRoot + "/sub", "/download-folders");
            expectMessage("error", "Compare these folders before synchronizing.");
            require(!copiesQueued, "copies were reported for a different root");
            console.log("files sync errors: done");
            Qt.exit(0);
        }
    ]

    function find(name, item) {
        if (item.objectName === name)
            return item;
        for (const c of item.children) {
            const f = find(name, c);
            if (f)
                return f;
        }
        return null;
    }
    function bail(why) {
        console.error("files vault check: FAILED at step " + step + ": " + why);
        Qt.exit(1);
    }
    readonly property var entry: ({
            "label": "box",
            "host": "h",
            "user": "u",
            "password": "enc:v2:AAAA"
        })

    // A password typed into the real Files panel logs in, and is in none of the files written after.
    readonly property var typedSteps: [
        () => {
            shell.openConnection(JSON.stringify({label: "asks", host: "asks.invalid", user: "u"}));
            shell.sideTabBar.currentIndex = 1;
            panel = find("filesPanel", shell.contentItem);
            panel.files.setTarget(JSON.stringify({label: "asks", host: "asks.invalid", user: "u"}), "asks");
        },
        () => {
            if (!panel.files.authRequired)
                return false;
            panel.files.submitPassword("typed-secret-31");
        },
        () => {
            if (panel.files.busy || panel.files.cwd !== "/fixture")
                return false;
            panel.files.addBookmark();
            require(shell.controller.persist(), "the settings were not saved");
            console.log("files typed password: done");
            shell.finishClose ? shell.finishClose() : shell.controller.finishClose();
        }
    ]

    readonly property var steps: [
        () => {
            shell.sideTabBar.currentIndex = 1;
            panel = find("filesPanel", shell.contentItem);
            if (!panel)
                return bail("no Files panel");
            panel.files.setTarget(JSON.stringify(entry), "box");
        },
        () => {
            if (panel.files.busy || !panel.files.vaultLocked)
                return false;
            const banner = find("filesVaultBanner", panel);
            if (!banner || !banner.visible)
                return bail("no vault banner (vaultLocked " + panel.files.vaultLocked + ")");
            const text = find("filesVaultText", panel);
            if (!text || !text.visible)
                return bail("no vault text");
            const unlock = find("filesUnlockButton", panel);
            if (!unlock || !unlock.visible)
                return bail("no Unlock button");
            unlock.click();
        },
        () => {
            const prompt = check.shell.vaultHost ? check.shell.vaultHost.lastPrompt : null;
            if (!prompt || !prompt.visible)
                return bail("Unlock did not ask for the master password");
            console.log("files vault check: done");
            Qt.exit(0);
        }
    ]

    Timer {
        interval: 200
        repeat: true
        running: true
        onTriggered: {
            if (check.waited % 25 === 5)
                console.log("files vault check: step", check.step, "busy", check.panel ? check.panel.files.busy : "-", "locked", check.panel ? check.panel.files.vaultLocked : "-", "status:", check.panel ? check.panel.files.status : "-");
            if (++check.waited > 200)
                return check.bail("timeout, status: " + (panel ? panel.files.status : syncMessage));
            let result;
            try {
                const cases = check.testTyped ? check.typedSteps : check.testJobs ? check.jobSteps : check.testFileOps ? check.fileOpsSteps : check.syncRoot ? check.syncSteps : check.steps;
                result = cases[check.step]();
            } catch (e) {
                check.bail("step " + check.step + " threw: " + e);
                return;
            }
            if (result !== false) {
                check.step++;
                check.waited = 0;
            }
        }
    }
}
