import QtQuick

// Offscreen check of the warning crocodile (tests/warning_smoke.rs). The config holds "silent",
// a local port that accepts and sends nothing (no SSH greeting): the connection test (opened from the
// host list and from the editor) show croc-warning instead of the pass, a refused port still shows the
// failure, and the warning message box and the import question carry croc-warning too. Grabs the
// test window next to the smoke shot (probe-editor.png); quits with 0.
Item {
    id: check

    required property var shell
    property int step: 0
    property var panel: null
    property var editor: null
    property var test: null
    property var tools: null

    function fail(reason) {
        console.error("termigator warning smoke: FAILED at step " + step + ": " + reason);
        Qt.exit(1);
    }

    function expect(ok, what) {
        if (!ok)
            throw new Error(what);
    }

    function all(item, pred, out) {
        out = out || [];
        if (pred(item))
            out.push(item);
        for (const c of item.children)
            all(c, pred, out);
        return out;
    }

    function croc(root) {
        return all(root, i => i.objectName === "statusCroc")[0];
    }

    // The status crocodile in `root` shows croc-<name>.png and the image is loaded.
    function shows(root, name) {
        const img = croc(root);
        expect(img, "no status crocodile");
        expect(String(img.source).endsWith("/croc-" + name + ".png") && img.status === Image.Ready, "crocodile " + img.source + " status " + img.status + ", wanted " + name);
    }

    function grab(item, file) {
        const path = String(shell.controller.smokeTestShot).replace(/[^\/\\]+$/, file);
        item.grabToImage(r => console.log("termigator warning smoke: grab " + file, r.saveToFile(path)));
    }

    function silentRow() {
        for (let r = 0; r < panel.list.count; ++r)
            if (panel.hosts.row(r).label === "silent")
                return r;
        return -1;
    }

    function silentJson() {
        return panel.hosts.entryJson("connection", panel.hosts.row(silentRow()).index);
    }

    readonly property var steps: [
        () => {
            panel = all(shell.contentItem, i => i.objectName === "hostsPanel")[0];
            expect(panel && silentRow() >= 0, "no host list or no 'silent' host");
            tools = all(shell.contentItem, i => "lastNotice" in i)[0];
            panel.testConnection(panel.hosts.row(silentRow()).index);
            test = tools.lastTest;
            expect(test && test.visible && test.title === "Test connection — silent", "the host list opened " + (test && test.title));
        },
        // The host list's test: reachable, no greeting -> the warning; the steps are icons, not glyphs.
        () => {
            if (test.running)
                return false;
            expect(test.outcome === true && test.doubtful === true && test.headline.includes("is reachable"), "report " + test.headline);
            shows(test.contentItem, "warning");
            const marks = all(test.contentItem, i => i.objectName === "stepMark").map(i => String(i.source)).filter(s => s !== "");
            expect(marks.length === test.steps.length && marks.includes("emblem-success") && marks.includes("emblem-information"), "step icons " + JSON.stringify(marks));
            test.close();
        },
        () => {
            test = tools.testConnection(JSON.stringify({
                "label": "refused",
                "host": "127.0.0.1",
                "port": 1,
                "user": "u"
            }));
        },
        () => {
            if (test.running)
                return false;
            expect(test.outcome === false && !test.doubtful, "refused report " + test.headline);
            shows(test.contentItem, "failed");
            test.close();
            // The editor's own test of the same host.
            editor = shell.openEditor("ssh", silentJson(), "", () => {});
            const button = all(editor.contentItem, i => "clicked" in i && "text" in i && String(i.text).replace("&", "") === "Test connection…")[0];
            expect(button, "no Test connection button");
            button.clicked();
        },
        () => {
            const host = all(shell.contentItem, i => "lastTest" in i && "messageWindow" in i)[0];
            test = host && host.lastTest;
            if (!test || test.running)
                return false;
            expect(test.outcome === true && test.doubtful === true, "editor test " + test.outcome + " " + test.doubtful);
            shows(test.contentItem, "warning");
            // A grab of the content leaves out the window's own colour: put it under the content.
            Qt.createQmlObject('import QtQuick; Rectangle { anchors.fill: parent; z: -1 }', test.contentItem).color = test.color;
            grab(test.contentItem, "probe-editor.png");
        },
        () => {
            test.close();
            editor.reject();
            // Every warning message box: the crocodile, from a resource that loads.
            const dialogs = all(shell.contentItem, i => "warningBox" in i)[0];
            expect(dialogs && dialogs.warningBox.crocSource().endsWith("/croc-warning.png"), "warning box crocodile");
            // The question before other programs' sessions are read.
            shell.vaultHost.ask("Import sessions", "text", shell, "Import", () => {}, "Skip Import", "warning");
        },
        () => {
            const box = shell.vaultHost.messageWindow;
            expect(box && box.visible && box.croc === "warning", "import question");
            const img = all(box.contentItem, i => "sourceSize" in i && String(i.source).endsWith("/croc-warning.png"))[0];
            expect(img && img.visible && img.status === Image.Ready, "import question crocodile");
            box.reject();
        }
    ]

    Timer {
        interval: 200
        repeat: true
        running: true
        property int waited: 0
        onTriggered: {
            if (check.step >= check.steps.length) {
                running = false;
                console.log("termigator warning smoke: ok");
                Qt.callLater(() => check.shell.finishClose());
                return;
            }
            let done;
            try {
                done = check.steps[check.step]();
            } catch (e) {
                check.fail(e.message);
                running = false;
                return;
            }
            if (done === false && (waited += interval) < 15000)
                return;
            if (done === false) {
                check.fail("timed out");
                running = false;
                return;
            }
            waited = 0;
            check.step++;
        }
    }
}
