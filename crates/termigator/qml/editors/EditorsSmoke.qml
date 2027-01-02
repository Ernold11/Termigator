import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Templates as T
import Termigator.Terminal.Probe

// Offscreen check (tests/editors_smoke.rs, --smoke-check=editors/EditorsSmoke.qml): opens each
// editor through shell.openEditor, fills it with real key presses where it matters, accepts and
// compares the entry handed to onAccepted. Quits with 0, or with 1 after a console.error.
Item {
    id: check

    required property var shell
    property int step: 0
    property int waited: 0
    property bool lateAnswer: false
    property bool tabbing: false
    property var dlg: null
    property var got: null
    property var quick: null
    property var pending: null

    // The EditorHost instance of ShellWindow (found by its API; ShellWindow keeps no alias for it).
    readonly property var host: all(shell.contentItem, i => "lastTest" in i && "messageWindow" in i)[0]

    function fail(reason) {
        console.error("termigator editors smoke: FAILED at step " + step + ": " + reason);
        Qt.exit(1);
    }

    function expect(ok, what) {
        if (!ok)
            fail(what);
    }

    function same(actual, wanted, what) {
        expect(JSON.stringify(actual) === JSON.stringify(wanted), what + ": got " + JSON.stringify(actual) + ", wanted " + JSON.stringify(wanted));
    }

    // All items under `item` that satisfy `pred`.
    function all(item, pred, out) {
        out = out || [];
        if (!item)
            return out;
        if (pred(item))
            out.push(item);
        for (const c of item.children)
            all(c, pred, out);
        return out;
    }

    function fields(win) {
        return all(win.contentItem, i => "placeholderText" in i && "echoMode" in i);
    }

    function passwordField(win) {
        return all(win.contentItem, i => "echoMode" in i && i.echoMode === TextInput.Password)[0];
    }

    function button(win, text) {
        return all(win.contentItem, i => "icon" in i && "clicked" in i && "text" in i && i.text.replace("&", "") === text)[0];
    }

    function check_(win, start) {
        return all(win.contentItem, i => "checked" in i && "tristate" in i && String(i.text).replace("&", "").startsWith(start))[0];
    }

    function combos(win) {
        return all(win.contentItem, i => "currentIndex" in i && "model" in i && "popup" in i);
    }

    function warnings(win) {
        return all(win.contentItem, i => "type" in i && "showCloseButton" in i && i.visible).map(i => i.text);
    }

    function press(win, key, modifiers, text) {
        Probe.key(win, key, modifiers || Qt.NoModifier, text || "");
    }

    // The dialog's FileDialogs sit wherever its default property put them.
    function fileDialogs(o) {
        return o instanceof FileDialog ? [o] : Array.from(o.data || []).reduce((found, c) => found.concat(fileDialogs(c)), []);
    }

    function pickFile(owner, browse, path) {
        const all_ = fileDialogs(owner);
        all_.forEach(o => o.options |= FileDialog.DontUseNativeDialog);
        browse.click();
        const picker = all_.find(o => o.visible);
        expect(picker !== undefined, "Browse did not open the file picker");
        const local = path.replace(/\\/g, "/");
        picker.selectedFile = "file://" + (local.startsWith("/") ? "" : "/") + encodeURI(local);
        picker.accepted();
        picker.close();
    }

    function editorButton(role) {
        return all(dlg.contentItem, i => i instanceof QQC2.DialogButtonBox)[0].standardButton(role);
    }

    function typeText(win, text) {
        for (const ch of text)
            press(win, ch.toUpperCase().charCodeAt(0), Qt.NoModifier, ch);
    }

    // The editor offers "Test connection" before saving, like SSH.
    function testButton(kind) {
        const b = button(dlg, "Test connection…");
        expect(dlg.testable && b && b.visible && b.enabled, kind + " has no usable Test connection button");
    }

    function open(kind, entry, group) {
        got = null;
        dlg = shell.openEditor(kind, entry, group || "", json => got = JSON.parse(json));
        dlg.requestActivate();
        return dlg;
    }

    Component {
        id: shotBackground

        Rectangle {
            anchors.fill: parent
            z: -1
        }
    }

    // Saves the dialog next to the shell's grab (to look at it); a step returns this to wait for it.
    // The window's content item gets its size only once the window is exposed.
    function shot(name) {
        const win = dlg;
        const path = shell.controller.smokeTestShot.replace(/[^/\\]*$/, name + ".png");
        let state = 0;
        return () => {
            if (state === 0 && win.contentItem.width >= 1) {
                state = 1;
                // grabToImage paints items, not the Window's background.
                const background = shotBackground.createObject(win.contentItem, {color: win.color});
                win.contentItem.grabToImage(r => {
                    background.destroy();
                    if (!r.saveToFile(path))
                        check.fail("cannot save " + path);
                    state = 2;
                });
            }
            return state === 2;
        };
    }

    readonly property string jumpKeyPath: shell.controller.smokeTestShot.replace(/[^/\\]*[/\\][^/\\]*$/, "termigator-u5-editors-keys/jump_key")
    readonly property var foldedEntry: ({
        files_switch_command: "sudo su - func",
        label: "db-primary",
        host: "db-1.example.com",
        user: "demo",
        port: null,
        extra_ssh_args: ["-v"],
        terminal: "embedded",
        group: "Database",
        local_forwards: ["8080:127.0.0.1:80", "8443:db-1.example.com:443"],
        proxy_jump: "bastion",
        startup_commands: "export TOKEN=not-for-the-summary",
        font_size: 12,
        tags: ["postgres", "demo"]
    })

    function inside(item, parent) {
        for (let it = item; it; it = it.parent)
            if (it === parent)
                return true;
        return false;
    }

    readonly property var savedEntries: ({
        rdp: {
            protocol: "rdp", label: "Office desktop", host: "rdp.example.com", port: 3390, user: "alex", domain: "OFFICE",
            group: "Office", terminal: Qt.platform.os === "linux" ? "external" : "embedded",
            resolution: "1920x1080", multimon: true, rdp_in_tab: false,
            clipboard: false, sound: true, microphone: true, home_drive: true, shared_folders: ["~/Downloads", "~/Pictures"],
            ssh_gateway: "bastion", gateway: "gateway.example.com", gateway_user: "alex", gateway_domain: "OFFICE",
            extra_rdp_args: ["/p:SECRET"]
        },
        vnc: {
            protocol: "vnc", label: "Lab desktop", host: "vnc.example.com", port: 5902, group: "Lab", terminal: "embedded",
            ssh_gateway: "bastion", vnc_client: "x", vnc_quality: 7, vnc_compression: 3, vnc_colors: "256",
            vnc_fullscreen: true, vnc_view_only: true, vnc_keep_remote_size: true, extra_vnc_args: ["-Shared"]
        },
        telnet: {
            protocol: "telnet", label: "Core switch", host: "10.0.0.2", port: 2323, user: "demo", group: "Lab", terminal: "embedded"
        },
        serial: {
            protocol: "serial", label: "Router console", device: "/dev/definitely-not-here", baud: 9600, group: "Lab", terminal: "embedded",
            data_bits: 7, parity: "even", stop_bits: 2, flow: "hardware"
        }
    })
    readonly property var tiger: ({
        program: "x", label: "TigerVNC — x", kind: "TigerVnc",
        options: ["quality", "compression", "colors", "fullscreen", "viewOnly", "keepRemoteSize"],
        colors: ["full", "256", "64", "8"]
    })

    function groupNamed(name) {
        return dlg.foldGroups.find(g => g.title === name);
    }

    function compareSaved(kind) {
        const wanted = savedEntries[kind];
        same(Object.keys(got).sort(), Object.keys(wanted).sort(), kind + " saved keys");
        for (const key of Object.keys(wanted))
            same(got[key], wanted[key], kind + " saved " + key);
    }

    function editorSize() {
        return [dlg.width, dlg.height, dlg.minimumWidth];
    }

    function wideForms() {
        expect(all(dlg.page, i => "wideMode" in i).every(form => form.wideMode), dlg.kind + " labels above the fields at width " + dlg.width);
    }

    function changedField(key, field) {
        const sample = ({
            jumpIdentityFile: jumpKeyPath,
            localFwd: "8080:localhost:80",
            remoteFwd: "9090:localhost:90",
            dynamic: "1080",
            startup: "export TOKEN=not-for-the-summary",
            remoteCmd: "echo SECRET",
            extra: dlg.kind === "rdp" ? "/p:SECRET" : "-o SetEnv=TOKEN=SECRET",
            sshGateway: "bastion",
            filesSwitch: "sudo -u SECRET"
        })[key] || "changed";
        if ("setText" in field) {
            const old = field.text;
            field.setText(sample);
            return () => field.setText(old);
        }
        const prop = "checked" in field ? "checked" : "currentIndex" in field ? "currentIndex" : "value" in field ? "value" : "text";
        const old = field[prop];
        field[prop] = ({checked: !old, currentIndex: old === 0 ? 1 : 0, value: key === "fontSize" ? 12 : 7, text: sample})[prop];
        return () => field[prop] = old;
    }

    function checkDefaults() {
        for (const section of dlg.foldGroups) {
            expect(!section.opened, section.title + " not folded on open");
            same(section.summary, "Default", section.title);
            for (const key of section.keys) {
                const undo = changedField(key, section.fields[key]);
                expect(section.summary !== "Default", key + " not reflected in the summary");
                if (key === "folders")
                    same(section.summary, "1 shared folder", "one RDP shared folder");
                expect(!section.summary.includes("SECRET") && !section.summary.includes("not-for-the-summary"), "secret in " + section.title);
                undo();
                same(section.summary, "Default", key + " after undo");
            }
            section.opened = false;
        }
    }

    function tabThroughForm() {
        const always = all(dlg.page, i => i.visible && i.enabled &&
            (i instanceof T.TextField || i instanceof T.ComboBox || i instanceof T.SpinBox || i instanceof T.CheckBox) &&
            !dlg.foldGroups.some(section => inside(i, section))).filter(i => {
                for (let p = i.parent; p !== dlg.page; p = p.parent)
                    if (p instanceof T.ComboBox || p instanceof T.SpinBox)
                        return false;
                return true;
            });
        const start = dlg.activeFocusItem;
        const seen = new Set([start]);
        let moving = false;
        tabbing = true;
        return () => {
            if (moving) {
                const item = dlg.activeFocusItem;
                if (item === start) {
                    const visited = [...seen];
                    const positions = always.map(field => visited.findIndex(i => inside(i, field)));
                    expect(positions.every(i => i >= 0), dlg.kind + " Tab skipped an always-open field: " + positions);
                    if (dlg.kind === "telnet") {
                        const ordered = [
                            dlg.initialFocus,
                            always.find(f => f.placeholderText === "e.g. 192.168.1.1"),
                            always.find(f => f instanceof T.SpinBox),
                            always.find(f => f.placeholderText === "optional — most devices ask anyway"),
                            always.find(f => f instanceof T.ComboBox && !f.editable),
                            always.find(f => f instanceof T.ComboBox && f.editable)
                        ];
                        if (Qt.platform.os !== "linux")
                            ordered.splice(4, 1);
                        same(ordered.map(field => visited.findIndex(i => inside(i, field))),
                            ordered.map((_, i) => i), "Telnet tab order: name, host, port, user, terminal, folder");
                    }
                    for (const section of dlg.foldGroups) {
                        expect(seen.has(section.header), "Tab skipped " + section.title);
                        for (const key of section.keys) {
                            const field = section.fields[key];
                            if (field.visible && field.enabled)
                                expect(visited.some(i => inside(i, field)), "Tab skipped " + key);
                        }
                    }
                    tabbing = false;
                    return true;
                }
                expect(item && !seen.has(item), "Tab stuck at " + item);
                seen.add(item);
                if (inside(item, dlg.viewport)) {
                    const top = item.mapToItem(dlg.viewport, 0, 0).y;
                    expect(top >= -1 && top + item.height <= dlg.viewport.height + 1, "focused control outside scroll view: " + item + " at " + top + " height " + item.height + " in " + dlg.viewport.height + ", focus reason " + item.focusReason);
                }
            }
            moving = true;
            press(dlg, Qt.Key_Tab);
            return false;
        };
    }

    function pageWheel(field) {
        const p = field.mapToItem(dlg.contentItem, field.width / 2, field.height / 2);
        const y = field.mapToItem(dlg.viewport, 0, field.height / 2).y;
        expect(y >= 0 && y < dlg.viewport.height, "wheel target outside the scroll view: " + field + " at " + y);
        const before = dlg.viewport.contentY;
        const down = before < dlg.viewport.contentHeight - dlg.viewport.height - 1;
        Probe.wheel(dlg, p.x, p.y, 0, down ? -120 : 120, Qt.NoModifier);
        return before;
    }

    readonly property var steps: [
        // SSH, new: typed with the keyboard from the first field, Enter accepts.
        () => {
            open("ssh", "", "prod");
            expect(dlg.title === "Add SSH connection", "title " + dlg.title);
            same(dlg.collect().group, "prod", "default folder");
            expect(dlg.testable, "SSH has a Test connection button");
            return shot("ssh-new");
        },
        () => {
            typeText(dlg, "web");
            press(dlg, Qt.Key_Tab);
            typeText(dlg, "10.0.0.5");
            press(dlg, Qt.Key_Tab); // Port
            press(dlg, Qt.Key_Tab); // User
            typeText(dlg, "root");
            press(dlg, Qt.Key_Tab); // Credential
            press(dlg, Qt.Key_Tab);
            typeText(dlg, "pw");
            same([dlg.collect().label, dlg.collect().host, dlg.collect().user, dlg.collect().password], ["web", "10.0.0.5", "root", "pw"], "typed fields");
            return shot("ssh");
        },
        () => {
            press(dlg, Qt.Key_Return);
        },
        () => {
            expect(got !== null, "Enter did not accept");
            same(Object.keys(got), ["label", "host", "user", "port", "terminal", "group", "password"], "new SSH keys");
            same(got.port, null, "default port");
            same(got.group, "prod", "group");
            const size = shell.controller.dialogSize("ConnectionDialog");
            expect(size.width > 0 && size.height > 0, "dialog size not kept");
        },
        // Esc cancels without answering.
        () => {
            open("ssh", "", "");
            press(dlg, Qt.Key_Escape);
        },
        () => {
            expect(got === null && (!dlg || !dlg.visible), "Esc did not cancel"); // a cancelled editor may already be destroyed
        },
        // The saved password and key can be removed; unknown keys survive.
        () => {
            open("ssh", JSON.stringify({
                "zz": {
                    "a": 1
                },
                "label": "x",
                "host": "h",
                "user": "u",
                "password": "pw",
                "identity_file": "~/.ssh/k"
            }), "");
            expect(dlg.title === "Edit SSH connection", "edit title");
            expect(fields(dlg).some(f => f.text === "~/.ssh/k"), "key shown");
            const identity = fields(dlg).find(f => f.text === "~/.ssh/k");
            pickFile(dlg, button(dlg, "Browse…"), jumpKeyPath);
            same(identity.text, jumpKeyPath.replace(/\\/g, "/"), "selected SSH identity");
            passwordField(dlg).text = "";
            identity.text = "";
            editorButton(QQC2.DialogButtonBox.Ok).click();
        },
        () => {
            same(Object.keys(got), ["zz", "label", "host", "user", "port", "terminal"], "cleared SSH keys");
            same(got.zz, {
                "a": 1
            }, "unknown key");
        },
        () => {
            open("ssh", JSON.stringify(foldedEntry), "");
            same(dlg.foldGroups.map(g => g.opened), [false, false, false, false, false], "saved groups folded");
            same(dlg.foldGroups.map(g => g.summary), ["bastion", "2 local forwards", "Startup commands", "12 pt", "Extra arguments, Files as another user"], "saved summaries");
            return shot("ssh-saved");
        },
        ...["network", "forwards", "session", "appearance", "advanced"].map((name, i) => () => {
            for (const [j, section] of dlg.foldGroups.entries())
                section.opened = i === j;
            if (i === 2 || i === 3)
                dlg.foldGroups[2].fields.startup.text = i === 2 ? "" : foldedEntry.startup_commands;
            return shot("ssh-" + name);
        }),
        () => {
            dlg.foldGroups[4].header.forceActiveFocus(Qt.TabFocusReason);
            press(dlg, Qt.Key_Return);
        },
        () => {
            same(got, foldedEntry, "unmodified SSH entry");
            open("ssh", "", "");
            checkDefaults();
        },
        () => {
            const first = dlg.foldGroups[0];
            first.header.forceActiveFocus(Qt.TabFocusReason);
            press(dlg, Qt.Key_Space);
            expect(first.opened, "Space did not open the group");
            first.fields.proxyJump.text = "bastion";
            first.fields.jumpIdentityFile.text = jumpKeyPath;
        },
        () => {
            // With the jump host set: its key's buttons are wider once enabled in some styles.
            pending = editorSize();
            for (const section of dlg.foldGroups)
                section.opened = true;
        },
        () => {
            same(editorSize(), pending, "all groups open");
            wideForms();
            const field = dlg.foldGroups[0].fields.strictHost;
            field.forceActiveFocus(Qt.TabFocusReason);
        },
        () => {
            pending = pageWheel(dlg.foldGroups[0].fields.strictHost);
        },
        () => {
            same(dlg.foldGroups[0].fields.strictHost.currentIndex, 0, "wheel changed Host key checking");
            expect(Math.abs(dlg.viewport.contentY - pending) > 1, "wheel over Host key checking did not scroll");
            const field = dlg.foldGroups[0].fields.proxyJump;
            field.forceActiveFocus(Qt.TabFocusReason);
        },
        () => {
            const field = dlg.foldGroups[0].fields.jumpIdentityFile.field;
            const top = field.mapToItem(dlg.contentItem, field.width / 2, field.height / 2);
            pending = dlg.viewport.contentY;
            Probe.click(dlg, top.x, top.y, Qt.LeftButton, 1, Qt.NoModifier);
        },
        () => {
            same(dlg.viewport.contentY, pending, "clicking a field moved the page");
            dlg.foldGroups[3].fields.fontSize.contentItem.forceActiveFocus(Qt.TabFocusReason);
        },
        () => {
            pending = pageWheel(dlg.foldGroups[3].fields.fontSize);
        },
        () => {
            same(dlg.foldGroups[3].fields.fontSize.value, 0, "wheel changed Font size");
            expect(Math.abs(dlg.viewport.contentY - pending) > 1, "wheel over Font size did not scroll");
            const start = fields(dlg).find(f => f.placeholderText === "e.g. Production server");
            start.forceActiveFocus(Qt.TabFocusReason);
            return tabThroughForm();
        },
        () => {
            dlg.reject();
            open("ssh", JSON.stringify({label: "db-primary", host: "db-1.example.com", user: "demo", dynamic_forward: 70000}), "");
        },
        () => {
            const section = dlg.foldGroups[1];
            expect(section.opened && warnings(dlg).includes("Port must be 1–65535."), "loaded SOCKS problem did not open the group");
            expect(fields(dlg)[0].activeFocus, "opening a group for a warning stole focus");
            return shot("ssh-socks-problem");
        },
        () => {
            const section = dlg.foldGroups[1];
            const header = section.header;
            const p = header.mapToItem(dlg.contentItem, header.width / 2, header.height / 2);
            Probe.click(dlg, p.x, p.y, Qt.LeftButton, 1, Qt.NoModifier);
            same(section.summary, "Invalid SOCKS port", "folded SOCKS problem");
            return shot("ssh-socks-folded");
        },
        () => {
            const section = dlg.foldGroups[1];
            section.fields.dynamic.text = "70001";
            expect(!section.opened, "the same problem reopened a folded group");
            dlg.accept();
        },
        () => {
            same(got.dynamic_forward, 70001, "warning prevented saving");
        },
        // The jump host's own key is shown in Jump host and network, checked, kept and cleared.
        // (The key sits beside the screenshot's folder; Windows paths use \.)
        () => {
            const key = jumpKeyPath;
            open("ssh", JSON.stringify({
                "label": "x",
                "host": "h",
                "user": "u",
                "proxy_jump": "ops@bastion",
                "jump_identity_file": key
            }), "");
            const jk = all(dlg.contentItem, i => i.objectName === "jumpKey")[0];
            if (jk === undefined) {
                fail("no jump key field");
                return;
            }
            expect(!dlg.foldGroups[0].opened && !jk.enabled, "passphrase note opened the group");
            dlg.foldGroups[0].opened = true;
            same(jk.text, key, "jump key shown");
            expect(jk.enabled, "jump key field disabled with a jump host");
            expect(jk.locked, "passphrase not recognised");
        },
        // A step later: the passphrase message has finished opening.
        () => {
            return shot("ssh-jump-key");
        },
        () => {
            wideForms();
            // Lower than its form: the page scrolls instead of cutting the form off.
            dlg.height = 360;
            dlg.foldGroups[0].opened = false;
        },
        () => {
            const view = all(dlg.contentItem, i => "contentHeight" in i && "availableHeight" in i && i.visible && all(i, j => j.objectName === "jumpKey").length > 0)[0];
            expect(view !== undefined && view.contentHeight > view.availableHeight, "nothing to scroll");
            dlg.foldGroups[0].opened = true;
            return shot("ssh-low");
        },
        () => {
            const key = jumpKeyPath;
            const jk = all(dlg.contentItem, i => i.objectName === "jumpKey")[0];
            const problem = all(jk, i => i.objectName === "keyProblem")[0];
            same(problem.text, "", "jump key warning");
            expect(button(dlg, "Browse…") !== undefined && button(dlg, "From SSH keys…") !== undefined, "jump key buttons");
            const hint = all(jk, i => i.objectName === "keyPassphrase")[0];
            const openInner = shell.openInner;
            let command = null;
            shell.openInner = (inner, title, mode) => command = { inner, title, mode };
            try {
                Array.from(hint.actions).find(a => a.text === "Add to agent…").trigger();
                expect(command?.title === "ssh-add: jump_key" && command.inner.startsWith("ssh-add ") && command.mode === "embedded",
                    "Add to agent did not open a command for the test key");
            } finally {
                shell.openInner = openInner;
            }
            jk.text = key + "-missing";
            expect(problem.text.startsWith("SSH key file not found"), "missing key: " + problem.text);
            pickFile(jk, all(jk, i => i instanceof QQC2.Button && i.text === "Browse…")[0], key);
            same(jk.text, key.replace(/\\/g, "/"), "selected jump identity");
            const env = all(dlg.contentItem, i => i.objectName === "environment")[0];
            env.forceActiveFocus();
            press(dlg, Qt.Key_Down);
            expect(env.currentValue === "production", "Down did not pick the first label");
        },
        // A step later: closing the file picker gives the focus back, which would close the list.
        () => {
            const env = all(dlg.contentItem, i => i.objectName === "environment")[0];
            env.popup.open();
            return () => env.popup.opened && env.popup.contentItem.itemAtIndex(0);
        },
        () => {
            const env = all(dlg.contentItem, i => i.objectName === "environment")[0];
            env.popup.contentItem.itemAtIndex(0).click();
            expect(env.currentValue === "", "Inherit from folder was not selected");
            // Offscreen, the closed file picker does not hand the window back.
            dlg.requestActivate();
            return () => !env.popup.visible && dlg.active;
        },
        () => {
            const env = all(dlg.contentItem, i => i.objectName === "environment")[0];
            env.forceActiveFocus();
            press(dlg, Qt.Key_Down);
            dlg.accept();
        },
        () => {
            same([got.proxy_jump, got.jump_identity_file !== undefined], ["ops@bastion", true], "jump key saved");
            same(got.environment, "production", "selected label saved");
            open("ssh", JSON.stringify({
                "label": "x",
                "host": "h",
                "user": "u",
                "proxy_jump": "ops@bastion",
                "jump_identity_file": "/k/jump"
            }), "");
            expect(dlg.foldGroups[0].opened, "jump key problem after load did not open the group");
            all(dlg.contentItem, i => i.objectName === "jumpKey")[0].text = "";
            dlg.accept();
        },
        () => {
            expect(!("jump_identity_file" in got), "cleared jump key kept");
        },
        // An encrypted password is never shown; "Remove the saved password" drops it.
        () => {
            open("ssh", JSON.stringify({
                "label": "x",
                "host": "h",
                "user": "u",
                "password": "enc:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
            }), "");
            expect(passwordField(dlg).text === "", "token in the field");
            expect(passwordField(dlg).placeholderText.startsWith("saved (encrypted)"), "placeholder " + passwordField(dlg).placeholderText);
            const forget = check_(dlg, "Remove the saved");
            expect(forget && forget.visible, "forget box hidden");
            dlg.accept();
        },
        () => {
            expect(got.password.startsWith("enc:v1:"), "sealed password lost");
            open("ssh", JSON.stringify({
                "label": "x",
                "host": "h",
                "user": "u",
                "password": "enc:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
            }), "");
            check_(dlg, "Remove the saved").checked = true;
            dlg.accept();
        },
        () => {
            expect(!("password" in got), "password kept although removed");
        },
        // A credential locks the user and the password.
        () => {
            open("ssh", JSON.stringify({
                "label": "x",
                "host": "h",
                "user": "me",
                "password": "own"
            }), "");
            const cred = combos(dlg).find(c => c.model[1] && c.model[1].value === "ops");
            expect(cred, "credential combo");
            cred.currentIndex = 1;
            const user = fields(dlg).find(f => f.text === "root");
            expect(user && !user.enabled, "user not locked to the credential");
            expect(passwordField(dlg).placeholderText === "from credential “ops”", "password placeholder");
            cred.currentIndex = 0;
            expect(fields(dlg).some(f => f.text === "me" && f.enabled), "own login not back");
            cred.currentIndex = 1;
            dlg.accept();
        },
        () => {
            same([got.credential, got.user, "password" in got], ["ops", "root", false], "credential entry");
        },
        // RDP.
        () => {
            open("rdp", "", "");
            expect(dlg.title === "Add RDP connection", "rdp title");
        },
        () => {
            typeText(dlg, "box");
            press(dlg, Qt.Key_Tab);
            typeText(dlg, "10.0.0.9");
            return shot("rdp");
        },
        () => {
            press(dlg, Qt.Key_Return);
        },
        () => {
            same(Object.keys(got), ["protocol", "label", "host", "port", "terminal", "dynamic_resolution"], "new RDP keys");
            same(got.protocol, "rdp", "protocol");
            open("rdp", JSON.stringify({
                "label": "w",
                "host": "h",
                "fullscreen": true,
                "resolution": "800x600",
                "clipboard": false
            }), "");
            expect(check_(dlg, "Full screen").checked && !check_(dlg, "C").checked, "RDP flags");
            testButton("RDP");
            dlg.accept();
        },
        () => {
            same([got.fullscreen, "resolution" in got, got.clipboard], [true, false, false], "RDP full screen");
        },
        ...["rdp", "vnc", "serial"].reduce((steps, kind) => steps.concat([
            () => {
                open(kind, "", "");
                if (kind === "vnc")
                    return () => dlg.viewers !== null;
            },
            () => {
                if (kind === "vnc") {
                    dlg.applyViewers("[]");
                    expect(all(dlg.contentItem, i => i.visible && i.text === "No VNC viewer found.").length === 1,
                        "the empty viewer status is not visible");
                }
                checkDefaults();
                return shot(kind + "-new");
            },
            () => {
                if (kind === "vnc")
                    dlg.applyViewers(JSON.stringify([tiger]));
                pending = editorSize();
                for (const section of dlg.foldGroups)
                    section.opened = true;
            },
            () => {
                same(editorSize(), pending, kind + " all groups open");
                wideForms();
                dlg.width = dlg.minimumWidth;
                dlg.height = dlg.minimumHeight;
            },
            () => {
                wideForms();
                const target = kind === "rdp" ? groupNamed("Display").fields.resolution
                    : kind === "vnc" ? groupNamed("Display").fields.quality : groupNamed("Line settings").fields.parity;
                dlg.reveal(target, 4);
                const prop = kind === "vnc" ? "value" : "currentIndex";
                pending = {target, prop, value: target[prop], scroll: pageWheel(target)};
            },
            () => {
                same(pending.target[pending.prop], pending.value, kind + " wheel changed a value");
                expect(Math.abs(dlg.viewport.contentY - pending.scroll) > 1, kind + " wheel did not scroll");
                dlg.initialFocus.forceActiveFocus(Qt.TabFocusReason);
                return tabThroughForm();
            },
            () => {
                if (kind === "serial") {
                    const baud = combos(dlg).find(c => c.items && c.items.includes("115200"));
                    dlg.reveal(baud, 4);
                    baud.popup.open();
                    pending = baud;
                }
            },
            () => {
                if (kind === "serial") {
                    const list = all(pending.popup.contentItem, i => i instanceof ListView)[0];
                    expect(list && list.contentHeight > list.height, "baud popup has nothing to scroll");
                    const p = list.mapToItem(dlg.contentItem, list.width / 2, list.height / 2);
                    const before = list.contentY;
                    const direction = list.atYEnd ? 120 : -120;
                    Probe.wheel(dlg, p.x, p.y, 0, direction, Qt.NoModifier);
                    return () => {
                        if (Math.abs(list.contentY - before) <= 1)
                            return false;
                        pending.popup.close();
                        return true;
                    };
                }
            },
            () => {
                dlg.reject();
                open(kind, JSON.stringify(savedEntries[kind]), "");
                if (kind === "vnc")
                    return () => dlg.viewers !== null;
            },
            () => {
                const windows = Qt.platform.os === "windows";
                const mstsc = kind === "rdp" && windows;
                const summaries = kind === "rdp" ? [
                    "1920x1080, All monitors, " + (windows ? "Own window, " : "") + "Fixed desktop size",
                    "Clipboard off, Sound, Microphone, Home folder, 2 shared folders",
                    "via bastion, gateway.example.com, Gateway user, Gateway domain",
                    (Qt.platform.os === "linux" ? "External window (launch.template), " : "") + "Extra arguments"
                ] : kind === "vnc" ? [
                    "via bastion", "Quality 7, Compression 3, 256 colors, Full screen, View only, Keep remote size", "Extra arguments"
                ] : ["7 data bits, Parity even, 2 stop bits, Flow control hardware"];
                if (kind === "vnc")
                    dlg.applyViewers(JSON.stringify([tiger]));
                same(dlg.foldGroups.map(g => g.opened), summaries.map((_, i) => mstsc && i >= 2), kind + " saved groups");
                same(dlg.foldGroups.map(g => g.summary), summaries, kind + " saved summaries");
                if (mstsc) {
                    expect(warnings(dlg).some(text => text.includes("through an SSH gateway")), "mstsc SSH gateway warning");
                    groupNamed("Gateway").opened = false;
                    same(groupNamed("Gateway").summary, "SSH gateway not supported", "folded mstsc gateway warning");
                    expect(warnings(dlg).some(text => text.includes("Clear this field to connect.")), "mstsc extra arguments warning");
                    groupNamed("Advanced").opened = false;
                    same(groupNamed("Advanced").summary, "Extra arguments not supported", "folded mstsc warning");
                }
                dlg.scrollTo(0);
                return shot(kind + "-saved");
            },
            ...({rdp: ["Display", "Redirection", "Gateway", "Advanced"], vnc: ["Gateway", "Display", "Advanced"], serial: ["Line settings"]})[kind].map(name => () => {
                if (kind === "vnc")
                    expect(dlg.supports("quality"), "detection replaced the viewer after rebuilding the list");
                for (const section of dlg.foldGroups)
                    section.opened = section.title === name;
                return shot(kind + "-" + name.toLowerCase().replace(/ /g, "-"));
            }),
            () => {
                for (const section of dlg.foldGroups)
                    section.opened = false;
                dlg.accept();
            },
            () => compareSaved(kind)
        ]), []),
        ...["rdp", "vnc"].reduce((steps, kind) => steps.concat([
            () => {
                open(kind, JSON.stringify({label: "Desktop", host: "desk", ssh_gateway: "former bastion"}), "");
            },
            () => {
                expect(groupNamed("Gateway").opened && warnings(dlg).includes("“former bastion” is not a saved SSH entry."), kind + " missing gateway warning");
                expect(dlg.initialFocus.activeFocus, kind + " gateway warning stole focus");
                return shot(kind + "-gateway-problem");
            },
            () => {
                const section = groupNamed("Gateway");
                section.opened = false;
                same(section.summary, "SSH gateway not found", kind + " folded gateway warning");
                dlg.scrollTo(0);
                return shot(kind + "-gateway-folded");
            },
            () => {
                const section = groupNamed("Gateway");
                expect(!section.opened, kind + " same gateway problem reopened its group");
                section.opened = true;
                const field = section.fields.sshGateway;
                field.forceActiveFocus();
                field.clear();
                typeText(dlg, "typo");
                expect(field.missing && !warnings(dlg).some(text => text.includes("not a saved SSH entry")), kind + " warned while typing");
                section.header.forceActiveFocus();
                expect(warnings(dlg).includes("“typo” is not a saved SSH entry."), kind + " warning after typing");
                dlg.accept();
            },
            () => same(got.ssh_gateway, "typo", kind + " gateway warning prevented save")
        ]), []),
        // VNC gateway suggestions and viewer capabilities.
        () => {
            open("vnc", JSON.stringify({
                "label": "v",
                "host": "h",
                "password": "stray",
                "ssh_gateway": "bastion"
            }), "");
            groupNamed("Gateway").opened = true;
            const gw = all(dlg.contentItem, i => i.objectName === "sshGateway")[0];
            expect(gw && gw.currentValue === "bastion" && !gw.missing, "VNC gateway");
            gw.text = "gone";
            expect(gw.missing, "a gateway that is no SSH entry is marked");
            gw.text = "BAS";
            same(gw.matches, ["bastion"], "gateway filter");
            Array.from(gw.rightActions).find(a => a.icon.name === "edit-clear").trigger();
            expect(gw.currentValue === "" && !gw.missing, "Direct did not clear the gateway");
            Array.from(gw.rightActions).find(a => a.icon.name === "go-down").trigger();
            expect(gw.popup.visible && gw.list.count === 1, "gateway list");
            press(dlg, Qt.Key_Down);
            press(dlg, Qt.Key_Return, Qt.NoModifier, "\r");
            expect(gw.currentValue === "bastion" && !gw.popup.visible, "gateway picked");
            testButton("VNC");
            gw.clear();
            gw.forceActiveFocus(Qt.TabFocusReason);
        },
        () => {
            const gw = groupNamed("Gateway").fields.sshGateway;
            const p = gw.mapToItem(dlg.contentItem, gw.width / 2, gw.height / 2);
            Probe.click(dlg, p.x, p.y, Qt.LeftButton, 1, Qt.NoModifier);
            expect(gw.popup.visible, "clicking the gateway field did not open suggestions");
            return () => gw.list.itemAtIndex(0) !== null;
        },
        () => {
            const gw = groupNamed("Gateway").fields.sshGateway;
            gw.list.itemAtIndex(0).click();
            expect(gw.currentValue === "bastion" && !gw.popup.visible, "clicking a gateway suggestion did not select it");
            editorButton(QQC2.DialogButtonBox.Ok).click();
        },
        () => {
            same([got.protocol, "password" in got, got.ssh_gateway], ["vnc", false, "bastion"], "VNC entry");
            // Display options follow the viewer; one it does not take is greyed out and kept.
            open("vnc", JSON.stringify({
                "label": "v",
                "host": "h",
                "vnc_client": "x",
                "vnc_quality": 7,
                "vnc_colors": "256",
                "vnc_fullscreen": true
            }), "");
            groupNamed("Display").opened = true;
            dlg.applyViewers(JSON.stringify([tiger]));
            expect(check_(dlg, "Full screen").enabled && check_(dlg, "Keep the remote").enabled, "TigerVNC options");
            dlg.applyViewers(JSON.stringify([{
                    "program": "x",
                    "label": "Other viewer — x",
                    "kind": "Other",
                    "options": [],
                    "colors": []
                }]));
            expect(!check_(dlg, "Full screen").enabled && check_(dlg, "Full screen").checked, "other viewer greys out");
            same(dlg.collect().viewer, "x", "viewer text kept");
            dlg.accept();
        },
        () => {
            same([got.vnc_client, got.vnc_quality, got.vnc_colors, got.vnc_fullscreen], ["x", 7, "256", true], "greyed options kept");
            open("telnet", "", "");
            return shot("telnet-new");
        },
        () => {
            return tabThroughForm();
        },
        () => {
            dlg.reject();
            open("telnet", JSON.stringify(savedEntries.telnet), "");
            return shot("telnet-saved");
        },
        () => {
            dlg.reject();
            open("telnet", JSON.stringify({
                "label": "sw",
                "host": "10.0.0.2",
                "port": 2323,
                "tags": ["x"]
            }), "");
            expect(warnings(dlg).includes("Telnet is not encrypted — use it only on trusted networks."), "telnet warning");
            dlg.accept();
        },
        () => {
            same([got.protocol, got.port, got.tags], ["telnet", 2323, ["x"]], "telnet entry");
            open("serial", JSON.stringify({
                "label": "con",
                "device": "/dev/definitely-not-here",
                "baud": 9600
            }), "");
            expect(!dlg.testable, "serial has no Test button");
            expect(warnings(dlg).length === 1, "serial warning " + JSON.stringify(warnings(dlg)));
            return shot("serial");
        },
        () => {
            dlg.accept();
        },
        () => {
            same([got.protocol, got.device, got.baud], ["serial", "/dev/definitely-not-here", 9600], "serial entry");
            open("favorite", "", "ops");
            press(dlg, Qt.Key_Return);
        },
        () => {
            // The editor stays open with the reason.
            expect(got === null, "empty favorite accepted");
            expect(dlg.visible && dlg.error === "Enter label and command." && !host.messageWindow, "no in-place error for an empty favorite: " + dlg.error);
        },
        () => {
            typeText(dlg, "sh");
            press(dlg, Qt.Key_Tab);
            typeText(dlg, "bash");
            press(dlg, Qt.Key_Return);
        },
        () => {
            same(got, {
                "label": "sh",
                "command": "bash",
                "terminal": "embedded",
                "group": "ops"
            }, "favorite");
        },
        // File → Quick connect…
        () => {
            quick = null;
            shell.quickConnectHandler = (text, mode) => {
                check.quick = [text, mode];
                return "";
            };
            shell.shellActions.actions["file.quick_connect"].trigger();
        },
        () => {
            dlg = host.lastQuick;
            expect(dlg && dlg.visible && dlg.title === "Quick SSH", "no Quick SSH dialog");
            dlg.requestActivate();
            same(dlg.terminal, "embedded", "default terminal");
            // Nothing typed: the window stays and says what is missing.
            press(dlg, Qt.Key_Return);
            expect(dlg.visible && dlg.error === "Enter user@host." && quick === null, "empty Quick SSH: " + dlg.error);
            typeText(dlg, "me@h.lan:2200");
            press(dlg, Qt.Key_Return);
        },
        () => {
            same(quick, ["me@h.lan:2200", "embedded"], "quick connect call");
        },
        // "Test connection" probes the values in the form without leaving the dialog.
        () => {
            open("ssh", JSON.stringify({
                "label": "closed",
                "host": "127.0.0.1",
                "user": "u",
                "port": 1
            }), "");
            button(dlg, "Test connection…").clicked();
        },
        () => {
            const t = host.lastTest;
            expect(t && t.visible, "no test window");
            pending = t;
            return () => !t.running;
        },
        () => {
            expect(pending.outcome === false && pending.headline !== "", "headline " + pending.outcome + " " + pending.headline);
            expect(pending.steps.length >= 2 && pending.steps[0].name === "DNS", "steps " + JSON.stringify(pending.steps));
            const token = pending.token;
            button(pending, "Test again").click();
            expect(pending.running && pending.token !== token && pending.outcome === null, "retry did not start a fresh test");
            return () => !pending.running;
        },
        () => {
            expect(pending.outcome === false && pending.steps[0].name === "DNS", "retry did not publish its result");
            button(pending, "Close").click();
            expect(!pending.visible, "Close left the test window visible");
            editorButton(QQC2.DialogButtonBox.Cancel).click();
            expect(got === null && (!dlg || !dlg.visible), "Cancel saved the editor or left it open");
        },
        // Closing the test window and the editor while the probe runs; its answer arrives
        // later at the shared backend, after both are gone, and nothing breaks.
        () => {
            open("ssh", JSON.stringify({
                "label": "slow",
                "host": "192.0.2.1",
                "user": "u",
                "port": 22
            }), "");
            button(dlg, "Test connection…").clicked();
        },
        () => {
            const t = host.lastTest;
            expect(t && t.visible && t.running, "no running test window");
            check.lateAnswer = false;
            t.backend.testFinished.connect(() => check.lateAnswer = true);
            t.close();
            dlg.reject();
            return () => check.lateAnswer;
        },
        () => {
            expect(check.lateAnswer, "the probe never answered");
            expect(!host.lastTest || !host.lastTest.visible, "the test window came back");
        },
        () => {
            open("ssh", "", "");
            button(dlg, "Test connection…").clicked();
        },
        () => {
            expect(host.messageWindow.visible && host.messageWindow.text === "Enter a host first.", "no hint without a host");
            host.messageWindow.close();
            dlg.reject();
            return () => !host.messageWindow;
        },
        // A message after the editor it was shown over is gone (it used to crash: the MessageDialog
        // kept a raw pointer to that window).
        () => {
            host.message("Termigator", "after the editor", shell);
            expect(host.messageWindow.visible && host.messageWindow.text === "after the editor", "no message after a destroyed editor");
            host.messageWindow.close();
            return () => !host.messageWindow;
        },
        () => {
            console.info("termigator editors smoke: ok");
            Qt.exit(0);
        }
    ]

    Timer {
        interval: check.tabbing ? 65 : 200
        repeat: true
        running: check.step < check.steps.length
        onTriggered: {
            if (check.waitFor) {
                if (check.waitFor()) {
                    check.waitFor = null;
                } else {
                    if (++check.waited > 100)
                        check.fail("timed out waiting for the previous step");
                    return;
                }
            }
            let result;
            try {
                result = check.steps[check.step]();
            } catch (e) {
                check.fail("step " + check.step + " threw: " + e);
                return;
            }
            const next = result;
            ++check.step;
            if (typeof next === "function") {
                check.waited = 0;
                check.waitFor = next;
            }
        }
    }

    property var waitFor: null
}
