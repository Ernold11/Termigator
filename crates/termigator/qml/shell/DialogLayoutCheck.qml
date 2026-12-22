import QtQuick
import QtQuick.Window

// Offscreen check (tests/dialog_layout_smoke.rs, R11): every dialog built on a frame
// (VaultDialog, ToolDialog, EditorDialog) and the settings window keeps its footer (the buttons)
// below the content and inside the window, in three states: as opened; made as small as it
// allows (a kept size or the user's resize); and with content that grows while it is open (a long
// message added to it). Grown content must grow the window up to the screen, or scroll.
// Geometry is compared, nothing is judged by eye; with TERMIGATOR_SMOKE_TEST each state is also
// grabbed to <shot>-<dialog>-<state>.png for review.
Item {
    id: check

    required property var shell
    property var queue: []
    property var current: null
    property bool popup: false
    property string name: ""
    property int phase: 0
    property var grown: null
    property int failures: 0
    readonly property string longMessage: 'import QtQuick.Layouts; import org.kde.kirigami as Kirigami; Kirigami.InlineMessage { Layout.fillWidth: true; visible: true; type: Kirigami.MessageType.Warning; text: "' + "A long message that a dialog can show while it is open, wrapped over several lines. ".repeat(12) + '" }'
    readonly property string shotBase: {
        const s = Qt.application.arguments.find(a => a.startsWith("--layout-shots="));
        return s ? s.slice("--layout-shots=".length) : "";
    }

    function hosts() {
        const find = item => {
            if (item.objectName === "hostsPanel")
                return item;
            for (const c of item.children) {
                const hit = find(c);
                if (hit)
                    return hit;
            }
            return null;
        };
        return find(shell.contentItem);
    }

    function fail(why) {
        failures++;
        console.error("termigator layout check: " + name + " [" + ["opened", "smallest", "grown"][phase] + "] " + why);
    }

    function rectIn(item, win) {
        const p = item.mapToItem(win.contentItem, 0, 0);
        return {
            x: p.x,
            y: p.y,
            w: item.width,
            h: item.height
        };
    }

    function shown(item) {
        for (let i = item; i; i = i.parent)
            if (!i.visible || i.opacity === 0)
                return false;
        return item.width > 0 && item.height > 0;
    }

    // The DialogBody (a ScrollView with `column` and `screenHeight`) and every DialogButtonBox.
    function collect(item, out) {
        if (item.screenHeight !== undefined && item.column !== undefined)
            out.body = item;
        else if (item.standardButtons !== undefined && item.buttonLayout !== undefined)
            out.boxes.push(item);
        for (const c of item.children)
            collect(c, out);
        return out;
    }

    // Controls and texts outside the button boxes, each as the part of it that is not clipped away
    // (a scrolled-out field is not "under" the buttons).
    function leaves(item, win, boxes, clipRect, out) {
        if (!item.visible || item.opacity === 0 || boxes.indexOf(item) >= 0)
            return out;
        const raw = rectIn(item, win);
        let r = raw;
        if (clipRect)
            r = cut(r, clipRect);
        const control = isControl(item);
        const isLeaf = !boxes.some(b => holds(item, b)) && (control || (item.text !== undefined && item.font !== undefined && item.text !== ""));
        if (isLeaf && r.w > 2 && r.h > 2) {
            out.push({
                item: item,
                r: r,
                raw: raw
            });
            if (control)
                return out; // a control's own parts are the control
        }
        const inner = item.clip ? (clipRect ? cut(rectIn(item, win), clipRect) : rectIn(item, win)) : clipRect;
        for (const c of item.children)
            leaves(c, win, boxes, inner, out);
        return out;
    }

    // A Qt Quick Controls control or a text field (every Item has focusPolicy since Qt 6.7).
    function isControl(item) {
        return (item.background !== undefined && item.contentItem !== undefined) || item.cursorPosition !== undefined;
    }

    function holds(item, inner) {
        for (let p = inner; p; p = p.parent)
            if (p === item)
                return true;
        return false;
    }

    function cut(a, b) {
        const x = Math.max(a.x, b.x), y = Math.max(a.y, b.y);
        return {
            x: x,
            y: y,
            w: Math.max(0, Math.min(a.x + a.w, b.x + b.w) - x),
            h: Math.max(0, Math.min(a.y + a.h, b.y + b.h) - y)
        };
    }

    function describe(item) {
        const t = item.text !== undefined && item.text !== "" ? " \"" + String(item.text).slice(0, 30) + "\"" : "";
        return String(item).split("(")[0] + (item.objectName ? "#" + item.objectName : "") + t;
    }

    function inside(r, win) {
        return r.x >= -1 && r.y >= -1 && r.x + r.w <= win.width + 1 && r.y + r.h <= win.height + 1;
    }

    // `root`: what belongs to the dialog (a popup's item inside the main window, else the window's).
    function verify(win, root) {
        if (root !== win.contentItem) {
            // A popup lies in the window's overlay, which also covers the menu bar.
            const o = root.mapToItem(root.parent, 0, 0);
            if (o.x < -1 || o.y < -1 || o.x + root.width > root.parent.width + 1 || o.y + root.height > root.parent.height + 1)
                fail("dialog outside the window: " + JSON.stringify(o) + " " + root.width + "x" + root.height + " in " + root.parent.width + "x" + root.parent.height);
        }
        const parts = collect(root, {
            body: null,
            boxes: []
        });
        const boxes = parts.boxes.filter(shown);
        // The user made it as small as it goes: it must stay so (the content scrolls), not grow back.
        if (phase === 1 && !popup && win.height > win.minimumHeight + 1)
            fail("grew back to " + win.height + " px after being made " + win.minimumHeight + " px high");
        const screenH = Screen.desktopAvailableHeight;
        if (screenH > 0 && win.height > screenH)
            fail("window " + win.height + " px tall on a " + screenH + " px screen (the buttons are off the screen)");
        // A window without OK / Cancel (SSH keys, Tunnels: Close in its own row) has only the content checks.
        for (const box of boxes) {
            const r = rectIn(box, win);
            if (!inside(r, win))
                fail("buttons outside the window: " + JSON.stringify(r) + " in " + win.width + "x" + win.height);
            if (parts.body) {
                const b = rectIn(parts.body, win);
                if (r.y < b.y + b.h - 1 && r.y + r.h > b.y + 1 && r.x < b.x + b.w && r.x + r.w > b.x)
                    fail("buttons over the content: buttons " + JSON.stringify(r) + ", content " + JSON.stringify(b));
            }
        }
        for (const leaf of leaves(root, win, boxes, null, [])) {
            for (const box of boxes) {
                const o = cut(leaf.r, rectIn(box, win));
                if (o.w > 2 && o.h > 2) {
                    fail("under the buttons: " + describe(leaf.item) + " " + JSON.stringify(leaf.r));
                    break;
                }
            }
        }
        const body = parts.body;
        if (!body) {
            // Not a frame (the settings window has its own pages): buttons inside is all we ask.
            return;
        }
        if (!inside(rectIn(body, win), win))
            fail("content outside the window");
        const need = body.column.implicitHeight;
        const fits = need <= body.availableHeight + 1;
        // Not fitting is fine only at the screen's height (then it scrolls), or below the window's
        // minimum on purpose (the smallest state, which must scroll too).
        if (!fits && phase !== 1 && !popup && win.height < body.screenHeight - 1)
            fail("content " + Math.ceil(need) + " px in " + Math.floor(body.availableHeight) + " px and the window did not grow (" + win.height + ", screen " + body.screenHeight + ")");
        if (!fits && body.contentHeight < need - 1)
            fail("content cut off instead of scrolling");
        // Cut off on the right: a field or text that reaches past the content's edge.
        const b = rectIn(body, win);
        const right = b.x + body.leftPadding + body.availableWidth;
        for (const leaf of leaves(body.column, win, boxes, null, [])) {
            if (leaf.raw.x + leaf.raw.w > right + 2) {
                fail("cut off on the right: " + describe(leaf.item) + " ends at " + Math.ceil(leaf.raw.x + leaf.raw.w) + ", content ends at " + Math.floor(right));
                break;
            }
        }
    }

    function grab(root, then) {
        if (shotBase === "") {
            then();
            return;
        }
        // Go on without the picture when the grab does not answer (a popup being moved can drop it).
        let done = false;
        const go = () => {
            if (!done) {
                done = true;
                then();
            }
        };
        grabTimeout.callback = go;
        grabTimeout.restart();
        root.grabToImage(r => {
            r.saveToFile(shotBase + "-" + name + "-" + ["opened", "smallest", "grown"][phase] + ".png");
            go();
        });
    }

    property bool tabsDone: false

    function findTabs(item) {
        if (item.currentIndex !== undefined && item.count !== undefined && item.position !== undefined && item.contentChildren !== undefined)
            return item;
        for (const c of item.children) {
            const hit = findTabs(c);
            if (hit)
                return hit;
        }
        return null;
    }

    function tabbed(win) {
        return (name === "Ssh" || name === "Rdp") && findTabs(win.contentItem) !== null;
    }

    // The editor keeps one size while its tabs are switched: the size that fits the largest tab.
    function visitTabs(win, i, open) {
        const bar = findTabs(win.contentItem);
        if (i > 0 && (win.width !== open.w || win.height !== open.h || win.minimumWidth !== open.m))
            fail("tab " + (i - 1) + " changed the window: " + open.w + "x" + open.h + " (min width " + open.m + ") -> " + win.width + "x" + win.height + " (min width " + win.minimumWidth + ")");
        if (i >= bar.count) {
            bar.currentIndex = 0;
            tabsDone = true;
            settle.restart();
            return;
        }
        bar.currentIndex = i;
        tabTimer.callback = () => visitTabs(win, i + 1, open);
        tabTimer.restart();
    }

    function bodyOf(win) {
        return collect(win.contentItem, {
            body: null,
            boxes: []
        }).body;
    }

    function next() {
        if (current) {
            if (grown)
                grown.destroy();
            grown = null;
            current.close();
            current = null;
        }
        if (queue.length === 0) {
            console.error("termigator layout check: done, " + failures + " problem(s)");
            Qt.exit(failures === 0 ? 0 : 1);
            return;
        }
        const job = queue.shift();
        name = job.name;
        popup = job.popup === true;
        console.error("termigator layout: checking " + name);
        phase = 0;
        tabsDone = false;
        current = job.open();
        if (!current) {
            fail("did not open");
            Qt.callLater(next);
            return;
        }
        settle.restart();
    }

    function step() {
        // A popup (QQC2.Dialog) lives in the main window; it has no size of its own to shrink.
        const win = popup ? shell : current;
        const root = popup ? current.background.parent : win.contentItem; // the popup's own item
        console.error("termigator layout: " + name + " phase " + phase + " " + root.width + "x" + root.height);
        verify(win, root);
        grab(root, () => {
            if (phase === 0 && popup) {
                phase = 2;
                // Into the dialog's own column (a popup sizes itself from its single content child).
                const kids = current.contentChildren;
                const into = kids && kids.length === 1 ? (kids[0].column !== undefined ? kids[0].column : kids[0]) : current.contentItem;
                grown = Qt.createQmlObject(longMessage, into, "grown");
                settle.restart();
            } else if (phase === 0 && tabbed(win) && !tabsDone) {
                visitTabs(win, 0, {
                    w: win.width,
                    h: win.height,
                    m: win.minimumWidth
                });
            } else if (phase === 0) {
                phase = 1;
                win.height = win.minimumHeight;
                win.width = win.minimumWidth;
                settle.restart();
            } else if (phase === 1) {
                phase = 2;
                // The frame's content column: the parent of its first child (old and new frames).
                let first = null;
                for (let i = 0; win.content && i < win.content.length; i++)
                    if (win.content[i] instanceof Item && win.content[i].parent) {
                        first = win.content[i];
                        break;
                    }
                if (!first) {
                    Qt.callLater(next);
                    return;
                }
                grown = Qt.createQmlObject(longMessage, first.parent, "grown");
                settle.restart();
            } else {
                Qt.callLater(next);
            }
        });
    }

    Timer {
        id: grabTimeout

        property var callback: null

        interval: 2000
        onTriggered: if (callback)
            callback()
    }

    Timer {
        id: tabTimer

        property var callback: null

        interval: 400
        onTriggered: callback()
    }

    Timer {
        id: settle

        interval: 400 // longer than DialogBody's 300 ms "the user resized" pause
        onTriggered: {
            try {
                check.step();
            } catch (e) {
                check.fail("check error: " + e);
                Qt.callLater(check.next);
            }
        }
    }

    Component.onCompleted: {
        const vault = shell.vaultHost;
        const tools = shell.tools;
        const editor = kind => () => shell.openEditor(kind, "", "", () => {});
        queue = [
            {
                name: "MasterPassword",
                open: () => vault.openMasterPassword()
            },
            {
                name: "Credentials",
                open: () => vault.openCredentials()
            },
            {
                name: "SshKeys",
                open: () => vault.openSshKeys()
            },
            {
                name: "GenerateKey",
                open: () => vault.openGenerate(shell)
            },
            {
                name: "Choice",
                open: () => vault.openChoice("Choose", "Which one?", ["first", "second"], shell)
            },
            {
                name: "PlainPassword",
                open: () => {
                    vault.resolvePassword({
                        state: "ask"
                    }, shell, () => {});
                    return vault.lastPlain;
                }
            },
            {
                name: "Ssh",
                open: editor("ssh")
            },
            {
                name: "Rdp",
                open: editor("rdp")
            },
            {
                name: "Vnc",
                open: editor("vnc")
            },
            {
                name: "Telnet",
                open: editor("telnet")
            },
            {
                name: "Serial",
                open: editor("serial")
            },
            {
                name: "Favorite",
                open: editor("favorite")
            },
            {
                name: "Snippets",
                open: () => {
                    tools.manageSnippets();
                    return tools.lastSnippets;
                }
            },
            {
                name: "Tunnels",
                open: () => {
                    tools.openTunnels();
                    return tools.tunnelsWindow;
                }
            },
            {
                name: "BulkEdit",
                open: () => {
                    tools.bulkEdit(2, ["lab"], () => {});
                    return tools.lastBulk;
                }
            },
            {
                name: "TestConnection",
                open: () => tools.testConnection(JSON.stringify({
                        label: "web",
                        host: "127.0.0.1",
                        port: 1
                    }), "web", shell)
            },
            {
                name: "Shortcuts",
                open: () => {
                    shell.shellActions.actions["settings.shortcuts"].trigger();
                    return shell.shortcutsWindow;
                }
            },
            {
                name: "HostTips",
                open: () => {
                    const w = shell.openTips();
                    if (w.height > 480)
                        fail("the tips window is " + w.height + " high");
                    return w;
                }
            },
            {
                name: "Setup",
                open: () => {
                    shell.openSetup();
                    return shell.setupWindow;
                }
            },
            {
                name: "Prompt",
                popup: true,
                open: () => {
                    const p = hosts().prompt;
                    p.ask("Rename", "New name:", "web", null, 0, () => {}, false);
                    return p;
                }
            },
            {
                name: "DeleteFolder",
                popup: true,
                open: () => {
                    const d = hosts().deleteFolderDialog;
                    d.ask("lab", "Delete the folder “lab” and what is in it?", "", ["(top level)", "other"], () => {});
                    return d;
                }
            },
            {
                name: "ConnectionTest",
                popup: true,
                open: () => {
                    const h = hosts();
                    const d = h.testDialog;
                    d.test(h.hosts.entryJson("connection", 0));
                    return d;
                }
            },
            {
                name: "Permissions",
                popup: true,
                open: () => {
                    const c = Qt.createComponent(Qt.resolvedUrl("../files/PermissionsDialog.qml"));
                    if (c.status !== Component.Ready) {
                        console.error("termigator layout: " + c.errorString());
                        return null;
                    }
                    const d = c.createObject(shell.contentItem);
                    d.ask("/srv/www/a-rather-long-folder-name/index.html", 420, false, () => {});
                    return d;
                }
            },
            {
                name: "Preferences-0",
                open: () => {
                    shell.openPreferences();
                    const d = shell.preferencesDialog;
                    // Every other page as a job of its own, right after this one.
                    const more = [];
                    for (let i = 1; d && i < d.pageList.count; i++)
                        more.push({
                            name: "Preferences-" + i,
                            open: () => {
                                shell.openPreferences();
                                shell.preferencesDialog.pageList.currentIndex = i;
                                return shell.preferencesDialog;
                            }
                        });
                    queue = more.concat(queue);
                    return d;
                }
            }
        ];
        Qt.callLater(next);
    }
}
