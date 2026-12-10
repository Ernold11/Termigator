import QtQuick
import Termigator

// Smoke-only check (tests/update_smoke.rs) of the update dialog against a local release
// (TERMIGATOR_UPDATE_URL; the installer is a stand-in script from termigator-core
// tests/fixtures/update, signed with the test key). --update-case=
//   install   Check for Updates → Update Now → signature + installer → verified → Install and
//             Restart: the app quits and starts the stand-in installer (the test reads its arguments)
//   tampered  the installer does not match its signature: an error, nothing can be installed
//   cancel    the installer comes slowly (the test's server): Cancel, then Update Now again → verified
//   outcome   the previous run's update (update-pending.json from the test): reported once
// Prints "update: <case> ok" before it quits.
Item {
    id: check

    required property var shell
    readonly property string mode: {
        const arg = Qt.application.arguments.find(a => a.startsWith("--update-case="));
        return arg ? arg.slice("--update-case=".length) : "";
    }
    property var dlg: null
    property string stage: "start"
    property bool failed: false

    function fail(msg) {
        console.error("update: " + msg);
        failed = true;
        Qt.exit(1);
    }

    function find(item, name) {
        if (!item)
            return null;
        if (item.objectName === name)
            return item;
        for (let i = 0; i < item.children.length; ++i) {
            const f = find(item.children[i], name);
            if (f)
                return f;
        }
        return null;
    }

    function shown(name) {
        const b = find(dlg.contentItem, name);
        return b !== null && b.visible;
    }

    function press(name) {
        const b = find(dlg.contentItem, name);
        if (!b || !b.visible || !b.enabled)
            return fail("button " + name + " not there in phase " + dlg.phase);
        b.clicked();
    }

    // Windows cannot start the stand-in installer (a script), so the app comes back as asked
    // (--restore-session); that run only quits, or it would update again without end.
    readonly property bool restarted: Qt.application.arguments.includes("--restore-session")
    Component.onCompleted: if (restarted) Qt.exit(0)

    Timer {
        interval: 100
        repeat: true
        running: !check.restarted
        onTriggered: check.tick()
    }

    function tick() {
        if (failed)
            return;
        if (mode === "outcome") {
            // The test writes the note right after the start; until then there is none.
            const r = shell.reportUpdateOutcome();
            if (!r)
                return;
            console.log("update: outcome " + r.result + " " + r.to + " status=" + shell.statusMessage);
            if (shell.reportUpdateOutcome())
                return fail("outcome reported twice");
            console.log("update: outcome ok");
            Qt.exit(0);
            return;
        }
        if (stage === "start") {
            dlg = shell.updateWindow();
            dlg.checkNow();
            stage = "checking";
            return;
        }
        const phase = dlg.phase;
        if (phase === "error")
            return fail("check failed: " + dlg.message);
        if (stage === "checking" && phase === "available") {
            const o = dlg.offer;
            if (o.version !== "9.9.9" || !o.newer || !o.installable)
                return fail("offer " + JSON.stringify(o));
            if (!shown("updateNow") || !shown("remindLater") || !shown("skipVersion"))
                return fail("Update Now / Remind Me Later / Skip This Version missing");
            if (find(dlg.contentItem, "releaseNotes").text.indexOf("Signed updates") < 0)
                return fail("release notes not shown");
            if (find(dlg.contentItem, "currentVersion").text !== shell.controller.version)
                return fail("current version not shown");
            stage = "downloading";
            press("updateNow");
            return;
        }
        if (stage === "downloading" && mode === "cancel" && phase === "downloading" && dlg.step === "installer" && find(dlg.contentItem, "downloadProgress").value > 0) {
            if (!shown("cancelDownload"))
                return fail("no Cancel while downloading");
            console.log("update: progress " + find(dlg.contentItem, "downloadStatus").text);
            stage = "cancelled";
            press("cancelDownload");
            return;
        }
        if (stage === "cancelled" && phase === "available") {
            if (dlg.message.indexOf("cancelled") < 0)
                return fail("cancel not reported: " + dlg.message);
            stage = "retried";
            press("updateNow");
            return;
        }
        if (phase === "failed") {
            if (mode !== "tampered")
                return fail("download failed: " + dlg.message);
            if (dlg.message.indexOf("not a genuine") < 0 || !shown("retry"))
                return fail("wrong failure " + dlg.message);
            // What failed the check can never be armed.
            if (dlg.controller.prepareInstall(dlg.installerPath, "9.9.9") === "")
                return fail("an unverified installer was armed");
            console.log("update: tampered ok");
            Qt.exit(0);
            return;
        }
        if (phase === "ready") {
            if (mode === "tampered")
                return fail("a tampered installer passed");
            if (!shown("installNow"))
                return fail("no Install and Restart");
            if (mode === "cancel") {
                console.log("update: cancel ok");
                Qt.exit(0);
                return;
            }
            dlg.contentItem.grabToImage(result => {
                result.saveToFile(check.shell.controller.smokeTestShot);
                console.log("update: install ok");
                check.stage = "installing";
                // Quits the app; the stand-in installer starts after the event loop.
                check.press("installNow");
            });
            stage = "grabbing";
        }
    }

    Timer {
        interval: 45000
        running: true
        onTriggered: {
            if (!check.failed && check.stage !== "installing")
                check.fail("timed out in stage " + check.stage + " phase " + (check.dlg ? check.dlg.phase : "-"));
        }
    }
}
