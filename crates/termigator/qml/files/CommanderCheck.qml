import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import Termigator
import Termigator.Terminal.Probe

// Offscreen check of the Commander card (tests/commander_smoke.rs): `launch.files_local_dir`
// and `HOME` are the test's folders (left: sub/, left.txt, copy.txt, copydir/, move.txt, …;
// home: sub/, right.txt, skip.txt, over.txt). The check opens the card by the File menu action,
// waits for both listings, enters a folder through activate, goes up, checks the active status
// line and the copy / move flows (file, folder, move, clash Skip and Overwrite, right-side owner)
// and closes the tab. Quits with 0 (1 after a failed expectation). A step returning false is
// retried.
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
    property string searchNormalColor: ""
    property string searchDir: ""

    PreferencesController {
        id: prefs
    }

    function fail(reason) {
        console.error("termigator commander smoke: FAILED at step " + step + ": " + reason);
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

    function press(key, modifiers, text) {
        Probe.key(shell, key, modifiers || Qt.NoModifier, text || "");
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

    function hasText(item, text) {
        if (!item)
            return false;
        if (item.text === text)
            return true;
        for (const c of item.children) {
            if (hasText(c, text))
                return true;
        }
        return false;
    }

    function doneJob() {
        if (!lastFinished)
            return null;
        if (lastFinished.state !== "done" && lastFinished.state !== "failed" && lastFinished.state !== "cancelled")
            return null;
        return lastFinished;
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

    property var shellTab: null
    readonly property var steps: [
        // The menu action is live and opens the Commander tab.
        () => {
            if (shell.openCommanderTab === null)
                return false;
            const act = shell.shellActions.actions["file.new_commander_tab"];
            if (!act || !act.enabled)
                fail("file.new_commander_tab missing or disabled");
            // The toolbar's button opens it, next to Files.
            const button = find("tb_file.new_commander_tab", shell.header);
            expect(button !== null && button.visible && button.action === act, "no Commander button on the toolbar");
            button.action.trigger(); // clicked() alone does not reach the action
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
            expect(tab.title === "Commander" && tab.embedded === false && tab.conn === null, "tab " + tab.title + " / " + tab.embedded + " / " + tab.conn);
            expect(tab.session && transfers && tab.session.key !== "", "session");
            expect(leftSide.files.transfersId === rightSide.files.transfersId && leftSide.files.transfersId === tab.session.key, "shared queue " + leftSide.files.transfersId + " / " + rightSide.files.transfersId);
            expect(leftSide.files.transfersOwner === "left" && rightSide.files.transfersOwner === "right", "owners " + leftSide.files.transfersOwner + " / " + rightSide.files.transfersOwner);
            expect(tab.closeQuestion() === "", "close question");
            expect(leftSide.active && !rightSide.active, "left side active at start");
            expect(find("commanderF2", view) !== null && find("commanderF7", view) !== null && find("commanderF8", view) !== null, "F-key buttons");
            expect(find("commanderCopy", view).text === "F5 Copy" && find("commanderMove", view).text === "F6 Move", "buttons " + find("commanderCopy", view).text);
            expect(view.copyTip === "Copy to the right side" && view.moveTip === "Move to the right side", "tips " + view.copyTip + " / " + view.moveTip);
        },
        // Both sides list their folders.
        () => {
            if (!leftSide.files.hasTarget || !rightSide.files.hasTarget || leftSide.files.busy || rightSide.files.busy)
                return false;
            const l = names(leftSide), r = names(rightSide);
            expect(l.includes("sub") && l.includes("left.txt"), "left rows " + l.join(","));
            expect(r.includes("sub") && r.includes("right.txt"), "right rows " + r.join(","));
            held.rightHome = rightSide.files.cwd;
            expect(leftSide.place === "This computer" && rightSide.place === "This computer", "places " + leftSide.place + " / " + rightSide.place);
            expect(leftSide.rowInfo(0).kind === "up" && rightSide.rowInfo(0).kind === "up", "no \"..\" row on this computer: " + leftSide.rowInfo(0).kind + " / " + rightSide.rowInfo(0).kind);
            const status = find("commanderStatus", view);
            expect(status !== null && status.text.indexOf(leftSide.files.status) === 0 && status.text.indexOf("This computer") >= 0, "status " + (status ? status.text : "none") + " vs " + leftSide.files.status);
            leftSide.list.forceActiveFocus();
        },
        () => {
            rightSide.list.forceActiveFocus();
            press(Qt.Key_Home);
            leftSide.list.forceActiveFocus();
            leftSide.list.positionViewAtIndex(rowOf(leftSide, "copy.txt") + 1, ListView.Contain);
        },
        () => {
            const row = rowOf(leftSide, "copy.txt");
            const marked = leftSide.list.itemAtIndex(row);
            const inactive = rightSide.list.itemAtIndex(rightSide.currentRow);
            if (!marked || !inactive)
                return false;
            held.selectionInk = String(marked.textColor);
            held.selectionFill = String(marked.color);
            const before = leftSide.files.status;
            leftSide.files.status = "Cannot read a file";
            leftSide.selectRows([row]);
            const status = find("commanderStatus", view).text;
            expect(status.startsWith("Cannot read a file · 1 selected, 9 B"), "single selection: " + status);
            leftSide.files.status = before;
            expect(marked.border.width === 1 && String(marked.border.color) === held.selectionInk,
                "cursor on a selection: width " + marked.border.width + ", color " + marked.border.color + " vs " + held.selectionInk);
            press(Qt.Key_Down);
        },
        () => {
            const marked = leftSide.list.itemAtIndex(rowOf(leftSide, "copy.txt"));
            const label = find("commanderRowName", marked);
            const inactive = rightSide.list.itemAtIndex(rightSide.currentRow);
            const cursor = leftSide.list.itemAtIndex(leftSide.currentRow);
            expect(marked !== cursor && marked.border.width === 0 && String(marked.color) === held.selectionFill,
                "selection fill or frame changed: " + marked.color + " vs " + held.selectionFill + ", border " + marked.border.width);
            expect(label.font.bold && String(label.color) !== held.selectionInk && String(marked.metadataColor) === String(label.color),
                "selection ink: " + label.color + " vs " + held.selectionInk + ", metadata " + marked.metadataColor + ", bold " + label.font.bold);
            expect(cursor && cursor.border.width === 1 && String(cursor.border.color) === String(cursor.textColor)
                && String(cursor.border.color) !== String(label.color), "cursor should be a neutral frame");
            expect(inactive.border.width === 1 && String(inactive.border.color) === String(Qt.alpha(inactive.textColor, 0.4)), "inactive cursor should keep a faint frame");
            leftSide.selectRows([]);
        },
        // The check of existing names refuses once either side changed its host: while the names
        // are read, or later, while a question is open.
        () => {
            const said = [];
            const side = host => ({
                    host: host,
                    localTarget: false,
                    files: { cwd: "/d", bindingJson: function () {
                            return JSON.stringify({ machine: this.owner.host });
                        } },
                    inform: t => said.push(t)
                });
            const from = side("a"), to = side("b");
            from.files.owner = from;
            to.files.owner = to;
            const lister = {
                namesListed: { connect: h => lister.answer = h, disconnect: () => {} },
                listNames: req => lister.req = req
            };
            let still = null;
            const ask = () => view.withExisting(lister, from, to, "/d", (names, unchanged) => still = unchanged);
            ask();
            lister.answer(lister.req, '{"names":[]}');
            expect(still !== null && still() && said.length === 0, "unchanged sides: " + said.join("|"));
            from.host = "c";
            expect(!still() && said.length === 1, "the source changed after the check: " + said.join("|"));
            still = null;
            ask();
            from.host = "a";
            lister.answer(lister.req, '{"names":[]}');
            expect(still === null && said.length === 2, "the source changed during the check: " + said.join("|"));
            // A folder that ignores letter case: `A.txt` is there as `a.txt`; `b` and `B` are one.
            from.host = "c";
            let there = null;
            view.withExisting(lister, from, to, "/d", names => there = names);
            lister.answer(lister.req, '{"names":[{"name":"a.txt","isDir":false},{"name":"l","isDir":false,"isLink":true}],"ignoreCase":true}');
            const found = view.collisionsOf(["A.txt", "b"], there, () => false, false);
            expect(found.collisions.join() === "A.txt" && found.refusal === "", "folded clash " + JSON.stringify(found));
            expect(view.collisionsOf(["l"], there, () => false, false).refusal !== "", "a link in the way");
            expect(view.collisionsOf(["b", "B"], there, () => false, false).refusal !== "", "two names of one file");
            expect(view.collisionsOf(["b", "B"], new Map(), () => false, false).refusal === "", "two files where case counts");
            expect(view.collisionsOf(["b", "B"], new Map(), () => false, true).refusal !== "", "a move of two names of one file");
        },
        // Column widths are shared between the two Commander columns.
        () => {
            const before = leftSide.widthFor("size");
            leftSide.setWidth("size", before + 30);
            leftSide.saveWidths();
            expect(leftSide.widthFor("size") === before + 30, "left size width " + leftSide.widthFor("size"));
            expect(rightSide.widthFor("size") === before + 30, "right size width " + rightSide.widthFor("size") + " vs " + (before + 30));
            rightSide.resetWidths();
            expect(rightSide.widthFor("size") === before && leftSide.widthFor("size") === before, "right reset did not reach left: " + leftSide.widthFor("size"));
        },
        // Space on the "sub" folder selects it and computes its size in the background; the
        // result appears in the row's Size cell and counts in the selected size in the status.
        () => {
            if (leftSide.files.busy)
                return false;
            if (!leftSide.list.activeFocus) {
                leftSide.list.forceActiveFocus();
                return false;
            }
            const target = rowOf(leftSide, "sub");
            if (target < 0)
                return false;
            if (!held.spaceFolder) {
                leftSide.selectRows([]);
                press(Qt.Key_Home);
                for (let i = 0; i < leftSide.model && leftSide.rowInfo(leftSide.currentRow).name !== "sub"; ++i)
                    press(Qt.Key_Down);
                expect(leftSide.currentRow === target, "cursor not on sub: " + leftSide.currentRow + " vs " + target);
                press(Qt.Key_Space);
                expect(leftSide.selection.length === 1 && leftSide.selection[0] === target, "Space on folder did not select: " + JSON.stringify(leftSide.selection));
                held.spaceFolder = true;
                return false;
            }
            const info = leftSide.rowInfo(target);
            if (!held.spaceSelected) {
                if (!(info.size > 0) || !hasText(leftSide.list.itemAtIndex(target), info.sizeText))
                    return false;
                expect(info.isDir && info.size === 5 && info.sizeText === "5 B", "folder size in row: " + JSON.stringify(info));
                leftSide.selectRows([target, rowOf(leftSide, "left.txt")]);
                held.spaceSelected = true;
                return false;
            }
            const status = find("commanderStatus", view);
            if (!status || status.text.indexOf("2 selected, 9 B") !== 0)
                return false;
            press(Qt.Key_Escape);
            expect(leftSide.selection.length === 0, "Space folder selection left: " + JSON.stringify(leftSide.selection));
            leftSide.selectRows([target]);
            find("commanderF3", view).click();
        },
        // Entering the subfolder through activate.
        () => {
            if (leftSide.files.busy || !leftSide.files.cwd.replace(/\\/g, "/").endsWith("/sub"))
                return false;
            expect(names(leftSide).includes("inner.txt"), "sub rows " + names(leftSide).join(","));
            leftSide.activate(0); // the ".." row
        },
        // Going up, then copying a file left -> right.
        () => {
            if (leftSide.files.busy || !leftSide.files.cwd.replace(/\\/g, "/").endsWith("/left"))
                return false;
            expect(rowOf(leftSide, "sub") >= 0, "up rows " + names(leftSide).join(","));
            leftSide.selectRows([rowOf(leftSide, "copy.txt")]);
            lastFinished = null;
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open");
        },
        // File copy finished: original stays, copy appears on the right, owner is left.
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "copy" && j.state === "done", "copy job " + JSON.stringify(j));
            if (rowOf(rightSide, "copy.txt") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            expect(rowOf(leftSide, "copy.txt") >= 0, "file original gone");
            transfers.clearFinished();
            lastFinished = null;
        },
        // Copy a folder left -> right.
        () => {
            leftSide.selectRows([rowOf(leftSide, "copydir")]);
            lastFinished = null;
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open");
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "copy" && j.state === "done", "folder copy job " + JSON.stringify(j));
            if (rowOf(rightSide, "copydir") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            expect(rowOf(leftSide, "copydir") >= 0, "folder original gone");
            transfers.clearFinished();
            lastFinished = null;
        },
        // Move a file left -> right: the confirmation comes first.
        () => {
            leftSide.selectRows([rowOf(leftSide, "move.txt")]);
            lastFinished = null;
            find("commanderMove", view).click();
            expect(view.transferDialog.visible, "move dialog did not open");
        },
        () => {
            const dlg = view.transferDialog;
            if (!dlg.maskField.visible)
                return false;
            dlg.maskField.forceActiveFocus();
            if (!dlg.maskField.activeFocus)
                return false;
            press(Qt.Key_Return, Qt.NoModifier, "\r");
        },
        () => {
            if (!leftSide.askBox.visible)
                return false;
            expect(leftSide.askBox.text.indexOf("Move 1 item(s) to ") === 0 && leftSide.askBox.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "move question " + leftSide.askBox.text);
            expect(leftSide.askBox.buttons === (MessageDialog.Yes | MessageDialog.No), "move buttons");
            leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            leftSide.askBox.close();
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "move" && j.state === "done", "move job " + JSON.stringify(j));
            if (rightSide.files.busy || rowOf(rightSide, "move.txt") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            if (rowOf(leftSide, "move.txt") >= 0)
                return false;
            transfers.clearFinished();
            lastFinished = null;
        },
        // A clash on this computer: answer Skip (nothing overwritten).
        () => {
            leftSide.selectRows([rowOf(leftSide, "skip.txt")]);
            lastFinished = null;
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open");
        },
        () => {
            if (!leftSide.askBox.visible)
                return false;
            expect(leftSide.askBox.buttons === (MessageDialog.Yes | MessageDialog.No | MessageDialog.Cancel), "clash buttons");
            expect(leftSide.askBox.text.indexOf("1 item(s) already exist in ") === 0 && leftSide.askBox.text.indexOf("skip.txt") > 0, "clash question " + leftSide.askBox.text);
            leftSide.askBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            leftSide.askBox.close();
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "copy" && j.state === "done", "skip job " + JSON.stringify(j));
            expect(rowOf(rightSide, "skip.txt") >= 0, "skip target gone");
            transfers.clearFinished();
            lastFinished = null;
        },
        // Another clash: answer Overwrite.
        () => {
            leftSide.selectRows([rowOf(leftSide, "over.txt")]);
            lastFinished = null;
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open");
        },
        () => {
            if (!leftSide.askBox.visible)
                return false;
            expect(leftSide.askBox.text.indexOf("over.txt") > 0, "overwrite question " + leftSide.askBox.text);
            leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            leftSide.askBox.close();
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "copy" && j.state === "done", "overwrite job " + JSON.stringify(j));
            expect(rowOf(rightSide, "over.txt") >= 0, "overwrite target gone");
            transfers.clearFinished();
            lastFinished = null;
        },
        // Right side active: the arrow turns left and its copy job belongs to the right side.
        () => {
            view.showSide(rightSide);
            expect(rightSide.active && !leftSide.active, "right side active");
            expect(find("commanderCopy", view).text === "F5 Copy" && find("commanderMove", view).text === "F6 Move", "buttons " + find("commanderCopy", view).text);
            expect(view.copyTip === "Copy to the left side" && view.moveTip === "Move to the left side", "tips " + view.copyTip + " / " + view.moveTip);
            rightSide.selectRows([rowOf(rightSide, "right.txt")]);
            lastFinished = null;
            view.copySelected();
            expect(acceptTransferDialog(), "copy dialog did not open");
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "right" && j.onComputer === "copy" && j.state === "done", "right job " + JSON.stringify(j));
            if (leftSide.files.busy || rowOf(leftSide, "right.txt") < 0) {
                if (!leftSide.files.busy)
                    leftSide.files.refresh();
                return false;
            }
            expect(rowOf(rightSide, "right.txt") >= 0, "right original gone");
            transfers.clearFinished();
            lastFinished = null;
        },
        // The place button opens the picker; "This computer" keeps this machine and has no
        // host label colour bar.
        () => {
            expect(find("leftPlace", leftSide) !== null && find("leftPlace", leftSide).text === "This computer", "left place button");
            expect(find("rightPlace", rightSide) !== null && find("rightPlace", rightSide).text === "This computer", "right place button");
            expect(leftSide.placeColor === "" && !find("leftPlaceColor", leftSide).visible, "left colour bar");
            expect(rightSide.placeColor === "" && !find("rightPlaceColor", rightSide).visible, "right colour bar");
            find("leftPlace", leftSide).forceActiveFocus();
            find("leftPlace", leftSide).click();
            expect(leftSide.placePicker.visible, "picker did not open");
            leftSide.placePicker.text = "This computer";
            leftSide.placePicker.accept();
            expect(leftSide.localTarget && leftSide.place === "This computer", "picker computer " + leftSide.place);
        },
        // Keyboard: the pane's focusCurrent() (tab switch, window activation) puts the focus on the
        // active side's list, and Tab switches the active side and its list's focus both ways.
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            view.showSide(leftSide);
            // Somewhere else first (the pane itself), as after another tab or the window had it.
            shell.panesArea.viewOf(tab).forceActiveFocus();
            shell.panesArea.viewOf(tab).focusCurrent();
            expect(leftSide.list.activeFocus, "focusCurrent did not reach the Commander list: " + shell.activeFocusItem);
            return leftSide.list.activeFocus;
        },
        () => {
            press(Qt.Key_Tab);
            expect(rightSide.active && rightSide.list.activeFocus && !leftSide.active, "Tab did not switch to the right side: focus " + shell.activeFocusItem);
            press(Qt.Key_Tab);
            expect(leftSide.active && leftSide.list.activeFocus && !rightSide.active, "Tab did not switch back to the left side");
        },
        // F5 on the left list copies the selected file to the right side.
        () => {
            leftSide.selectRows([rowOf(leftSide, "keycopy.txt")]);
            lastFinished = null;
            press(Qt.Key_F5);
            expect(view.transferDialog.visible && view.transferDialog.title === "Copy", "F5 dialog " + view.transferDialog.title);
            expect(acceptTransferDialog(), "keyboard copy dialog did not open");
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "copy" && j.state === "done", "keyboard copy job " + JSON.stringify(j));
            if (rightSide.files.busy || rowOf(rightSide, "keycopy.txt") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            expect(rowOf(leftSide, "keycopy.txt") >= 0, "keyboard copy source gone");
            transfers.clearFinished();
            lastFinished = null;
        },
        // F6 moves the selected file after the confirmation.
        () => {
            leftSide.list.forceActiveFocus();
            leftSide.selectRows([rowOf(leftSide, "keymove.txt")]);
            lastFinished = null;
            press(Qt.Key_F6);
            expect(view.transferDialog.visible && view.transferDialog.title === "Move", "F6 dialog " + view.transferDialog.title);
            expect(acceptTransferDialog(), "keyboard move dialog did not open");
        },
        () => {
            if (!leftSide.askBox.visible)
                return false;
            expect(leftSide.askBox.text.indexOf("Move 1 item(s) to ") === 0, "F6 move question " + leftSide.askBox.text);
            leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            leftSide.askBox.close();
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "move" && j.state === "done", "F6 move job " + JSON.stringify(j));
            if (rightSide.files.busy || rowOf(rightSide, "keymove.txt") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            if (rowOf(leftSide, "keymove.txt") >= 0)
                return false;
            transfers.clearFinished();
            lastFinished = null;
        },
        // The context menu shows the keys that really work in a Commander: F7 and Ctrl+R, not
        // the Files keys (Ctrl+N, F5 — F5 is Copy here).
        () => {
            const keysOf = text => {
                const e = leftSide.menuEntries(-1).find(x => x !== "-" && x.text === text);
                return e ? e.keys : "";
            };
            expect(keysOf(qsTr("New folder…")) === "F7", "menu: New folder shows F7, got " + keysOf(qsTr("New folder…")));
            expect(keysOf(qsTr("Refresh")) === "Ctrl+R", "menu: Refresh shows Ctrl+R, got " + keysOf(qsTr("Refresh")));
            return true;
        },
        // F7 asks for the folder name and lists the new folder.
        () => {
            leftSide.list.forceActiveFocus();
            press(Qt.Key_F7);
        },
        () => {
            if (!leftSide.prompt.visible)
                return false;
            expect(leftSide.prompt.title === "New local folder", "F7 prompt " + leftSide.prompt.title);
            leftSide.prompt.field.text = "keynewdir";
            leftSide.prompt.accept();
        },
        () => {
            if (leftSide.prompt.visible || rowOf(leftSide, "keynewdir") < 0)
                return false;
        },
        // F8 asks before deleting; Yes removes the file.
        () => {
            leftSide.list.forceActiveFocus();
            leftSide.selectRows([rowOf(leftSide, "keydel.txt")]);
            press(Qt.Key_F8);
        },
        () => {
            if (!leftSide.askBox.visible)
                return false;
            expect(leftSide.askBox.text.indexOf("\"keydel.txt\"") >= 0, "F8 delete question " + leftSide.askBox.text);
            leftSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            leftSide.askBox.close();
        },
        () => {
            if (rowOf(leftSide, "keydel.txt") >= 0)
                return false;
        },
        // The F-key bar works on the active right side, not on the remembered left folder.
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            rightSide.list.forceActiveFocus();
            if (!rightSide.active)
                return false;
            const button = find("commanderF7", view);
            expect(button.visible && button.enabled, "right F7 button disabled");
            button.click();
        },
        () => {
            if (!rightSide.prompt.opened)
                return false;
            expect(rightSide.prompt.title === "New local folder" && !leftSide.prompt.visible, "F7 prompted on the wrong side");
            rightSide.prompt.field.text = "right-button-folder";
            rightSide.prompt.accept();
        },
        () => {
            const row = rowOf(rightSide, "right-button-folder");
            if (rightSide.files.busy || rightSide.prompt.visible || row < 0)
                return false;
            expect(rightSide.rowInfo(row).isDir && rowOf(leftSide, "right-button-folder") < 0, "F7 created the wrong entry");
            rightSide.selectRows([row]);
            find("commanderF2", view).click();
        },
        () => {
            if (!rightSide.prompt.opened)
                return false;
            expect(rightSide.prompt.field.text === "right-button-folder", "F2 did not prefill the current name");
            rightSide.prompt.field.text = "right-renamed-folder";
            rightSide.prompt.accept();
        },
        () => {
            const row = rowOf(rightSide, "right-renamed-folder");
            if (rightSide.files.busy || rightSide.prompt.visible || row < 0)
                return false;
            expect(rowOf(rightSide, "right-button-folder") < 0 && rowOf(leftSide, "right-renamed-folder") < 0, "F2 did not rename only on the right");
            rightSide.selectRows([row]);
            find("commanderF8", view).click();
        },
        () => {
            if (!rightSide.askBox.visible)
                return false;
            expect(rightSide.askBox.text.includes('"right-renamed-folder"') && !leftSide.askBox.visible, "F8 confirmed the wrong target");
            rightSide.askBox.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            rightSide.askBox.close();
        },
        () => {
            if (rightSide.files.busy)
                return false;
            expect(rowOf(rightSide, "right-renamed-folder") >= 0, "Cancel deleted the folder");
            rightSide.selectRows([rowOf(rightSide, "right-renamed-folder")]);
            find("commanderF8", view).click();
        },
        () => {
            if (!rightSide.askBox.visible)
                return false;
            rightSide.askBox.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            rightSide.askBox.close();
        },
        () => {
            if (rightSide.files.busy || rowOf(rightSide, "right-renamed-folder") >= 0)
                return false;
            expect(rowOf(rightSide, "right.txt") >= 0 && rowOf(leftSide, "keynewdir") >= 0, "F8 removed an unrelated entry");
            leftSide.list.forceActiveFocus();
        },
        // Ctrl+R refreshes the active side (the listing starts again).
        () => {
            leftSide.list.forceActiveFocus();
            press(Qt.Key_R, Qt.ControlModifier);
            expect(leftSide.files.busy, "Ctrl+R did not refresh");
        },
        () => {
            if (leftSide.files.busy)
                return false;
            expect(leftSide.files.hasTarget && rowOf(leftSide, "left.txt") >= 0, "Ctrl+R list " + names(leftSide).join(","));
        },
        // Insert / Space select rows in the Commander card, ".." is never selected and more
        // than one selected row shows the count and size in the status line.
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            leftSide.list.forceActiveFocus();
            if (!leftSide.list.activeFocus)
                return false;
            leftSide.selectRows([]);
            press(Qt.Key_Home);
            expect(leftSide.currentRow === 0 && leftSide.selection.length === 0, "Home selected the \"..\" row: " + JSON.stringify(leftSide.selection));
            press(Qt.Key_Space);
            expect(leftSide.currentRow === 0 && leftSide.selection.length === 0, "Space selected \"..\": " + JSON.stringify(leftSide.selection));
            press(Qt.Key_Insert);
            expect(leftSide.currentRow === 1 && leftSide.selection.length === 0, "Insert on \"..\": row " + leftSide.currentRow + " sel " + JSON.stringify(leftSide.selection));
            const first = leftSide.currentRow;
            expect(leftSide.rowInfo(first).kind === "entry", "not on an entry: " + leftSide.rowInfo(first).kind);
            press(Qt.Key_Insert);
            expect(leftSide.selection.length === 1 && leftSide.selection[0] === first && leftSide.currentRow === Math.min(leftSide.model - 1, first + 1), "Insert: sel " + JSON.stringify(leftSide.selection) + " row " + leftSide.currentRow + " first " + first);
            const second = leftSide.currentRow;
            press(Qt.Key_Space);
            expect(leftSide.selection.length === 2 && leftSide.selection.includes(first) && leftSide.selection.includes(second) && leftSide.currentRow === second, "Space: sel " + JSON.stringify(leftSide.selection) + " row " + leftSide.currentRow);
            expect(!leftSide.selection.includes(0), ".. selected: " + JSON.stringify(leftSide.selection));
            press(Qt.Key_Space);
            expect(leftSide.selection.length === 1 && leftSide.selection[0] === first && leftSide.currentRow === second, "Space toggle off: " + JSON.stringify(leftSide.selection));
            expect(rowOf(leftSide, "left.txt") >= 0 && rowOf(leftSide, "copy.txt") >= 0, "files for the counter missing: " + names(leftSide).join(","));
            // As in Midnight Commander the cursor is not the selection: the arrows select nothing,
            // Insert toggles the row under the cursor (the first one too) and the marks stay.
            press(Qt.Key_Escape);
            press(Qt.Key_Home);
            press(Qt.Key_Down);
            const a = leftSide.currentRow;
            expect(leftSide.selection.length === 0, "Down selected a row: " + JSON.stringify(leftSide.selection));
            press(Qt.Key_Insert);
            expect(leftSide.selection.length === 1 && leftSide.selection[0] === a && leftSide.currentRow === a + 1, "Insert did not mark the cursor row: " + JSON.stringify(leftSide.selection) + " row " + leftSide.currentRow);
            press(Qt.Key_Down);
            expect(leftSide.selection.length === 1 && leftSide.selection[0] === a && leftSide.currentRow === a + 2, "Down lost the marks: " + JSON.stringify(leftSide.selection) + " row " + leftSide.currentRow);
            press(Qt.Key_Insert);
            expect(leftSide.selection.length === 2 && leftSide.selection.includes(a) && leftSide.selection.includes(a + 2), "second mark: " + JSON.stringify(leftSide.selection));
            press(Qt.Key_Up);
            press(Qt.Key_Up);
            press(Qt.Key_Up);
            expect(leftSide.currentRow === a, "cursor not back on the first mark: " + leftSide.currentRow);
            press(Qt.Key_Insert);
            expect(leftSide.selection.length === 1 && leftSide.selection[0] === a + 2, "Insert did not unmark the cursor row: " + JSON.stringify(leftSide.selection));
            expect(JSON.stringify(leftSide.keyRows()) === JSON.stringify([a + 2]), "F8 rows are not the marks: " + JSON.stringify(leftSide.keyRows()));
            press(Qt.Key_Escape);
            expect(JSON.stringify(leftSide.keyRows()) === JSON.stringify([leftSide.currentRow]), "F8 without marks is not the cursor row: " + JSON.stringify(leftSide.keyRows()));
            leftSide.selectRows([rowOf(leftSide, "left.txt"), rowOf(leftSide, "copy.txt")]);
        },
        () => {
            const status = find("commanderStatus", view);
            if (!status || status.text.indexOf("2 selected, 13 B") !== 0)
                return false;
            press(Qt.Key_Escape);
            expect(leftSide.selection.length === 0, "Escape: " + JSON.stringify(leftSide.selection));
            const f3 = find("commanderF3", view);
            expect(f3 !== null && f3.text === "F3 View" && f3.enabled, "F3 button");
            const f4 = find("commanderF4", view);
            expect(f4 !== null && f4.text === "F4 Edit" && f4.enabled, "F4 button");
            const entries = leftSide.menuEntries(rowOf(leftSide, "left.txt"));
            const viewEntry = entries.find(e => e !== "-" && e.text === "View");
            expect(viewEntry && viewEntry.keys === "F3" && typeof viewEntry.fn === "function", "local View menu: " + JSON.stringify(entries));
            const edit = entries.find(e => e !== "-" && e.text === "Edit");
            expect(edit && edit.keys === "F4" && typeof edit.fn === "function", "local Edit menu: " + JSON.stringify(entries));
            const openTerminal = entries.find(e => e !== "-" && e.text === "Open terminal here");
            expect(openTerminal && openTerminal.keys === "Ctrl+T" && typeof openTerminal.fn === "function", "local Open terminal here menu: " + JSON.stringify(entries));
            expect(!entries.some(e => e !== "-" && e.text === "Permissions…"), "local menu has Permissions");
        },
        // F3 on a local file calls the opener hook with its file URL (the default application);
        // the folder stays.
        () => {
            if (leftSide.files.busy)
                return false;
            if (!leftSide.list.activeFocus) {
                leftSide.list.forceActiveFocus();
                return false;
            }
            const row = rowOf(leftSide, "left.txt");
            if (row < 0)
                return false;
            leftSide.selectRows([row]);
            press(Qt.Key_Escape);
            expect(leftSide.currentRow === row, "F3 cursor " + leftSide.currentRow + " vs " + row);
            const before = leftSide.files.cwd;
            const opened = [];
            const saved = leftSide.openExternally;
            leftSide.openExternally = url => opened.push(url.toString());
            try {
                press(Qt.Key_F3);
            } finally {
                leftSide.openExternally = saved;
            }
            expect(opened.length === 1 && opened[0].indexOf("left.txt") >= 0, "F3 local view opener: " + JSON.stringify(opened));
            expect(leftSide.files.cwd === before, "F3 on a file changed folder: " + leftSide.files.cwd);
        },
        // Enter on a plain local file opens it; an executable file type refuses with a message.
        () => {
            if (leftSide.files.busy)
                return false;
            const note = rowOf(leftSide, "note.txt");
            const bat = rowOf(leftSide, "run.jar");
            if (note < 0 || bat < 0)
                return false;
            const opened = [];
            const saved = leftSide.openExternally;
            leftSide.openExternally = url => opened.push(url.toString());
            try {
                leftSide.activate(note);
                leftSide.activate(bat);
            } finally {
                leftSide.openExternally = saved;
            }
            expect(opened.length === 1 && opened[0].indexOf("note.txt") >= 0, "local activate opener: " + JSON.stringify(opened));
            expect(leftSide.messageBox.visible, "no message for local executable activate");
            if (leftSide.messageBox.visible) {
                expect(leftSide.messageBox.text === "Not opened: executable file type", "local executable message " + leftSide.messageBox.text);
                leftSide.messageBox.close();
            }
        },
        // F3 on a folder enters it like Enter; F3 on ".." goes back up.
        () => {
            if (leftSide.files.busy)
                return false;
            if (!leftSide.list.activeFocus) {
                leftSide.list.forceActiveFocus();
                return false;
            }
            const row = rowOf(leftSide, "sub");
            if (row < 0)
                return false;
            held.f3Base = leftSide.files.cwd;
            leftSide.selectRows([row]);
            press(Qt.Key_Escape);
            expect(leftSide.currentRow === row, "F3 folder cursor " + leftSide.currentRow + " vs " + row);
            press(Qt.Key_F3);
        },
        () => {
            if (leftSide.files.busy || !leftSide.files.cwd.replace(/\\/g, "/").endsWith("/sub"))
                return false;
            expect(names(leftSide).includes("inner.txt"), "F3 folder rows " + names(leftSide).join(","));
            leftSide.list.forceActiveFocus();
            press(Qt.Key_Home);
            expect(leftSide.currentRow === 0 && leftSide.rowInfo(0).kind === "up", "F3 up row " + leftSide.currentRow);
            press(Qt.Key_F3);
        },
        () => {
            if (leftSide.files.busy || leftSide.files.cwd !== held.f3Base)
                return false;
            expect(rowOf(leftSide, "left.txt") >= 0, "F3 up rows " + names(leftSide).join(","));
        },
        // Hidden files: the column switch hides dotfiles and remembers the choice.
        () => {
            if (leftSide.files.busy)
                return false;
            expect(names(leftSide).includes(".hidden"), "missing .hidden: " + names(leftSide).join(","));
            leftSide.hiddenButton.toggle();
            expect(!names(leftSide).includes(".hidden"), "hidden file still listed: " + names(leftSide).join(","));
            expect(leftSide.files.twoPane("files_commander_hide_hidden_left"), "hidden setting not stored");
            expect(!rightSide.files.twoPane("files_commander_hide_hidden_right") && rightSide.showHidden, "the right column's hidden switch followed the left one");
            leftSide.hiddenButton.toggle();
            expect(names(leftSide).includes(".hidden"), "hidden file not back: " + names(leftSide).join(","));
            expect(!leftSide.files.twoPane("files_commander_hide_hidden_left"), "hidden setting not cleared");
        },
        // Folder bookmarks in each column; the local side stores its own.
        () => {
            expect(find("leftBookmarks", leftSide) !== null && find("rightBookmarks", rightSide) !== null, "bookmark buttons");
            leftSide.fillBookmarks();
            const menu = leftSide.bookmarkMenu;
            expect(menu.count >= 2 && menu.itemAt(0).text === "Bookmark this folder" && menu.itemAt(0).enabled, "bookmark menu " + menu.count + " / " + (menu.count ? menu.itemAt(0).text : ""));
            menu.itemAt(0).triggered();
            const s = JSON.parse(leftSide.files.bookmarkState());
            expect(s.canRemove && s.marks.length === 1 && s.marks[0] === leftSide.files.cwd, "local bookmark " + JSON.stringify(s));
            leftSide.fillBookmarks();
            expect(menu.count === 4 && menu.itemAt(1).text === "Remove bookmark" && menu.itemAt(3).text === leftSide.files.cwd, "bookmark list " + menu.count + " / " + (menu.count === 4 ? menu.itemAt(3).text : "") + " vs " + leftSide.files.cwd);
            held.bookmark = leftSide.files.cwd;
            leftSide.list.forceActiveFocus();
            press(Qt.Key_Backspace);
        },
        // The bookmark (as the menu shows it) opens its folder again.
        () => {
            if (leftSide.files.busy || leftSide.files.cwd === held.bookmark)
                return false;
            leftSide.fillBookmarks();
            leftSide.bookmarkMenu.itemAt(3).triggered();
        },
        () => {
            if (leftSide.files.busy || leftSide.files.cwd !== held.bookmark)
                return false;
            leftSide.fillBookmarks();
            leftSide.bookmarkMenu.itemAt(1).triggered();
            expect(!JSON.parse(leftSide.files.bookmarkState()).canRemove, "bookmark not removed");
        },
        // The card keeps its own side panel: hidden when it opened, toggled from the toolbar.
        () => {
            const b = find("tb_view.sidebar", shell.header);
            expect(!shell.sidebarVisible, "side panel shown in a new Commander card");
            const shared = find("sharedResourceFooter", shell.footer);
            expect(shared.core === shell.panesArea.activeView.footerCore && shared.core !== null && shared.tabTitle === "This computer", "footer of the Commander card: " + shared.tabTitle);
            expect(b !== null && b.visible && !b.checked && b.hint === "Show side panel", "side panel button " + b?.hint);
            b.click();
            expect(shell.sidebarVisible && b.checked && b.hint === "Hide side panel", "side panel not shown by the button");
            b.click();
            expect(!shell.sidebarVisible && !b.checked, "side panel not hidden again");
        },
        // A shell tab shows the shared state (visible); back on the card, its own (hidden).
        () => {
            shell.panesArea.newLocalShell("");
        },
        () => {
            const t = shell.panesArea.activeTab;
            if (!t || t === tab)
                return false;
            expect(shell.sidebarVisible, "side panel hidden in a shell tab");
            shellTab = t;
            const act = shell.shellActions.actions["tabs.goto_" + (shell.panesArea.tabList.indexOf(tab) + 1)];
            expect(act !== undefined, "no tabs.goto action for the card");
            act.trigger();
        },
        () => {
            if (shell.panesArea.activeTab !== tab)
                return false;
            expect(!shell.sidebarVisible, "side panel shown back on the Commander card");
            shell.panesArea.closeTab(shellTab, false, true);
        },
        // Local "Open terminal here": the list menu opens a shell tab in this column's folder.
        () => {
            if (leftSide.files.busy || leftSide.files.cwd === "")
                return false;
            const entries = leftSide.menuEntries(rowOf(leftSide, "left.txt"));
            const open = entries.find(e => e !== "-" && e.text === "Open terminal here");
            expect(open && open.keys === "Ctrl+T" && typeof open.fn === "function", "local Open terminal here menu: " + JSON.stringify(entries));
            held.terminalDir = leftSide.files.cwd;
            open.fn();
        },
        () => {
            const t = shell.panesArea.activeTab;
            if (!t || t === tab || !t.session)
                return false;
            const cwd = t.session.localCwd();
            if (cwd === "")
                return false;
            // Windows: the shell reports its folder with OSC 7 only, which a WSL / cmd shell does not do in time.
            if (Qt.platform.os === "linux")
                expect(cwd === held.terminalDir, "Open terminal here cwd " + cwd + " vs " + held.terminalDir);
            shellTab = t;
            const act = shell.shellActions.actions["tabs.goto_" + (shell.panesArea.tabList.indexOf(tab) + 1)];
            expect(act !== undefined, "no tabs.goto action for the card");
            act.trigger();
        },
        () => {
            if (shell.panesArea.activeTab !== tab)
                return false;
            shell.panesArea.closeTab(shellTab, false, true);
        },
        // Quick search in the Commander columns (typing moves the cursor without selecting).
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            leftSide.list.forceActiveFocus();
            if (!leftSide.list.activeFocus)
                return false;
            const indicator = find("leftSearch", view);
            expect(indicator !== null && !indicator.visible, "search indicator shown before typing");
            leftSide.selectRows([rowOf(leftSide, "copy.txt")]);
            press(Qt.Key_Home);
            expect(leftSide.currentRow === 0 && leftSide.selection.length === 1, "initial cursor " + leftSide.currentRow + " sel " + JSON.stringify(leftSide.selection));
            press(Qt.Key_L, Qt.NoModifier, "l");
            expect(indicator.visible && indicator.text === "Search: l", "search indicator " + (indicator ? indicator.text : "none"));
            press(Qt.Key_E, Qt.NoModifier, "e");
            const target = rowOf(leftSide, "left.txt");
            expect(target >= 0 && leftSide.currentRow === target, "search row " + leftSide.currentRow + " vs " + target);
            expect(JSON.stringify(leftSide.selection) === JSON.stringify([rowOf(leftSide, "copy.txt")]), "search changed selection " + JSON.stringify(leftSide.selection));
            expect(indicator.text === "Search: le", "search text " + indicator.text);
            searchNormalColor = String(indicator.color);
            searchDir = leftSide.files.cwd;
            // Backspace shortens the search text and keeps the folder.
            press(Qt.Key_Backspace);
            expect(indicator.visible && indicator.text === "Search: l", "backspace text " + indicator.text);
            expect(leftSide.files.cwd === searchDir && leftSide.currentRow === target, "backspace folder/cursor " + leftSide.files.cwd + " / " + leftSide.currentRow);
            // The last Backspace empties the text and ends the search without going up.
            press(Qt.Key_Backspace);
            expect(!indicator.visible, "indicator stayed after empty text");
            expect(leftSide.files.cwd === searchDir && leftSide.currentRow === target && leftSide.selection.length === 1, "empty backspace " + leftSide.files.cwd + " sel " + JSON.stringify(leftSide.selection));
        },
        // A text without a match leaves the cursor, colours the indicator and Escape ends it
        // without clearing the selection on that press.
        () => {
            const indicator = find("leftSearch", view);
            const row = leftSide.currentRow;
            press(Qt.Key_Z, Qt.ShiftModifier, "Z");
            expect(indicator.visible && indicator.text === "Search: Z", "no-match indicator " + (indicator ? indicator.text : "none"));
            expect(leftSide.currentRow === row, "no-match moved cursor " + leftSide.currentRow + " vs " + row);
            expect(String(indicator.color) !== searchNormalColor, "no-match colour unchanged " + String(indicator.color));
            press(Qt.Key_Escape);
            expect(!indicator.visible, "indicator stayed after Escape");
            expect(leftSide.currentRow === row, "Escape moved cursor " + leftSide.currentRow);
            expect(JSON.stringify(leftSide.selection) === JSON.stringify([rowOf(leftSide, "copy.txt")]), "Escape during search cleared selection " + JSON.stringify(leftSide.selection));
            // A second Escape (no search) clears the selection as before.
            press(Qt.Key_Escape);
            expect(leftSide.selection.length === 0, "second Escape: " + JSON.stringify(leftSide.selection));
        },
        // Arrows and Enter end the search and act normally.
        () => {
            const indicator = find("leftSearch", view);
            press(Qt.Key_Home);
            press(Qt.Key_S, Qt.NoModifier, "s");
            const sub = rowOf(leftSide, "sub");
            expect(sub >= 1 && leftSide.currentRow === sub, "search sub " + leftSide.currentRow + " vs " + sub);
            expect(indicator.visible && indicator.text === "Search: s", "search s " + indicator.text);
            press(Qt.Key_Down);
            expect(!indicator.visible, "indicator stayed after Down");
            expect(leftSide.currentRow === Math.min(leftSide.model - 1, sub + 1), "Down after search " + leftSide.currentRow);
            expect(leftSide.selection.length === 0, "Down selected " + JSON.stringify(leftSide.selection));
            press(Qt.Key_Home);
            press(Qt.Key_S, Qt.NoModifier, "s");
            expect(leftSide.currentRow === sub && indicator.visible, "search again " + leftSide.currentRow);
            press(Qt.Key_Return);
            expect(!indicator.visible, "indicator stayed after Enter");
        },
        () => {
            if (leftSide.files.busy || !leftSide.files.cwd.replace(/\\/g, "/").endsWith("/sub"))
                return false;
            expect(names(leftSide).includes("inner.txt"), "sub rows " + names(leftSide).join(","));
            // A folder change with an active search ends it.
            const indicator = find("leftSearch", view);
            leftSide.list.forceActiveFocus();
            press(Qt.Key_I, Qt.NoModifier, "i");
            expect(indicator.visible && indicator.text === "Search: i", "search in sub " + indicator.text);
            leftSide.goTo(searchDir);
        },
        () => {
            if (leftSide.files.busy || leftSide.files.cwd !== searchDir || rowOf(leftSide, "left.txt") < 0)
                return false;
            expect(!find("leftSearch", view).visible, "indicator stayed after folder change");
            // Backspace without a search still goes up a folder.
            leftSide.list.forceActiveFocus();
            press(Qt.Key_Backspace);
        },
        () => {
            if (leftSide.files.busy || leftSide.files.cwd === searchDir)
                return false;
            expect(leftSide.files.cwd !== "" && searchDir.indexOf(leftSide.files.cwd) === 0 && leftSide.files.cwd.length < searchDir.length, "Backspace did not go up: " + leftSide.files.cwd + " vs " + searchDir);
            leftSide.goTo(searchDir);
        },
        () => {
            if (leftSide.files.busy || leftSide.files.cwd !== searchDir)
                return false;
        },
        // ---- Commander: free space, same folder in the other side (Alt+I), swap sides (Ctrl+U).
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            view.showSide(leftSide);
            leftSide.list.forceActiveFocus();
            return leftSide.list.activeFocus;
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy || leftSide.files.cwd === "")
                return false;
            held.commanderBase = leftSide.files.cwd;
            // Windows shows C:\...\left; join with the separator the path already uses.
            const sep = held.commanderBase.indexOf("\\") >= 0 ? "\\" : "/";
            held.commanderSub = held.commanderBase.replace(/[\\/]+$/, "") + sep + "sub";
            if (rightSide.files.cwd === held.commanderSub)
                return true;
            rightSide.goTo(held.commanderSub);
            return true;
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            return rightSide.files.cwd === held.commanderSub;
        },
        // Alt+I: both sides are this computer, so the right column opens the left folder.
        () => {
            leftSide.list.forceActiveFocus();
            if (!leftSide.list.activeFocus)
                return false;
            press(Qt.Key_I, Qt.AltModifier);
            return true;
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (rightSide.files.cwd !== held.commanderBase)
                return false;
            expect(leftSide.files.cwd === held.commanderBase, "Alt+I moved the active side: " + leftSide.files.cwd);
            expect(names(rightSide).includes("left.txt") || names(rightSide).includes("sub"), "Alt+I right rows " + names(rightSide).join(","));
        },
        // Ctrl+U: left at base/sub, right at base -> the columns trade folders.
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            leftSide.goTo(held.commanderSub);
            return true;
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (leftSide.files.cwd !== held.commanderSub || rightSide.files.cwd !== held.commanderBase)
                return false;
            view.showSide(leftSide);
            leftSide.list.forceActiveFocus();
            if (!leftSide.list.activeFocus)
                return false;
            press(Qt.Key_U, Qt.ControlModifier);
            return true;
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            expect(leftSide.files.cwd === held.commanderBase, "Ctrl+U left " + leftSide.files.cwd);
            expect(rightSide.files.cwd === held.commanderSub, "Ctrl+U right " + rightSide.files.cwd);
            expect(leftSide.active && !rightSide.active && leftSide.list.activeFocus, "Ctrl+U focus: " + leftSide.active + "/" + rightSide.active);
        },
        // The active local side's status line carries its free space.
        () => {
            const status = find("commanderStatus", view);
            if (!status || leftSide.files.busy || rightSide.files.busy)
                return false;
            if (status.text.indexOf("free") < 0 || leftSide.files.freeSpace < 0)
                return false;
            expect(status.text.indexOf("This computer") >= 0, "status " + status.text);
        },
        // ---- Commander: the F5 / F6 destination window (editable path + mask).
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (leftSide.files.cwd !== held.commanderBase) {
                leftSide.goTo(held.commanderBase);
                return false;
            }
            if (!held.resetRight) {
                rightSide.goTo(held.rightHome);
                held.resetRight = true;
                return false;
            }
            if (rightSide.files.cwd !== held.rightHome)
                return false;
            return rowOf(leftSide, "mask.txt") >= 0 && rowOf(leftSide, "skip.bin") >= 0 && rowOf(rightSide, "sub") >= 0;
        },
        // F5 opens the Copy window with the other side's folder and "*"; Cancel copies nothing.
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            view.showSide(leftSide);
            leftSide.list.forceActiveFocus();
            if (!leftSide.list.activeFocus)
                return false;
            leftSide.selectRows([rowOf(leftSide, "left.txt")]);
            lastFinished = null;
            press(Qt.Key_F5);
            return true;
        },
        () => {
            const dlg = view.transferDialog;
            if (!dlg.visible)
                return false;
            expect(dlg.title === "Copy", "F5 dialog title " + dlg.title);
            expect(dlg.heading === 'Copy "left.txt" to:', "F5 dialog heading " + dlg.heading);
            expect(dlg.pathField.text === rightSide.files.cwd, "F5 default path " + dlg.pathField.text + " vs " + rightSide.files.cwd);
            expect(dlg.maskField.text === "*", "F5 default mask " + dlg.maskField.text);
            expect(dlg.canAccept && dlg.standardButton(QQC2.Dialog.Ok).enabled, "F5 OK not enabled");
            dlg.pathField.text = "";
            expect(!dlg.canAccept && !dlg.standardButton(QQC2.Dialog.Ok).enabled, "OK enabled with empty path");
            dlg.pathField.text = rightSide.files.cwd;
            dlg.maskField.text = "";
            expect(!dlg.canAccept && !dlg.standardButton(QQC2.Dialog.Ok).enabled, "OK enabled with empty mask");
            dlg.maskField.text = "*";
            // Tab order: path, mask, OK, Cancel, the header's close button, path again.
            // org.kde.breeze and ours have no such button.
            const breeze = ["org.kde.breeze", "Termigator.Style"].includes(prefs.runningStyle());
            dlg.pathField.forceActiveFocus();
            const order = [];
            for (let k = 0; k < 5; ++k) {
                press(Qt.Key_Tab);
                const f = shell.activeFocusItem;
                order.push(f === dlg.maskField ? "mask" : f === dlg.pathField ? "path" : f && f.text ? f.text : String(f));
            }
            expect(order.join(",") === (breeze ? "mask,OK,Cancel,path,mask" : "mask,OK,Cancel,Close,path"), "Tab order " + order.join(","));
            const back = [];
            for (let k = 0; k < 5; ++k) {
                press(Qt.Key_Backtab, Qt.ShiftModifier);
                const f = shell.activeFocusItem;
                back.push(f === dlg.maskField ? "mask" : f === dlg.pathField ? "path" : f && f.text ? f.text : String(f));
            }
            expect(back.join(",") === (breeze ? "path,Cancel,OK,mask,path" : "Close,Cancel,OK,mask,path"), "Shift+Tab order " + back.join(","));
            // Enter on the focused Cancel button presses it (Tab from the fields lands on the buttons).
            dlg.standardButton(QQC2.Dialog.Cancel).forceActiveFocus();
            press(Qt.Key_Return);
            expect(lastFinished === null, "Cancel started a job");
        },
        () => {
            // `opened` ends when closing starts; `visible` waits for the exit transition (slow on Windows).
            expect(!view.transferDialog.opened, "dialog stayed open after Cancel");
            expect(rowOf(rightSide, "left.txt") < 0, "Cancel copied left.txt");
        },
        // The context menu's Copy opens the same window; OK copies to the default folder.
        () => {
            const entries = leftSide.menuEntries(rowOf(leftSide, "left.txt"));
            const copy = entries.find(e => e !== "-" && e.text === "Copy to the other side…");
            expect(copy && copy.keys === "F5" && typeof copy.fn === "function", "menu Copy entry: " + JSON.stringify(entries));
            lastFinished = null;
            copy.fn();
        },
        () => {
            const dlg = view.transferDialog;
            if (!dlg.visible)
                return false;
            expect(dlg.pathField.text === rightSide.files.cwd && dlg.maskField.text === "*", "menu dialog defaults");
            // Tab from the mask field to OK, then Enter presses OK.
            dlg.standardButton(QQC2.Dialog.Ok).forceActiveFocus();
            press(Qt.Key_Return);
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "copy" && j.state === "done", "dialog copy job " + JSON.stringify(j));
            if (rightSide.files.busy || rowOf(rightSide, "left.txt") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            expect(rowOf(leftSide, "left.txt") >= 0, "dialog copy source gone");
            transfers.clearFinished();
            lastFinished = null;
        },
        // Edited relative path (a subfolder of the other side) and mask *.txt: skip.bin is left out.
        () => {
            // Windows keeps `visible` through the exit transition; a window opened meanwhile is lost.
            if (view.transferDialog.visible)
                return false;
            leftSide.selectRows([rowOf(leftSide, "mask.txt"), rowOf(leftSide, "skip.bin")]);
            lastFinished = null;
            find("commanderCopy", view).click();
        },
        () => {
            const dlg = view.transferDialog;
            if (!dlg.visible)
                return false;
            dlg.pathField.text = "sub";
            dlg.maskField.text = "*.txt";
            expect(dlg.canAccept, "edited dialog not acceptable");
            dlg.maskField.forceActiveFocus();
            press(Qt.Key_Return);
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "copy" && j.state === "done", "masked copy job " + JSON.stringify(j));
            transfers.clearFinished();
            lastFinished = null;
            if (rightSide.files.busy)
                return false;
            rightSide.goTo(rightSide.files.cwd.replace(/[\\/]+$/, "") + "/sub");
        },
        () => {
            if (rightSide.files.busy || !/[\\/]sub$/.test(rightSide.files.cwd))
                return false;
            expect(rowOf(rightSide, "mask.txt") >= 0, "masked copy missing in sub: " + names(rightSide).join(","));
            expect(rowOf(rightSide, "skip.bin") < 0, "masked-out file copied: " + names(rightSide).join(","));
            expect(rowOf(leftSide, "mask.txt") >= 0 && rowOf(leftSide, "skip.bin") >= 0, "masked copy sources gone");
        },
        // A mask without matches informs and starts nothing.
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            shell.requestActivate();
            if (!shell.active)
                return false;
            view.showSide(leftSide);
            leftSide.list.forceActiveFocus();
            if (!leftSide.list.activeFocus)
                return false;
            leftSide.selectRows([rowOf(leftSide, "left.txt")]);
            lastFinished = null;
            press(Qt.Key_F5);
            return true;
        },
        () => {
            const dlg = view.transferDialog;
            if (!dlg.visible)
                return false;
            dlg.maskField.text = "*.bin";
            dlg.accept();
        },
        () => {
            expect(leftSide.messageBox.visible, "no message for a mask without matches");
            if (!leftSide.messageBox.visible)
                return false;
            expect(leftSide.messageBox.text.indexOf("No files match the mask") === 0, "mask message " + leftSide.messageBox.text);
            expect(lastFinished === null, "mask without matches started a job");
            leftSide.messageBox.close();
        },
        // Drag and drop between the columns (a synthetic drop: the real drag cannot be
        // simulated offscreen): a drop onto the same column does nothing; a drop from the
        // other column copies the dragged rows like F5 and leaves the source selection alone.
        () => {
            if (leftSide.files.busy || rightSide.files.busy || leftSide.files.cwd === "" || rightSide.files.cwd === "")
                return false;
            const src = rowOf(leftSide, "left.txt");
            expect(src >= 0, "left.txt missing for drag: " + names(leftSide).join(","));
            expect(rowOf(rightSide, "left.txt") < 0, "left.txt already on the right: " + names(rightSide).join(","));
            leftSide.selectRows([src]);
            const selBefore = JSON.stringify(leftSide.selection);
            const curBefore = leftSide.currentRow;
            const payload = leftSide.dragMimeFor([src]);
            expect(Object.keys(payload).includes("text/uri-list"), "local drag has no file URLs: " + Object.keys(payload).join(","));
            const drop = {
                "formats": Object.keys(payload),
                "hasUrls": false,
                "urls": [],
                "getDataAsString": f => String(payload[f] || "")
            };
            expect(!leftSide.acceptsDropOf(drop), "same-column drop accepted");
            expect(!leftSide.droppedAt(drop, -1000), "same-column drop handled");
            expect(JSON.stringify(leftSide.selection) === selBefore && leftSide.currentRow === curBefore, "same-column drop changed the source");
            expect(rightSide.acceptsDropOf(drop), "cross-column drop refused");
            lastFinished = null;
            transfers.clearFinished();
            expect(rightSide.droppedAt(drop, -1000), "cross-column drop not handled");
            expect(JSON.stringify(leftSide.selection) === selBefore && leftSide.currentRow === curBefore, "drop changed the source selection/cursor");
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "copy" && j.state === "done", "drop copy job " + JSON.stringify(j));
            if (rightSide.files.busy || rowOf(rightSide, "left.txt") < 0) {
                if (!rightSide.files.busy)
                    rightSide.files.refresh();
                return false;
            }
            expect(rowOf(leftSide, "left.txt") >= 0, "drop copy source gone");
            transfers.clearFinished();
            lastFinished = null;
        },
        // A drop onto a folder row copies into that folder, not the current one.
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (rightSide.files.cwd !== held.rightHome) {
                rightSide.goTo(held.rightHome);
                return false;
            }
            expect(rowOf(rightSide, "sub") >= 0 && rowOf(leftSide, "dropfile.txt") >= 0, "drop rows missing: " + names(rightSide).join(","));
        },
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            const src = rowOf(leftSide, "dropfile.txt");
            const dst = rowOf(rightSide, "sub");
            expect(src >= 0 && dst >= 0, "drop rows missing: " + names(leftSide).join(",") + " / " + names(rightSide).join(","));
            expect(rightSide.rowInfo(dst).isDir, "drop target is not a folder");
            const payload = leftSide.dragMimeFor([src]);
            const drop = {
                "formats": Object.keys(payload),
                "hasUrls": false,
                "urls": [],
                "getDataAsString": f => String(payload[f] || "")
            };
            expect(rightSide.acceptsDropOf(drop), "folder-row drop refused");
            const item = rightSide.list.itemAtIndex(dst);
            expect(item !== null, "folder row delegate missing");
            const y = item.y - rightSide.list.contentY + item.height / 2;
            expect(rightSide.list.indexAt(5, y + rightSide.list.contentY) === dst, "drop y does not hit the folder row");
            lastFinished = null;
            transfers.clearFinished();
            expect(rightSide.droppedAt(drop, y), "folder-row drop not handled");
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "copy" && j.state === "done", "folder-row drop job " + JSON.stringify(j));
            transfers.clearFinished();
            lastFinished = null;
        },
        // A local column refuses files dragged in from a file manager; only the other column's
        // own drag payload is accepted there.
        () => {
            const ext = {
                "formats": ["text/uri-list"],
                "hasUrls": true,
                "urls": ["file:///tmp/termigator-not-dropped.txt"],
                "getDataAsString": () => ""
            };
            expect(!leftSide.acceptsDropOf(ext), "left local column accepted an external drop");
            expect(!leftSide.droppedAt(ext, -1000), "left local column handled an external drop");
            expect(!rightSide.acceptsDropOf(ext), "right local column accepted an external drop");
            expect(!rightSide.droppedAt(ext, -1000), "right local column handled an external drop");
            expect(lastFinished === null, "external drop started a job");
        },
        // ---- Commander: Synchronize folders is unavailable for two local columns.
        () => {
            shell.requestActivate();
            if (!shell.active)
                return false;
            view.showSide(leftSide);
            leftSide.list.forceActiveFocus();
            if (!leftSide.list.activeFocus)
                return false;
            const b = find("commanderSync", view);
            expect(b !== null && !b.enabled, "sync button on two local sides " + (b ? b.enabled : "none"));
            expect(!view.canSyncFolders && view.syncBlock.length > 0, "sync supported on two local sides: " + view.syncBlock);
            press(Qt.Key_S, Qt.ControlModifier | Qt.ShiftModifier);
            return true;
        },
        () => {
            if (!leftSide.messageBox.visible)
                return false;
            expect(leftSide.messageBox.text.indexOf("SSH host") >= 0, "sync unsupported message: " + leftSide.messageBox.text);
            leftSide.messageBox.close();
        },
        // Shift+F5: copy the cursor row in the same folder under a new name; the original stays.
        () => {
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (leftSide.files.cwd !== held.commanderBase) {
                leftSide.goTo(held.commanderBase);
                return false;
            }
            view.showSide(leftSide);
            leftSide.list.forceActiveFocus();
            if (!leftSide.list.activeFocus || rowOf(leftSide, "left.txt") < 0)
                return false;
            leftSide.selectRows([rowOf(leftSide, "left.txt")]);
            press(Qt.Key_Escape);
            expect(leftSide.selection.length === 0 && leftSide.currentRow === rowOf(leftSide, "left.txt"), "Shift+F5 cursor " + leftSide.currentRow);
            lastFinished = null;
            transfers.clearFinished();
            find("commanderCopyAs", view).click();
            return true;
        },
        () => {
            if (!leftSide.prompt.visible)
                return false;
            expect(leftSide.prompt.title === "Copy under a new name", "Copy as prompt " + leftSide.prompt.title);
            leftSide.prompt.field.text = "left-copy.txt";
            leftSide.prompt.accept();
        },
        () => {
            const j = doneJob();
            if (!j)
                return false;
            expect(j.owner === "left" && j.onComputer === "copy" && j.state === "done", "Shift+F5 copy job " + JSON.stringify(j));
            if (rowOf(leftSide, "left-copy.txt") < 0) {
                if (!leftSide.files.busy)
                    leftSide.files.refresh();
                return false;
            }
            expect(rowOf(leftSide, "left.txt") >= 0, "Shift+F5 original gone");
            expect(rowOf(rightSide, "left-copy.txt") < 0, "Shift+F5 copied to the other side");
            transfers.clearFinished();
            lastFinished = null;
        },
        // Shift+F5 with an existing name: refused with a message and no job.
        () => {
            if (leftSide.files.busy)
                return false;
            view.showSide(leftSide);
            leftSide.list.forceActiveFocus();
            if (!leftSide.list.activeFocus)
                return false;
            leftSide.selectRows([rowOf(leftSide, "left.txt")]);
            press(Qt.Key_Escape);
            expect(leftSide.selection.length === 0 && leftSide.currentRow === rowOf(leftSide, "left.txt"), "Shift+F5 clash cursor " + leftSide.currentRow);
            lastFinished = null;
            transfers.clearFinished();
            press(Qt.Key_F5, Qt.ShiftModifier);
            return true;
        },
        () => {
            if (!leftSide.prompt.visible)
                return false;
            leftSide.prompt.field.text = "left-copy.txt";
            leftSide.prompt.accept();
            return true;
        },
        () => {
            if (!leftSide.messageBox.visible)
                return false;
            expect(leftSide.messageBox.text.indexOf("already exists") >= 0, "Shift+F5 clash message " + leftSide.messageBox.text);
            expect(lastFinished === null, "Shift+F5 clash queued a job");
            leftSide.messageBox.close();
        },
        // F5's window open while the source folder changes: OK does nothing but say so.
        () => {
            if (leftSide.files.busy || rowOf(leftSide, "left.txt") < 0 || rowOf(leftSide, "sub") < 0)
                return false;
            transfers.clearFinished();
            lastFinished = null;
            leftSide.selectRows([rowOf(leftSide, "left.txt")]);
            view.copySelected();
            expect(view.transferDialog.visible, "copy dialog did not open");
            leftSide.activate(rowOf(leftSide, "sub"));
        },
        () => {
            if (leftSide.files.busy || !leftSide.files.cwd.replace(/\\/g, "/").endsWith("/sub"))
                return false;
            expect(acceptTransferDialog(), "copy dialog closed by itself");
        },
        () => {
            if (!leftSide.messageBox.visible)
                return false;
            expect(leftSide.messageBox.text.indexOf("folder changed") >= 0, "stale source message " + leftSide.messageBox.text);
            expect(lastFinished === null, "a job was queued from another folder");
            leftSide.messageBox.close();
            leftSide.activate(0); // the ".." row
        },
        () => {
            if (leftSide.files.busy || rowOf(leftSide, "left.txt") < 0)
                return false;
        },
        // Closing the card.
        () => {
            closingId = tab.tabId;
            shell.panesArea.closeTab(tab, false);
        },
        () => {
            if (shell.panesArea.tabById(closingId) !== null)
                return false;
            expect(shell.sidebarVisible, "side panel stays hidden after the Commander card closed");
            console.info("termigator commander smoke: done");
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

    function collisionSide(which) {
        return which === "left" ? leftSide : rightSide;
    }

    function collisionLog(name, ok, reason) {
        console.info("termigator commander collision: " + (ok ? "PASS " : "FAIL ") + name + (ok ? "" : " — " + reason));
        cResults.push({
            "name": name,
            "ok": ok,
            "reason": reason
        });
    }

    function collisionDoneJob() {
        if (!lastFinished)
            return null;
        if (lastFinished.state !== "done" && lastFinished.state !== "failed" && lastFinished.state !== "cancelled")
            return null;
        return lastFinished;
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

    function collisionEnsurePlace(leftPath, rightPath, leftHidden, rightHidden) {
        return () => {
            if (!leftSide || !rightSide)
                return false;
            if (leftSide.files.busy || rightSide.files.busy)
                return false;
            if (leftSide.files.cwd !== leftPath) {
                leftSide.goTo(leftPath);
                return false;
            }
            if (rightSide.files.cwd !== rightPath) {
                rightSide.goTo(rightPath);
                return false;
            }
            if (leftSide.showHidden !== leftHidden) {
                leftSide.hiddenButton.toggle();
                return false;
            }
            if (rightSide.showHidden !== rightHidden) {
                rightSide.hiddenButton.toggle();
                return false;
            }
            return !leftSide.files.busy && !rightSide.files.busy && leftSide.files.cwd === leftPath && rightSide.files.cwd === rightPath;
        };
    }

    function collisionReady(fromWhich, item, destWhich, destHidden, destRowName) {
        return () => {
            const from = collisionSide(fromWhich);
            const to = collisionSide(destWhich);
            if (!from || !to || from.files.busy || to.files.busy)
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

    function collisionStartCopy(fromWhich, item, move) {
        return () => {
            const from = collisionSide(fromWhich);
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

    function collisionAcceptDialog(expectedPathFn, subPath) {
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

    // The move confirmation after accepting the F6 destination dialog: on this computer it
    // comes before the clash question; its Yes callback opens the clash question in the same
    // askBox, so that one stays open.
    function collisionConfirmMove(fromWhich) {
        return () => {
            const from = collisionSide(fromWhich);
            const box = from.askBox;
            if (!box.visible)
                return false;
            expectCollision(box.buttons === (MessageDialog.Yes | MessageDialog.No), "move buttons");
            expectCollision(box.text.indexOf("Move 1 item(s) to ") === 0 && box.text.indexOf("The originals are deleted once they are copied without errors.") > 0, "move question " + box.text);
            box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            if (box.visible && box.buttons === (MessageDialog.Yes | MessageDialog.No))
                box.close();
        };
    }

    function collisionAsk(fromWhich, item, destPathFn, answer) {
        return () => {
            const from = collisionSide(fromWhich);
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
            if (answer === "cancel")
                box.buttonClicked(MessageDialog.Cancel, MessageDialog.RejectRole);
            else if (answer === "skip")
                box.buttonClicked(MessageDialog.No, MessageDialog.NoRole);
            else
                box.buttonClicked(MessageDialog.Yes, MessageDialog.YesRole);
            box.close();
        };
    }

    function collisionNoJob() {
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

    function collisionLocalCopyDone(kind) {
        return () => {
            const j = collisionDoneJob();
            if (!j)
                return false;
            expectCollision(j.owner === "left" && j.onComputer === (kind || "copy") && j.state === "done", "job " + JSON.stringify(j));
            transfers.clearFinished();
            lastFinished = null;
        };
    }

    // Skip may either queue nothing or a job that leaves the folder alone; wait for whichever.
    function collisionSettled(kind) {
        return () => {
            if (!leftSide || !rightSide || leftSide.files.busy || rightSide.files.busy)
                return false;
            let jobs = [];
            try {
                jobs = JSON.parse(transfers.jobsJson());
            } catch (e) {
            }
            if (jobs.some(j => j.state === "queued" || j.state === "running"))
                return false;
            if (lastFinished !== null) {
                const j = collisionDoneJob();
                if (!j)
                    return false;
                expectCollision(j.owner === "left" && j.onComputer === (kind || "copy") && j.state === "done", "job " + JSON.stringify(j));
                transfers.clearFinished();
                lastFinished = null;
            }
            return true;
        };
    }

    // The merged folder: keep.txt and same.txt stay, new.txt only after Overwrite, no cdir inside.
    function collisionFolderState(dstPath, expectNew) {
        return () => {
            const side = rightSide;
            if (!side || side.files.busy)
                return false;
            const dir = dstPath() + (Qt.platform.os === "windows" ? "\\" : "/") + "cdir";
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
            },
            () => {
                if (!leftSide.files.hasTarget || !rightSide.files.hasTarget || leftSide.files.busy || rightSide.files.busy)
                    return false;
                if (leftSide.files.cwd === "" || rightSide.files.cwd === "")
                    return false;
                held.leftDir = leftSide.files.cwd;
                held.rightDir = rightSide.files.cwd;
            }
        ];
    }

    function buildCollisionChecks() {
        // The native separator: a listed folder and the dialog's path are compared as text.
        const sep = Qt.platform.os === "windows" ? "\\" : "/";
        function destDir(suffix) {
            return held.rightDir.replace(/[\\/]+$/, "") + sep + suffix;
        }
        function hiddenCase(answer, suffix) {
            const path = () => destDir(suffix);
            const steps = [
                () => collisionEnsurePlace(held.leftDir, path(), true, false)(),
                collisionReady("left", ".x", "right", true, ""),
                collisionStartCopy("left", ".x"),
                collisionAcceptDialog(path, ""),
                collisionAsk("left", ".x", path, answer.toLowerCase())
            ];
            // On this computer Skip still queues a job with Existing::Skip (it copies
            // nothing); Cancel queues nothing.
            if (answer === "Cancel")
                steps.push(collisionNoJob());
            else
                steps.push(collisionLocalCopyDone());
            return {
                "name": "CC/A hidden " + answer,
                "steps": steps
            };
        }
        const bPath = () => held.rightDir;
        const bSub = () => held.rightDir.replace(/[\\/]+$/, "") + "/sub";
        function moveFolderCase(answer, suffix) {
            const src = () => held.leftDir.replace(/[\\/]+$/, "") + sep + "cc_c_" + suffix + "_src";
            const dst = () => destDir("cc_c_" + suffix + "_dst");
            const steps = [
                () => collisionEnsurePlace(src(), dst(), false, false)(),
                collisionReady("left", "cdir", "right", false, "cdir"),
                collisionStartCopy("left", "cdir", true),
                collisionAcceptDialog(dst, ""),
                collisionConfirmMove("left"),
                collisionAsk("left", "cdir", dst, answer.toLowerCase())
            ];
            if (answer === "Cancel") {
                steps.push(collisionNoJob());
                steps.push(collisionFolderState(dst, false));
            } else if (answer === "Skip") {
                // Observed: a move with Skip merges (mc "skip all") - existing names stay,
                // new.txt moves over and is removed from the source folder, which keeps same.txt.
                steps.push(collisionSettled("move"));
                steps.push(collisionFolderState(dst, true));
            } else {
                steps.push(collisionLocalCopyDone("move"));
                steps.push(collisionFolderState(dst, true));
            }
            return {
                "name": "CC/C move folder " + answer,
                "steps": steps
            };
        }
        function folderCase(answer, suffix) {
            const src = () => held.leftDir.replace(/[\\/]+$/, "") + sep + "cc_c_" + suffix + "_src";
            const dst = () => destDir("cc_c_" + suffix + "_dst");
            const steps = [
                () => collisionEnsurePlace(src(), dst(), false, false)(),
                collisionReady("left", "cdir", "right", false, "cdir"),
                collisionStartCopy("left", "cdir"),
                collisionAcceptDialog(dst, ""),
                collisionAsk("left", "cdir", dst, answer.toLowerCase())
            ];
            if (answer === "Cancel") {
                steps.push(collisionNoJob());
                steps.push(collisionFolderState(dst, false));
            } else if (answer === "Skip") {
                steps.push(collisionSettled());
                steps.push(collisionFolderState(dst, false));
            } else {
                steps.push(collisionLocalCopyDone());
                steps.push(collisionFolderState(dst, true));
            }
            return {
                "name": "CC/C folder " + answer,
                "steps": steps
            };
        }
        return [
            hiddenCase("Cancel", "cc_a_cancel"),
            hiddenCase("Skip", "cc_a_skip"),
            hiddenCase("Overwrite", "cc_a_over"),
            {
                "name": "CC/B typed sub Skip",
                "steps": [
                    () => collisionEnsurePlace(held.leftDir, held.rightDir, true, true)(),
                    collisionReady("left", "collide.txt", "right", false, "sub"),
                    collisionStartCopy("left", "collide.txt"),
                    collisionAcceptDialog(bPath, "sub"),
                    collisionAsk("left", "collide.txt", bSub, "skip"),
                    collisionLocalCopyDone()
                ]
            },
            folderCase("Cancel", "cancel"),
            folderCase("Skip", "skip"),
            folderCase("Overwrite", "over"),
            moveFolderCase("Cancel", "move_cancel"),
            moveFolderCase("Skip", "move_skip"),
            moveFolderCase("Overwrite", "move_over")
        ];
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
                if (++cWaited >= 80) {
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
                if (++cWaited >= 80) {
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
            if (++cCleanTicks >= 120) {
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
            if (done === false && ++check.waited < 70)
                return;
            if (done === false) {
                check.fail("timed out");
                return;
            }
            check.waited = 0;
            ++check.step;
        }
    }
}
