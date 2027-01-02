import QtQuick
import QtQuick.Dialogs

// Commander C4 end-to-end check against the real OpenSSH server of scripts/e2e-sshd.sh
// (tests/e2e_ssh.rs). Two saved entries (e2e-c4-a / e2e-c4-b) reach the same sshd through two
// test proxies whose ports differ, so the two sides are different hosts for the routing and the
// transfer goes through the relay folder. Scenarios:
// - main: file/folder collisions (ask; F5 folder Cancel, F6 folder Overwrite), F5 relay copy,
//   F6 relay move, F6 folder with a symlink (original kept), big file copy, same-host F5/F6,
//   same-host clash-free copy/move.
// - cancel: F5 relay copy of a throttled 50 MB file, cancelled while running.
// Markers on stderr: `E2E_STEP <name>`, `E2E_DONE`; a step returning false is retried.
Item {
    id: check

    required property var shell
    property int step: 0
    property int waited: 0
    property bool failed: false
    property var view: null
    property var leftSide: null
    property var rightSide: null
    property var tab: null
    property var transfers: null
    property var lastFinished: null
    property bool sawRunning: false
    property bool cancelled: false
    property bool sawRunningUpload: false
    property bool sawRunningDownload: false
    property bool sawRunningUpMove: false
    property bool sawRunningRelayMove: false

    function arg(name) {
        return Qt.application.arguments.filter(a => a.startsWith(name + "=")).map(a => a.slice(name.length + 1))[0] || "";
    }

    readonly property string scenario: arg("--e2e")
    readonly property string root: arg("--e2e-root")
    readonly property string localDir: arg("--e2e-local")
    readonly property string relaySrc: arg("--e2e-src")
    readonly property string relayDst: arg("--e2e-dst")
    readonly property string srcA: root + "/a"
    readonly property string dstB: root + "/b"
    readonly property string sameSrc: root + "/same-src"
    readonly property string sameDst: root + "/same-dst"

    function fail(reason) {
        failed = true;
        console.error("C4_FAILED " + scenario + " at step " + step + " (" + steps[step].name + "): " + reason);
        Qt.exit(1);
    }

    function expect(ok, what) {
        if (!ok && !failed)
            fail(what);
        return ok;
    }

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

    function names(side) {
        const out = [];
        for (let r = 0; r < side.model; ++r)
            out.push(side.rowInfo(r).name);
        return out;
    }

    function rowOf(side, name) {
        return names(side).indexOf(name);
    }

    function doneJob() {
        if (!lastFinished)
            return null;
        if (lastFinished.state !== "done" && lastFinished.state !== "failed" && lastFinished.state !== "cancelled")
            return null;
        return lastFinished;
    }

    function jobs() {
        return JSON.parse(transfers.jobsJson());
    }

    function acceptTransferDialog() {
        if (!view)
            return false;
        const dlg = view.transferDialog;
        if (!dlg || !dlg.visible)
            return false;
        dlg.accept();
        return true;
    }

    function pickSaved(side, label) {
        side.placePicker.start();
        side.placePicker.text = label;
        side.placePicker.list.currentIndex = 0;
        side.placePicker.accept();
    }

    function listed(side, path) {
        if (!side || !side.files.hasTarget || side.files.busy)
            return false;
        if (side.files.cwd !== path) {
            side.goTo(path);
            return false;
        }
        return true;
    }

    function refreshIfMissing(side, name) {
        if (rowOf(side, name) >= 0)
            return true;
        if (!side.files.busy)
            side.files.refresh();
        return false;
    }

    function wake(name) {
        return {
            "name": name,
            "fn": () => {
                if (!shell.shellActions || shell.openCommanderTab === null)
                    return false;
                const act = shell.shellActions.actions["file.new_commander_tab"];
                if (!act || !act.enabled)
                    fail("file.new_commander_tab missing or disabled");
                act.trigger();
                return true;
            }
        };
    }

    function findView() {
        view = find("commanderView", shell.contentItem);
        if (!view)
            return false;
        leftSide = find("commanderLeft", view);
        rightSide = find("commanderRight", view);
        if (!leftSide || !rightSide)
            return false;
        tab = shell.panesArea ? shell.panesArea.activeTab : null;
        if (!tab || !tab.session || !tab.session.transfers)
            return false;
        transfers = tab.session.transfers;
        return true;
    }

    function raise(left, right) {
        transfers.clearFinished();
        lastFinished = null;
        view.showSide(left ? leftSide : rightSide);
    }

    function quiet(onJob) {
        return {
            "name": "wait job",
            "fn": onJob
        };
    }

    Connections {
        target: check.transfers

        function onJobFinished(json) {
            try {
                check.lastFinished = JSON.parse(json);
            } catch (e) {
                check.lastFinished = null;
            }
        }
    }

    property real heldSinceClock: 0

    // A step that only lets time pass: false until `ms` went by since it first ran.
    function hold(ms) {
        const now = Date.now();
        if (heldSinceClock === 0)
            heldSinceClock = now;
        if (now - heldSinceClock < ms)
            return false;
        heldSinceClock = 0;
        return true;
    }

    readonly property var scenarios: ({
        "main": [
            wake("open commander"),
            {
                "name": "view and two saved entries",
                "fn": () => {
                    if (!findView())
                        return false;
                    pickSaved(leftSide, "e2e-c4-a");
                    pickSaved(rightSide, "e2e-c4-b");
                    expect(!leftSide.localTarget && leftSide.place === "e2e-c4-a", "left picker " + leftSide.place + " err=" + leftSide.placePicker.error);
                    expect(!rightSide.localTarget && rightSide.place === "e2e-c4-b", "right picker " + rightSide.place + " err=" + rightSide.placePicker.error);
                }
            },
            {
                "name": "list source and target",
                "fn": () => {
                    if (!listed(leftSide, srcA) || !listed(rightSide, dstB))
                        return false;
                    if (leftSide.files.cwd !== srcA || rightSide.files.cwd !== dstB)
                        return false;
                    const la = JSON.parse(leftSide.files.bindingJson()).conn || {};
                    const rb = JSON.parse(rightSide.files.bindingJson()).conn || {};
                    expect(la.host === "127.0.0.1" && rb.host === "127.0.0.1" && la.user !== "" && la.user === rb.user, "same sshd entries " + JSON.stringify([la, rb]));
                    expect(String(la.port) !== String(rb.port), "two entries must route as different hosts: " + JSON.stringify([la.port, rb.port]));
                    const l = names(leftSide), r = names(rightSide);
                    expect(l.includes("copy.txt") && l.includes("move.txt") && l.includes("linkdir") && l.includes("clash.txt") && l.includes("clashdir") && l.includes("big.bin"), "source rows " + l.join(","));
                    expect(r.includes("clash.txt") && r.includes("clashdir") && !r.includes("copy.txt"), "target rows " + r.join(","));
                }
            },
            // File collision: asks; Skip keeps the target and queues nothing.
            {
                "name": "open file clash",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "clash.txt")]);
                    view.copySelected();
                    expect(acceptTransferDialog(), "copy dialog did not open for file clash");
                }
            },
            {
                "name": "file clash asks",
                "fn": () => {
                    if (!leftSide.askBox.visible)
                        return false;
                    expect(leftSide.askBox.text.indexOf("1 item(s) already exist in ") === 0 && leftSide.askBox.text.indexOf("clash.txt") > 0, "file clash question " + leftSide.askBox.text);
                    expect(JSON.parse(transfers.jobsJson()).length === 0, "job queued before clash answer: " + transfers.jobsJson());
                    leftSide.askBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
                    leftSide.askBox.close();
                }
            },
            // Folder collision: blocked whole, no question.
            {
                "name": "open folder clash",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "clashdir")]);
                    view.copySelected();
                    expect(acceptTransferDialog(), "copy dialog did not open for folder clash");
                }
            },
            {
                "name": "folder clash asks",
                "fn": () => {
                    const box = leftSide.askBox;
                    if (!box.visible)
                        return false;
                    expect(box.text.indexOf("clashdir") > 0 && box.text.indexOf("Overwrite them, or skip them?") > 0, "folder clash question " + box.text);
                    box.buttonClicked(MessageDialog.Cancel, MessageDialog.RejectRole);
                    box.close();
                    expect(JSON.parse(transfers.jobsJson()).length === 0, "relay job started for a cancelled folder clash: " + transfers.jobsJson());
                }
            },
            // F5 relay: copy copy.txt host A -> host B.
            {
                "name": "start relay copy",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "copy.txt")]);
                    view.copySelected();
                    expect(acceptTransferDialog(), "copy dialog did not open relay copy");
                }
            },
            quiet(() => {
                if (!lastFinished)
                    return false;
                const j = lastFinished;
                expect(j.owner === "left" && j.relay === true && j.moving === false && j.state === "done", "relay copy job " + JSON.stringify(j));
                expect(j.plainLabel.indexOf("e2e-c4-a → e2e-c4-b") >= 0, "relay label " + j.plainLabel);
                if (leftSide.files.busy || rightSide.files.busy)
                    return false;
                if (!refreshIfMissing(leftSide, "copy.txt") || !refreshIfMissing(rightSide, "copy.txt"))
                    return false;
            }),
            // F6 relay: move move.txt host A -> host B after the question.
            {
                "name": "start relay move",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "move.txt")]);
                    view.moveSelected();
                    expect(acceptTransferDialog(), "move dialog did not open relay move");
                }
            },
            {
                "name": "confirm relay move",
                "fn": () => {
                    if (!leftSide.askBox.visible)
                        return false;
                    expect(leftSide.askBox.text.indexOf("Move 1 item(s) to ") === 0 && leftSide.askBox.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "relay move question " + leftSide.askBox.text);
                    leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                    leftSide.askBox.close();
                }
            },
            quiet(() => {
                if (!lastFinished)
                    return false;
                const j = lastFinished;
                expect(j.owner === "left" && j.relay === true && j.moving === true && j.state === "done", "relay move job " + JSON.stringify(j));
                if (leftSide.files.busy || rightSide.files.busy)
                    return false;
                if (rowOf(leftSide, "move.txt") >= 0) {
                    if (!leftSide.files.busy)
                        leftSide.files.refresh();
                    return false;
                }
                if (!refreshIfMissing(rightSide, "move.txt"))
                    return false;
            }),
            // F6 relay: folder with a symlink - the copy happens, the original stays.
            {
                "name": "start linkdir move",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "linkdir")]);
                    view.moveSelected();
                    expect(acceptTransferDialog(), "move dialog did not open linkdir move");
                }
            },
            {
                "name": "confirm linkdir move",
                "fn": () => {
                    if (!leftSide.askBox.visible)
                        return false;
                    expect(leftSide.askBox.text.indexOf("Move 1 item(s) to ") === 0, "linkdir move question " + leftSide.askBox.text);
                    leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                    leftSide.askBox.close();
                }
            },
            quiet(() => {
                if (!lastFinished)
                    return false;
                const j = lastFinished;
                expect(j.owner === "left" && j.relay === true && j.moving === true && j.state === "done", "linkdir move job " + JSON.stringify(j));
                expect(j.note.indexOf("original was kept") >= 0, "linkdir move note " + JSON.stringify(j.note));
                if (leftSide.files.busy || rightSide.files.busy)
                    return false;
                if (!refreshIfMissing(leftSide, "linkdir") || !refreshIfMissing(rightSide, "linkdir"))
                    return false;
            }),
            // Big relay copy: 200 MB host A -> host B.
            {
                "name": "start big relay copy",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "big.bin")]);
                    view.copySelected();
                    expect(acceptTransferDialog(), "copy dialog did not open big.bin");
                }
            },
            quiet(() => {
                if (!lastFinished)
                    return false;
                const j = lastFinished;
                expect(j.owner === "left" && j.relay === true && j.moving === false && j.state === "done", "big relay job " + JSON.stringify(j));
                if (leftSide.files.busy || rightSide.files.busy)
                    return false;
                if (!refreshIfMissing(rightSide, "big.bin"))
                    return false;
            }),
            // F6 relay folder onto an existing folder: Overwrite merges the target and
            // removes the source folder on host A.
            {
                "name": "start relay folder move",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "clashdir")]);
                    view.moveSelected();
                    expect(acceptTransferDialog(), "move dialog did not open relay folder move");
                }
            },
            {
                "name": "relay folder clash asks",
                "fn": () => {
                    const box = leftSide.askBox;
                    if (!box.visible)
                        return false;
                    expect(box.buttons === (MessageDialog.Yes | MessageDialog.No | MessageDialog.Cancel) && box.text.indexOf("1 item(s) already exist in ") === 0 && box.text.indexOf("clashdir") > 0 && box.text.indexOf("Overwrite them, or skip them?") > 0, "relay folder clash question " + box.text);
                    expect(JSON.parse(transfers.jobsJson()).length === 0, "relay job queued before clash answer: " + transfers.jobsJson());
                    box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                    // The move confirmation opens in the same askBox; leave it for the next step.
                }
            },
            {
                "name": "confirm relay folder move",
                "fn": () => {
                    const box = leftSide.askBox;
                    if (!box.visible)
                        return false;
                    expect(box.buttons === (MessageDialog.Yes | MessageDialog.No) && box.text.indexOf("Move 1 item(s) to ") === 0 && box.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "relay folder move question " + box.text);
                    box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                    box.close();
                }
            },
            quiet(() => {
                if (!lastFinished)
                    return false;
                const j = lastFinished;
                expect(j.owner === "left" && j.relay === true && j.moving === true && j.state === "done", "relay folder move job " + JSON.stringify(j));
                if (leftSide.files.busy || rightSide.files.busy)
                    return false;
                if (rowOf(leftSide, "clashdir") >= 0) {
                    if (!leftSide.files.busy)
                        leftSide.files.refresh();
                    return false;
                }
                if (!refreshIfMissing(rightSide, "clashdir"))
                    return false;
            }),
            {
                "name": "relay folder merged",
                "fn": () => {
                    if (leftSide.files.busy || rightSide.files.busy)
                        return false;
                    const target = dstB + "/clashdir";
                    if (rightSide.files.cwd !== target) {
                        rightSide.goTo(target);
                        return false;
                    }
                    if (rightSide.files.busy || rightSide.files.cwd !== target)
                        return false;
                    const r = names(rightSide);
                    expect(r.includes("old.txt") && r.includes("new.txt") && !r.includes("clashdir"), "relay folder target rows " + r.join(","));
                    rightSide.goTo(dstB);
                    return true;
                }
            },
            // Same host: both sides show the same saved entry (e2e-c4-a).
            {
                "name": "pick same host right",
                "fn": () => {
                    pickSaved(rightSide, "e2e-c4-a");
                    expect(!rightSide.localTarget && rightSide.place === "e2e-c4-a", "right same host " + rightSide.place + " err=" + rightSide.placePicker.error);
                }
            },
            {
                "name": "list same-host folders",
                "fn": () => {
                    if (!listed(leftSide, sameSrc) || !listed(rightSide, sameDst))
                        return false;
                    if (leftSide.files.cwd !== sameSrc || rightSide.files.cwd !== sameDst)
                        return false;
                    const la = JSON.parse(leftSide.files.bindingJson()).conn || {};
                    const rb = JSON.parse(rightSide.files.bindingJson()).conn || {};
                    expect(la.user === rb.user && la.host === rb.host && String(la.port) === String(rb.port), "same host entries " + JSON.stringify([la, rb]));
                    const l = names(leftSide), r = names(rightSide);
                    expect(l.includes("samecopy.txt") && l.includes("samecopydir") && l.includes("samemove.txt"), "same source rows " + l.join(","));
                    expect(!r.includes("samecopy.txt") && !r.includes("samemove.txt"), "same target rows " + r.join(","));
                }
            },
            // Same host F5: one job for both items, with no relay.
            {
                "name": "start same-host copy",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "samecopy.txt"), rowOf(leftSide, "samecopydir")]);
                    view.copySelected();
                    expect(acceptTransferDialog(), "copy dialog did not open same-host copy");
                }
            },
            {
                "name": "same-host copy done",
                "fn": () => {
                    const j = doneJob();
                    if (!j || leftSide.files.busy || rightSide.files.busy)
                        return false;
                    expect(jobs().length === 1 && j.owner === "left" && j.onHost === "copy" && !j.relay && j.state === "done", "same-host copy " + transfers.jobsJson());
                    expect(rowOf(leftSide, "samecopy.txt") >= 0 && rowOf(leftSide, "samecopydir") >= 0, "same-host copy originals");
                    expect(rowOf(rightSide, "samecopy.txt") >= 0 && rowOf(rightSide, "samecopydir") >= 0, "same-host copy destination refresh");
                }
            },
            // Same host F6: the job moves the original without a relay.
            {
                "name": "start same-host move",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "samemove.txt")]);
                    view.moveSelected();
                    expect(acceptTransferDialog(), "move dialog did not open same-host move");
                }
            },
            {
                "name": "confirm same-host move",
                "fn": () => {
                    if (!leftSide.askBox.visible)
                        return false;
                    expect(leftSide.askBox.text.indexOf("Move 1 item(s) to ") === 0 && leftSide.askBox.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "same move question " + leftSide.askBox.text);
                    leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                    leftSide.askBox.close();
                }
            },
            {
                "name": "same-host move done",
                "fn": () => {
                    const j = doneJob();
                    if (!j || leftSide.files.busy || rightSide.files.busy)
                        return false;
                    expect(jobs().length === 1 && j.owner === "left" && j.onHost === "move" && !j.relay && j.state === "done", "same-host move " + transfers.jobsJson());
                    expect(rowOf(leftSide, "samemove.txt") < 0 && rowOf(rightSide, "samemove.txt") >= 0, "same-host move refresh");
                }
            },
            {
                "name": "quit",
                "fn": () => {
                    console.info("E2E_DONE");
                    shell.requestQuit();
                }
            }
        ],
        "host_cancel": [
            wake("open commander"),
            {
                "name": "pick same host",
                "fn": () => {
                    if (!findView())
                        return false;
                    pickSaved(leftSide, "e2e-c4-a");
                    pickSaved(rightSide, "e2e-c4-a");
                }
            },
            {
                "name": "copy to a FIFO",
                "fn": () => {
                    if (!listed(leftSide, sameSrc) || !listed(rightSide, sameDst))
                        return false;
                    expect(rowOf(leftSide, "first.txt") >= 0 && rowOf(leftSide, "large.bin") >= 0, "same-host cancel sources");
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "first.txt"), rowOf(leftSide, "large.bin")]);
                    view.copySelected();
                    expect(acceptTransferDialog(), "copy dialog did not open");
                }
            },
            {
                "name": "accept FIFO overwrite",
                "fn": () => {
                    const box = leftSide.askBox;
                    if (!box.visible)
                        return false;
                    expect(box.text.includes("large.bin"), "FIFO overwrite question " + box.text);
                    box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                    box.close();
                }
            },
            {
                "name": "one item copied",
                "fn": () => {
                    const list = jobs();
                    if (list.length === 0)
                        return false;
                    const j = list[0];
                    expect(list.length === 1 && j.onHost === "copy" && j.state === "running", "slow copy " + transfers.jobsJson());
                    // Windows reports no per-item progress: give the first item two seconds instead.
                    if (Qt.platform.os === "windows")
                        return check.waited >= 2000;
                    return j.percent === 50 && j.stateText === "1/2 items";
                }
            },
            {
                "name": "browse during host copy",
                "fn": () => {
                    if (!listed(leftSide, root + "/browse"))
                        return false;
                    expect(jobs()[0].state === "running", "copy finished before browsing");
                    console.info("E2E_HOST_BROWSING");
                }
            },
            {
                "name": "stop confirmed running cp",
                "fn": () => {
                    if (leftSide.files.busy)
                        return false;
                    if (!refreshIfMissing(leftSide, "running"))
                        return false;
                    expect(jobs()[0].state === "running", "copy finished before stop");
                    if (arg("--e2e-quit") === "true") {
                        console.info("E2E_DONE");
                        shell.requestQuit();
                    } else {
                        const queue = find("transfersCancel", view);
                        expect(queue && queue.enabled, "Cancel button missing");
                        if (queue)
                            queue.clicked();
                    }
                }
            },
            {
                "name": "cancelled",
                "fn": () => {
                    const j = doneJob();
                    if (!j || leftSide.files.busy || rightSide.files.busy)
                        return false;
                    const forced = arg("--e2e-stdin-null") === "true";
                    const note = "The last item may be incomplete." + (forced ? " The host may still be finishing." : "");
                    expect(j.state === "cancelled" && j.note === note, "same-host cancel " + JSON.stringify(j));
                    expect(leftSide.files.cwd === root + "/browse" && rowOf(rightSide, "first.txt") >= 0, "listings after cancel");
                    console.info("E2E_DONE");
                    shell.requestQuit();
                }
            }
        ],
        "cancel": [
            wake("open commander"),
            {
                "name": "view and two saved entries",
                "fn": () => {
                    if (!findView())
                        return false;
                    pickSaved(leftSide, "e2e-c4-a");
                    pickSaved(rightSide, "e2e-c4-b");
                    expect(!leftSide.localTarget && leftSide.place === "e2e-c4-a", "left picker " + leftSide.place + " err=" + leftSide.placePicker.error);
                    expect(!rightSide.localTarget && rightSide.place === "e2e-c4-b", "right picker " + rightSide.place + " err=" + rightSide.placePicker.error);
                }
            },
            {
                "name": "list cancel folders",
                "fn": () => {
                    if (!listed(leftSide, srcA) || !listed(rightSide, dstB))
                        return false;
                    if (leftSide.files.cwd !== srcA || rightSide.files.cwd !== dstB)
                        return false;
                    expect(rowOf(leftSide, "cancel.bin") >= 0, "cancel.bin missing: " + names(leftSide).join(","));
                }
            },
            {
                "name": "start throttled relay copy",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "cancel.bin")]);
                    view.copySelected();
                    expect(acceptTransferDialog(), "copy dialog did not open cancel test");
                }
            },
            {
                "name": "relay running",
                "fn": () => {
                    const list = jobs().filter(j => j.relay);
                    if (list.length === 0)
                        return false;
                    const j = list[0];
                    if (j.state === "done" || j.state === "failed" || j.state === "cancelled")
                        return fail("relay finished before cancel: " + JSON.stringify(j));
                    if (j.state !== "running")
                        return false;
                    if (!sawRunning) {
                        sawRunning = true;
                        console.info("E2E_SAW_RUNNING");
                    }
                    return hold(1500);
                }
            },
            {
                "name": "cancel relay",
                "fn": () => {
                    const list = jobs().filter(j => j.relay);
                    expect(list.length === 1, "relay jobs " + transfers.jobsJson());
                    const j = list[0];
                    expect(j.state === "running", "relay not running at cancel: " + JSON.stringify(j));
                    transfers.cancelIds(JSON.stringify([j.id]));
                }
            },
            {
                "name": "cancelled",
                "fn": () => {
                    const list = jobs().filter(j => j.relay);
                    if (list.length !== 1)
                        return false;
                    const j = list[0];
                    if (j.state === "running" || j.state === "queued")
                        return false;
                    expect(j.state === "cancelled", "relay after cancel " + JSON.stringify(j));
                    cancelled = true;
                    return true;
                }
            },
            {
                "name": "settle",
                "fn": () => hold(300)
            },
            {
                "name": "quit",
                "fn": () => {
                    console.info("E2E_DONE");
                    shell.requestQuit();
                }
            }
        ],
        "cancel_scp": [
            wake("open commander"),
            {
                "name": "view and local/host places",
                "fn": () => {
                    if (!findView())
                        return false;
                    pickSaved(rightSide, "e2e-c4-a");
                    expect(leftSide.localTarget && leftSide.place === "This computer", "left not local: " + leftSide.place);
                    expect(!rightSide.localTarget && rightSide.place === "e2e-c4-a", "right host " + rightSide.place + " err=" + rightSide.placePicker.error);
                }
            },
            {
                "name": "list cancel scp folders",
                "fn": () => {
                    if (!listed(leftSide, localDir) || !listed(rightSide, srcA))
                        return false;
                    if (leftSide.files.cwd !== localDir || rightSide.files.cwd !== srcA || leftSide.files.busy || rightSide.files.busy)
                        return false;
                    const l = names(leftSide), r = names(rightSide);
                    expect(l.includes("up.bin") && l.includes("upmove.bin"), "local cancel rows " + l.join(","));
                    expect(r.includes("down.bin") && r.includes("move.bin"), "host cancel rows " + r.join(","));
                }
            },
            // Upload (scp local → host) cancelled while running.
            {
                "name": "start upload cancel",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "up.bin")]);
                    view.copySelected();
                    expect(acceptTransferDialog(), "copy dialog did not open for upload");
                }
            },
            {
                "name": "upload running",
                "fn": () => {
                    const j = jobs().find(x => x.plainLabel === "up.bin");
                    if (!j)
                        return false;
                    if (j.state === "done" || j.state === "failed" || j.state === "cancelled")
                        return fail("upload finished before cancel: " + JSON.stringify(j));
                    if (j.state !== "running")
                        return false;
                    expect(j.owner === "right" && j.upload === true && !j.relay, "upload job " + JSON.stringify(j));
                    if (!sawRunningUpload) {
                        sawRunningUpload = true;
                        console.info("E2E_SAW_RUNNING_UPLOAD");
                    }
                    return hold(1500);
                }
            },
            {
                "name": "cancel upload",
                "fn": () => {
                    const list = jobs().filter(x => x.plainLabel === "up.bin");
                    expect(list.length === 1, "upload jobs " + transfers.jobsJson());
                    const j = list[0];
                    expect(j.state === "running", "upload not running at cancel: " + JSON.stringify(j));
                    transfers.cancelIds(JSON.stringify([j.id]));
                }
            },
            {
                "name": "upload cancelled",
                "fn": () => {
                    const j = jobs().find(x => x.plainLabel === "up.bin");
                    if (!j || j.state === "running" || j.state === "queued")
                        return false;
                    expect(j.state === "cancelled", "upload after cancel " + JSON.stringify(j));
                    transfers.clearFinished();
                    lastFinished = null;
                }
            },
            // Download (scp host → local) cancelled while running.
            {
                "name": "start download cancel",
                "fn": () => {
                    // The context menu's Download…, without its file dialog.
                    raise(false, true);
                    rightSide.files.downloadEntry(rowOf(rightSide, "down.bin"), localDir + "/down.bin");
                }
            },
            {
                "name": "download running",
                "fn": () => {
                    const j = jobs().find(x => x.plainLabel === "down.bin");
                    if (!j)
                        return false;
                    if (j.state === "done" || j.state === "failed" || j.state === "cancelled")
                        return fail("download finished before cancel: " + JSON.stringify(j));
                    if (j.state !== "running")
                        return false;
                    expect(j.owner === "right" && j.upload === false && !j.relay, "download job " + JSON.stringify(j));
                    if (!sawRunningDownload) {
                        sawRunningDownload = true;
                        console.info("E2E_SAW_RUNNING_DOWNLOAD");
                    }
                    const bar = find("transferBar", view);
                    if (!bar || !bar.visible || bar.value <= 0)
                        return false; // the meter must reach the screen, not only the job
                    return hold(1500);
                }
            },
            {
                "name": "cancel download",
                "fn": () => {
                    const list = jobs().filter(x => x.plainLabel === "down.bin");
                    expect(list.length === 1, "download jobs " + transfers.jobsJson());
                    const j = list[0];
                    expect(j.state === "running", "download not running at cancel: " + JSON.stringify(j));
                    transfers.cancelIds(JSON.stringify([j.id]));
                }
            },
            {
                "name": "download cancelled",
                "fn": () => {
                    const j = jobs().find(x => x.plainLabel === "down.bin");
                    if (!j || j.state === "running" || j.state === "queued")
                        return false;
                    expect(j.state === "cancelled", "download after cancel " + JSON.stringify(j));
                    transfers.clearFinished();
                    lastFinished = null;
                }
            },
            // F6 move (scp upload local → host) cancelled while running; the original stays.
            {
                "name": "start upload move cancel",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "upmove.bin")]);
                    view.moveSelected();
                    expect(acceptTransferDialog(), "move dialog did not open for upload move");
                }
            },
            {
                "name": "confirm upload move cancel",
                "fn": () => {
                    if (!leftSide.askBox.visible)
                        return false;
                    expect(leftSide.askBox.text.indexOf("Move 1 item(s) to ") === 0 && leftSide.askBox.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "upload move question " + leftSide.askBox.text);
                    leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                    leftSide.askBox.close();
                }
            },
            {
                "name": "upload move running",
                "fn": () => {
                    const j = jobs().find(x => x.plainLabel === "upmove.bin");
                    if (!j)
                        return false;
                    if (j.state === "done" || j.state === "failed" || j.state === "cancelled")
                        return fail("upload move finished before cancel: " + JSON.stringify(j));
                    if (j.state !== "running")
                        return false;
                    expect(j.owner === "right" && j.upload === true && j.moving === true, "upload move job " + JSON.stringify(j));
                    if (!sawRunningUpMove) {
                        sawRunningUpMove = true;
                        console.info("E2E_SAW_RUNNING_UPMOVE");
                    }
                    return hold(1500);
                }
            },
            {
                "name": "cancel upload move",
                "fn": () => {
                    const list = jobs().filter(x => x.plainLabel === "upmove.bin");
                    expect(list.length === 1, "upload move jobs " + transfers.jobsJson());
                    const j = list[0];
                    expect(j.state === "running", "upload move not running at cancel: " + JSON.stringify(j));
                    transfers.cancelIds(JSON.stringify([j.id]));
                }
            },
            {
                "name": "upload move cancelled",
                "fn": () => {
                    const j = jobs().find(x => x.plainLabel === "upmove.bin");
                    if (!j || j.state === "running" || j.state === "queued")
                        return false;
                    expect(j.state === "cancelled", "upload move after cancel " + JSON.stringify(j));
                    transfers.clearFinished();
                    lastFinished = null;
                }
            },
            // F6 relay move (host A → host B) cancelled while the download leg runs; the source
            // stays and the relay folder is cleaned up.
            {
                "name": "pick relay cancel hosts",
                "fn": () => {
                    pickSaved(leftSide, "e2e-c4-a");
                    pickSaved(rightSide, "e2e-c4-b");
                    expect(!leftSide.localTarget && leftSide.place === "e2e-c4-a", "relay left " + leftSide.place + " err=" + leftSide.placePicker.error);
                    expect(!rightSide.localTarget && rightSide.place === "e2e-c4-b", "relay right " + rightSide.place + " err=" + rightSide.placePicker.error);
                }
            },
            {
                "name": "list relay cancel folders",
                "fn": () => {
                    if (!listed(leftSide, srcA) || !listed(rightSide, dstB))
                        return false;
                    if (leftSide.files.cwd !== srcA || rightSide.files.cwd !== dstB || leftSide.files.busy || rightSide.files.busy)
                        return false;
                    if (rowOf(leftSide, "move.bin") < 0) {
                        if (!leftSide.files.busy)
                            leftSide.files.refresh();
                        return false;
                    }
                }
            },
            {
                "name": "start relay move cancel",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "move.bin")]);
                    view.moveSelected();
                    expect(acceptTransferDialog(), "move dialog did not open for relay move");
                }
            },
            {
                "name": "confirm relay move cancel",
                "fn": () => {
                    if (!leftSide.askBox.visible)
                        return false;
                    expect(leftSide.askBox.text.indexOf("Move 1 item(s) to ") === 0 && leftSide.askBox.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "relay move question " + leftSide.askBox.text);
                    leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                    leftSide.askBox.close();
                }
            },
            {
                "name": "relay move running",
                "fn": () => {
                    const j = jobs().find(x => x.relay === true && x.plainLabel.indexOf("move.bin") >= 0);
                    if (!j)
                        return false;
                    if (j.state === "done" || j.state === "failed" || j.state === "cancelled")
                        return fail("relay move finished before cancel: " + JSON.stringify(j));
                    if (j.state !== "running")
                        return false;
                    expect(j.owner === "left" && j.moving === true, "relay move job " + JSON.stringify(j));
                    if (!sawRunningRelayMove) {
                        sawRunningRelayMove = true;
                        console.info("E2E_SAW_RUNNING_MOVE");
                    }
                    return hold(1500);
                }
            },
            {
                "name": "cancel relay move",
                "fn": () => {
                    const list = jobs().filter(x => x.relay === true && x.plainLabel.indexOf("move.bin") >= 0);
                    expect(list.length === 1, "relay move jobs " + transfers.jobsJson());
                    const j = list[0];
                    expect(j.state === "running", "relay move not running at cancel: " + JSON.stringify(j));
                    transfers.cancelIds(JSON.stringify([j.id]));
                }
            },
            {
                "name": "relay move cancelled",
                "fn": () => {
                    const j = jobs().find(x => x.relay === true && x.plainLabel.indexOf("move.bin") >= 0);
                    if (!j || j.state === "running" || j.state === "queued")
                        return false;
                    expect(j.state === "cancelled", "relay move after cancel " + JSON.stringify(j));
                    transfers.clearFinished();
                    lastFinished = null;
                }
            },
            {
                "name": "settle",
                "fn": () => hold(300)
            },
            {
                "name": "quit",
                "fn": () => {
                    console.info("E2E_DONE");
                    shell.requestQuit();
                }
            }
        ],
        "password_relay": [
            wake("open commander"),
            {
                "name": "view and password hosts",
                "fn": () => {
                    if (!findView())
                        return false;
                    pickSaved(leftSide, "e2e-c5-a");
                    pickSaved(rightSide, "e2e-c5-b");
                    expect(!leftSide.localTarget && leftSide.place === "e2e-c5-a", "left password host " + leftSide.place + " err=" + leftSide.placePicker.error);
                    expect(!rightSide.localTarget && rightSide.place === "e2e-c5-b", "right password host " + rightSide.place + " err=" + rightSide.placePicker.error);
                }
            },
            {
                "name": "list password users folders",
                "fn": () => {
                    if (!listed(leftSide, relaySrc) || !listed(rightSide, relayDst))
                        return false;
                    if (leftSide.files.cwd !== relaySrc || rightSide.files.cwd !== relayDst || leftSide.files.busy || rightSide.files.busy)
                        return false;
                    const la = JSON.parse(leftSide.files.bindingJson()).conn || {};
                    const rb = JSON.parse(rightSide.files.bindingJson()).conn || {};
                    expect(la.host === "127.0.0.1" && rb.host === "127.0.0.1", "same sshd: " + JSON.stringify([la.host, rb.host]));
                    expect(la.user === "bob" && rb.user === "carol" && la.user !== rb.user, "two users: " + la.user + " / " + rb.user);
                    expect(String(la.port) !== String(rb.port), "two entries route as different hosts: " + JSON.stringify([la.port, rb.port]));
                    const l = names(leftSide), r = names(rightSide);
                    expect(l.includes("copy.txt") && l.includes("clash_skip.txt") && l.includes("clash_over.txt"), "password source rows " + l.join(","));
                    expect(r.includes("clash_skip.txt") && r.includes("clash_over.txt") && !r.includes("copy.txt"), "password target rows " + r.join(","));
                }
            },
            // F5 relay copy with password auth (sshpass) on two different users.
            {
                "name": "start password relay copy",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "copy.txt")]);
                    view.copySelected();
                    expect(acceptTransferDialog(), "copy dialog did not open for password relay copy");
                }
            },
            {
                "name": "password relay copy done",
                "fn": () => {
                    const j = doneJob();
                    if (!j)
                        return false;
                    expect(j.owner === "left" && j.relay === true && j.moving === false && j.state === "done", "password relay copy " + JSON.stringify(j));
                    expect(j.plainLabel.indexOf("e2e-c5-a → e2e-c5-b") >= 0, "password relay label " + j.plainLabel);
                    if (leftSide.files.busy || rightSide.files.busy)
                        return false;
                    if (!refreshIfMissing(rightSide, "copy.txt"))
                        return false;
                    transfers.clearFinished();
                    lastFinished = null;
                }
            },
            // Clash while relaying: Skip keeps the target and queues nothing.
            {
                "name": "open password relay clash",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "clash_skip.txt")]);
                    view.copySelected();
                    expect(acceptTransferDialog(), "copy dialog did not open for clash skip");
                }
            },
            {
                "name": "password relay clash asks",
                "fn": () => {
                    const box = leftSide.askBox;
                    if (!box.visible)
                        return false;
                    expect(box.buttons === (MessageDialog.Yes | MessageDialog.No | MessageDialog.Cancel) && box.text.indexOf("1 item(s) already exist in ") === 0 && box.text.indexOf("clash_skip.txt") > 0 && box.text.indexOf("Overwrite them, or skip them?") > 0, "password clash question " + box.text);
                    expect(JSON.parse(transfers.jobsJson()).length === 0, "job queued before clash answer: " + transfers.jobsJson());
                    box.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
                    box.close();
                }
            },
            {
                "name": "password clash skipped",
                "fn": () => {
                    expect(lastFinished === null && JSON.parse(transfers.jobsJson()).length === 0, "skipped clash started a job: " + transfers.jobsJson());
                }
            },
            // Overwrite on a clash during the relay: the target is replaced.
            {
                "name": "open password relay overwrite",
                "fn": () => {
                    raise(true, false);
                    leftSide.selectRows([rowOf(leftSide, "clash_over.txt")]);
                    view.copySelected();
                    expect(acceptTransferDialog(), "copy dialog did not open for clash overwrite");
                }
            },
            {
                "name": "password relay overwrite asks",
                "fn": () => {
                    const box = leftSide.askBox;
                    if (!box.visible)
                        return false;
                    expect(box.buttons === (MessageDialog.Yes | MessageDialog.No | MessageDialog.Cancel) && box.text.indexOf("clash_over.txt") > 0, "overwrite question " + box.text);
                    box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                    box.close();
                }
            },
            {
                "name": "password relay overwrite done",
                "fn": () => {
                    const j = doneJob();
                    if (!j)
                        return false;
                    expect(j.owner === "left" && j.relay === true && j.moving === false && j.state === "done", "password relay overwrite " + JSON.stringify(j));
                    if (leftSide.files.busy || rightSide.files.busy)
                        return false;
                    if (!refreshIfMissing(rightSide, "clash_over.txt"))
                        return false;
                    transfers.clearFinished();
                    lastFinished = null;
                }
            },
            {
                "name": "settle",
                "fn": () => hold(300)
            },
            {
                "name": "quit",
                "fn": () => {
                    console.info("E2E_DONE");
                    shell.requestQuit();
                }
            }
        ]
    })

    readonly property var steps: scenarios[scenario] || [{
        "name": "scenario",
        "fn": () => fail("unknown scenario '" + scenario + "'")
    }]

    Timer {
        interval: 100
        repeat: true
        running: !check.failed && check.step < check.steps.length
        onTriggered: {
            const s = check.steps[check.step];
            let r;
            try {
                r = s.fn();
            } catch (e) {
                check.fail("exception: " + e);
                return;
            }
            if (check.failed)
                return;
            if (r === false) {
                check.waited += 100;
                if (check.waited > 120000)
                    check.fail("timed out waiting; left busy=" + (check.leftSide ? check.leftSide.files.busy : "-") + " cwd=" + (check.leftSide ? check.leftSide.files.cwd : "-") + " status=" + (check.leftSide ? check.leftSide.files.status : "-") + " msg=" + (check.leftSide ? check.leftSide.messageBox.visible + ":" + check.leftSide.messageBox.text : "-") + " ask=" + (check.leftSide ? check.leftSide.askBox.visible : "-") + " | right busy=" + (check.rightSide ? check.rightSide.files.busy : "-") + " cwd=" + (check.rightSide ? check.rightSide.files.cwd : "-") + " status=" + (check.rightSide ? check.rightSide.files.status : "-") + " | jobs=" + (check.transfers ? check.transfers.jobsJson() : "none") + " last=" + JSON.stringify(check.lastFinished));
                return;
            }
            console.info("E2E_STEP " + s.name);
            check.waited = 0;
            ++check.step;
        }
    }
}
