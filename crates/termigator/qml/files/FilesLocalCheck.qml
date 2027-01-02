import QtQuick
import Termigator

// Offscreen check of `FilesCore` on this computer (tests/files_local_smoke.rs), in the folder
// `local/` beside the smoke-test grab (sub/, a.txt, .hid, note.txt, run.jar, plus an unreadable
// sibling `denied/`): list, hidden files, local pane activation (executables refuse), the local
// status line, a new folder, the delete question, and a file the test makes, which `FolderWatch`
// has to notice. Quits with 0 (1 after a failed expectation). A step returning false is retried.
Item {
    id: check

    required property var shell
    property int step: 0
    property int waited: 0
    property string dir: ""
    property string deniedDir: ""
    property var panel: null
    property bool deniedTried: false
    property string deniedBefore: ""

    function fail(reason) {
        console.error("termigator files local smoke: FAILED at step " + step + ": " + reason + " | " + names() + " | " + files.status);
        Qt.exit(1);
    }

    function expect(ok, what) {
        if (!ok)
            fail(what);
        return ok;
    }

    function value(row, role) {
        return files.data(files.index(row, 0), Qt.UserRole + role);
    }

    function names() {
        const out = [];
        for (let r = 0; r < files.rowCount(files.index(-1, -1)); ++r)
            out.push(value(r, 1));
        return out.join(",");
    }

    function findItem(name, item) {
        if (item.objectName === name)
            return item;
        for (const c of item.children) {
            const f = findItem(name, c);
            if (f)
                return f;
        }
        return null;
    }

    function localRow(name) {
        if (!panel || !panel.local)
            return -1;
        for (let r = 0; r < panel.local.model; ++r)
            if (panel.local.rowInfo(r).name === name)
                return r;
        return -1;
    }

    readonly property var session: shell.filesHost.newSession("files_two_pane_side")
    readonly property var files: session.files
    readonly property var queue: session.transfers

    Component {
        id: panelComponent

        FilesPanel {
            visible: false
            width: 400
            height: 300
        }
    }

    FolderWatch {
        path: check.files.cwd
        onFolderChanged: check.files.folderChanged()
    }

    ResourceFooter {
        id: footerCheck

        core: check.files
        visible: false
    }

    readonly property var steps: [
        // The resource footer's thresholds and rate formatting (R25 v2).
        () => {
            // Default: coloured. "Quiet": healthy values are muted, only a warning takes a colour.
            shell.controller.setWindowBool("resource_footer_per_pane", true);
            shell.controller.persist();
            const c = v => String(footerCheck.textColor(v));
            expect(!footerCheck.quiet && c("ok") === String(footerCheck.ink) && String(footerCheck.levelColor("ok")) === String(footerCheck.okColor) && footerCheck.color.a === 0, "colour style: " + c("ok") + " " + footerCheck.levelColor("ok") + " " + footerCheck.color);
            footerCheck.quiet = true;
            expect(c("ok") === String(footerCheck.muted) && String(footerCheck.levelColor("ok")) === c("ok") && c("warn") !== c("ok") && String(footerCheck.netColor(true)) === c("ok"), "quiet style: " + c("ok") + " " + c("warn"));
            footerCheck.quiet = false;
            expect(footerCheck.level(0) === "ok", "level 0: " + footerCheck.level(0));
            expect(footerCheck.level(80) === "ok", "level 80: " + footerCheck.level(80));
            expect(footerCheck.level(81) === "warn", "level 81: " + footerCheck.level(81));
            expect(footerCheck.level(90) === "warn", "level 90: " + footerCheck.level(90));
            expect(footerCheck.level(91) === "crit", "level 91: " + footerCheck.level(91));
            expect(footerCheck.formatRate(1258291) === "1.2M/s", "rate 1.2M: " + footerCheck.formatRate(1258291));
            expect(footerCheck.formatRate(314573) === "307.2K/s", "rate K: " + footerCheck.formatRate(314573));
            expect(footerCheck.parseStats("{}") === null, "empty stats parsed");
        },
        () => {
            const shot = String(shell.controller.smokeTestShot);
            const base = shot.slice(0, Math.max(shot.lastIndexOf("/"), shot.lastIndexOf("\\")));
            check.dir = base + "/local";
            check.deniedDir = base + "/denied";
            files.setActive(true);
            files.setLocalTarget(check.dir, "This computer");
            if (!files.busy || !files.hasTarget)
                fail("no listing started");
            files.setLocalDir(check.dir);
            panel = panelComponent.createObject(check, {
                "session": session,
                "files": files,
                "transfers": queue,
                "localMode": true
            });
        },
        () => {
            if (files.busy || names() !== "..,sub,.hid,a.txt,note.txt,run.jar")
                return false;
            if (!/^\d{4}-\d\d-\d\d \d\d:\d\d$/.test(value(3, 6)))
                fail("time " + value(3, 6));
            if (files.deleteQuestion("[3]").includes("remote"))
                fail("remote: " + files.deleteQuestion("[3]"));
        },
        // The local status line is the core's: it counts the files / folders, not "..".
        () => {
            if (!panel || !panel.local || panel.local.model < 2)
                return false;
            const entries = names().split(",").filter(n => n !== "..").length;
            const status = panel.statusText;
            expect(entries > 0, "no entries");
            expect(status.indexOf(entries + " shown (" + entries + " total") >= 0, "local status counts \"..\" or wrong: " + status + " with " + entries + " entries");
            expect(status.indexOf(panel.local.model + " shown") < 0, "local status counted the row model: " + status);
            expect(status.indexOf("This computer · ") >= 0 && status.indexOf("This computer · This computer") < 0, "local status label: " + status);
            // This computer without a terminal beside it keeps its resource footer.
            const footer = findItem("resourceFooterContent", panel.local);
            if (!expect(footer !== null, "no local resource footer"))
                return;
            panel.visible = true;
            const footerShown = footer.parent.visible;
            panel.visible = false;
            expect(!panel.hasVisibleTerminal && footerShown, "local footer hidden without a terminal: terminal=" + panel.hasVisibleTerminal);
        },
        // Enter on a plain local file opens it; an executable file type refuses with a message.
        () => {
            if (!panel || !panel.local || panel.local.model < 2)
                return false;
            const pane = panel.local;
            if (typeof pane.openExternally !== "function")
                fail("local pane has no openExternally hook");
            const note = localRow("note.txt");
            const bat = localRow("run.jar");
            if (note < 0 || bat < 0)
                return false;
            const opened = [];
            const saved = pane.openExternally;
            pane.openExternally = url => opened.push(url.toString());
            try {
                pane.activate(note);
                pane.activate(bat);
            } finally {
                pane.openExternally = saved;
            }
            expect(opened.length === 1 && opened[0].indexOf("note.txt") >= 0, "local activate opener: " + JSON.stringify(opened));
            expect(panel.messageBox.visible, "no message for local executable activate");
            if (panel.messageBox.visible) {
                expect(panel.messageBox.text === "Not opened: executable file type", "local executable message " + panel.messageBox.text);
                panel.messageBox.close();
            }
        },
        // A folder that cannot be listed shows the core's listing error (Unix, when it is really unreadable).
        () => {
            if (Qt.platform.os === "windows")
                return;
            // Readable after all (CI runs as root): the empty folder lists only "..", so this goes
            // before the row count below.
            if (deniedTried && panel.local.path.replace(/\\/g, "/").endsWith("/denied"))
                return;
            if (!panel || !panel.local || (!deniedTried && panel.local.model < 2))
                return false;
            if (!deniedTried) {
                deniedTried = true;
                deniedBefore = panel.local.status;
                panel.local.goTo(deniedDir);
                return false;
            }
            if (panel.local.status === deniedBefore || panel.local.status.indexOf("Listing ") === 0)
                return false;
            const status = panel.statusText;
            expect(status.indexOf("Cannot open") >= 0 || status.toLowerCase().indexOf("permission denied") >= 0, "denied folder status: " + status);
        },
        () => files.mkdir("made"), // the test answers with outside.txt
        () => names().includes("made") && names().includes("outside.txt"),
        // The transfer queue copies on this computer; a name that exists comes back as a question.
        () => {
            const source = JSON.stringify([files.cwd + "/a.txt"]);
            if (queue.copyOnComputer(source, files.cwd + "/sub", false, "", "") !== "")
                fail("asked without a reason");
            if (queue.jobCount !== 1)
                fail("not queued");
        },
        () => {
            const jobs = JSON.parse(queue.jobsJson());
            if (jobs[0].state !== "done")
                return false;
            const source = JSON.stringify([files.cwd + "/a.txt"]);
            const asked = queue.copyOnComputer(source, files.cwd + "/sub", true, "", "");
            if (asked !== '["a.txt"]' || queue.jobCount !== 1)
                fail("not asked: " + asked);
            queue.copyOnComputer(source, files.cwd + "/sub", true, "overwrite", "");
        },
        () => !names().includes("a.txt") && JSON.parse(queue.jobsJson())[1].state === "done",
        () => {
            console.info("termigator files local smoke: done");
            Qt.exit(0);
        }
    ]

    Timer {
        interval: 150
        repeat: true
        running: check.step < check.steps.length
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
