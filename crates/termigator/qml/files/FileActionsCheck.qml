import QtQuick
import Termigator

// Offscreen check of FileActions (tests/file_actions_smoke.rs): the row actions in front of a
// core that is busy reading a folder ask their dialog at once and queue the work until idle.
// T1..T5 cover the busy wait, T6 link view/edit, and N1..N8 the shared navigation queue
// (last target wins, work before navigation, user goTo/goUp before follow, goUp at idle end,
// a waiting navigation dropped when the page target changed).
// Quits 0 on success, 1 after FAILED.
QtObject {
    id: check

    // The launcher passes the window; this check drives FileActions with fakes and ignores it.
    property var shell: null
    property int step: 0
    property int waited: 0
    property bool failed: false
    property string current: ""
    property var failures: []

    property QtObject core: QtObject {
        id: fakeCore

        property bool busy: false
        property bool hasTarget: true
        property string cwd: "/x"
        property string binding: ""
        property var calls: []

        function rowInfo(row) {
            return JSON.stringify({kind: "entry", name: "n" + row, isDir: false, isLink: row === 3, path: "/x/n" + row});
        }
        function viewEntry(row) {
            calls.push("viewEntry:" + row);
        }
        function editEntry(row) {
            calls.push("editEntry:" + row);
        }
        function mkdir(name) {
            calls.push("mkdir:" + name);
        }
        function rename(row, name) {
            calls.push("rename:" + row + ":" + name);
        }
        function deleteRows(json) {
            calls.push("deleteRows:" + json);
        }
        function deleteQuestion(json) {
            calls.push("deleteQuestion:" + json);
            return "q";
        }
        function navigate(path) {
            calls.push("navigate:" + path);
        }
        function goUp() {
            calls.push("goUp:" + cwd);
        }
        function bindingJson() {
            return JSON.stringify({ "conn": { "host": binding }, "label": binding, "cwd": cwd });
        }
    }

    // A second core object for N9 (the page's core swapped under a waiting navigation).
    property QtObject otherCore: QtObject {
        id: fakeCoreB

        property bool busy: false
        property bool hasTarget: true
        property string cwd: "/b"
        property string binding: ""
        property var calls: []

        function bindingJson() {
            return JSON.stringify({ "conn": { "host": binding }, "label": binding, "cwd": cwd });
        }
        function navigate(path) {
            calls.push("navigate:" + path);
        }
        function goUp() {
            calls.push("goUp:" + cwd);
        }
    }

    property QtObject fileList: QtObject {
        id: fakeList

        property var selection: []
        property QtObject list: QtObject {
            property int count: 5
        }
        function keyRows() {
            return [];
        }
    }

    property QtObject dialogs: QtObject {
        id: fakeDialogs

        property QtObject promptDialog: QtObject {
            id: fakePrompt

            property int asked: 0
            property var cb: null

            function ask(title, label, initial, a, b, callback) {
                asked++;
                cb = callback;
            }
        }
        property int confirms: 0
        property var confirmCb: null
        property string question: ""
        property var informs: []

        function confirm(q, label, cb) {
            confirms++;
            question = q;
            confirmCb = cb;
        }
        function held(core, rows, fn) {
            return function(text) {
                return fn(rows, text);
            };
        }
        function inform(text) {
            informs.push(text);
        }
    }

    property FileActions remote: FileActions {
        id: remoteActions

        core: fakeCore
        fileList: fakeList
        dialogs: fakeDialogs
        localTarget: false
    }

    property FileActions local: FileActions {
        id: localActions

        core: fakeCore
        fileList: fakeList
        dialogs: fakeDialogs
        localTarget: true
    }

    function resetFakes() {
        // Restore the cores first: a failed scenario may have swapped them.
        remoteActions.core = fakeCore;
        localActions.core = fakeCore;
        fakeCoreB.busy = false;
        fakeCoreB.hasTarget = true;
        fakeCoreB.cwd = "/b";
        fakeCoreB.binding = "";
        fakeCoreB.calls = [];
        // Drop busy first so any leftover pending work of a failed scenario runs before the reset.
        fakeCore.busy = false;
        fakeCore.hasTarget = true;
        fakeCore.cwd = "/x";
        fakeCore.binding = "";
        fakeCore.calls = [];
        fakePrompt.asked = 0;
        fakePrompt.cb = null;
        fakeDialogs.confirms = 0;
        fakeDialogs.confirmCb = null;
        fakeDialogs.question = "";
        fakeDialogs.informs = [];
    }

    function expect(ok, what) {
        if (!ok)
            failures.push(current + ": " + what);
        return ok;
    }

    function run(name, fn) {
        current = name;
        const before = failures.length;
        try {
            fn();
        } catch (e) {
            failures.push(name + ": threw " + (e && e.message ? e.message : e));
        }
        if (failures.length !== before) {
            const reason = failures.slice(before).join("; ");
            console.info("file actions check: FAIL " + name + " — " + reason);
        } else {
            console.info("file actions check: PASS " + name);
        }
    }

    function callsOf(prefix) {
        return fakeCore.calls.filter(c => c.indexOf(prefix) === 0);
    }

    function target(local) {
        return local ? localActions : remoteActions;
    }

    function side(local) {
        return local ? "local" : "remote";
    }

    function navPaths() {
        return callsOf("navigate").map(c => c.slice("navigate:".length));
    }

    function expectNav(paths, what) {
        return expect(JSON.stringify(navPaths()) === JSON.stringify(paths),
            what + ", calls=" + JSON.stringify(fakeCore.calls));
    }

    function expectAllCalls(expected, what) {
        return expect(JSON.stringify(fakeCore.calls) === JSON.stringify(expected),
            what + ", calls=" + JSON.stringify(fakeCore.calls));
    }

    function expectPending(a, value, what) {
        return expect(a.pendingTarget === value, what + " (pendingTarget=" + a.pendingTarget + ")");
    }

    function expectPendingNonEmpty(a, what) {
        return expect(typeof a.pendingTarget === "string" && a.pendingTarget !== "",
            what + " (pendingTarget=" + a.pendingTarget + ")");
    }

    function nav1(local) {
        run("N1 goTo during busy (" + side(local) + ")", () => {
            resetFakes();
            const a = target(local);
            fakeCore.busy = true;
            a.goTo("/y");
            if (!expectNav([], "navigate reached core while busy"))
                return;
            if (!expectPending(a, "/y", "goTo not queued"))
                return;
            fakeCore.cwd = "/landed"; // the folder that was being read is shown now
            fakeCore.busy = false;
            expectNav(["/y"], "expected one navigate /y after busy ends");
            expectPending(a, "", "pendingTarget not cleared");
        });
    }

    function nav2(local) {
        run("N2 two goTo during busy (" + side(local) + ")", () => {
            resetFakes();
            const a = target(local);
            fakeCore.busy = true;
            a.goTo("/first");
            a.goTo("/second");
            if (!expectPending(a, "/second", "last goTo did not win"))
                return;
            fakeCore.busy = false;
            expectNav(["/second"], "expected only the last target");
            expectPending(a, "", "pendingTarget not cleared");
        });
    }

    function nav3(local) {
        run("N3 work before navigation (" + side(local) + ")", () => {
            for (let i = 0; i < 2; i++) {
                for (let j = 0; j < 2; j++) {
                    const goFirst = i === 1;
                    const rebusy = j === 1;
                    resetFakes();
                    const a = target(local);
                    fakeCore.busy = true;
                    const work = () => {
                        fakeCore.calls.push("work");
                        if (rebusy)
                            fakeCore.busy = true;
                    };
                    if (goFirst) {
                        a.goTo("/y");
                        a.whenIdle(work);
                    } else {
                        a.whenIdle(work);
                        a.goTo("/y");
                    }
                    fakeCore.busy = false;
                    if (rebusy) {
                        if (!expectAllCalls(["work"], "navigation ran before work or while its busy (goFirst=" + goFirst + ")"))
                            return;
                        if (!expectPending(a, "/y", "navigation lost while work was busy"))
                            return;
                        fakeCore.busy = false;
                    }
                    expectAllCalls(["work", "navigate:/y"], "expected work then navigate (goFirst=" + goFirst + ", rebusy=" + rebusy + ")");
                    expectPending(a, "", "pendingTarget not cleared");
                }
            }
        });
    }

    function nav4(local) {
        run("N4 goTo beats follow (" + side(local) + ")", () => {
            for (let i = 0; i < 2; i++) {
                const followFirst = i === 1;
                resetFakes();
                const a = target(local);
                fakeCore.busy = true;
                if (followFirst) {
                    a.follow("/b");
                    a.goTo("/a");
                } else {
                    a.goTo("/a");
                    a.follow("/b");
                }
                if (!expectPending(a, "/a", "user goTo did not win (followFirst=" + followFirst + ")"))
                    return;
                fakeCore.busy = false;
                expectNav(["/a"], "expected only goTo target (followFirst=" + followFirst + ")");
                expectPending(a, "", "pendingTarget not cleared");
            }
        });
    }

    function nav5(local) {
        run("N5 last follow wins (" + side(local) + ")", () => {
            resetFakes();
            const a = target(local);
            fakeCore.busy = true;
            a.follow("/b1");
            a.follow("/b2");
            if (!expectPending(a, "/b2", "last follow not kept"))
                return;
            fakeCore.busy = false;
            expectNav(["/b2"], "expected only the last follow target");
            expectPending(a, "", "pendingTarget not cleared");
        });
    }

    function nav6(local) {
        run("N6 goUp during busy (" + side(local) + ")", () => {
            resetFakes();
            let a = target(local);
            fakeCore.cwd = "/a/b";
            fakeCore.busy = true;
            a.goUp();
            if (!expectPendingNonEmpty(a, "goUp not queued"))
                return;
            fakeCore.cwd = "/a/b/c";
            fakeCore.busy = false;
            if (local)
                expectAllCalls(["navigate:/a/b"], "goUp did not navigate from the folder shown at busy end");
            else
                expectAllCalls(["goUp:/a/b/c"], "goUp did not run once from the folder shown at busy end");
            expectPending(a, "", "pendingTarget not cleared");

            resetFakes();
            a = target(local);
            fakeCore.cwd = "/p/q";
            fakeCore.busy = true;
            a.goTo("/old");
            a.goUp();
            if (!expectPendingNonEmpty(a, "goUp did not replace pending navigation"))
                return;
            fakeCore.busy = false;
            if (local)
                expectAllCalls(["navigate:/p"], "replaced goTo still reached core");
            else
                expectAllCalls(["goUp:/p/q"], "replaced goTo still reached core");
            expectPending(a, "", "pendingTarget not cleared");

            resetFakes();
            a = target(local);
            fakeCore.cwd = "/p/q";
            fakeCore.busy = true;
            a.goUp();
            a.goTo("/new");
            if (!expectPending(a, "/new", "later goTo did not replace goUp"))
                return;
            fakeCore.busy = false;
            expectAllCalls(["navigate:/new"], "replaced goUp still reached core");
            expectPending(a, "", "pendingTarget not cleared");
        });
    }

    function nav7() {
        run("N7 goUp without target (remote)", () => {
            resetFakes();
            fakeCore.hasTarget = false;
            remoteActions.goUp();
            if (!expectAllCalls([], "goUp acted without a target"))
                return;
            expectPending(remoteActions, "", "goUp without target left pendingTarget");
            fakeCore.busy = true;
            remoteActions.goUp();
            expectPending(remoteActions, "", "goUp without target queued while busy");
            fakeCore.busy = false;
            expectAllCalls([], "queued goUp without target acted after busy");
        });
    }

    function nav8(local) {
        run("N8 goTo when idle (" + side(local) + ")", () => {
            resetFakes();
            const a = target(local);
            a.goTo("/y");
            expectAllCalls(["navigate:/y"], "goTo did not navigate at once");
            expectPending(a, "", "pendingTarget set when idle");
        });
    }

    function nav9() {
        run("N9 pending navigation dropped when the page target changed", () => {
            // Another host on the same core: bindingJson changed since the request.
            resetFakes();
            fakeCore.binding = "a";
            fakeCore.busy = true;
            remoteActions.goTo("/host-a");
            if (!expectPending(remoteActions, "/host-a", "goTo not queued"))
                return;
            fakeCore.binding = "b";
            fakeCore.busy = false;
            expectAllCalls([], "a path from host a opened on host b");
            expectPending(remoteActions, "", "dropped navigation left pendingTarget");
            // Another core object: even with the same bindingJson, the path is dropped.
            resetFakes();
            fakeCore.busy = true;
            remoteActions.goTo("/old-core");
            if (!expectPending(remoteActions, "/old-core", "goTo not queued before the core swap"))
                return;
            remoteActions.core = fakeCoreB;
            expectPending(remoteActions, "", "core swap left pendingTarget");
            fakeCore.busy = false;
            fakeCoreB.busy = true;
            fakeCoreB.busy = false;
            expectAllCalls([], "old core got a navigation after the swap");
            expect(fakeCoreB.calls.length === 0, "new core got a path from the old one: " + JSON.stringify(fakeCoreB.calls));
        });
    }

    property Timer timer: Timer {
        interval: 50
        repeat: true
        running: true

        onTriggered: {
            if (check.failed || check.step >= check.steps.length)
                return;
            if (++check.waited > 100) {
                console.error("file actions check: FAILED: timeout at step " + check.step);
                check.failed = true;
                check.timer.stop();
                Qt.exit(1);
                return;
            }
            let result;
            try {
                result = check.steps[check.step]();
            } catch (e) {
                console.error("file actions check: FAILED: step " + check.step + " threw: " + e);
                check.failed = true;
                check.timer.stop();
                Qt.exit(1);
                return;
            }
            if (result !== false) {
                check.step++;
                check.waited = 0;
            }
        }
    }

    readonly property var steps: [
        // T1: remote mkdir asks its dialog at once while busy, then runs the queued mkdir once idle.
        () => {
            run("T1", () => {
                resetFakes();
                fakeCore.busy = true;
                remoteActions.mkdir();
                if (!expect(fakePrompt.asked === 1, "prompt not asked while busy (asked=" + fakePrompt.asked + ")"))
                    return;
                if (!expect(typeof fakePrompt.cb === "function", "no prompt callback"))
                    return;
                fakePrompt.cb("d");
                if (!expect(callsOf("mkdir").length === 0, "mkdir called while busy: " + JSON.stringify(fakeCore.calls)))
                    return;
                fakeCore.busy = false;
                expect(callsOf("mkdir").length === 1 && callsOf("mkdir")[0] === "mkdir:d",
                    "expected one mkdir:d after busy=false, calls=" + JSON.stringify(fakeCore.calls));
            });
        },
        // T2: remote rename asks its dialog at once while busy, then runs the queued rename once idle.
        () => {
            run("T2", () => {
                resetFakes();
                fakeCore.busy = true;
                remoteActions.rename(1);
                if (!expect(fakePrompt.asked === 1, "prompt not asked while busy (asked=" + fakePrompt.asked + ")"))
                    return;
                if (!expect(typeof fakePrompt.cb === "function", "no prompt callback"))
                    return;
                fakePrompt.cb("z");
                if (!expect(callsOf("rename").length === 0, "rename called while busy: " + JSON.stringify(fakeCore.calls)))
                    return;
                fakeCore.busy = false;
                expect(callsOf("rename").length === 1 && callsOf("rename")[0] === "rename:1:z",
                    "expected one rename:1:z after busy=false, calls=" + JSON.stringify(fakeCore.calls));
            });
        },
        // T3: remote deleteRows asks its confirm at once while busy, then deletes the rows once idle.
        () => {
            run("T3", () => {
                resetFakes();
                fakeCore.busy = true;
                remoteActions.deleteRows([2]);
                if (!expect(fakeDialogs.confirms === 1, "confirm not asked while busy (confirms=" + fakeDialogs.confirms + ")"))
                    return;
                if (!expect(typeof fakeDialogs.confirmCb === "function", "no confirm callback"))
                    return;
                fakeDialogs.confirmCb();
                if (!expect(callsOf("deleteRows").length === 0, "deleteRows called while busy: " + JSON.stringify(fakeCore.calls)))
                    return;
                fakeCore.busy = false;
                expect(callsOf("deleteRows").length === 1 && callsOf("deleteRows")[0] === "deleteRows:[2]",
                    "expected one deleteRows:[2] after busy=false, calls=" + JSON.stringify(fakeCore.calls));
            });
        },
        // T4: two queued whenIdle works both run after busy ends, in the order they were asked.
        () => {
            run("T4", () => {
                resetFakes();
                fakeCore.busy = true;
                const order = [];
                remoteActions.whenIdle(() => order.push("a"));
                remoteActions.whenIdle(() => order.push("b"));
                fakeCore.busy = false;
                expect(JSON.stringify(order) === '["a","b"]', "expected a then b, ran " + JSON.stringify(order));
            });
        },
        // T5 (control): local mkdir while busy waits for the busy end and then runs once.
        () => {
            run("T5", () => {
                resetFakes();
                fakeCore.busy = true;
                localActions.mkdir();
                if (!expect(fakePrompt.asked === 1, "prompt not asked while busy (asked=" + fakePrompt.asked + ")"))
                    return;
                if (!expect(typeof fakePrompt.cb === "function", "no prompt callback"))
                    return;
                fakePrompt.cb("d");
                if (!expect(callsOf("mkdir").length === 0, "mkdir called while busy: " + JSON.stringify(fakeCore.calls)))
                    return;
                fakeCore.busy = false;
                expect(callsOf("mkdir").length === 1 && callsOf("mkdir")[0] === "mkdir:d",
                    "expected one mkdir:d after busy=false, calls=" + JSON.stringify(fakeCore.calls));
            });
        },
        // T6: View and Edit on a symbolic link of a host work like on a file (as in Files).
        () => {
            run("T6", () => {
                resetFakes();
                remote.viewRow(3);
                remote.editRow(3);
                expect(callsOf("viewEntry").length === 1 && callsOf("viewEntry")[0] === "viewEntry:3",
                    "view of a link did not reach the core, calls=" + JSON.stringify(fakeCore.calls));
                expect(callsOf("editEntry").length === 1 && callsOf("editEntry")[0] === "editEntry:3",
                    "edit of a link did not reach the core, calls=" + JSON.stringify(fakeCore.calls));
            });
        },
        () => nav1(true),
        () => nav1(false),
        () => nav2(true),
        () => nav2(false),
        () => nav3(true),
        () => nav3(false),
        () => nav4(true),
        () => nav4(false),
        () => nav5(true),
        () => nav5(false),
        () => nav6(true),
        () => nav6(false),
        () => nav7(),
        () => nav8(true),
        () => nav8(false),
        () => nav9(),
        () => {
            if (failures.length > 0) {
                console.error("file actions check: FAILED (" + failures.length + "): " + failures.join("; "));
                check.failed = true;
                check.timer.stop();
                Qt.exit(1);
                return false;
            }
            console.log("file actions check: done");
            check.failed = true;
            check.timer.stop();
            Qt.exit(0);
            return false;
        }
    ]
}
