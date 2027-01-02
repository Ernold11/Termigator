import QtQuick
import QtQuick.Dialogs
import Termigator
import Termigator.Terminal.Probe

// Offscreen check of Commander upload / download moves against a "remote host" that is this
// machine (tests/commander_smoke.rs puts a stand-in ssh first in PATH): the left computer side
// starts in <stem>left, the right side is the host at <stem>remote. Checks the folder-collision
// refusal, an upload move (F6) and a download move, each owned by the host side. Quits with 0
// (1 after a failed expectation). A step returning false is retried.
Item {
    id: check

    required property var shell
    property int step: 0
    property int waited: 0
    property var view: null
    property var leftSide: null
    property var rightSide: null
    property var tab: null
    property var transfers: null
    property var lastFinished: null
    property int closingId: -1
    property var held: ({})
    property bool failed: false

    readonly property string stem: shell.controller.smokeTestShot.replace(/shot\.png$/, "")
    readonly property string localDir: stem + "left"
    readonly property string remote: stem + "remote"
    readonly property string remoteB: stem + "remoteB"
    readonly property string syncLocal: stem + "synclocal"
    readonly property string syncRemote: stem + "syncremote"
    readonly property string entryJson: JSON.stringify({
        "label": "box",
        "host": "h",
        "user": "u"
    })
    readonly property string entryJsonB: JSON.stringify({
        "label": "box2",
        "host": "h",
        "user": "v"
    })
    readonly property string lockedEntryJson: JSON.stringify({
        "label": "locked",
        "host": "locked",
        "user": "u"
    })

    function fail(reason) {
        console.error("termigator commander host smoke: FAILED at step " + step + ": " + reason);
        Qt.exit(1);
    }

    function expect(ok, what) {
        if (!ok && !failed)
            fail(what);
        return ok;
    }

    function press(key, modifiers, text) {
        Probe.key(shell, key, modifiers || Qt.NoModifier, text || "");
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

    function findBy(item, pred) {
        if (!item)
            return null;
        if (pred(item))
            return item;
        for (const list of [item.children, item.resources]) {
            if (!list)
                continue;
            for (const c of list) {
                const f = findBy(c, pred);
                if (f)
                    return f;
            }
        }
        return null;
    }

    // The octal mode of a row from FilesCore (delegates outside the viewport do not exist).
    function rowMode(side, name) {
        const row = rowOf(side, name);
        if (row < 0)
            return -1;
        const info = JSON.parse(side.files.permissionsInfo(JSON.stringify([row])));
        return typeof info.mode === "number" ? info.mode : -1;
    }

    function rowY(side, row) {
        const item = side.list.itemAtIndex(row);
        if (!item)
            return -1;
        return item.y - side.list.contentY + item.height / 2;
    }

    function jobs() {
        return JSON.parse(transfers.jobsJson());
    }

    function transfersView() {
        return findBy(view, it => typeof it.reload === "function" && typeof it.cancelSelected === "function");
    }

    // Opens the TransfersView context menu of `jobId`, checks which actions it offers and
    // triggers `text` (Retry / Resume) when present.
    function triggerTransferMenu(jobId, text) {
        const tv = transfersView();
        if (!tv || tv.indexOfJob(jobId) < 0)
            return false;
        tv.menu(jobId);
        const menu = findBy(tv, it => typeof it.addItem === "function" && typeof it.takeItem === "function" && it.count !== undefined);
        if (!menu)
            return false;
        let hit = null;
        const texts = [];
        for (let i = 0; i < menu.count; ++i) {
            const entry = menu.itemAt(i);
            if (!entry)
                continue;
            texts.push(entry.text);
            if (entry.text === text)
                hit = entry;
        }
        held.transferMenu = texts.join("|");
        if (hit)
            hit.triggered();
        menu.close();
        return hit !== null;
    }

    function showing(raw) {
        return raw.map(e => e === "-" ? "-" : e.text).join("|");
    }

    function doneJob() {
        if (!lastFinished)
            return null;
        if (lastFinished.state !== "done" && lastFinished.state !== "failed" && lastFinished.state !== "cancelled")
            return null;
        return lastFinished;
    }

    // The side named "left" / "right" at the time a step runs (both are set after setup).
    function sideOf(which) {
        return which === "left" ? leftSide : rightSide;
    }

    // F5 copy from `which` to the other side, with the destination window accepted.
    function startCopy(which, name) {
        return () => {
            const side = sideOf(which);
            view.showSide(side);
            side.selectRows([rowOf(side, name)]);
            lastFinished = null;
            transfers.clearFinished();
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open for " + name);
        };
    }

    // The Overwrite / Skip / Cancel question about one existing name.
    function answerClash(which, name, answer) {
        return () => {
            const box = sideOf(which).askBox;
            if (!box.visible)
                return false;
            expect(box.buttons === (MessageDialog.Yes | MessageDialog.No | MessageDialog.Cancel), "clash buttons");
            expect(box.text.indexOf("1 item(s) already exist in ") === 0 && box.text.indexOf(name) > 0 && box.text.indexOf("Overwrite them, or skip them?") > 0, "clash question " + box.text);
            if (answer === "cancel")
                box.buttonClicked(MessageDialog.Cancel, MessageDialog.RejectRole);
            else if (answer === "skip")
                box.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            else
                box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            box.close();
        };
    }

    function noJobAfter(name) {
        return () => {
            const jobs = JSON.parse(transfers.jobsJson());
            expect(lastFinished === null && jobs.length === 0, "cancelled/skipped clash " + name + " queued a job: " + transfers.jobsJson());
        };
    }

    function copyDoneStep(upload, name) {
        return () => {
            const j = doneJob();
            if (!j)
                return false;
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            expect(j.owner === "right" && j.upload === upload && !j.moving && j.state === "done", "copy job " + name + " " + JSON.stringify(j));
            expect(rowOf(leftSide, name) >= 0 && rowOf(rightSide, name) >= 0, "copy rows " + name);
            transfers.clearFinished();
            lastFinished = null;
        };
    }

    // F8 on `which` with the cursor row selected.
    function pressF8(which, name) {
        return () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            const side = sideOf(which);
            if (side.files.busy)
                return false;
            view.showSide(side);
            side.list.forceActiveFocus();
            if (!side.list.activeFocus)
                return false;
            side.selectRows([rowOf(side, name)]);
            press(Qt.Key_F8);
        };
    }

    function answerDelete(which, name, isDir, yes) {
        return () => {
            const box = sideOf(which).askBox;
            if (!box.visible)
                return false;
            expect(box.buttons === (MessageDialog.Yes | MessageDialog.No), "delete buttons");
            const what = isDir ? "Delete remote directory (recursively!) “" + name + "”?" : "Delete remote file “" + name + "”?";
            expect(box.text === what + "\nThis cannot be undone.", "delete question " + box.text);
            if (yes)
                box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            else
                box.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            box.close();
        };
    }

    function rowGone(which, name) {
        return () => {
            const side = sideOf(which);
            if (side.files.busy)
                return false;
            if (rowOf(side, name) >= 0)
                return false;
        };
    }

    // Accepts the Copy / Move destination window (F5 / F6) with its default path and mask.
    function acceptTransferDialog() {
        if (!view)
            return false;
        const dlg = view.transferDialog;
        if (!dlg || !dlg.visible)
            return false;
        dlg.accept();
        return true;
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

    readonly property var steps: [
        () => {
            if (shell.openCommanderTab === null)
                return false;
            const act = shell.shellActions.actions["file.new_commander_tab"];
            if (!act || !act.enabled)
                fail("file.new_commander_tab missing or disabled");
            act.trigger();
        },
        () => {
            view = find("commanderView", shell.contentItem);
            if (!view)
                return false;
            leftSide = find("commanderLeft", view);
            rightSide = find("commanderRight", view);
            if (!leftSide || !rightSide)
                return false;
            tab = shell.panesArea ? shell.panesArea.activeTab : null;
            if (!tab)
                return false;
            transfers = tab.session ? tab.session.transfers : null;
            expect(transfers !== null, "session");
            // Picker: "This computer" stays on this machine; no label colour bar.
            rightSide.placePicker.start();
            expect(rightSide.placePicker.visible, "picker did not open");
            rightSide.placePicker.text = "This computer";
            rightSide.placePicker.accept();
            expect(rightSide.localTarget && rightSide.place === "This computer", "picker computer " + rightSide.place);
            expect(rightSide.placeColor === "" && !find("rightPlaceColor", rightSide).visible, "computer colour bar");
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy || rightSide.files.cwd === "")
                return false;
            // Picker: a saved SSH host, with its environment's label colour beside the name.
            rightSide.placePicker.start();
            rightSide.placePicker.text = "box";
            rightSide.placePicker.accept();
            expect(!rightSide.localTarget && rightSide.place === "box", "picker host " + rightSide.place);
        },
        // Wait for the local left side and the right host to list.
        () => {
            if (leftSide.files.busy || rightSide.files.busy || !rightSide.files.hasTarget)
                return false;
            if (leftSide.files.cwd === "" || rightSide.files.cwd === "")
                return false;
            expect(rightSide.files.label === "box" && find("rightPlace", rightSide).text === "box", "side label " + rightSide.files.label);
            expect(rightSide.placeColor.toLowerCase() === "#da4453" && find("rightPlaceColor", rightSide).visible, "right label colour " + rightSide.placeColor);
            expect(leftSide.placeColor === "" && !find("leftPlaceColor", leftSide).visible, "left colour bar");
            rightSide.goTo(remote);
        },
        () => {
            if (rightSide.files.busy || leftSide.files.busy)
                return false;
            if (rightSide.files.cwd !== remote && !rightSide.files.cwd.endsWith("/remote")) {
                rightSide.goTo(remote);
                return false;
            }
            const l = names(leftSide), r = names(rightSide);
            expect(l.includes("up.txt") && l.includes("clashdir"), "left rows " + l.join(","));
            expect(r.includes("down.txt") && r.includes("clashdir"), "remote rows " + r.join(","));
            // A folder collision between the sides is refused whole.
            leftSide.selectRows([rowOf(leftSide, "clashdir")]);
            lastFinished = null;
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open");
        },
        // A folder onto a folder asks (Overwrite / Skip / Cancel); Cancel starts nothing.
        answerClash("left", "clashdir", "cancel"),
        () => {
            expect(lastFinished === null, "a transfer started for a folder clash");
        },
        // Menus: the host side offers Edit (F4), Permissions… and bookmarks; the local side
        // offers Edit but no Permissions….
        () => {
            const hostEntries = rightSide.menuEntries(rowOf(rightSide, "down.txt")).filter(e => e !== "-");
            const hostView = hostEntries.find(e => e.text === "View");
            expect(hostView && hostView.keys === "F3" && typeof hostView.fn === "function", "host View " + JSON.stringify(hostEntries));
            const hostEdit = hostEntries.find(e => e.text === "Edit");
            const hostPerm = hostEntries.find(e => e.text === "Permissions…");
            expect(hostEdit && hostEdit.keys === "F4" && typeof hostEdit.fn === "function", "host Edit " + JSON.stringify(hostEntries));
            expect(hostPerm && typeof hostPerm.fn === "function", "host Permissions " + JSON.stringify(hostEntries));
            const hostTerm = hostEntries.find(e => e.text === "Open terminal here");
            expect(hostTerm && hostTerm.keys === "Ctrl+T" && typeof hostTerm.fn === "function", "host Open terminal here " + JSON.stringify(hostEntries));
            const savedOpen = shell.openConnection;
            let openedJson = "";
            shell.openConnection = json => {
                openedJson = json;
            };
            try {
                hostTerm.fn();
            } finally {
                shell.openConnection = savedOpen;
            }
            const terminalEntry = openedJson !== "" ? JSON.parse(openedJson) : {};
            expect(terminalEntry.host === "h" && terminalEntry.user === "u" && terminalEntry.label === "box", "host terminal entry " + openedJson);
            expect(terminalEntry.startup_commands.indexOf("cd -- ") === 0 && terminalEntry.startup_commands.indexOf(rightSide.files.cwd) >= 0, "host terminal cd " + openedJson);
            const localEntries = leftSide.menuEntries(rowOf(leftSide, "up.txt")).filter(e => e !== "-");
            const localEdit = localEntries.find(e => e.text === "Edit");
            expect(localEdit && localEdit.keys === "F4" && typeof localEdit.fn === "function", "local Edit " + JSON.stringify(localEntries));
            expect(!localEntries.some(e => e.text === "Permissions…"), "local Permissions " + JSON.stringify(localEntries));
            expect(find("leftBookmarks", leftSide) !== null && find("rightBookmarks", rightSide) !== null, "bookmark buttons");
            rightSide.fillBookmarks();
            expect(rightSide.bookmarkMenu.count >= 2 && rightSide.bookmarkMenu.itemAt(0).text === "Bookmark this folder" && rightSide.bookmarkMenu.itemAt(0).enabled, "host bookmark menu " + rightSide.bookmarkMenu.count);
            hostPerm.fn();
            expect(rightSide.permissionsDialog.visible, "permissions dialog did not open");
            rightSide.permissionsDialog.close();
        },
        // Multiple selected host rows: the Commander multi menu offers Delete and Permissions,
        // never Download; the order is Copy, Move, Permissions (host only), separator, Delete.
        () => {
            const rows = [rowOf(rightSide, "down.txt"), rowOf(rightSide, "hcopy.txt"), rowOf(rightSide, "clashdir")];
            expect(rows.every(r => r >= 0), "multi host rows " + JSON.stringify(rows));
            rightSide.selectRows(rows);
            const row = rows[1];
            const raw = rightSide.menuEntries(row);
            expect(showing(raw) === "Copy to the other side…|Move to the other side…|Permissions of 3 items…|-|Delete 3 items…|-|Open terminal here|New folder…|Refresh", "host multi menu " + showing(raw));
            const texts = raw.filter(e => e !== "-").map(e => e.text);
            expect(texts.includes("Delete 3 items…"), "host multi Delete " + texts.join("|"));
            const perm = raw.find(e => e !== "-" && e.text === "Permissions of 3 items…");
            expect(perm && typeof perm.fn === "function", "host multi Permissions " + texts.join("|"));
            expect(!texts.some(t => t === "Download 3 items…" || t.indexOf("Download") === 0), "host multi Download " + texts.join("|"));
            rightSide.selectRows([]);
        },
        // A symlink on the host keeps Open and also offers View, Edit and Download.
        () => {
            const row = rowOf(rightSide, "hlink.txt");
            if (row < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            const i = rightSide.rowInfo(row);
            expect(i.isLink, "hlink row is not a link: " + JSON.stringify(i));
            const raw = rightSide.menuEntries(row);
            expect(showing(raw).indexOf("Open|View|Edit|Download…|") === 0, "host link menu " + showing(raw));
            const first = raw.slice(0, 4);
            expect(first.every(e => e !== "-" && typeof e.fn === "function"), "host link menu fns " + showing(raw));
        },
        // Host View (F3): downloads a private temporary copy and opens it locally.
        () => {
            if (rightSide.files.busy)
                return false;
            const entries = rightSide.menuEntries(rowOf(rightSide, "down.txt")).filter(e => e !== "-");
            const hostView = entries.find(e => e.text === "View");
            expect(hostView && hostView.keys === "F3" && typeof hostView.fn === "function", "host View " + JSON.stringify(entries));
            held.hostOpened = [];
            held.savedOpen = rightSide.openExternally;
            rightSide.openExternally = url => held.hostOpened.push(url.toString());
            lastFinished = null;
            transfers.clearFinished();
            hostView.fn();
        },
        () => {
            if (held.hostOpened.length === 0)
                return false;
            const j = lastFinished;
            expect(j && j.owner === "right" && j.upload === false && j.moving === false && j.purpose.indexOf("view:") === 0 && j.state === "done", "host view job " + JSON.stringify(j));
            expect(held.hostOpened.length === 1 && held.hostOpened[0].indexOf("down.txt") >= 0, "host view opener " + JSON.stringify(held.hostOpened));
            rightSide.openExternally = held.savedOpen;
            transfers.clearFinished();
            lastFinished = null;
        },
        // Upload move (F6) left -> right host.
        () => {
            leftSide.selectRows([rowOf(leftSide, "up.txt")]);
            lastFinished = null;
            view.moveSelected();
            expect(acceptTransferDialog(), "move dialog did not open");
        },
        () => {
            if (!leftSide.askBox.visible)
                return false;
            expect(leftSide.askBox.text.indexOf("Move 1 item(s) to ") === 0 && leftSide.askBox.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "move question " + leftSide.askBox.text);
            leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            leftSide.askBox.close();
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "right" && j.upload === true && j.moving === true && j.state === "done", "upload move job " + JSON.stringify(j));
            if (rowOf(rightSide, "up.txt") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            if (rowOf(leftSide, "up.txt") >= 0) {
                if (!leftSide.files.busy)
                    leftSide.files.refresh();
                return false;
            }
            transfers.clearFinished();
            lastFinished = null;
        },
        // Download move (F6) right host -> left computer.
        () => {
            view.showSide(rightSide);
            rightSide.selectRows([rowOf(rightSide, "down.txt")]);
            lastFinished = null;
            view.moveSelected();
            expect(acceptTransferDialog(), "move dialog did not open");
        },
        () => {
            if (!rightSide.askBox.visible)
                return false;
            expect(rightSide.askBox.text.indexOf("Move 1 item(s) to ") === 0 && rightSide.askBox.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "move question " + rightSide.askBox.text);
            rightSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            rightSide.askBox.close();
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "right" && j.upload === false && j.moving === true && j.state === "done", "download move job " + JSON.stringify(j));
            if (rowOf(leftSide, "down.txt") < 0) {
                if (!leftSide.files.busy)
                    leftSide.files.refresh();
                return false;
            }
            transfers.clearFinished();
            lastFinished = null;
        },
        // ---- File clashes on the destination host (upload) and on this computer (download).
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (!leftSide.localTarget || rightSide.localTarget || !rightSide.files.hasTarget)
                return false;
            const l = names(leftSide), r = names(rightSide);
            expect(l.includes("clash_up_cancel.txt") && l.includes("clash_down_cancel.txt"), "clash left rows " + l.join(","));
            expect(r.includes("clash_up_cancel.txt") && r.includes("clash_down_cancel.txt"), "clash right rows " + r.join(","));
            expect(r.includes("hdel_no.txt") && r.includes("hdeldir") && r.includes("hrenamedir") && r.includes("hguard.txt"), "host action rows " + r.join(","));
        },
        // Upload (computer -> host): Cancel and Skip queue nothing, Overwrite replaces the target.
        startCopy("left", "clash_up_cancel.txt"),
        answerClash("left", "clash_up_cancel.txt", "cancel"),
        noJobAfter("clash_up_cancel.txt"),
        startCopy("left", "clash_up_skip.txt"),
        answerClash("left", "clash_up_skip.txt", "skip"),
        noJobAfter("clash_up_skip.txt"),
        startCopy("left", "clash_up_over.txt"),
        answerClash("left", "clash_up_over.txt", "overwrite"),
        copyDoneStep(true, "clash_up_over.txt"),
        // A link inside the folder on the host: the upload says so and writes nothing.
        startCopy("left", "clash_linked"),
        answerClash("left", "clash_linked", "overwrite"),
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.state === "failed" && j.stateText.indexOf("“sub”") > 0, "upload through a link " + JSON.stringify(j));
            transfers.clearFinished();
            lastFinished = null;
        },
        // Download (host -> computer): the same three answers.
        startCopy("right", "clash_down_cancel.txt"),
        answerClash("right", "clash_down_cancel.txt", "cancel"),
        noJobAfter("clash_down_cancel.txt"),
        startCopy("right", "clash_down_skip.txt"),
        answerClash("right", "clash_down_skip.txt", "skip"),
        noJobAfter("clash_down_skip.txt"),
        startCopy("right", "clash_down_over.txt"),
        answerClash("right", "clash_down_over.txt", "overwrite"),
        copyDoneStep(false, "clash_down_over.txt"),
        // F8 on the host: No deletes nothing; Yes removes a file and a non-empty folder.
        pressF8("right", "hdel_no.txt"),
        answerDelete("right", "hdel_no.txt", false, false),
        () => {
            if (rightSide.files.busy)
                return false;
            expect(rowOf(rightSide, "hdel_no.txt") >= 0, "No deleted hdel_no.txt");
        },
        pressF8("right", "hdel_yes.txt"),
        answerDelete("right", "hdel_yes.txt", false, true),
        rowGone("right", "hdel_yes.txt"),
        pressF8("right", "hdeldir"),
        answerDelete("right", "hdeldir", true, true),
        rowGone("right", "hdeldir"),
        // F7 on the host: a new folder is asked for and listed.
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            if (rightSide.files.busy || rightSide.prompt.visible)
                return false;
            view.showSide(rightSide);
            rightSide.list.forceActiveFocus();
            if (!rightSide.list.activeFocus)
                return false;
            press(Qt.Key_F7);
        },
        () => {
            if (!rightSide.prompt.visible)
                return false;
            expect(rightSide.prompt.title === "New remote folder", "F7 prompt " + rightSide.prompt.title);
            rightSide.prompt.field.text = "hnewdir";
            rightSide.prompt.accept();
        },
        () => {
            if (rightSide.prompt.visible || rightSide.files.busy)
                return false;
            if (rowOf(rightSide, "hnewdir") < 0)
                return false;
            expect(rightSide.rowInfo(rowOf(rightSide, "hnewdir")).isDir, "hnewdir is not a folder");
        },
        // F2 on the host: renaming a folder keeps its contents.
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            if (rightSide.files.busy || rightSide.prompt.visible)
                return false;
            view.showSide(rightSide);
            rightSide.list.forceActiveFocus();
            if (!rightSide.list.activeFocus)
                return false;
            rightSide.selectRows([rowOf(rightSide, "hrenamedir")]);
            press(Qt.Key_F2);
        },
        () => {
            if (!rightSide.prompt.visible)
                return false;
            expect(rightSide.prompt.title === "Rename" && rightSide.prompt.field.text === "hrenamedir", "F2 prompt " + rightSide.prompt.title + " / " + rightSide.prompt.field.text);
            rightSide.prompt.field.text = "hrenamedir2";
            rightSide.prompt.accept();
        },
        () => {
            if (rightSide.prompt.visible || rightSide.files.busy)
                return false;
            if (rowOf(rightSide, "hrenamedir2") < 0 || rowOf(rightSide, "hrenamedir") >= 0)
                return false;
        },
        // Rename to an existing name: refused with the reason in the status line.
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            if (rightSide.files.busy || rightSide.prompt.visible)
                return false;
            view.showSide(rightSide);
            rightSide.list.forceActiveFocus();
            if (!rightSide.list.activeFocus)
                return false;
            rightSide.selectRows([rowOf(rightSide, "hcollide.txt")]);
            press(Qt.Key_F2);
        },
        () => {
            if (!rightSide.prompt.visible)
                return false;
            expect(rightSide.prompt.title === "Rename" && rightSide.prompt.field.text === "hcollide.txt", "clash prompt " + rightSide.prompt.title + " / " + rightSide.prompt.field.text);
            rightSide.prompt.field.text = "hrename_target.txt";
            rightSide.prompt.accept();
        },
        () => {
            if (rightSide.prompt.visible || rightSide.files.busy)
                return false;
            expect(rightSide.files.status === "Could not rename: 'hrename_target.txt' already exists", "rename clash message " + rightSide.files.status);
            expect(rowOf(rightSide, "hcollide.txt") >= 0 && rowOf(rightSide, "hrename_target.txt") >= 0, "rename clash rows");
            const status = find("commanderStatus", view);
            expect(status !== null && status.text.indexOf("Could not rename") === 0, "rename clash status line " + (status ? status.text : "none"));
        },
        // F2 asked before the folder changed again: the held guard refuses the stale row.
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            if (rightSide.files.busy || rightSide.prompt.visible)
                return false;
            view.showSide(rightSide);
            rightSide.list.forceActiveFocus();
            if (!rightSide.list.activeFocus)
                return false;
            rightSide.selectRows([rowOf(rightSide, "hguard.txt")]);
            press(Qt.Key_F2);
        },
        () => {
            if (!rightSide.prompt.visible)
                return false;
            expect(rightSide.prompt.title === "Rename" && rightSide.prompt.field.text === "hguard.txt", "guard prompt " + rightSide.prompt.title + " / " + rightSide.prompt.field.text);
            if (!held.guardMoved) {
                held.guardMoved = true;
                const row = rowOf(rightSide, "hguard.txt");
                expect(row >= 0, "guard row missing");
                rightSide.files.rename(row, "hguard_moved.txt");
                return false;
            }
            if (rightSide.files.busy || rowOf(rightSide, "hguard_moved.txt") < 0 || rowOf(rightSide, "hguard.txt") >= 0)
                return false;
            rightSide.prompt.field.text = "hguard_new.txt";
            rightSide.prompt.accept();
        },
        () => {
            if (!rightSide.messageBox.visible)
                return false;
            expect(rightSide.messageBox.text === "The folder changed in the meantime. Nothing was done; please try again.", "held message " + rightSide.messageBox.text);
            rightSide.messageBox.close();
        },
        () => {
            if (rightSide.files.busy)
                return false;
            expect(rowOf(rightSide, "hguard_moved.txt") >= 0 && rowOf(rightSide, "hguard.txt") < 0 && rowOf(rightSide, "hguard_new.txt") < 0, "held guard rows " + names(rightSide).join(","));
        },
        // ---- chmod from the card: Permissions… on a file and a folder (recursion only for folders).
        () => {
            if (rightSide.files.busy || rightSide.permissionsDialog.visible)
                return false;
            const row = rowOf(rightSide, "hperm.txt");
            expect(row >= 0, "hperm.txt missing: " + names(rightSide).join(","));
            const perm = rightSide.menuEntries(row).find(e => e !== "-" && e.text === "Permissions…");
            expect(perm && typeof perm.fn === "function", "no Permissions… on host file");
            perm.fn();
            const d = rightSide.permissionsDialog;
            expect(d.visible && d.title === "Permissions", "permissions dialog " + d.title);
            expect(!d.recursive.visible, "recursive offered for a file");
            expect(d.octal.text === "0644", "file mode in dialog " + d.octal.text);
            d.octal.text = "0600";
            d.fromOctal();
            d.accept();
        },
        () => {
            if (rightSide.files.busy)
                return false;
            return rowMode(rightSide, "hperm.txt") === 384;
        },
        () => {
            if (rightSide.files.busy || rightSide.permissionsDialog.visible)
                return false;
            const row = rowOf(rightSide, "hpermdir");
            expect(row >= 0, "hpermdir missing: " + names(rightSide).join(","));
            const perm = rightSide.menuEntries(row).find(e => e !== "-" && e.text === "Permissions…");
            expect(perm && typeof perm.fn === "function", "no Permissions… on host folder");
            perm.fn();
            const d = rightSide.permissionsDialog;
            expect(d.visible, "folder permissions dialog did not open");
            expect(d.recursive.visible && !d.recursive.checked, "recursive not offered or pre-checked for a folder");
            expect(d.octal.text === "0755", "folder mode in dialog " + d.octal.text);
            d.octal.text = "0700";
            d.fromOctal();
            d.accept();
        },
        () => {
            if (rightSide.files.busy)
                return false;
            if (rowMode(rightSide, "hpermdir") !== 448)
                return false;
            rightSide.activate(rowOf(rightSide, "hpermdir"));
        },
        () => {
            if (rightSide.files.busy || !/[\\/]hpermdir$/.test(rightSide.files.cwd))
                return false;
            expect(rowOf(rightSide, "inner.txt") >= 0, "inner.txt missing in hpermdir: " + names(rightSide).join(","));
            expect(rowMode(rightSide, "inner.txt") === 420, "non-recursive chmod changed inner.txt: " + rowMode(rightSide, "inner.txt"));
            rightSide.goTo(remote);
        },
        () => {
            if (rightSide.files.busy || rightSide.files.cwd !== remote)
                return false;
        },
        () => {
            if (rightSide.files.busy || rightSide.permissionsDialog.visible)
                return false;
            const row = rowOf(rightSide, "hpermdir");
            expect(row >= 0, "hpermdir missing for recursive chmod");
            const perm = rightSide.menuEntries(row).find(e => e !== "-" && e.text === "Permissions…");
            expect(perm && typeof perm.fn === "function", "no Permissions… on host folder");
            perm.fn();
            const d = rightSide.permissionsDialog;
            expect(d.visible && d.recursive.visible, "recursive chmod dialog missing");
            d.octal.text = "0700";
            d.fromOctal();
            d.recursive.checked = true;
            d.accept();
        },
        () => {
            if (rightSide.files.busy)
                return false;
            if (rowMode(rightSide, "hpermdir") !== 448)
                return false;
            rightSide.activate(rowOf(rightSide, "hpermdir"));
        },
        () => {
            if (rightSide.files.busy || !/[\\/]hpermdir$/.test(rightSide.files.cwd))
                return false;
            expect(rowMode(rightSide, "inner.txt") === 448, "recursive chmod inner.txt mode " + rowMode(rightSide, "inner.txt"));
            rightSide.goTo(remote);
        },
        () => {
            if (rightSide.files.busy || rightSide.files.cwd !== remote)
                return false;
        },
        // ---- Retry in TransfersView: a forced upload failure, the failure goes away, Retry.
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            const row = rowOf(leftSide, "FAIL_ALL");
            expect(row >= 0, "FAIL_ALL local marker missing: " + names(leftSide).join(","));
            view.showSide(leftSide);
            leftSide.selectRows([row]);
            lastFinished = null;
            transfers.clearFinished();
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open for FAIL_ALL marker");
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "right" && j.upload === true && j.state === "done", "FAIL_ALL upload " + JSON.stringify(j));
            if (rowOf(rightSide, "FAIL_ALL") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            transfers.clearFinished();
            lastFinished = null;
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            const row = rowOf(leftSide, "retry_up.txt");
            expect(row >= 0, "retry_up.txt missing on the left: " + names(leftSide).join(","));
            expect(rowOf(rightSide, "FAIL_ALL") >= 0, "FAIL_ALL marker missing on the host");
            view.showSide(leftSide);
            leftSide.selectRows([row]);
            lastFinished = null;
            transfers.clearFinished();
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open for retry upload");
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "right" && j.upload === true && j.state === "failed", "forced failure job " + JSON.stringify(j));
            expect(j.stateText.indexOf("failed: ") === 0, "failure state text " + j.stateText);
            held.failedUpload = j.id;
            const marker = rowOf(rightSide, "FAIL_ALL");
            expect(marker >= 0, "FAIL_ALL disappeared before cleanup");
            rightSide.files.deleteRows(JSON.stringify([marker]));
        },
        () => {
            if (rightSide.files.busy || rowOf(rightSide, "FAIL_ALL") >= 0)
                return false;
            lastFinished = null;
            expect(triggerTransferMenu(held.failedUpload, "Retry"), "TransfersView menu without Retry: " + held.transferMenu);
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "right" && j.upload === true && j.state === "done" && j.plainLabel === "retry_up.txt", "retried upload job " + JSON.stringify(j));
            expect(j.id !== held.failedUpload, "retry kept the failed job id");
            if (rowOf(rightSide, "retry_up.txt") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            transfers.clearFinished();
            lastFinished = null;
            held.failedUpload = -1;
        },
        // ---- Resume in TransfersView: a cancelled download continues with sftp reget.
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (rightSide.files.cwd !== remote) {
                rightSide.goTo(remote);
                return false;
            }
            const slow = rowOf(leftSide, "SLOW");
            expect(slow >= 0, "SLOW marker missing locally");
            view.showSide(leftSide);
            leftSide.selectRows([slow]);
            lastFinished = null;
            transfers.clearFinished();
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open for SLOW marker");
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "right" && j.upload === true && j.state === "done", "SLOW upload job " + JSON.stringify(j));
            if (rowOf(rightSide, "SLOW") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            transfers.clearFinished();
            lastFinished = null;
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            const dir = localDir + "/resume";
            if (leftSide.files.cwd !== dir) {
                leftSide.goTo(dir);
                return false;
            }
            expect(rowOf(rightSide, "rbig.bin") >= 0, "rbig.bin missing on the host");
            held.downloadId = -1;
            view.showSide(rightSide);
            rightSide.selectRows([rowOf(rightSide, "rbig.bin")]);
            lastFinished = null;
            transfers.clearFinished();
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open for resume download");
        },
        () => {
            const list = jobs().filter(x => x.plainLabel === "rbig.bin" && x.upload === false);
            if (list.length === 0)
                return false;
            const j = list[0];
            if (j.state === "done" || j.state === "failed" || j.state === "cancelled")
                return fail("download finished before cancel: " + JSON.stringify(j));
            if (j.state !== "running")
                return false;
            expect(j.owner === "right", "download job owner " + JSON.stringify(j));
            held.downloadId = j.id;
            transfers.cancelIds(JSON.stringify([j.id]));
        },
        () => {
            const j = jobs().find(x => x.id === held.downloadId);
            if (!j)
                return false;
            if (j.state === "running" || j.state === "queued")
                return false;
            expect(j.state === "cancelled", "download after cancel " + JSON.stringify(j));
            const slow = rowOf(rightSide, "SLOW");
            if (slow < 0)
                return false;
            rightSide.files.deleteRows(JSON.stringify([slow]));
        },
        () => {
            if (rightSide.files.busy || rowOf(rightSide, "SLOW") >= 0)
                return false;
            lastFinished = null;
            expect(triggerTransferMenu(held.downloadId, "Resume"), "TransfersView menu without Resume: " + held.transferMenu);
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "right" && j.upload === false && j.state === "done", "resumed download job " + JSON.stringify(j));
            expect(j.plainLabel.indexOf("(resume)") >= 0, "resumed label " + j.plainLabel);
            expect(j.id !== held.downloadId, "resume kept the interrupted job id");
            transfers.clearFinished();
            lastFinished = null;
            held.downloadId = -1;
        },
        // ---- Drag and drop: file URLs from a file manager onto a host folder row, a host row
        // dragged onto a local folder row, and the local column refusing external file drops.
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (leftSide.files.cwd !== localDir) {
                leftSide.goTo(localDir);
                return false;
            }
            if (rightSide.files.cwd !== remote) {
                rightSide.goTo(remote);
                return false;
            }
            const dst = rowOf(rightSide, "dst");
            expect(dst >= 0 && rightSide.rowInfo(dst).isDir, "host dst folder missing: " + names(rightSide).join(","));
            const url = "file://" + localDir + "/drop_up.txt";
            const drop = {
                "formats": ["text/uri-list"],
                "hasUrls": true,
                "urls": [url],
                "getDataAsString": () => ""
            };
            expect(rowOf(leftSide, "drop_up.txt") >= 0, "drop_up.txt missing locally");
            expect(rightSide.acceptsDropOf(drop), "host column refused external file drop");
            if (!rightSide.list.itemAtIndex(dst)) {
                rightSide.list.positionViewAtIndex(dst, ListView.Contain);
                return false;
            }
            const y = rowY(rightSide, dst);
            expect(y >= 0 && rightSide.list.indexAt(5, y + rightSide.list.contentY) === dst, "external drop y does not hit dst: " + y);
            lastFinished = null;
            transfers.clearFinished();
            expect(rightSide.droppedAt(drop, y), "external drop onto host folder not handled");
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "right" && j.upload === true && j.state === "done" && j.plainLabel === "drop_up.txt", "dropped upload job " + JSON.stringify(j));
            transfers.clearFinished();
            lastFinished = null;
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            const url = "file://" + localDir + "/drop_up.txt";
            const drop = {
                "formats": ["text/uri-list"],
                "hasUrls": true,
                "urls": [url],
                "getDataAsString": () => ""
            };
            expect(!leftSide.acceptsDropOf(drop), "local column accepted an external file drop");
            const target = rowOf(leftSide, "droptarget");
            expect(target >= 0 && leftSide.rowInfo(target).isDir, "local droptarget missing: " + names(leftSide).join(","));
            expect(!leftSide.droppedAt(drop, rowY(leftSide, target)), "local column handled an external file drop");
            expect(lastFinished === null && jobs().length === 0, "refused drop queued a job: " + transfers.jobsJson());
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            const src = rowOf(rightSide, "dragdown.txt");
            const dst = rowOf(leftSide, "droptarget");
            expect(src >= 0 && dst >= 0, "host drag rows missing");
            expect(leftSide.rowInfo(dst).isDir, "local drop target is not a folder");
            const payload = rightSide.dragMimeFor([src]);
            const drop = {
                "formats": Object.keys(payload),
                "hasUrls": false,
                "urls": [],
                "getDataAsString": f => String(payload[f] || "")
            };
            expect(leftSide.acceptsDropOf(drop), "local column refused the host column drag");
            if (!leftSide.list.itemAtIndex(dst)) {
                leftSide.list.positionViewAtIndex(dst, ListView.Contain);
                return false;
            }
            const y = rowY(leftSide, dst);
            expect(y >= 0 && leftSide.list.indexAt(5, y + leftSide.list.contentY) === dst, "host drop y does not hit droptarget: " + y);
            lastFinished = null;
            transfers.clearFinished();
            expect(leftSide.droppedAt(drop, y), "host column drop onto local folder not handled");
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "right" && j.upload === false && j.state === "done" && j.plainLabel === "dragdown.txt", "host drop download job " + JSON.stringify(j));
            transfers.clearFinished();
            lastFinished = null;
        },
        // A host that refuses the login: the side shows the password button and the prompt names
        // the side's host label.
        () => {
            if (rightSide.files.busy)
                return false;
            rightSide.showHost(lockedEntryJson, "locked");
        },
        () => {
            if (rightSide.files.busy || !rightSide.files.authRequired)
                return false;
            expect(rightSide.place === "locked" && rightSide.files.label === "locked", "locked label " + rightSide.place + " / " + rightSide.files.label);
            expect(rightSide.files.status.indexOf("Authentication required") === 0, "status " + rightSide.files.status);
            const b = find("rightPasswordButton", rightSide);
            expect(b !== null && b.visible, "no password button");
            rightSide.askPassword();
        },
        () => {
            const p = rightSide.prompt;
            if (!p.visible)
                return false;
            expect(p.secret && p.title === "Password" && p.label === "Password for locked:", "prompt " + p.title + " / " + p.label);
            p.field.text = "open-sesame";
            p.accept();
        },
        () => {
            if (rightSide.files.authRequired || rightSide.files.busy || rightSide.files.cwd === "")
                return false;
            expect(!find("rightPasswordButton", rightSide).visible, "password button still shown");
        },
        () => {
            closingId = tab.tabId;
            shell.panesArea.closeTab(tab, false);
        },
        // "Open in Commander": the right side starts at the host, the left at the local folder.
        () => {
            if (shell.panesArea.tabById(closingId) !== null)
                return false;
            expect(shell.openCommanderTab !== null, "openCommanderTab hook missing");
            held.cmdr2 = shell.openCommanderTab(entryJson);
            expect(held.cmdr2 !== null && held.cmdr2.title === "Commander", "commander tab");
            transfers = held.cmdr2.session ? held.cmdr2.session.transfers : null;
            view = null;
            leftSide = null;
            rightSide = null;
        },
        () => {
            view = find("commanderView", shell.contentItem);
            if (!view)
                return false;
            leftSide = find("commanderLeft", view);
            rightSide = find("commanderRight", view);
            if (!leftSide || !rightSide)
                return false;
            expect(rightSide.place === "box" && !rightSide.localTarget && rightSide.files.label === "box", "right place " + rightSide.place);
            expect(leftSide.place === "This computer" && leftSide.localTarget, "left place " + leftSide.place);
            expect(rightSide.placeColor.toLowerCase() === "#da4453" && find("rightPlaceColor", rightSide).visible, "right label colour " + rightSide.placeColor);
            tab = held.cmdr2;
            closingId = tab.tabId;
            // Both sides on the same host (box), in two different remote folders.
            view.showSide(leftSide);
            leftSide.showHost(entryJson, "box");
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (!leftSide.files.hasTarget || !rightSide.files.hasTarget)
                return false;
            if (leftSide.files.cwd !== remote) {
                leftSide.goTo(remote);
                return false;
            }
            if (rightSide.files.cwd !== remote + "/dst") {
                rightSide.goTo(remote + "/dst");
                return false;
            }
            const l = names(leftSide), r = names(rightSide);
            expect(l.includes("hcopy.txt") && l.includes("hcopydir") && l.includes("hmove.txt") && l.includes("hclashdir"), "host source rows " + l.join(","));
            expect(r.includes("hclashdir"), "host target rows " + r.join(","));
            // A folder collision on the same host is refused whole.
            view.showSide(leftSide);
            leftSide.selectRows([rowOf(leftSide, "hclashdir")]);
            lastFinished = null;
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open");
        },
        // A folder onto a folder asks (Overwrite / Skip / Cancel); Cancel starts nothing.
        answerClash("left", "hclashdir", "cancel"),
        () => {
            expect(lastFinished === null, "a transfer started for a host folder clash");
        },
        // F5 on the same host: copy a file and a folder (originals stay).
        () => {
            view.showSide(leftSide);
            leftSide.selectRows([rowOf(leftSide, "hcopy.txt"), rowOf(leftSide, "hcopydir")]);
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open");
        },
        () => {
            const job = doneJob();
            if (!job || leftSide.files.busy || rightSide.files.busy)
                return false;
            expect(job.onHost === "copy" && job.owner === "left" && job.plainLabel === "2 items" && job.state === "done", "host copy " + JSON.stringify(job));
            expect(rowOf(leftSide, "hcopy.txt") >= 0 && rowOf(leftSide, "hcopydir") >= 0, "source after host copy");
            expect(rowOf(rightSide, "hcopy.txt") >= 0 && rowOf(rightSide, "hcopydir") >= 0, "destination after host copy");
            lastFinished = null;
        },
        () => {
            rightSide.runCopyAs(rowOf(rightSide, "hcopy.txt"), "hcopy renamed.txt");
        },
        () => {
            const job = doneJob();
            if (!job || leftSide.files.busy || rightSide.files.busy)
                return false;
            expect(job.onHost === "copy" && job.owner === "right" && job.state === "done", "host copy-as " + JSON.stringify(job));
            expect(rowOf(rightSide, "hcopy renamed.txt") >= 0, "destination after host copy-as");
            lastFinished = null;
        },
        // F6 on the same host: move a file (confirmed, originals gone).
        () => {
            view.showSide(leftSide);
            leftSide.selectRows([rowOf(leftSide, "hmove.txt")]);
            view.moveSelected();
            expect(acceptTransferDialog(), "move dialog did not open");
        },
        () => {
            if (!leftSide.askBox.visible)
                return false;
            expect(leftSide.askBox.text.indexOf("Move 1 item(s) to ") === 0 && leftSide.askBox.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "host move question " + leftSide.askBox.text);
            leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            leftSide.askBox.close();
        },
        () => {
            const job = doneJob();
            if (!job || leftSide.files.busy || rightSide.files.busy)
                return false;
            expect(job.onHost === "move" && job.owner === "left" && job.state === "done", "host move " + JSON.stringify(job));
            expect(rowOf(leftSide, "hmove.txt") < 0 && rowOf(rightSide, "hmove.txt") >= 0, "listings after host move");
        },
        // Two different hosts: the right side becomes box2 at its own remote folder.
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            view.showSide(leftSide);
            rightSide.showHost(entryJsonB, "box2");
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy || !rightSide.files.hasTarget)
                return false;
            if (rightSide.files.cwd !== remoteB) {
                rightSide.goTo(remoteB);
                return false;
            }
            if (leftSide.files.cwd !== remote) {
                leftSide.goTo(remote);
                return false;
            }
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (!leftSide.files.cwd.endsWith("/remote") || !rightSide.files.cwd.endsWith("/remoteB"))
                return false;
            const l = names(leftSide), r = names(rightSide);
            expect(l.includes("relaycopy.txt") && l.includes("relaycopydir") && l.includes("relaymove.txt") && l.includes("relayclashdir"), "relay source rows " + l.join(","));
            expect(r.includes("relayclashdir"), "relay target rows " + r.join(","));
            // A folder collision on the destination host is refused whole.
            transfers.clearFinished();
            view.showSide(leftSide);
            leftSide.selectRows([rowOf(leftSide, "relayclashdir")]);
            lastFinished = null;
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open");
        },
        // A folder onto a folder asks (Overwrite / Skip / Cancel); Cancel starts nothing.
        answerClash("left", "relayclashdir", "cancel"),
        () => {
            expect(lastFinished === null, "a relay transfer started for a folder clash");
        },
        // F5 relay: copy a file and a folder from host A to host B (originals stay).
        () => {
            view.showSide(leftSide);
            leftSide.selectRows([rowOf(leftSide, "relaycopy.txt"), rowOf(leftSide, "relaycopydir")]);
            lastFinished = null;
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open");
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            const jobs = JSON.parse(transfers.jobsJson());
            if (jobs.length < 2 || jobs.some(j => j.state === "queued" || j.state === "running"))
                return false;
            expect(jobs.length === 2 && jobs.every(j => j.relay === true && j.state === "done" && j.owner === "left" && j.plainLabel.indexOf("box → box2") >= 0), "relay copy jobs " + transfers.jobsJson());
            if (rowOf(leftSide, "relaycopy.txt") < 0 || rowOf(leftSide, "relaycopydir") < 0)
                return false;
            if (rowOf(rightSide, "relaycopy.txt") < 0 || rowOf(rightSide, "relaycopydir") < 0)
                return false;
            transfers.clearFinished();
            lastFinished = null;
        },
        // F6 relay: move a file after the confirmation; the original on host A goes.
        () => {
            view.showSide(leftSide);
            leftSide.selectRows([rowOf(leftSide, "relaymove.txt")]);
            lastFinished = null;
            view.moveSelected();
            expect(acceptTransferDialog(), "move dialog did not open");
        },
        () => {
            if (!leftSide.askBox.visible)
                return false;
            expect(leftSide.askBox.text.indexOf("Move 1 item(s) to ") === 0 && leftSide.askBox.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "relay move question " + leftSide.askBox.text);
            leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            leftSide.askBox.close();
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.relay === true && j.moving === true && j.state === "done", "relay move job " + JSON.stringify(j));
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (rowOf(leftSide, "relaymove.txt") >= 0) {
                if (!leftSide.files.busy)
                    leftSide.files.refresh();
                return false;
            }
            if (rowOf(rightSide, "relaymove.txt") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            transfers.clearFinished();
            lastFinished = null;
        },
        // ---- Commander: host free space and Alt+I with two different hosts.
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            view.showSide(leftSide);
            leftSide.list.forceActiveFocus();
            return leftSide.list.activeFocus;
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            const status = find("commanderStatus", view);
            if (!status)
                return false;
            if (status.text.indexOf("free") < 0 || leftSide.files.freeSpace < 0)
                return false;
            expect(!leftSide.localTarget && leftSide.files.hasTarget, "left place " + leftSide.place);
            expect(status.text.indexOf("free") >= 0, "host status " + status.text);
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            held.hostLeftCwd = leftSide.files.cwd;
            held.hostRightCwd = rightSide.files.cwd;
            view.openSameFolder();
            expect(leftSide.messageBox.visible && leftSide.messageBox.text.indexOf("different") >= 0, "Alt+I different places: " + leftSide.messageBox.text);
            leftSide.messageBox.close();
            expect(leftSide.files.cwd === held.hostLeftCwd && rightSide.files.cwd === held.hostRightCwd, "Alt+I changed a folder");
        },
        // ---- Commander: Ctrl+U between two hosts (box and box2): the columns trade host and
        // folder; today the left (active) column stays active and keeps the keyboard.
        () => swapCheckReady(),
        () => swapCheckLanded(expect),
        // ---- Commander: Synchronize folders between this computer and a host.
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            view.showSide(leftSide);
            leftSide.showComputer("");
            rightSide.showHost(entryJson, "box");
            return true;
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy || !leftSide.localTarget || rightSide.localTarget || !rightSide.files.hasTarget)
                return false;
            if (leftSide.files.cwd !== syncLocal) {
                leftSide.goTo(syncLocal);
                return false;
            }
            if (rightSide.files.cwd !== syncRemote) {
                rightSide.goTo(syncRemote);
                return false;
            }
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            const l = names(leftSide), r = names(rightSide);
            expect(l.includes("l_only.txt") && !r.includes("l_only.txt"), "sync initial left " + l.join(",") + " right " + r.join(","));
            expect(r.includes("r_only.txt") && !l.includes("r_only.txt"), "sync initial right " + r.join(",") + " left " + l.join(","));
        },
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            view.showSide(leftSide);
            leftSide.list.forceActiveFocus();
            if (!leftSide.list.activeFocus)
                return false;
            const b = find("commanderSync", view);
            expect(b !== null && b.enabled, "sync button " + (b ? b.enabled : "none"));
            expect(view.canSyncFolders, "canSyncFolders: " + view.syncBlock);
            b.click();
            return true;
        },
        () => {
            const dlg = view.syncDialog;
            if (!dlg || !dlg.visible)
                return false;
            expect(dlg.info.label === "box", "sync dialog label " + dlg.info.label);
            expect(dlg.localField.text === syncLocal, "sync local " + dlg.localField.text);
            expect(dlg.remoteField.text === syncRemote, "sync remote " + dlg.remoteField.text);
            expect(dlg.direction.currentValue === "upload", "sync direction " + dlg.direction.currentValue);
            // A lock takes a password typed for the host out of the open dialog.
            const plain = dlg.binding;
            dlg.binding = JSON.stringify(Object.assign({}, dlg.info, {
                "conn": Object.assign({}, dlg.info.conn, {
                    "password": "typed"
                })
            }));
            dlg.filesPanel.host.shell.vaultHost.passwordsLocked();
            expect(dlg.info.conn.password === undefined && dlg.info.cwd === JSON.parse(plain).cwd, "a typed password stayed in the sync dialog");
            dlg.compare();
        },
        () => {
            const dlg = view.syncDialog;
            if (!dlg || dlg.plan.count === 0)
                return false;
            const rows = [];
            for (let i = 0; i < dlg.plan.count; ++i) {
                const r = dlg.plan.get(i);
                rows.push(r.opLabel + " " + r.rel);
            }
            expect(dlg.plan.count === 1 && dlg.plan.get(0).rel === "l_only.txt" && dlg.plan.get(0).opLabel === "↑ Upload", "sync upload plan " + rows.join("|"));
            expect(dlg.message.text.indexOf("1 file(s) to copy") === 0 && dlg.runnable, "sync upload message " + dlg.message.text);
            lastFinished = null;
            dlg.synchronize();
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.purpose === "sync" && j.upload === true && j.state === "done", "sync upload job " + JSON.stringify(j));
            if (rightSide.files.busy)
                return false;
            if (rowOf(rightSide, "l_only.txt") < 0)
                return false;
            expect(rowOf(leftSide, "l_only.txt") >= 0, "sync upload local source gone");
            transfers.clearFinished();
            lastFinished = null;
            view.syncDialog.close();
        },
        () => view.syncDialog === null,
        () => {
            view.showSide(rightSide);
            rightSide.list.forceActiveFocus();
            if (!rightSide.list.activeFocus)
                return false;
            press(Qt.Key_S, Qt.ControlModifier | Qt.ShiftModifier);
            return true;
        },
        () => {
            const dlg = view.syncDialog;
            if (!dlg || !dlg.visible)
                return false;
            expect(dlg.localField.text === syncLocal && dlg.remoteField.text === syncRemote, "sync download folders " + dlg.localField.text + " / " + dlg.remoteField.text);
            expect(dlg.direction.currentValue === "download", "sync download direction " + dlg.direction.currentValue);
            dlg.compare();
        },
        () => {
            const dlg = view.syncDialog;
            if (!dlg || dlg.plan.count === 0)
                return false;
            const rows = [];
            for (let i = 0; i < dlg.plan.count; ++i) {
                const r = dlg.plan.get(i);
                rows.push(r.opLabel + " " + r.rel);
            }
            expect(dlg.plan.count === 1 && dlg.plan.get(0).rel === "r_only.txt" && dlg.plan.get(0).opLabel === "↓ Download", "sync download plan " + rows.join("|"));
            expect(dlg.message.text.indexOf("1 file(s) to copy") === 0 && dlg.runnable, "sync download message " + dlg.message.text);
            lastFinished = null;
            dlg.synchronize();
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.purpose === "sync" && j.upload === false && j.state === "done", "sync download job " + JSON.stringify(j));
            if (leftSide.files.busy)
                return false;
            if (rowOf(leftSide, "r_only.txt") < 0)
                return false;
            expect(rowOf(rightSide, "r_only.txt") >= 0, "sync download host source gone");
            transfers.clearFinished();
            lastFinished = null;
            view.syncDialog.close();
        },
        () => view.syncDialog === null,
        // The Windows probe must update the registered connection before a queued copy uses it.
        () => {
            leftSide.showHost(JSON.stringify({ label: "Windows", host: "win", user: "u" }), "Windows");
        },
        () => {
            if (leftSide.files.busy || rowOf(leftSide, "one.txt") < 0)
                return false;
            const count = transfers.jobCount;
            leftSide.runCopyAs(rowOf(leftSide, "one.txt"), "new.txt");
            expect(leftSide.messageBox.visible && leftSide.messageBox.text.indexOf("Copying within a Windows host") >= 0, "Windows copy-as error " + leftSide.messageBox.text);
            expect(transfers.jobCount === count, "a Windows host copy was queued");
            leftSide.messageBox.close();
        },
        // F4 on a host file: closing the card now warns, later saves would not be uploaded.
        () => {
            if (rightSide.files.busy)
                return false;
            expect(tab.closeQuestion() === "", "close question before any edit: " + tab.closeQuestion());
            view.showSide(rightSide);
            rightSide.selectRows([rowOf(rightSide, "r_only.txt")]);
            find("commanderF4", view).click();
        },
        () => {
            if (!rightSide.files.editing)
                return false;
            expect(tab.closeQuestion().indexOf("not uploaded") >= 0 && tab.closeQuestion().indexOf("r_only.txt") >= 0, "close question while editing: " + tab.closeQuestion());
            // Quitting the application asks too, also with window.confirm_close off.
            shell.requestQuit();
            expect(!shell.closedForGood && shell.closeBox.visible && shell.closeBox.text.indexOf("not uploaded") >= 0, "quit while editing: " + shell.closeBox.text);
            shell.closeBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            shell.closeBox.close();
            closingId = tab.tabId;
            tab.closeQuestion = null;
            shell.panesArea.closeTab(tab, false);
        },
        () => {
            if (shell.panesArea.tabById(closingId) !== null)
                return false;
            console.info("termigator commander host smoke: done");
            Qt.exit(0);
        }
    ]

    // ---- Collision checks, kept apart from `steps` and run only when the Rust test passes
    // `--commander-collisions` (TERMIGATOR_COMMANDER_COLLISIONS=1). They describe the correct
    // behavior: F5 must ask before overwriting a hidden target or a typed `sub` target.
    readonly property bool collisionRun: Qt.application.arguments.indexOf("--commander-collisions") >= 0
    property var collisionChecks: []
    property int cPhase: 0 // 0 setup, 1 scenarios, 2 cleanup, 3 done
    property int cIdx: 0
    property int cStep: 0
    property int cWaited: 0
    property int cCleanTicks: 0
    property var cResults: []

    Component.onCompleted: {
        if (collisionRun)
            collisionChecks = buildCollisionChecks();
    }

    function collisionFail(reason) {
        const e = new Error(reason);
        e.collision = true;
        throw e;
    }

    function expectCollision(ok, what) {
        if (!ok)
            collisionFail(what);
    }

    function collisionLog(name, ok, reason) {
        console.info("termigator commander collision: " + (ok ? "PASS " : "FAIL ") + name + (ok ? "" : " — " + reason));
        cResults.push({
            "name": name,
            "ok": ok,
            "reason": reason
        });
    }

    function collisionJobStarted() {
        if (lastFinished !== null)
            return true;
        if (leftSide && leftSide.files.busy || rightSide && rightSide.files.busy)
            return true;
        if (transfers) {
            try {
                if (JSON.parse(transfers.jobsJson()).length > 0)
                    return true;
            } catch (e) {
            }
        }
        return false;
    }

    function hostPlaceStep(which, isHost, entry, label, dir) {
        return () => {
            const side = sideOf(which);
            if (!side || side.files.busy)
                return false;
            if (isHost) {
                if (side.localTarget || side.place !== label) {
                    side.showHost(entry, label);
                    return false;
                }
                if (!side.files.hasTarget || side.files.cwd === "")
                    return false;
                if (side.files.cwd !== dir) {
                    side.goTo(dir);
                    return false;
                }
                return side.files.cwd === dir;
            }
            if (!side.localTarget) {
                side.showComputer(dir);
                return false;
            }
            if (!side.files.hasTarget || side.files.cwd === "")
                return false;
            if (side.files.cwd !== dir) {
                side.goTo(dir);
                return false;
            }
            return side.files.cwd === dir;
        };
    }

    // Ctrl+U host <-> host (box at remote, box2 at remoteB): focus the left list, remember both
    // sides and press the key. Waits until the window and keyboard are ready.
    function swapCheckReady() {
        shell.requestActivate();
        if (!shell.active)
            return false;
        view.showSide(leftSide);
        leftSide.list.forceActiveFocus();
        if (!leftSide.list.activeFocus || leftSide.files.busy || rightSide.files.busy)
            return false;
        if (!leftSide.files.hasTarget || !rightSide.files.hasTarget || leftSide.localTarget || rightSide.localTarget)
            return false;
        if (leftSide.files.label !== "box" || rightSide.files.label !== "box2")
            return false;
        if (leftSide.files.cwd !== remote || rightSide.files.cwd !== remoteB)
            return false;
        held.swapBefore = {
            "leftCwd": leftSide.files.cwd,
            "rightCwd": rightSide.files.cwd
        };
        press(Qt.Key_U, Qt.ControlModifier);
        return true;
    }

    // Today's state after Ctrl+U between two hosts: each column shows the other host and
    // folder (label colour included); the left (active) column stays active and focused.
    function swapCheckLanded(expectFn) {
        if (leftSide.files.busy || rightSide.files.busy)
            return false;
        if (leftSide.files.cwd !== held.swapBefore.rightCwd || rightSide.files.cwd !== held.swapBefore.leftCwd)
            return false;
        expectFn(!leftSide.localTarget && !rightSide.localTarget, "a side left the hosts: " + leftSide.localTarget + "/" + rightSide.localTarget);
        expectFn(leftSide.place === "box2" && leftSide.files.label === "box2", "left host after Ctrl+U: " + leftSide.place + " / " + leftSide.files.label);
        expectFn(rightSide.place === "box" && rightSide.files.label === "box", "right host after Ctrl+U: " + rightSide.place + " / " + rightSide.files.label);
        expectFn(leftSide.placeColor === "" && !find("leftPlaceColor", leftSide).visible, "left colour after Ctrl+U: " + leftSide.placeColor);
        expectFn(rightSide.placeColor.toLowerCase() === "#da4453" && find("rightPlaceColor", rightSide).visible, "right colour after Ctrl+U: " + rightSide.placeColor);
        expectFn(leftSide.files.cwd === held.swapBefore.rightCwd, "left folder after Ctrl+U: " + leftSide.files.cwd);
        expectFn(rightSide.files.cwd === held.swapBefore.leftCwd, "right folder after Ctrl+U: " + rightSide.files.cwd);
        expectFn(names(leftSide).includes("relayclashdir") && names(rightSide).includes("relaycopy.txt"), "rows after Ctrl+U: left " + names(leftSide).join(",") + " right " + names(rightSide).join(","));
        expectFn(leftSide.active && !rightSide.active && leftSide.list.activeFocus, "Ctrl+U active/focus: " + leftSide.active + "/" + rightSide.active + "/" + leftSide.list.activeFocus);
        expectFn(view.copyTip === "Copy to the right side" && view.moveTip === "Move to the right side", "Ctrl+U tips: " + view.copyTip + " / " + view.moveTip);
        const status = find("commanderStatus", view);
        expectFn(status !== null && status.text.indexOf(leftSide.files.status) === 0 && status.text.indexOf("box2") >= 0, "Ctrl+U status: " + (status ? status.text : "none"));
        const before = leftSide.currentRow;
        press(Qt.Key_Down);
        expectFn(leftSide.currentRow > before, "Down after Ctrl+U left the cursor at " + before + " (focus " + shell.activeFocusItem + ")");
        return true;
    }

    function hostHiddenStep(leftWant, rightWant) {
        return () => {
            if (!leftSide || !rightSide || leftSide.files.busy || rightSide.files.busy)
                return false;
            if (leftSide.showHidden !== leftWant) {
                leftSide.hiddenButton.toggle();
                return false;
            }
            if (rightSide.showHidden !== rightWant) {
                rightSide.hiddenButton.toggle();
                return false;
            }
            return leftSide.showHidden === leftWant && rightSide.showHidden === rightWant;
        };
    }

    function hostReadyStep(fromWhich, toWhich, item, destHidden, destRowName) {
        return () => {
            const from = sideOf(fromWhich);
            const to = sideOf(toWhich);
            if (!from || !to || from.files.busy || to.files.busy)
                return false;
            if (!from.files.hasTarget || !to.files.hasTarget)
                return false;
            if (from.files.cwd === "" || to.files.cwd === "")
                return false;
            if (rowOf(from, item) < 0)
                return false;
            if (destHidden) {
                expectCollision(!to.showHidden, "destination hidden files are still shown");
                if (rowOf(to, ".x") >= 0)
                    return false;
            }
            if (destRowName !== "" && rowOf(to, destRowName) < 0)
                return false;
            return true;
        };
    }

    function hostStartCopy(fromWhich, item, move) {
        return () => {
            const from = sideOf(fromWhich);
            if (!from || leftSide.files.busy || rightSide.files.busy)
                return false;
            if (view.transferDialog.visible || rowOf(from, item) < 0)
                return false;
            view.showSide(from);
            from.selectRows([rowOf(from, item)]);
            lastFinished = null;
            transfers.clearFinished();
            held.qWait = 0;
            if (move)
                view.moveSelected();
            else
                view.copySelected();
            return true;
        };
    }

    function hostAcceptDialog(expectedPathFn, subPath) {
        return () => {
            const dlg = view.transferDialog;
            if (!dlg.visible)
                return false;
            const expected = expectedPathFn();
            expectCollision(dlg.pathField.text === expected, "dialog path " + dlg.pathField.text + " vs " + expected);
            if (subPath !== "") {
                dlg.pathField.text = subPath;
                dlg.maskField.text = "*";
            }
            dlg.accept();
        };
    }

    function hostAsk(fromWhich, item, destPathFn, answer) {
        return () => {
            const from = sideOf(fromWhich);
            const box = from.askBox;
            if (!box.visible) {
                if (from.messageBox.visible)
                    collisionFail("message instead of clash question: " + from.messageBox.text);
                if (collisionJobStarted())
                    collisionFail("no clash question; transfer started or queued");
                if (++held.qWait >= 8)
                    collisionFail("no clash question appeared");
                return false;
            }
            const destPath = destPathFn();
            expectCollision(box.buttons === (MessageDialog.Yes | MessageDialog.No | MessageDialog.Cancel), "clash buttons");
            expectCollision(box.text.indexOf("1 item(s) already exist in ") === 0 && box.text.indexOf(item) > 0 && box.text.indexOf(destPath) > 0 && box.text.indexOf("Overwrite them, or skip them?") > 0, "clash question " + box.text);
            if (answer === "cancel") {
                box.buttonClicked(MessageDialog.Cancel, MessageDialog.RejectRole);
                box.close();
            } else if (answer === "skip") {
                box.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
                box.close();
            } else {
                box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
                // On a move the Yes callback opens the move confirmation in the same askBox.
                if (box.visible && box.buttons === (MessageDialog.Yes | MessageDialog.No | MessageDialog.Cancel))
                    box.close();
            }
        };
    }

    // The move confirmation that follows the clash question on a move (Overwrite).
    function hostConfirmMove(fromWhich, destPathFn) {
        return () => {
            const from = sideOf(fromWhich);
            const box = from.askBox;
            if (!box.visible)
                return false;
            expectCollision(box.buttons === (MessageDialog.Yes | MessageDialog.No), "move buttons");
            const destPath = destPathFn();
            expectCollision(box.text.indexOf("Move 1 item(s) to ") === 0 && box.text.indexOf(destPath) > 0 && box.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "move question " + box.text);
            box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            box.close();
        };
    }

    function hostNoJob() {
        return () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            let jobs = [];
            try {
                jobs = JSON.parse(transfers.jobsJson());
            } catch (e) {
            }
            expectCollision(lastFinished === null && jobs.length === 0, "cancel/skip queued a job: " + transfers.jobsJson());
            transfers.clearFinished();
        };
    }

    // The merged folder: keep.txt and same.txt stay, new.txt only after Overwrite, no cdir inside.
    function hostFolderState(toWhich, dstPath, expectNew) {
        return () => {
            const side = sideOf(toWhich);
            if (!side || side.files.busy)
                return false;
            const dir = dstPath() + "/cdir";
            if (side.files.cwd !== dir) {
                side.goTo(dir);
                return false;
            }
            if (side.files.busy || side.files.cwd !== dir)
                return false;
            const n = names(side);
            expectCollision(n.includes("keep.txt") && n.includes("same.txt"), "folder target rows " + n.join(","));
            expectCollision(n.includes("new.txt") === expectNew, "new.txt " + (expectNew ? "missing" : "present after Skip/Cancel") + ": " + n.join(","));
            expectCollision(!n.includes("cdir"), "nested cdir: " + n.join(","));
            return true;
        };
    }

    function hostQueueDone(owner, upload, moving) {
        return () => {
            const j = doneJob();
            if (!j)
                return false;
            expectCollision(j.owner === owner && j.upload === upload && j.moving === moving && j.state === "done", "copy job " + JSON.stringify(j));
            transfers.clearFinished();
            lastFinished = null;
        };
    }

    function hostRelayDone(moving) {
        return () => {
            const j = doneJob();
            if (!j)
                return false;
            expectCollision(j.owner === "left" && j.relay === true && j.moving === moving && j.state === "done", "relay job " + JSON.stringify(j));
            transfers.clearFinished();
            lastFinished = null;
        };
    }

    function hostSameDone(moving) {
        return () => {
            const j = doneJob();
            if (!j || leftSide.files.busy || rightSide.files.busy)
                return false;
            expectCollision(j.owner === "left" && j.onHost === (moving ? "move" : "copy") && j.state === "done", "host job " + JSON.stringify(j));
            transfers.clearFinished();
            lastFinished = null;
        };
    }

    function collisionCleanup() {
        if (leftSide) {
            if (leftSide.askBox.visible)
                leftSide.askBox.close();
            if (leftSide.messageBox.visible)
                leftSide.messageBox.close();
        }
        if (rightSide) {
            if (rightSide.askBox.visible)
                rightSide.askBox.close();
            if (rightSide.messageBox.visible)
                rightSide.messageBox.close();
        }
        if (view && view.transferDialog && view.transferDialog.visible)
            view.transferDialog.close();
    }

    function collisionFinish() {
        const failed = cResults.filter(r => !r.ok).length;
        console.info("termigator commander collision: summary PASS=" + (cResults.length - failed) + " FAIL=" + failed);
        console.info("termigator commander collision: done");
        cPhase = 3;
        Qt.exit(failed === 0 ? 0 : 1);
    }

    function collisionSetupSteps() {
        return [
            () => {
                if (shell.openCommanderTab === null)
                    return false;
                const act = shell.shellActions.actions["file.new_commander_tab"];
                if (!act || !act.enabled)
                    collisionFail("file.new_commander_tab missing or disabled");
                act.trigger();
            },
            () => {
                view = find("commanderView", shell.contentItem);
                if (!view)
                    return false;
                leftSide = find("commanderLeft", view);
                rightSide = find("commanderRight", view);
                if (!leftSide || !rightSide)
                    return false;
                tab = shell.panesArea ? shell.panesArea.activeTab : null;
                if (!tab)
                    return false;
                transfers = tab.session ? tab.session.transfers : null;
                expectCollision(transfers !== null, "session");
            }
        ];
    }

    function buildCollisionChecks() {
        const leftRoot = stem + "left";
        const routes = [
            {
                "key": "upload",
                "from": "left",
                "to": "right",
                "itemA": ".x",
                "itemB": "b_up.txt",
                "srcRoot": leftRoot,
                "destRoot": remote,
                "prefix": "ch_up",
                "placeFrom": dir => hostPlaceStep("left", false, "", "", dir),
                "placeTo": dir => hostPlaceStep("right", true, entryJson, "box", dir),
                "done": moving => hostQueueDone("right", true, moving)
            },
            {
                "key": "download",
                "from": "right",
                "to": "left",
                "itemA": ".x",
                "itemB": "b_down.txt",
                "srcRoot": remote,
                "destRoot": leftRoot,
                "prefix": "ch_down",
                "placeFrom": dir => hostPlaceStep("right", true, entryJson, "box", dir),
                "placeTo": dir => hostPlaceStep("left", false, "", "", dir),
                "done": moving => hostQueueDone("right", false, moving)
            },
            {
                "key": "relay",
                "from": "left",
                "to": "right",
                "itemA": ".x",
                "itemB": "b_relay.txt",
                "srcRoot": remote,
                "destRoot": remoteB,
                "prefix": "ch_relay",
                "placeFrom": dir => hostPlaceStep("left", true, entryJson, "box", dir),
                "placeTo": dir => hostPlaceStep("right", true, entryJsonB, "box2", dir),
                "done": moving => hostRelayDone(moving)
            },
            {
                "key": "same",
                "from": "left",
                "to": "right",
                "itemA": ".x",
                "itemB": "b_same.txt",
                "srcRoot": remote,
                "destRoot": remote,
                "prefix": "ch_same",
                "placeFrom": dir => hostPlaceStep("left", true, entryJson, "box", dir),
                "placeTo": dir => hostPlaceStep("right", true, entryJson, "box", dir),
                "done": moving => hostSameDone(moving)
            }
        ];
        const checks = [];
        for (const route of routes) {
            for (const [ans, suffix] of [["Cancel", "cancel"], ["Skip", "skip"], ["Overwrite", "over"]]) {
                const destDir = route.destRoot + "/" + route.prefix + "_a_" + suffix;
                const destPath = () => destDir;
                const steps = [
                    route.placeFrom(route.srcRoot + "/" + route.prefix + "_src"),
                    route.placeTo(destDir),
                    hostHiddenStep(route.from === "left", route.from === "right"),
                    hostReadyStep(route.from, route.to, route.itemA, true, ""),
                    hostStartCopy(route.from, route.itemA),
                    hostAcceptDialog(destPath, ""),
                    hostAsk(route.from, route.itemA, destPath, ans.toLowerCase())
                ];
                if (ans === "Overwrite")
                    steps.push(route.done(false));
                else
                    steps.push(hostNoJob());
                checks.push({
                    "name": route.key + "/A hidden " + ans,
                    "steps": steps
                });
            }
            const bDir = route.destRoot + "/" + route.prefix + "_b_dst";
            const bDest = () => bDir;
            const bSub = () => bDir + "/sub";
            checks.push({
                "name": route.key + "/B typed sub Skip",
                "steps": [
                    route.placeFrom(route.srcRoot + "/" + route.prefix + "_src"),
                    route.placeTo(bDir),
                    hostHiddenStep(true, true),
                    hostReadyStep(route.from, route.to, route.itemB, false, "sub"),
                    hostStartCopy(route.from, route.itemB),
                    hostAcceptDialog(bDest, "sub"),
                    hostAsk(route.from, route.itemB, bSub, "skip"),
                    hostNoJob()
                ]
            });
            for (const [ans, suffix] of [["Cancel", "cancel"], ["Skip", "skip"], ["Overwrite", "over"]]) {
                const srcDir = route.srcRoot + "/" + route.prefix + "_c_" + suffix + "_src";
                const dstDir = route.destRoot + "/" + route.prefix + "_c_" + suffix + "_dst";
                const dstPath = () => dstDir;
                const steps = [
                    route.placeFrom(srcDir),
                    route.placeTo(dstDir),
                    hostReadyStep(route.from, route.to, "cdir", false, "cdir"),
                    hostStartCopy(route.from, "cdir"),
                    hostAcceptDialog(dstPath, ""),
                    hostAsk(route.from, "cdir", dstPath, ans.toLowerCase())
                ];
                if (ans === "Overwrite") {
                    steps.push(route.done(false));
                    steps.push(hostFolderState(route.to, dstPath, true));
                } else {
                    steps.push(hostNoJob());
                    steps.push(hostFolderState(route.to, dstPath, false));
                }
                checks.push({
                    "name": route.key + "/C folder " + ans,
                    "steps": steps
                });
            }
            for (const [ans, suffix] of [["Cancel", "move_cancel"], ["Skip", "move_skip"], ["Overwrite", "move_over"]]) {
                const srcDir = route.srcRoot + "/" + route.prefix + "_c_" + suffix + "_src";
                const dstDir = route.destRoot + "/" + route.prefix + "_c_" + suffix + "_dst";
                const dstPath = () => dstDir;
                const steps = [
                    route.placeFrom(srcDir),
                    route.placeTo(dstDir),
                    hostReadyStep(route.from, route.to, "cdir", false, "cdir"),
                    hostStartCopy(route.from, "cdir", true),
                    hostAcceptDialog(dstPath, ""),
                    hostAsk(route.from, "cdir", dstPath, ans.toLowerCase())
                ];
                if (ans === "Overwrite") {
                    // A move asks for confirmation after the clash question.
                    steps.push(hostConfirmMove(route.from, dstPath));
                    steps.push(route.done(true));
                    steps.push(hostFolderState(route.to, dstPath, true));
                } else {
                    steps.push(hostNoJob());
                    steps.push(hostFolderState(route.to, dstPath, false));
                }
                checks.push({
                    "name": route.key + "/C move folder " + ans,
                    "steps": steps
                });
            }
        }
        checks.push({
            "name": "hosts/Ctrl+U swap",
            "steps": [
                hostPlaceStep("left", true, entryJson, "box", remote),
                hostPlaceStep("right", true, entryJsonB, "box2", remoteB),
                () => swapCheckReady(),
                () => swapCheckLanded(expectCollision)
            ]
        });
        return checks;
    }

    function collisionTick() {
        if (cPhase === 0) {
            const setup = collisionSetupSteps();
            if (cIdx >= setup.length) {
                cPhase = 1;
                cIdx = 0;
                cStep = 0;
                cWaited = 0;
                return;
            }
            let done;
            try {
                done = setup[cIdx]();
            } catch (e) {
                console.error("termigator commander collision: setup failed: " + (e && e.message ? e.message : e));
                cPhase = 3;
                Qt.exit(1);
                return;
            }
            if (done === false) {
                if (++cWaited >= 120) {
                    console.error("termigator commander collision: setup timed out");
                    cPhase = 3;
                    Qt.exit(1);
                }
                return;
            }
            cWaited = 0;
            ++cIdx;
            return;
        }
        if (cPhase === 1) {
            if (cIdx >= collisionChecks.length) {
                collisionFinish();
                return;
            }
            const sc = collisionChecks[cIdx];
            let done;
            try {
                done = sc.steps[cStep]();
            } catch (e) {
                collisionLog(sc.name, false, String(e && e.message ? e.message : e));
                ++cIdx;
                cStep = 0;
                cWaited = 0;
                cCleanTicks = 0;
                cPhase = 2;
                return;
            }
            if (done === false) {
                if (++cWaited >= 100) {
                    collisionLog(sc.name, false, "timed out at step " + cStep);
                    ++cIdx;
                    cStep = 0;
                    cWaited = 0;
                    cCleanTicks = 0;
                    cPhase = 2;
                }
                return;
            }
            cWaited = 0;
            ++cStep;
            if (cStep >= sc.steps.length) {
                collisionLog(sc.name, true, "");
                ++cIdx;
                cStep = 0;
                cCleanTicks = 0;
                cPhase = 2;
            }
            return;
        }
        collisionCleanup();
        if (cIdx >= collisionChecks.length) {
            collisionFinish();
            return;
        }
        const busy = (leftSide && leftSide.files.busy) || (rightSide && rightSide.files.busy);
        let active = false;
        if (transfers) {
            try {
                active = JSON.parse(transfers.jobsJson()).some(j => j.state === "queued" || j.state === "running");
            } catch (e) {
            }
        }
        if (busy || active) {
            if (++cCleanTicks >= 140) {
                console.error("termigator commander collision: cleanup timed out");
                cPhase = 3;
                Qt.exit(1);
            }
            return;
        }
        if (++cCleanTicks < 2)
            return;
        if (transfers)
            transfers.clearFinished();
        lastFinished = null;
        cCleanTicks = 0;
        cPhase = 1;
        cStep = 0;
        cWaited = 0;
    }

    Timer {
        interval: 150
        repeat: true
        running: check.collisionRun && check.cPhase < 3
        onTriggered: check.collisionTick()
    }

    Timer {
        interval: 150
        repeat: true
        running: !check.collisionRun && check.step < check.steps.length
        onTriggered: {
            let done;
            try {
                done = check.steps[check.step]();
            } catch (e) {
                check.fail(e);
                return;
            }
            if (done === false && ++check.waited < 140)
                return;
            if (done === false) {
                check.fail("timed out: left busy=" + leftSide.files.busy + " cwd=" + leftSide.files.cwd + " status=" + leftSide.files.status + " msg=" + leftSide.messageBox.visible + ":" + leftSide.messageBox.text + " hostmsg=" + leftSide.host.messageBox.visible + ":" + leftSide.host.messageBox.text + " ask=" + leftSide.askBox.visible + " | right busy=" + rightSide.files.busy + " hasTarget=" + rightSide.files.hasTarget + " cwd=" + rightSide.files.cwd + " status=" + rightSide.files.status + " | jobs=" + (transfers ? transfers.jobsJson() : "none") + " last=" + JSON.stringify(lastFinished));
                return;
            }
            check.waited = 0;
            ++check.step;
        }
    }
}
