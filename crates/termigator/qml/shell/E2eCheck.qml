import QtQuick
import QtQuick.Dialogs

// End-to-end check (tests/e2e_ssh.rs): the app against a real OpenSSH server (the tg-e2e container
// of scripts/e2e-sshd.sh) reached through the test's TCP proxy, which counts the connections
// (one per login) and can hold each one back to make the login slow. The test passes the scenario
// (`--e2e=<name>`) and the connection entry (`--e2e-entry=<json>`), then checks the proxy, the
// server and the leftover processes after this side quits.
//
// Every step runs every 100 ms until it returns something other than false (30 s at most).
// Markers on stderr: `E2E_STEP <name>` when a step is done, `E2E_DONE` at the end.
Item {
    id: check

    required property var shell
    property var panel: null
    property var files: null
    property int step: 0
    property int waited: 0
    property bool failed: false
    property bool sawWait: false
    property bool opened: false
    property bool asUserAsked: false
    property bool cded: false
    property var moved: null

    function arg(name) {
        return Qt.application.arguments.filter(a => a.startsWith(name + "=")).map(a => a.slice(name.length + 1))[0] || "";
    }

    readonly property string scenario: arg("--e2e")
    readonly property string entryJson: arg("--e2e-entry")

    function fail(reason) {
        failed = true;
        console.error("E2E_FAILED " + scenario + " at step " + step + " (" + steps[step].name + "): " + reason);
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

    function findShown(name, item) {
        if (item.objectName === name && item.visible)
            return item;
        for (const c of item.children) {
            const f = findShown(name, c);
            if (f)
                return f;
        }
        return null;
    }

    function footerShown(tab) {
        const pane = tab ? shell.panesArea.viewOf(tab) : null;
        if (pane && pane.windowId > 0) {
            const view = pane.views[tab.tabId];
            return !!view && findShown("resourceFooterContent", view) !== null;
        }
        const footer = find("sharedResourceFooter", shell.footer);
        return !!tab && tab === shell.panesArea.activeTab && footer.visible
                && footer.core === shell.panesArea.activeView?.footerCore && footer.hasData;
    }

    // The Files side panel follows the active session; created lazily on the first visit.
    function showFiles() {
        shell.sideTabBar.currentIndex = 1;
        panel = find("filesPanel", shell.contentItem);
        files = panel ? panel.files : null;
        return files !== null;
    }

    function listed() {
        return files.hasTarget && files.cwd !== "" && !files.busy;
    }

    // Every `name:state` of `wanted` is a row of the first host.
    function workloadsShown(wanted) {
        const discovery = find("hostsPanel", shell.contentItem).workloadDiscovery;
        const rows = discovery.results[discovery.hostKeys[0]]?.rows ?? [];
        const shown = rows.map(row => row.name + ":" + row.state);
        return wanted.split(",").every(w => w === "" || shown.includes(w));
    }

    readonly property var start: {
        "name": "ready",
        "fn": () => {
            if (!shell.openConnection || !shell.sideTabBar)
                return false;
            expect(entryJson !== "", "no --e2e-entry");
        }
    }

    readonly property var quit: {
        "name": "quit",
        "fn": () => {
            console.info("E2E_DONE");
            shell.requestQuit();
        }
    }

    function twoTabs(footer) {
        return [start,
            {
                "name": "open two",
                "fn": () => {
                    shell.openConnection(entryJson);
                    shell.openConnection(entryJson);
                }
            },
            {
                // The one waiting for the other's login too.
                "name": "both log in",
                "fn": () => shell.panesArea.tabList.length === 2 && shell.panesArea.tabList.every(t => t.connecting)
            },
            {
                "name": "files lists",
                "fn": () => showFiles() && listed()
            },
            {
                "name": "settle",
                // The startup commands of both tabs run after their login.
                "fn": () => check.hold(3000)
            },
            {
                "name": "both connected",
                "fn": () => shell.panesArea.tabList.every(t => t.live && !t.connecting)
            },
            {
                // The footer reads over the tab's master (the test still counts one login).
                "name": footer ? "footer shows the host" : "no footer",
                "fn": () => footerShown(shell.panesArea.activeTab) === footer
            }, quit];
    }

    // ---- "tour": the Files panel's actions on the real server

    function rowOf(name) {
        for (let r = 0; r < panel.list.list.count; ++r)
            if (panel.list.info(r).name === name)
                return r;
        return -1;
    }

    function localRow(name) {
        for (let r = 0; r < panel.local.model; ++r)
            if (panel.local.rowInfo(r).name === name)
                return r;
        return -1;
    }

    // Nothing running: no listing in flight and every transfer ended.
    function idle() {
        return !files.busy && jobs().every(j => j.state === "done" || j.state === "failed" || j.state === "cancelled");
    }

    function shown(name) {
        return idle() && rowOf(name) >= 0;
    }

    function answer(button, role) {
        if (!panel.askBox.visible)
            return false;
        panel.askBox.buttonClicked(button, role);
        panel.askBox.close();
        return true;
    }

    // Accepts an open file / folder picker with `path`.
    function pick(picker, path, folder) {
        if (!picker.visible)
            return false;
        if (folder)
            picker.selectedFolder = panel.pathToUrl(path);
        else
            picker.selectedFile = panel.pathToUrl(path);
        picker.accepted();
        picker.close();
        return true;
    }

    // A step that runs once nothing is in flight.
    function act(name, fn) {
        return {
            "name": name,
            "fn": () => idle() && fn() !== false
        };
    }

    function when(name, fn) {
        return {
            "name": name,
            "fn": fn
        };
    }

    // As `find`, through popups too (they are no child items).
    function findPopup(name, item) {
        if (item.objectName === name)
            return item;
        for (const list of [item.children || item.data || [], item.resources || [], item.contentData || []]) {
            for (const c of Array.from(list)) {
                const f = findPopup(name, c);
                if (f)
                    return f;
            }
        }
        return null;
    }

    function drag(name, dx) {
        const g = find(name, panel);
        g.dragTo(dx);
        g.committed();
    }

    function columns() {
        const l = panel.list;
        for (const name of ["colPermissions", "colOwner"]) {
            l.openHeaderMenu();
            const menu = findPopup("fileHeaderMenu", l);
            for (let i = 0; i < menu.count; ++i)
                if (menu.itemAt(i).objectName === name)
                    menu.itemAt(i).click();
            menu.close();
        }
        expect(l.showPermissions && l.showOwner, "columns off");
        drag("grip0", 40);
        drag("grip1", 20);
        find("grip0", panel).doubleClicked(null);
        expect(l.fitWidth(0) > 0, "fit");
        l.resetWidths();
        expect(l.menuTexts(rowOf("a.txt")) !== "" && l.menuTexts(rowOf("sub")) !== "" && l.menuTexts(-1) !== "", "no menus");
    }

    function localColumns() {
        const l = panel.local;
        l.setWidth("size", 120);
        l.saveWidths();
        expect(l.widthFor("size") === 120 && l.fixedWidth() > 0 && l.fitWidth(0) > 0, "local widths");
        l.resetWidths();
        l.selection = [localRow("up2.txt")];
        expect(l.menuTexts(localRow("up2.txt")) !== "" && l.selectedPaths().length === 1, "local selection");
    }

    function tour() {
        const root = arg("--e2e-root");
        const local = arg("--e2e-local");
        let sync = null;
        return [start, openAndList(),
            act("enter the folder", () => {
                for (const d of [panel.dialogs.openDialog, panel.dialogs.folderDialog, panel.saveDialog])
                    d.options |= FileDialog.DontUseNativeDialog;
                panel.goTo(root);
            }),
            when("folder listed", () => files.cwd === root && shown("a.txt")),
            act("columns", columns),
            act("bookmark", () => {
                panel.fillBookmarks();
                panel.bookmarkMenu.itemAt(0).run();
                panel.fillBookmarks();
                expect(panel.bookmarkMenu.count > 2, "no bookmark kept");
            }),
            act("new folder", () => panel.mkdir()),
            when("name it", () => {
                if (!panel.prompt.visible)
                    return false;
                panel.prompt.field.text = "newdir";
                panel.prompt.accept();
            }),
            when("made", () => shown("newdir")),
            act("rename", () => panel.rename(rowOf("newdir"))),
            when("rename it", () => {
                if (!panel.prompt.visible)
                    return false;
                panel.prompt.field.text = "renamed";
                panel.prompt.accept();
            }),
            when("renamed", () => shown("renamed")),
            act("permissions", () => panel.permissions([rowOf("a.txt")])),
            when("set them", () => {
                const d = panel.permissionsDialog;
                if (!d.visible)
                    return false;
                const other = find("perm8", d.contentItem);
                other.toggle();
                other.toggled();
                const octal = find("permOctal", d.contentItem);
                octal.text = "0600";
                octal.textEdited();
                d.accept();
            }),
            act("delete", () => panel.deleteRows([rowOf("renamed")])),
            when("confirm", () => answer(MessageDialog.Yes, MessageDialog.YesRole)),
            when("deleted", () => idle() && rowOf("renamed") < 0),
            act("upload", () => panel.uploadPaths([local + "/up1.txt"], -1)),
            when("uploaded", () => shown("up1.txt")),
            act("upload again", () => panel.uploadPaths([local + "/up1.txt"], -1)),
            when("skip the clash", () => answer(MessageDialog.No, MessageDialog.NoRole)),
            act("upload picker", () => panel.uploadFiles()),
            when("pick a file", () => pick(panel.dialogs.openDialog, local + "/up2.txt", false)),
            when("picked file there", () => shown("up2.txt")),
            act("upload folder", () => panel.uploadFolder()),
            when("pick a folder", () => pick(panel.dialogs.folderDialog, local + "/updir", true)),
            when("folder there", () => shown("updir")),
            act("drop files", () => expect(panel.dropUrls([panel.pathToUrl(local + "/drop.txt")], 100000), "drop refused")),
            when("dropped", () => shown("drop.txt")),
            act("download one", () => panel.downloadEntry(rowOf("a.txt"))),
            when("save it", () => pick(panel.saveDialog, local + "/dl_a.txt", false)),
            act("download many", () => panel.downloadMany([rowOf("a.txt"), rowOf("sub")])),
            when("into a folder", () => pick(panel.dialogs.folderDialog, local + "/dlmany", true)),
            when("overwrite sub", () => answer(MessageDialog.Yes, MessageDialog.YesRole)),
            act("two panes", () => panel.setTwoPane(true)),
            when("local pane", () => !!panel.local),
            act("local folder", () => panel.local.goTo(local)),
            when("local listed", () => localRow("up1.txt") >= 0),
            act("local columns", localColumns),
            act("download beside", () => {
                panel.list.selection = [rowOf("big.bin")];
                panel.downloadSelected();
            }),
            when("beside", () => idle() && localRow("big.bin") >= 0),
            act("drop remote rows", () => panel.downloadDropped(files.dragPayload(JSON.stringify([rowOf("a.txt")])), local + "/dlmany/sub")),
            act("upload selected", () => {
                panel.local.selection = [localRow("side.txt")];
                panel.local.uploadSelected();
            }),
            when("side uploaded", () => shown("side.txt")),
            act("compare", () => {
                sync = panel.synchronize(local + "/sync");
                expect(sync !== null, "no sync dialog");
            }),
            when("dialog up", () => {
                if (!sync.opened)
                    return false;
                sync.compare();
            }),
            when("plan", () => {
                if (!sync.runnable)
                    return false;
                sync.synchronize(true);
            }),
            when("synchronized", () => idle() && check.hold(1500)),
            act("close the dialog", () => sync.close()),
            act("transfers", () => {
                const view = panel.transfersView;
                const ids = jobs().map(j => j.id);
                view.select(ids[0], Qt.NoModifier);
                view.select(ids[1], Qt.ShiftModifier);
                view.select(ids[0], Qt.ControlModifier);
                view.menu(ids[0]);
            }),
            act("path field", () => {
                panel.setTwoPane(false);
                panel.pathField.text = root + "/sub";
                panel.pathField.accepted();
            }),
            when("in sub", () => files.cwd === root + "/sub" && idle()),
            act("up", () => panel.goUp()),
            when("back", () => files.cwd === root && shown("sub")),
            act("enter", () => panel.activate(rowOf("sub"))),
            when("entered", () => files.cwd === root + "/sub" && idle()),
            quit];
    }

    readonly property var scenarios: ({
            // Two tabs to one host started in the same tick (like a session restore): the second
            // waits at the ControlMaster gate and rides the first one's master — one login.
            "two_tabs": twoTabs(true),
            "tour": tour(),
            // The same with ControlMaster off: every tab logs in, and the footer never does.
            "two_tabs_apart": twoTabs(false),
            // The login prints no greeting: the bootstrap read the system from os-release.
            "system": [start,
                {
                    "name": "open",
                    "fn": () => shell.openConnection(entryJson)
                },
                {
                    "name": "the host's system",
                    "fn": () => shell.panesArea.tabList[0]?.conn.distro === "ubuntu"
                }, quit],
            // The footer through its own shell (Windows' way, TERMIGATOR_FOOTER_SHELL): two tabs of one
            // host share it, and a tab moved to a window of its own keeps it. The test counts logins.
            "footer_shell": [start,
                {
                    "name": "open two",
                    "fn": () => {
                        shell.openConnection(entryJson);
                        shell.openConnection(entryJson);
                    }
                },
                {
                    "name": "footer shows the host",
                    "fn": () => footerShown(shell.panesArea.activeTab)
                },
                {
                    "name": "switch",
                    "fn": () => shell.panesArea.cycleTab(1)
                },
                {
                    "name": "the other tab's footer too",
                    "fn": () => footerShown(shell.panesArea.activeTab)
                },
                {
                    "name": "detach",
                    "fn": () => {
                        check.moved = shell.panesArea.activeTab;
                        shell.panesArea.detachTab(check.moved);
                    }
                },
                {
                    "name": "its new view too",
                    "fn": () => footerShown(check.moved) && check.hold(3000)
                },
                {
                    // The last session takes the connection along: the next one needs a login again.
                    "name": "close both",
                    "fn": () => shell.panesArea.tabList.slice().forEach(t => shell.panesArea.closeTab(t, false, true))
                },
                {
                    "name": "closed",
                    "fn": () => shell.panesArea.tabList.length === 0 && check.hold(2000)
                },
                {
                    "name": "open again",
                    "fn": () => shell.openConnection(entryJson)
                },
                {
                    "name": "footer again",
                    "fn": () => footerShown(shell.panesArea.activeTab)
                }, quit],
            // Files opened while the tab is still logging in (the proxy holds the login back):
            // the listing waits at the gate for the tab's master instead of a login of its own.
            "files_waits": [start,
                {
                    "name": "open tab and files",
                    "fn": () => {
                        shell.openConnection(entryJson);
                        expect(showFiles(), "no Files panel");
                    }
                },
                {
                    "name": "files lists",
                    "fn": () => {
                        // Evidence for the test that the gate's wait path ran (not a fast login).
                        if (!check.sawWait && files.status.indexOf("Waiting for the terminal") >= 0) {
                            check.sawWait = true;
                            console.info("E2E_SAW_WAIT");
                        }
                        return listed();
                    }
                },
                {
                    "name": "settle",
                    "fn": () => check.hold(1000)
                }, quit],
            // Several uploads at once to the home folder: all through the tab's master.
            "upload": [start, openAndList(), startUpload(),
                {
                    "name": "uploads done",
                    "fn": () => {
                        const j = jobs();
                        if (!j.every(x => x.state === "done" || x.state === "failed" || x.state === "cancelled"))
                            return false;
                        expect(j.every(x => x.state === "done"), "jobs " + JSON.stringify(j.map(x => x.state + ":" + x.error)));
                    }
                }, quit],
            // Quit while uploads run (the proxy throttles them): no scp may outlive the app.
            "quit_mid_upload": [start, openAndList(), startUpload(),
                {
                    "name": "uploading",
                    "fn": () => jobs().some(x => x.state === "running") && check.hold(1500)
                }, quit],
            // Containers under the host in Hosts: listed after the login with their states
            // (`--e2e-states=web:running,…`), then again on Refresh (`--e2e-then=…`), with no login
            // of their own. `--e2e-shot=<png>` keeps a picture.
            "workloads": [start,
                {
                    "name": "open",
                    "fn": () => shell.openConnection(entryJson)
                },
                {
                    "name": "containers listed",
                    "fn": () => workloadsShown(arg("--e2e-states")) && check.hold(500)
                },
                {
                    // The login may have brought Files to the front.
                    "name": "counter shown",
                    "fn": () => {
                        shell.sideTabBar.currentIndex = 0;
                        const running = arg("--e2e-states").split(",").filter(w => w.endsWith(":running")).length;
                        const toggle = findShown("workloadToggle", find("hostsPanel", shell.contentItem));
                        return !!toggle && Number(toggle.text.split(" / ")[0]) >= running;
                    }
                },
                {
                    "name": "picture",
                    "fn": () => arg("--e2e-shot") === "" || find("hostsPanel", shell.contentItem).grabToImage(r => r.saveToFile(arg("--e2e-shot")))
                },
                {
                    "name": "refresh",
                    "fn": () => {
                        if (arg("--e2e-then") !== "")
                            find("hostsPanel", shell.contentItem).refreshWorkloads(0);
                        return undefined;
                    }
                },
                {
                    "name": "new states",
                    "fn": () => workloadsShown(arg("--e2e-then")) && check.hold(500)
                }, quit],
            // Files as another user (`sudo su - func`): the long-lived `ssh -tt` rides the
            // tab's master — one login — lists func's home, then Stop ends it.
            "as_user": [start, openAndList(), asUserReady(),
                {
                    "name": "stop as user",
                    "fn": () => files.stopAsUser()
                },
                {
                    "name": "as user off",
                    "fn": () => panel.asUser.state === "off" && listed()
                }, quit],
            // As another user started while the tab still logs in (the proxy holds the login):
            // the shell waits at the gate. Then quit with the shell still up: it ends with the app.
            "as_user_waits": [start,
                {
                    "name": "open tab, files and as user",
                    "fn": () => {
                        shell.openConnection(entryJson);
                        if (!showFiles() || !files.hasTarget)
                            return false;
                        files.startAsUser();
                        check.asUserAsked = true;
                    }
                }, asUserReady(), quit],
            // The panel's position is per terminal tab (R21): two tabs whose shells cd to /tmp,
            // Files browsed to /etc in tab A — tab B brings Files back to /tmp, returning to A
            // goes back to /etc, the folder Files showed when A was left.
            "follow_per_tab": [start,
                {
                    "name": "open two",
                    "fn": () => {
                        shell.openConnection(entryJson);
                        shell.openConnection(entryJson);
                    }
                },
                {
                    "name": "both shells in tmp",
                    "fn": () => {
                        const area = shell.panesArea;
                        if (!area || area.tabList.length !== 2)
                            return false;
                        if (!area.tabList.every(t => t.session && t.session.remoteCwd !== ""))
                            return false;
                        if (!check.cded) {
                            area.tabList.forEach(t => t.session.ext.sendText("cd /tmp\n"));
                            check.cded = true;
                        }
                        return area.tabList.every(t => t.session.remoteCwd === "/tmp")
                            && showFiles() && listed() && files.cwd === "/tmp";
                    }
                },
                {
                    // The tab opened last (B) is in front: browse in A, the first one.
                    "name": "switch to tab A",
                    "fn": () => check.switchTab(0)
                },
                {
                    "name": "files on A's tmp",
                    "fn": () => listed() && files.cwd === "/tmp"
                },
                {
                    "name": "browse to etc",
                    "fn": () => {
                        if (!listed())
                            return false;
                        files.navigate("/etc");
                    }
                },
                {
                    "name": "etc shown",
                    "fn": () => {
                        if (listed() && files.cwd === "/etc")
                            return true;
                        if (!files.busy && files.cwd !== "")
                            files.navigate("/etc");
                        return false;
                    }
                },
                {
                    "name": "switch to tab B",
                    "fn": () => check.switchTab(1)
                },
                {
                    "name": "files follows B to tmp",
                    "fn": () => listed() && files.cwd === "/tmp"
                },
                {
                    "name": "switch back to tab A",
                    "fn": () => check.switchTab(0)
                },
                {
                    "name": "files back to etc",
                    "fn": () => listed() && files.cwd === "/etc"
                }, quit]
        })

    function asUserReady() {
        return {
            "name": "as user lists func's home",
            "fn": () => {
                if (!check.asUserAsked && listed()) {
                    files.startAsUser();
                    check.asUserAsked = true;
                }
                const st = panel.asUser ? panel.asUser.state : "";
                if (st === "failed")
                    return fail("as user failed: " + files.asUser);
                return st === "ready" && listed() && names().indexOf("FUNC_FILE") >= 0;
            }
        };
    }

    function names() {
        const out = [];
        for (let i = 0; i < panel.list.list.count; ++i)
            out.push(JSON.parse(files.rowInfo(i)).name);
        return out;
    }

    // The tab of `scenarios`' follow_per_tab: both tabs sit in the first pane, in creation order.
    function switchTab(index) {
        const area = shell.panesArea;
        const tab = area.tabList[index];
        const pv = area.viewOf(tab);
        area.select(pv, pv.tabIds.indexOf(tab.tabId));
    }

    // Functions, not properties: `scenarios` may be evaluated before later properties.
    function openAndList() {
        return {
        "name": "open and list",
        "fn": () => {
            if (!check.opened) {
                shell.openConnection(entryJson);
                check.opened = true;
            }
            return showFiles() && listed();
        }
        };
    }

    function startUpload() {
        return {
        "name": "start upload",
        "fn": () => {
            const local = arg("--e2e-local");
            const names = arg("--e2e-files").split(",");
            expect(local !== "" && names.length > 0, "no --e2e-local / --e2e-files");
            panel.uploadPaths(names.map(n => local + "/" + n), -1);
        }
        };
    }

    function jobs() {
        return JSON.parse(panel.transfers.jobsJson());
    }

    readonly property var steps: scenarios[scenario] || [
        {
            "name": "scenario",
            "fn": () => fail("unknown scenario '" + scenario + "'")
        }
    ]

    property real heldSince: 0

    // A step that only lets time pass: false until `ms` went by since it first ran.
    function hold(ms) {
        const now = Date.now();
        if (heldSince === 0)
            heldSince = now;
        if (now - heldSince < ms)
            return false;
        heldSince = 0;
        return true;
    }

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
                if (check.waited > 30000)
                    check.fail("timed out waiting; files status=" + (check.files ? check.files.status : "-"));
                return;
            }
            console.info("E2E_STEP " + s.name);
            check.waited = 0;
            ++check.step;
        }
    }
}
