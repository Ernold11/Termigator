import QtQuick
import QtQuick.Dialogs
import QtQuick.Controls as QQC2
import Termigator

// Smoke-only check (tests/update_smoke.rs). TERMIGATOR_UPDATE_URL points at a local "latest release"
// JSON for 9.9.9. With window.check_updates on: the banner shows 9.9.9, "Skip This Version" hides it
// and is remembered; a message box's check box (a real QMessageBox) reports its state. With it off:
// no banner. Prints "update: shown" / "update: none".
Item {
    id: check

    required property var shell
    readonly property bool checking: check.shell.controller.windowBool("check_updates", true)

    property bool failed: false
    property var sceneAnswers: []

    function find(item, predicate) {
        if (item.visible && predicate(item))
            return item;
        for (const child of item.children) {
            const found = find(child, predicate);
            if (found)
                return found;
        }
        return null;
    }

    // Qt.exit() only queues the exit: callers return right after, and nothing passes once failed.
    function fail(msg) {
        console.error("update: " + msg);
        failed = true;
        Qt.exit(1);
    }

    MessageBox {
        id: box

        text: "check box"
        checkBoxText: "Check for new versions"
        checked: true
    }

    MessageBox {
        id: warning

        text: "Discard the draft?"
        icon: "warning"
        buttons: MessageDialog.Yes | MessageDialog.No
        checkBoxText: "Do not ask again"
        systemDialog: false
        onButtonClicked: (button, role) => check.sceneAnswers.push([button, role, checked])
    }

    Timer {
        interval: 200
        repeat: true
        running: true
        property int ticks: 0
        onTriggered: {
            ticks++;
            const b = check.shell.updates;
            if (!check.checking) {
                if (b.version !== "" || check.shell.updateStatus.latest !== "") {
                    running = false;
                    check.fail("update shown although check_updates is off: " + b.version);
                } else if (ticks > 30) { // 6 s: well past the 3 s start delay
                    console.log("update: none");
                    Qt.exit(0);
                }
                return;
            }
            if (b.version === "")
                return;
            running = false;
            if (b.version !== "9.9.9" || b.url !== "https://github.com/Ernold11/Termigator/releases/tag/v9.9.9")
                return check.fail("wrong release " + b.version + " " + b.url);
            if (!b.visible)
                return check.fail("banner not visible");
            // The status bar's corner offers it too, linked to its page.
            const st = check.shell.updateStatus;
            if (!st.newer || st.latest !== "9.9.9" || st.url !== b.url)
                return check.fail("status bar " + JSON.stringify(st));
            console.log("update: shown " + b.version);
            // A picture of the banner for a look (tests keep it next to the config).
            check.shell.contentArea.grabToImage(result => {
                console.log("update: grab", result.saveToFile(check.shell.controller.smokeTestShot));
                check.afterBanner(b);
            });
        }
    }

    function afterBanner(b) {
        if (Qt.application.arguments.includes("--skip-from-dialog")) {
            b.actions[0].trigger();
            const dialog = shell.updateWindow();
            if (!dialog.visible || dialog.phase !== "available" || dialog.offer.version !== "9.9.9" || b.visible)
                return fail("banner details did not present the release");
            find(dialog.contentItem, i => i.objectName === "remindLater").click();
            if (dialog.visible || dialog.offer.skipped)
                return fail("Remind Me Later skipped the release");
            dialog.present(dialog.offer);
            find(dialog.contentItem, i => i.objectName === "skipVersion").click();
            if (dialog.visible || !dialog.offer.skipped)
                return fail("the dialog did not skip the release");
        } else {
            b.actions[1].trigger();
            if (b.visible || b.version !== "")
                return fail("Skip This Version did not hide the banner");
        }
        // A skipped version is never offered again (the answer is nothing).
        if (shell.controller.updateCheckResult(200, "", '{"tag_name":"v9.9.9","html_url":"https://github.com/x/y"}'))
            return fail("skipped version offered again");

        box.open();
        const d = box.current;
        if (!d || d.dialogClass !== "QMessageBox")
            return fail("message box is not a QMessageBox");
        d.checked = false; // unticks the real check box
        d.click(MessageDialog.Ok);
        if (box.checked !== false)
            return fail("check box state not reported");
        console.log("update: checkbox ok");

        warning.open();
        find(warning.current.contentItem, i => "checked" in i && i.text === "Do not ask again").click();
        warning.current.standardButton(QQC2.Dialog.No).click();
        if (warning.current !== null || JSON.stringify(sceneAnswers) !== JSON.stringify([[MessageDialog.No, MessageDialog.RejectRole, true]]))
            return fail("in-scene warning did not report No and release the dialog");
        warning.open();
        const again = find(warning.current.contentItem, i => "checked" in i && i.text === "Do not ask again");
        if (!again.checked)
            return fail("in-scene warning lost the checkbox state");
        warning.current.standardButton(QQC2.Dialog.Yes).click();
        if (warning.current !== null || JSON.stringify(sceneAnswers[1]) !== JSON.stringify([MessageDialog.Yes, MessageDialog.AcceptRole, true]))
            return fail("in-scene warning did not report Yes and release the dialog");
        Qt.exit(0);
    }

    Timer {
        interval: 30000
        running: true
        onTriggered: {
            if (!check.failed)
                check.fail("timed out");
        }
    }
}
