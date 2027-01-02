import QtQuick
import QtQuick.Dialogs
import Termigator.Terminal.Probe

// Offscreen check (tests/setup_smoke.rs) of the setup window, one --setup-run=<name> per start:
//   quit     first start: open, the update check waits, only found programs can be ticked; the
//            application quits without an answer
//   skip     the next start: open again; updates unticked, then closed
//   menu     done: opens only from the menu; the ssh config ticked, the look and habits clicked, Finish
//   hint     first start: choosing the colors does not change the window's height
//   finish   first start: Finish with nothing changed
//   offer    a config from before window.setup_done: the banner, closed with its ×
//   look-no, look-yes   the banner that offers the Termigator style: closed with its ×; Try It
//   ask      first start, Windows: PuTTY ticked, Finish asks before reading; Skip Import reads nothing
Item {
    id: check

    required property var shell
    readonly property string run: Qt.application.arguments.find(s => s.startsWith("--setup-run=")).slice("--setup-run=".length)
    readonly property var win: shell.setupWindow

    function expect(ok, what) {
        if (!ok)
            throw new Error(what);
    }

    // The control named `name` in the setup window.
    function control(name, text) {
        const find = item => (text ? item.visible && "clicked" in item && item.text === text : item.objectName === name)
            ? item : [...item.children].reduce((hit, c) => hit || find(c), null);
        return find(win.contentItem);
    }

    // Clicks the control named `name` in the setup window.
    function click(name) {
        const control = check.control(name);
        expect(control && control.visible, "no " + name);
        control.click();
        expect(control.checked, name + " not chosen");
    }

    function quit() {
        shell.finishClose();
    }

    readonly property var runs: ({
            quit: () => {
                expect(win && win.visible && win.firstRun, "not open on the first start");
                expect(!shell.updateTimer.running, "the update check did not wait");
                // Only names and places: nothing is read before Finish.
                expect(win.sources.some(s => s.id === "ssh_config") && win.sources.every(s => s.count === undefined), "sources " + JSON.stringify(win.sources));
                expect(win.picked.length === 0, "an import is ticked by default");
                // Only a program found here can be ticked; the test home has an ssh config.
                expect(win.sources.find(s => s.id === "ssh_config").found === true, "ssh config not found");
                for (const s of win.sources)
                    expect(typeof s.found === "boolean" && control("source-" + s.id).enabled === s.found, "box of " + s.id + " " + JSON.stringify(s));
            },
            skip: () => {
                expect(win && win.visible && win.firstRun, "not open again after quitting");
                win.updatesBox.click();
                expect(!win.updatesBox.checked, "update check stayed selected");
                control("", "Skip").click();
                expect(!win.visible && shell.controller.setupState() === "done", "still not answered");
                expect(shell.updateTimer.running, "the update timer did not start");
            },
            menu: () => {
                expect(!win, "opened by itself though done");
                shell.shellActions.actions["settings.setup"].trigger();
                expect(win.visible && !win.firstRun && !win.updatesBox.checked, "not open from the menu");
                click("source-ssh_config");
                click("sidebar_side-right");
                Probe.key(win, Qt.Key_Escape, Qt.NoModifier, "");
                expect(!win.visible && !shell.sidebarRight && shell.importHost.lastMessage === "", "Escape applied the changes or started the import");
                shell.shellActions.actions["settings.setup"].trigger();
                expect(win.visible && win.picked.length === 0, "Cancel retained the checked import");
                click("source-ssh_config");
                expect(!shell.sidebarRight, "the panel starts on the right");
                ["ui_theme-light", "ui_theme-dark", "accent_color-#e9643a", "accent_color-#b875dc", "sidebar_side-right", "paste_on_right_click", "session_restore"].forEach(click);
                expect(!shell.sidebarRight, "changed before Finish");
                control("", "Finish").click();
                expect(!win.visible, "still open");
                expect(shell.sidebarRight, "the panel did not move");
                expect(shell.importHost.lastMessage.startsWith("Imported 2 host(s)"), "message " + shell.importHost.lastMessage);
                expect(shell.vaultHost.messageWindow.visible, "the result is not shown");
            },
            // The restart hint comes and goes with the colors; the window keeps its height.
            hint: () => {
                win.startTheme = "light";
                click("ui_theme-light");
                return () => {
                    const before = win.height;
                    click("ui_theme-auto");
                    return () => expect(win.height === before, "Automatic changed the height from " + before + " to " + win.height);
                };
            },
            ask: () => {
                if (Qt.platform.os !== "windows") {
                    win.finish(); // no question elsewhere
                    return;
                }
                win.pick("putty", true);
                win.finish();
                const box = shell.vaultHost.messageWindow;
                expect(box && box.visible && box.title === "Import sessions" && box.text.includes("saved by PuTTY") && box.croc === "warning", "no question before reading");
                expect(shell.importHost.lastMessage === "", "imported before the answer");
                box.reject();
                expect(shell.importHost.lastMessage === "", "imported after Skip Import");
            },
            finish: () => {
                control("", "Finish").click();
                expect(!win.visible && shell.importHost.lastMessage === "", "imported without a tick");
            },
            offer: () => {
                expect(!win && shell.controller.setupState() === "offer" && shell.updateTimer.running, "an older config is not a first run");
                shell.setupOffer = true; // hidden in smoke-test mode
                expect(shell.setupBanner.visible, "no banner");
                shell.setupBanner.visible = false; // its × does this
                expect(shell.controller.setupState() === "done" && !shell.setupOffer, "the × is not remembered");
                expect(!shell.lookOffer, "two banners");
                shell.setupOffer = true;
                shell.setupBanner.actions[0].trigger();
                expect(win && win.visible && !win.firstRun, "Set Up on the banner did not open the setup window");
                const picker = shell.importHost.pickers.restore;
                picker.options |= FileDialog.DontUseNativeDialog;
                const link = control("", "Restore a backup…"); // a LinkButton has no click() in every style
                const at = link.mapToItem(null, link.width / 2, link.height / 2);
                Probe.click(win, at.x, at.y, Qt.LeftButton, 1, Qt.NoModifier);
                expect(!win.visible && picker.visible, "Restore did not close setup before opening its picker");
                picker.close();
            },
            "look-no": () => {
                expect(!win && shell.controller.offerLook(), "the look is not offered");
                shell.lookOffer = true; // hidden in smoke-test mode
                expect(shell.lookBanner.visible, "no banner");
                shell.lookBanner.actions[1].trigger();
                expect(!shell.controller.offerLook() && !shell.lookOffer, "the × is not remembered");
            },
            "look-yes": () => {
                shell.lookOffer = true;
                shell.lookBanner.actions[0].trigger();
                expect(!shell.lookBanner.visible && !shell.controller.offerLook(), "still offered");
                expect(shell.restartBox.visible, "no question about the restart");
                shell.restartBox.close();
            }
        })

    // What a run returned: its next step, once the window is laid out again.
    property var next: null

    Timer {
        id: timer

        interval: 800
        running: true
        onTriggered: {
            try {
                check.next = (check.next || check.runs[check.run])();
            } catch (e) {
                console.error("termigator setup smoke: FAILED in " + check.run + ": " + e.message);
                Qt.exit(1);
                return;
            }
            if (check.next) {
                timer.restart();
                return;
            }
            console.log("termigator setup smoke: done");
            const shown = check.win && check.win.visible ? check.win.contentItem : null;
            if (!shown || !shown.grabToImage(r => {
                r.saveToFile(check.shell.controller.smokeTestShot);
                check.quit();
            }))
                check.quit();
        }
    }
}
