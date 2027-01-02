import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Window
import Termigator.Terminal.Probe

// Offscreen check (tests/vault_smoke.rs). First run: the master password (set, change), the
// unlock hook that PanesArea and the tab restore use, opening a connection with a sealed password,
// the Credentials dialog and the sealing on save, the SSH keys window (list, copy, agent, generate,
// install); then quits through the close path (the snapshot has two connection tabs). With
// --u7-restore (second run on the saved config, vault locked): the restore asks for the master
// password, Cancel opens the tab without the password and the next tab asks again; then Remove.
// --u7-plain=editor|credentials: saving a password without a master password (every answer of the
// question), then a changed target of a sealed one, and two autostart tunnels with a locked vault.
// Passwords are never printed: failures compare, they do not quote.
Item {
    id: check

    required property var shell
    readonly property bool restoreRun: Qt.application.arguments.indexOf("--u7-restore") >= 0
    readonly property var host: shell.vaultHost
    readonly property var backend: host.backend
    property var area: null
    property var panel: null
    property var seen: null
    property var started: ({})
    property int step: 0
    property bool shotSaved: false
    property int waits: 0
    property bool failed: false
    property int retried: 0
    property int cancelled: 0
    property int lockNotices: 0
    property var commands: []
    property string lateUnlock: ""
    property string resealed: ""
    property var answers: ({}) // token -> the outcome
    property bool rekeyPromptRejected: false
    property bool rekeyInputCleared: false
    property var waiting: []

    Connections {
        target: check.backend

        function onUnlockFinished(token, json) {
            check.answers[token] = JSON.parse(json);
            if (token === -7)
                check.lateUnlock = JSON.parse(json).error;
        }

        function onMasterFinished(token, json) {
            check.answers[token] = JSON.parse(json);
            if (token === -8)
                check.resealed = JSON.parse(json).ok ? "ok" : json;
        }
    }

    function fail(reason) {
        failed = true;
        console.error("termigator vault smoke: FAILED at step " + step + ": " + reason);
        Qt.exit(1);
    }

    function expect(ok, what) {
        if (!ok && !failed)
            fail(what);
    }

    function argument(prefix) {
        const a = Qt.application.arguments.find(s => s.startsWith(prefix));
        return a ? a.slice(prefix.length) : "";
    }

    function find(name, item) {
        if (item.objectName === name)
            return item;
        for (const child of item.children) {
            const hit = find(name, child);
            if (hit)
                return hit;
        }
        return null;
    }

    function control(text, item, property) {
        if (item.visible && (property ? item[property]?.text === text : "clicked" in item && item.text === text))
            return item;
        for (const child of item.children) {
            const hit = control(text, child, property);
            if (hit)
                return hit;
        }
        return null;
    }

    // What would log `tab` in again now.
    function login(tab) {
        return area.controller.tabLogin(JSON.stringify(tab.conn), "", "");
    }

    function press(window, key, modifiers, text) {
        Probe.key(window, key, modifiers, text || "");
    }

    // Real key presses into `field` of `window`.
    function typeInto(window, field, text) {
        field.forceActiveFocus();
        for (const ch of text)
            press(window, ch.toUpperCase().charCodeAt(0), Qt.NoModifier, ch);
    }

    // The user typed `text` into a field (after a message box the offscreen window has no active
    // focus item, so the key presses of typeInto would go nowhere).
    function edit(field, text) {
        field.text = text;
        field.textEdited();
    }

    function enter(window) {
        press(window, Qt.Key_Return, Qt.NoModifier, "\r");
    }

    function isLive(dlg) {
        return dlg !== null && dlg !== undefined && dlg.visible;
    }

    // A password prompt that is not the one we saw before (the next question), or false.
    function nextPrompt() {
        const p = host.lastPrompt;
        if (p === seen || !isLive(p))
            return false;
        seen = p;
        return p;
    }

    function headline(tab) {
        return tab.session.overlayText.split("\n")[0];
    }

    function connectionJson(i) {
        return panel.hosts.entryJson("connection", i);
    }

    function status() {
        return JSON.parse(backend.statusJson());
    }

    function credNames() {
        return JSON.parse(backend.credentialsJson()).map(c => c.name).join(",");
    }

    readonly property var firstRun: [
        // The hooks are set; the config has plain passwords and no vault.
        () => {
            area = find("panesArea", shell.contentItem);
            panel = find("hostsPanel", shell.contentItem);
            expect(area !== null && panel !== null, "no panes area or host list");
            expect(typeof shell.unlockVault === "function" && typeof area.unlockVault === "function", "unlock hooks not set");
            for (const id of ["tools.master_password", "tools.credentials", "tools.ssh_keys"])
                expect(shell.shellActions.actions[id].enabled, id + " not handled");
            expect(status().text === "⚠ 2 saved password(s) stored in plain text in session.yaml and config.yaml.", "status " + status().text);
            expect(!backend.needsUnlock(), "locked without a vault");
            expect(!shell.shellActions.actions["tools.lock_passwords"].enabled, "nothing to lock without a vault");
            shell.shellActions.actions["tools.master_password"].trigger();
        },
        // Set master password: the two entries must match (real keys).
        () => {
            const m = host.masterDialog;
            expect(isLive(m), "master dialog not shown");
            expect(m.status.text === status().text && m.setButton.enabled && !m.changeButton.enabled && !m.removeButton.enabled, "buttons");
            m.setButton.click();
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.title === "Set master password" && p.confirm, "set prompt " + p.title);
            typeInto(p, p.field, "m1");
            typeInto(p, p.repeat, "x");
            enter(p);
        },
        () => {
            const p = seen;
            expect(isLive(p) && p.problem.text === "The passwords do not match.", "mismatch not reported");
            p.repeat.text = "";
            typeInto(p, p.repeat, "m1");
            enter(p);
        },
        () => {
            if (!host.masterDialog.done.visible)
                return false;
            const m = host.masterDialog;
            expect(m.done.text === "Master password set — 2 saved password(s) encrypted.", "done " + m.done.text);
            expect(m.status.text === "✔ Master password is set — 2 saved password(s) encrypted.", "status " + m.status.text);
            expect(!m.setButton.enabled && m.changeButton.enabled && m.removeButton.enabled, "buttons after set");
            expect(!backend.needsUnlock(), "locked right after Set");
            expect(shell.shellActions.actions["tools.lock_passwords"].enabled && m.lockButton.enabled, "Lock is off after Set");
            expect(backend.isSealed(JSON.parse(backend.credentialsJson())[0].password), "credential not sealed");
            host.passwordsLocked.connect(() => ++check.lockNotices);
            m.changeButton.click();
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            press(p, Qt.Key_Escape, Qt.NoModifier, "");
        },
        () => {
            if (isLive(host.lastPrompt))
                return false;
            const m = host.masterDialog;
            expect(isLive(m) && backend.needsUnlock() && !m.lockButton.enabled, "Cancel Change did not leave the vault locked");
            expect(lockNotices === 1 && m.changeButton.enabled, "Cancel Change did not notify consumers or prevented retry");
            expect(backend.isSealed(JSON.parse(backend.credentialsJson())[0].password), "Cancel Change modified the saved credential");
            m.changeButton.click();
        },
        // Change: the current master first (wrong, then right), then the new one.
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.title === "Unlock saved passwords" && p.prompt === "Enter the current master password.\n\nMaster password:", "unlock prompt " + p.prompt);
            typeInto(p, p.field, "zz");
            enter(p);
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.error === "Wrong master password — try again.", "wrong password not reported: " + p.error);
            typeInto(p, p.field, "m1");
            enter(p);
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.title === "Change master password", "change prompt " + p.title);
            typeInto(p, p.field, "m2");
            typeInto(p, p.repeat, "m2");
            enter(p);
        },
        () => {
            const m = host.masterDialog;
            if (m.done.text !== "Master password changed — 2 password(s) re-encrypted.")
                return false;
            expect(m.status.text === "✔ Master password is set — 2 saved password(s) encrypted.", "status after change " + m.status.text);
            m.changeButton.click();
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.title === "Unlock saved passwords", "re-confirm prompt " + p.title);
            typeInto(p, p.field, "m2");
            enter(p);
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.title === "Change master password", "second change prompt " + p.title);
            typeInto(p, p.field, "stale-new-master");
            typeInto(p, p.repeat, "stale-new-master");
            rekeyPromptRejected = false;
            rekeyInputCleared = false;
            p.rejected.connect(() => {
                rekeyInputCleared = p.field.text === "" && p.repeat.text === "";
                rekeyPromptRejected = true;
            });
            host.lockIdleMinutes = 5;
            host.lockWatch.simulateIdle();
        },
        () => {
            if (backend.needsUnlock() === false)
                return false;
            expect(rekeyPromptRejected && rekeyInputCleared, "idle lock retained rekey prompt/input");
            expect(host.rekeyPrompt === null, "idle lock retained rekey authorization");
            host.lockIdleMinutes = 0;
            shell.unlockVault(() => {}, () => {});
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m2");
            enter(p);
        },
        () => {
            if (backend.needsUnlock())
                return false;
            const m = host.masterDialog;
            m.close();
            backend.lock();
            expect(backend.needsUnlock(), "not locked after forgetting the key");
            shell.unlockVault(() => ++check.retried, () => ++check.cancelled);
        },
        // The hook PanesArea uses: Cancel → cancelled(); then the right master → retry().
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.prompt === "This connection uses a saved password.\n\nMaster password:", "hook prompt " + p.prompt);
            typeInto(p, p.field, "m2");
            press(p, Qt.Key_Escape, Qt.NoModifier, "");
        },
        () => {
            expect(cancelled === 1 && retried === 0 && backend.needsUnlock(), "Cancel: " + cancelled + "/" + retried);
            // Two callers at once (autostart tunnels, restored tabs): one question, one answer for both.
            shell.unlockVault(() => ++check.retried, () => ++check.cancelled);
            const first = host.lastPrompt;
            shell.unlockVault(() => ++check.retried, () => ++check.cancelled);
            expect(host.lastPrompt === first, "a second unlock dialog");
            press(first, Qt.Key_Escape, Qt.NoModifier, "");
            seen = first;
        },
        () => {
            expect(cancelled === 3 && retried === 0, "Cancel for both: " + cancelled + "/" + retried);
            shell.unlockVault(() => ++check.retried, () => ++check.cancelled);
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m2");
            enter(p);
        },
        () => {
            if (retried !== 1)
                return false;
            expect(!backend.needsUnlock() && cancelled === 3, "unlock hook");
            expect(backend.unlocked && !backend.locked, "lock state after the unlock");
            // Locked while the right master is still being checked: it stays locked.
            backend.startUnlock(-7, "m2");
            backend.lock();
            expect(backend.locked && !backend.unlocked, "lock state after the lock");
        },
        () => {
            if (lateUnlock === "")
                return false;
            expect(lateUnlock.indexOf("locked meanwhile") > 0 && backend.needsUnlock(), "a late unlock undid the lock: " + lateUnlock);
            backend.startUnlock(-9, "m2");
        },
        () => {
            if (!answers[-9])
                return false;
            // Locked while the passwords are sealed under a new master: the new vault is kept,
            // its key is not.
            backend.startChange(-10, "m3");
            backend.lock();
        },
        () => {
            if (!answers[-10])
                return false;
            expect(answers[-10].ok, "a lock stopped the change: " + answers[-10].warning);
            expect(backend.needsUnlock() && backend.locked && !backend.unlocked, "the change undid the lock");
            backend.startUnlock(-11, "m2");
        },
        () => {
            if (!answers[-11])
                return false;
            expect(!answers[-11].ok && backend.needsUnlock(), "the old master still opens the vault");
            backend.startUnlock(-12, "m3");
        },
        () => {
            if (!answers[-12])
                return false;
            expect(answers[-12].ok && !backend.needsUnlock(), "the new master does not open the vault: " + answers[-12].error);
            backend.startChange(-13, "m2"); // the steps below type m2
        },
        () => {
            if (!answers[-13])
                return false;
            expect(answers[-13].ok, "change back: " + answers[-13].warning);
            // A connection with a sealed password asks through PanesArea, then opens its tab.
            backend.lock();
            shell.openConnection(connectionJson(0));
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.title === "Unlock saved passwords", "connect prompt");
            expect(!area.messageBox.visible, "the 'Cannot decrypt' warning instead of the prompt");
            typeInto(p, p.field, "m2");
            enter(p);
        },
        () => {
            if (area.tabList.length !== 1)
                return false;
            expect(!area.messageBox.visible, "warning after unlock: " + area.messageBox.text);
            // The tab hands the password to ssh through the askpass helper (a new host key is asked in the tab).
            expect(area.tabList[0].extraEnv === null, "the tab keeps its login after the start");
            const l = login(area.tabList[0]);
            expect(!!l.env.SSH_ASKPASS && !l.env.SSHPASS, "no askpass helper in the tab's environment");
            shell.openConnection(connectionJson(0)); // unlocked: no question
        },
        () => {
            expect(area.tabList.length === 2 && nextPrompt() === false, "second tab asked again");
            // The passwords are sealed again under a new key: the open tabs must still log in.
            backend.startChange(-8, "m2");
        },
        () => {
            if (resealed === "")
                return false;
            const old = area.tabList[1];
            const fresh = area.reconnectTab(old, true);
            expect(resealed === "ok" && !!fresh && area.tabList.indexOf(old) < 0, "reconnect after a new master: " + resealed);
            expect(!area.messageBox.visible && !!login(fresh).env.SSH_ASKPASS, "the reconnected tab has no password: " + area.messageBox.text);
            // Both sessions end (nothing listens there) while the passwords are locked; the second
            // one reconnects by itself.
            fresh.conn = Object.assign({
                "auto_reconnect": true
            }, fresh.conn);
            const auto = area.reconnectTab(fresh, true);
            waiting = [area.tabList.find(t => t !== auto), auto];
            backend.lock();
        },
        () => {
            if (waiting.some(t => t.session.overlayText === ""))
                return false;
            expect(headline(waiting[1]) === "Saved passwords are locked" && nextPrompt() === false, "auto-reconnect while locked: " + headline(waiting[1]));
            expect(waiting[1].text === waiting[1].title, "title " + waiting[1].text);
            // R asks; Cancel leaves the tab as it is.
            waiting[0].session.core.overlayKey("r", false);
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            press(p, Qt.Key_Escape, Qt.NoModifier, "");
        },
        () => {
            if (host.lastPrompt && host.lastPrompt.visible)
                return false;
            expect(headline(waiting[0]) === "Saved passwords are locked", "after Cancel: " + headline(waiting[0]));
            expect(waiting.every(t => area.tabList.indexOf(t) >= 0), "a Cancel closed a tab");
            waiting[0].session.core.overlayKey("r", false);
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m2");
            enter(p);
        },
        () => {
            if (backend.needsUnlock())
                return false;
            expect(area.tabList.length === 2 && waiting.every(t => area.tabList.indexOf(t) < 0), "a waiting tab did not start after the unlock");
            // Credentials, locked: a new typed password makes the save ask (sealNeeded).
            backend.lock();
            shell.shellActions.actions["tools.credentials"].trigger();
        },
        () => {
            const d = host.credentialsDialog;
            expect(isLive(d) && d.names.count === 1 && d.nameField.text === "ops" && d.userField.text === "root", "credential list");
            expect(d.passwordField.text === "" && d.passwordField.placeholderText === "saved (encrypted) — leave empty to keep" && d.forgetBox.visible, "sealed password shown");
            expect(d.usedLabel.text === "Used by 1 entry.", "used " + d.usedLabel.text);
            d.forgetBox.click();
            expect(!d.credentials()[0].password && backend.isSealed(JSON.parse(backend.credentialsJson())[0].password), "Forget did not just clear the draft password");
            d.forgetBox.click();
            expect(backend.isSealed(d.credentials()[0].password), "turning Forget off did not restore the sealed draft password");
            d.deleteButton.click();
        },
        () => {
            const box = host.messageWindow;
            if (!isLive(box))
                return false;
            expect(box.title === "Delete credential" && box.text.startsWith("1 entry uses this credential."), "missing warning about shared usage");
            box.buttons.standardButton(QQC2.DialogButtonBox.No).click();
        },
        () => {
            const d = host.credentialsDialog;
            expect(isLive(d) && d.names.count === 1 && d.nameField.text === "ops", "Cancel removed the credential");
            d.deleteButton.click();
        },
        () => {
            const box = host.messageWindow;
            if (!isLive(box))
                return false;
            box.buttons.standardButton(QQC2.DialogButtonBox.Yes).click();
        },
        () => {
            const d = host.credentialsDialog;
            if (d.names.count !== 0 || d.deleteButton.enabled)
                return false;
            expect(credNames() === "ops", "confirmed deletion was not confined to the draft");
            control("Add credential", d.contentItem, "helpfulAction").helpfulAction.trigger();
            expect(d.names.count === 1 && d.nameField.text === "credential1", "empty list did not add a credential");
            d.buttons.standardButton(QQC2.DialogButtonBox.Cancel).click();
            expect(credNames() === "ops" && backend.credentialUsage("ops") === 1, "Cancel changed the saved credential or its reference");
            shell.shellActions.actions["tools.credentials"].trigger();
        },
        () => {
            const d = host.credentialsDialog;
            if (!d.nameField.activeFocus) {
                d.nameField.forceActiveFocus();
                return false;
            }
            // Rename with real keys; an empty name is refused.
            d.nameField.selectAll();
            press(d, Qt.Key_Backspace, Qt.NoModifier, "");
            d.accept();
        },
        () => {
            const d = host.credentialsDialog;
            expect(isLive(d) && host.lastMessage === "Every credential needs a name.", "empty name accepted");
            host.messageWindow.close();
        },
        () => {
            const d = host.credentialsDialog;
            if (host.messageWindow !== null)
                return false;
            edit(d.nameField, "prod");
            d.addButton.click();
        },
        () => {
            const d = host.credentialsDialog;
            expect(d.names.count === 2 && d.nameField.text === "credential1" && d.list.currentIndex === 1, "added");
            d.nameField.text = "prod";
            d.nameField.textEdited();
            d.accept();
        },
        () => {
            const d = host.credentialsDialog;
            expect(isLive(d) && host.lastMessage === "Credential names must be unique.", "duplicate name accepted");
            host.messageWindow.close();
        },
        () => {
            const d = host.credentialsDialog;
            if (host.messageWindow !== null)
                return false;
            edit(d.nameField, "late");
            edit(d.userField, "bob");
            edit(d.passwordField, "pw3");
            const domain = d.domainField;
            typeInto(d, domain, "LAB");
            expect(d.credentials()[1].domain === "LAB", "typing a domain did not change the credential draft");
            d.list.itemAtIndex(0).click();
            expect(d.nameField.text === "prod", "clicking the first credential did not load it");
            d.list.itemAtIndex(1).click();
            expect(d.nameField.text === "late" && domain.text === "LAB", "switching rows lost the typed domain");
            d.accept();
        },
        // The save finds the vault locked: the file gets no plain text, the host asks, saves again.
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.prompt === "Unlock to save the new password encrypted.\n\nMaster password:", "seal prompt " + p.prompt);
            typeInto(p, p.field, "m2");
            enter(p);
        },
        () => {
            if (backend.needsUnlock())
                return false;
            expect(credNames() === "prod,late", "credentials " + credNames());
            const late = JSON.parse(backend.credentialsJson())[1];
            expect(late.user === "bob" && backend.isSealed(late.password), "new password not sealed");
            expect(late.domain === "LAB", "RDP domain not saved");
            expect(backend.credentialUsage("prod") === 1, "references not followed the rename");
            // The same, answered with Cancel: the user is told, nothing plain reaches the disk.
            backend.lock();
            shell.shellActions.actions["tools.credentials"].trigger();
        },
        () => {
            const d = host.credentialsDialog;
            d.addButton.click();
            edit(d.nameField, "late2");
            edit(d.passwordField, "pw4");
            d.accept();
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            press(p, Qt.Key_Escape, Qt.NoModifier, "");
        },
        () => {
            if (host.messageWindow === null)
                return false;
            expect(host.lastMessage.startsWith("The new password was not saved to disk — saved passwords are encrypted and the master password was not entered.\n"), "cancel message " + host.lastMessage);
            host.messageWindow.close();
            expect(!host.sealing, "still sealing");
            // SSH keys: the directory is the test's own.
            host.backend.sshDir = argument("--u7-ssh-dir=");
            shell.openInner = (inner, title, mode, env) => check.commands.push({
                    "inner": inner,
                    "title": title,
                    "mode": mode,
                    "env": env
                });
            shell.shellActions.actions["tools.ssh_keys"].trigger();
        },
        () => {
            const k = host.sshKeys;
            if (!isLive(k) || k.rows.count < 1)
                return false;
            const row = k.rows.get(0);
            expect(k.rows.count === 1 && row.name === "id_ed25519" && row.type === "ED25519 256", "key row " + row.name + " " + row.type);
            expect(row.fingerprint.startsWith("SHA256:") && row.comment === "u7@test", "key details");
            expect(!k.copyButton.enabled && !k.agentButton.enabled && !k.installButton.enabled, "buttons without a selection");
            const item = k.table.itemAtIndex(0);
            if (!item)
                return false;
            item.click();
            expect(k.copyButton.enabled && k.agentButton.enabled && k.installButton.enabled, "buttons with a selection");
            k.copyButton.click();
            expect(k.message.text.startsWith("Public key id_ed25519.pub copied — paste it into authorized_keys"), "copy message " + k.message.text);
            k.agentButton.click();
        },
        () => {
            const c = commands[0];
            expect(commands.length === 1 && c.title === "ssh-add: id_ed25519" && c.inner.startsWith("ssh-add ") && /[\\/]id_ed25519'?$/.test(c.inner) && c.mode === "embedded", "ssh-add command " + JSON.stringify(commands));
            host.sshKeys.generateButton.click();
        },
        // Generate: an existing name is refused, a free one runs ssh-keygen in a tab.
        () => {
            const g = host.lastGenerate;
            const k = host.sshKeys;
            expect(g !== null && g.visible, "generate dialog");
            expect(/[\\/]id_ed25519_2$/.test(g.pathField.text) && g.commentField.text.indexOf("@") > 0, "defaults " + g.pathField.text);
            g.typeCombo.currentIndex = 1;
            g.typeCombo.activated(1);
            expect(/[\\/]id_rsa$/.test(g.pathField.text), "path for rsa " + g.pathField.text);
            g.pathField.text = k.keys[0].path;
            enter(g);
        },
        () => {
            const g = host.lastGenerate;
            expect(g.visible && g.errorMessage.text.endsWith("already exists — pick another name (an existing key is never overwritten)."), "overwrite allowed: " + g.errorMessage.text);
            g.pathField.text = host.sshKeys.keys[0].path.replace("id_ed25519", "id_new");
            enter(g);
        },
        () => {
            const c = commands[1];
            expect(commands.length === 2 && c.title === "ssh-keygen: id_new" && c.inner.startsWith("ssh-keygen -t rsa -b 4096 -f "), "keygen command " + JSON.stringify(commands[1]));
            host.sshKeys.installButton.click();
        },
        // Install on a host: the saved password goes through the environment, not the command.
        () => {
            const c = host.lastChoice;
            expect(c !== null && c.visible && c.label === "Append id_ed25519.pub to authorized_keys on:", "choice dialog");
            expect(c.choices.join(",") === "web,db", "choices " + c.choices);
            c.combo.currentIndex = 1;
            c.accept();
        },
        // The credential's password is sealed and the vault is locked again: the unlock comes first.
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.prompt === "This connection uses a saved password.\n\nMaster password:", "install prompt " + p.prompt);
            typeInto(p, p.field, "m2");
            enter(p);
        },
        () => {
            if (commands.length < 3 && host.messageWindow === null)
                return false;
            if (commands.length < 3) {
                // No ssh-copy-id / sshpass here: the reason is shown instead.
                expect(host.lastMessage.indexOf("is not installed") >= 0 || host.lastMessage.indexOf("sshpass is needed") >= 0, "install error " + host.lastMessage);
                host.messageWindow.close();
            } else {
                const c = commands[2];
                expect(c.title === "ssh-copy-id: db" && c.inner.startsWith("sshpass -e ssh-copy-id -i ") && c.inner.endsWith("root@127.0.0.1") && c.inner.indexOf("pw") < 0, "install command " + c.inner);
                expect(c.env && JSON.parse(c.env).SSHPASS !== undefined, "no SSHPASS in the environment");
            }
            host.sshKeys.requestActivate();
        },
        () => {
            const grabbed = host.sshKeys.contentItem.grabToImage(result => {
                if (!result.saveToFile(shell.controller.smokeTestShot))
                    check.fail("cannot save the grab");
                console.info("termigator vault smoke: first run done");
                check.shotSaved = true;
            });
            expect(grabbed, "grab not started");
        },
        () => {
            if (!shotSaved)
                return false;
            const k = host.sshKeys;
            control("Close", k.contentItem).click();
            expect(!k.visible, "Close left the SSH keys window open");
            backend.sshDir = argument("--u7-ssh-dir=") + "/empty";
            shell.shellActions.actions["tools.ssh_keys"].trigger();
        },
        () => {
            const k = host.sshKeys;
            const empty = control("Generate a key…", k.contentItem, "helpfulAction");
            if (!empty || k.rows.count !== 0)
                return false;
            empty.helpfulAction.trigger();
            expect(isLive(host.lastGenerate) && /[/\\]empty[/\\]id_ed25519$/.test(host.lastGenerate.pathField.text),
                "generate from an empty list did not offer a path in that directory");
            host.lastGenerate.close();
            shell.requestQuit();
        }
    ]

    readonly property var secondRun: [
        // The restore asks for the master: Cancel opens the first tab without the password.
        () => {
            area = find("panesArea", shell.contentItem);
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.title === "Unlock saved passwords" && p.prompt === "This connection uses a saved password.\n\nMaster password:", "restore prompt " + p.prompt);
            expect(area.tabList.length === 0, "tabs before the answer");
            press(p, Qt.Key_Escape, Qt.NoModifier, "");
        },
        // ... and the next tab asks again; the right master gives it the password.
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(area.tabList.length === 1 && area.tabList[0].extraEnv === null, "first tab after Cancel");
            typeInto(p, p.field, "m2");
            enter(p);
        },
        () => {
            if (area.tabList.length !== 2)
                return false;
            expect(area.tabList[0].title === "web" && area.tabList[1].title === "web", "restored tabs");
            expect(!!login(area.tabList[1]).env.SSH_ASKPASS, "second tab without the password helper");
            expect(!backend.needsUnlock() && !area.messageBox.visible, "state after restore");
            // A command with a password of its own (scp, ssh-copy-id) in a tab without an entry.
            shell.openInner(Qt.platform.os === "windows" ? "cmd /d /c pause>nul" : "exec cat", "command", "embedded", JSON.stringify({
                "TG_LOCK_CHECK": "1"
            }));
        },
        // Lock: that tab goes on without its password, and its command cannot be started again.
        () => {
            const tab = area.tabList[2];
            if (!tab.live)
                return false;
            expect(tab.extraEnv !== null, "the command got no environment");
            const lock = shell.shellActions.actions["tools.lock_passwords"];
            expect(lock.enabled, "Lock is off with an open vault");
            // A password typed into Files comes along with "Open terminal here".
            area.tabList[0].conn = Object.assign({}, area.tabList[0].conn, {
                "password": "typed"
            });
            lock.trigger();
            expect(backend.needsUnlock() && !lock.enabled, "Lock did not lock");
            expect(tab.live && tab.extraEnv === null, "the open tab");
            expect(area.tabList[0].conn.host !== undefined && area.tabList[0].conn.password === undefined, "a typed password stayed in its tab");
            expect(backend.isSealed(area.tabList[1].conn.password), "a sealed one went");
            expect(login(area.tabList[1]).locked, "a new login without the master password");
            expect(area.duplicateTab(tab) === null && area.messageBox.visible && area.messageBox.text === "Start this operation again: its password was locked.", "Duplicate: " + area.messageBox.text);
            area.messageBox.close();
            area.closeTab(tab, false, true);
            shell.unlockVault(() => {}, () => {});
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m2");
            enter(p);
        },
        // A lock while the new master password is being set: it is set, and stays locked.
        () => {
            if (backend.needsUnlock())
                return false;
            changed = null;
            host.start(t => backend.startChange(t, "m3"), r => check.changed = r);
            host.lockNow();
            expect(host.lockWatch.watchSleep, "a sleep is missed while the master password is checked");
        },
        () => {
            if (changed === null)
                return false;
            expect(changed.ok && backend.needsUnlock(), "a change in progress undid the lock: " + JSON.stringify(changed));
            shell.controller.persist();
            shell.unlockVault(() => {}, () => {});
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m3");
            enter(p);
        },
        // Before a sleep, unless it is turned off.
        () => {
            if (backend.needsUnlock())
                return false;
            host.lockOnSleep = false;
            host.lockWatch.simulateSleep();
            expect(!backend.needsUnlock(), "locked before a sleep in spite of the setting");
            host.lockOnSleep = true;
            host.lockWatch.simulateSleep();
            expect(backend.needsUnlock(), "not locked before a sleep");
            shell.unlockVault(() => {}, () => {});
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m3");
            enter(p);
        },
        // Without input for a while: not under a running transfer, right after it.
        () => {
            if (backend.needsUnlock())
                return false;
            const watch = host.lockWatch;
            watch.simulateIdle();
            expect(!watch.idleNow && !backend.needsUnlock(), "idle with the setting at Never");
            host.lockIdleMinutes = 5;
            shell.activeTransfers = 1;
            watch.simulateIdle();
        },
        () => {
            const watch = host.lockWatch;
            expect(watch.idleNow && !backend.needsUnlock(), "locked under a running transfer");
            press(shell, Qt.Key_Shift, Qt.NoModifier, "");
            expect(!watch.idleNow, "still idle after a key press");
            watch.simulateIdle();
            shell.activeTransfers = 0;
        },
        () => {
            expect(backend.needsUnlock(), "not locked once the transfer was over");
            host.lockIdleMinutes = 0;
            shell.unlockVault(() => {}, () => {});
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m3");
            enter(p);
        },
        () => {
            if (backend.needsUnlock())
                return false;
            shell.shellActions.actions["tools.master_password"].trigger();
        },
        // The same button in the dialog.
        () => {
            const m = host.masterDialog;
            expect(isLive(m) && m.lockButton.enabled, "no Lock in the dialog");
            m.lockButton.click();
            expect(backend.needsUnlock() && !m.lockButton.enabled && m.status.text === status().text, "Lock in the dialog");
            shell.unlockVault(() => {}, () => {});
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m3");
            enter(p);
        },
        () => !backend.needsUnlock(),
        // Remove: Yes, the current master again, then plain text.
        () => {
            const m = host.masterDialog;
            expect(isLive(m) && m.changeButton.enabled, "master dialog");
            m.removeButton.click();
        },
        () => {
            const q = host.messageWindow;
            expect(q !== null && q.question && q.text === "Saved passwords will be decrypted and stored in plain text in session.yaml and config.yaml again.\nContinue?", "remove question");
            expect(q.buttons.standardButton(QQC2.DialogButtonBox.Yes).text === "Remove Password" && q.buttons.standardButton(QQC2.DialogButtonBox.No).text === "Cancel", "remove buttons");
            // Cancel keeps the vault; Remove Password goes on.
            q.reject();
        },
        () => {
            expect(host.messageWindow === null && host.masterDialog.removeButton.enabled && !backend.needsUnlock(), "No removed it");
            host.masterDialog.removeButton.click();
        },
        () => {
            host.messageWindow.accept();
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.prompt === "Enter the current master password.\n\nMaster password:", "remove prompt");
            typeInto(p, p.field, "m3");
            enter(p);
        },
        () => {
            const m = host.masterDialog;
            if (m.done.text !== "Master password removed — saved passwords are plain text again.")
                return false;
            expect(m.status.text.startsWith("⚠ 3 saved password(s) stored in plain text"), "status " + m.status.text);
            expect(m.setButton.enabled && !m.changeButton.enabled && !m.removeButton.enabled && !backend.needsUnlock(), "after remove");
            const grabbed = m.contentItem.grabToImage(result => {
                if (!result.saveToFile(shell.controller.smokeTestShot))
                    check.fail("cannot save the grab");
                console.info("termigator vault smoke: restore run done");
                shell.requestQuit();
            });
            expect(grabbed, "grab not started");
        }
    ]

    // --u7-sleep: logind says that a sleep is coming (scripts/fake-login1.py). The passwords must be
    // locked while the delay lock is still held.
    readonly property var sleepRun: [
        () => {
            host.start(t => backend.startSet(t, "m1"), r => check.changed = r);
        },
        () => {
            if (changed === null || !host.lockWatch.delaysSleep())
                return false;
            expect(backend.unlocked, "not unlocked after Set");
            host.passwordsLocked.connect(() => check.changed = host.lockWatch.delaysSleep() && backend.needsUnlock() ? "in time" : "late");
        },
        () => {
            if (typeof changed !== "string" || host.lockWatch.delaysSleep())
                return false;
            expect(changed === "in time", "the computer could sleep before the lock");
            shell.unlockVault(() => {}, () => {});
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m1");
            enter(p);
        },
        // Awake and unlocked: the next sleep is delayed again.
        () => {
            if (!host.lockWatch.delaysSleep())
                return false;
            console.info("termigator vault smoke: sleep run done");
            shell.requestQuit();
        }
    ]

    readonly property var steps: Qt.application.arguments.includes("--u7-sleep") ? sleepRun : restoreRun ? secondRun : plainWhere !== "" ? plainRun : firstRun

    // ---- --u7-plain: the same steps for the SSH editor and for the Credentials dialog

    readonly property string plainWhere: argument("--u7-plain=")
    readonly property bool inEditor: plainWhere === "editor"
    property var form: null
    property var before: null
    property int prompts: 0
    property var changed: null

    function all(item, pred, out) {
        out = out || [];
        if (pred(item))
            out.push(item);
        for (const c of item.children)
            all(c, pred, out);
        return out;
    }

    // Opens the form on the saved entry / credential.
    function openForm() {
        if (inEditor)
            panel.editEntry({
                "kind": "connection",
                "protocol": "ssh",
                "index": 0
            });
        else
            form = host.openCredentials();
    }

    function stored() {
        return inEditor ? JSON.parse(connectionJson(0)) : JSON.parse(backend.credentialsJson())[0];
    }

    function formField(name) {
        if (!inEditor)
            return form[name + "Field"];
        const edits = all(form.contentItem, i => "placeholderText" in i && "echoMode" in i);
        return name === "password" ? edits.find(i => i.echoMode === TextInput.Password) : edits.find(i => i.text === String(stored()[name === "name" ? "label" : name]));
    }

    function plainWarning() {
        return all(form.contentItem, i => i.objectName === "plainPassword")[0].visible;
    }

    // The saved password opens for the entry as it is stored now.
    function opens(password) {
        const r = JSON.parse(backend.passwordEnv(JSON.stringify(inEditor ? stored() : {
            "host": "h",
            "user": "u",
            "credential": stored().name
        })));
        return r.state === "env" && (r.env.SSHPASS === undefined || r.env.SSHPASS === password);
    }

    // The form is still there with `text` typed, and nothing was stored.
    function keptOpen(text) {
        expect(isLive(form) && formField("password").text === text, "the form was closed or lost its input");
        expect(JSON.stringify(stored()) === before, "the stored entry changed");
        expect(!shell.controller.windowBool("plain_passwords_ok", false) && status().canSet, "consent or a vault after Cancel");
    }

    readonly property var plainRun: [
        () => {
            area = find("panesArea", shell.contentItem);
            panel = find("hostsPanel", shell.contentItem);
            const open = shell.openEditor;
            shell.openEditor = (...args) => check.form = open(...args);
            // (The property also changes to null when a dialog is destroyed.)
            host.lastPromptChanged.connect(() => check.prompts += host.lastPrompt ? 1 : 0);
            // Another name for an entry with a plain password: no question.
            openForm();
            expect(plainWarning(), "no plain text warning");
            edit(formField("name"), "renamed");
            form.accept();
        },
        () => {
            expect(!isLive(form) && host.lastPlain === null, "asked about an unchanged password");
            expect((stored().label || stored().name) === "renamed" && stored().password === "old1", "rename not stored");
            before = JSON.stringify(stored());
            openForm();
            edit(formField("password"), "never1");
            form.accept();
            form.accept(); // while the question is open
        },
        // Esc, closing the window, Cancel, and Cancel of the new master password.
        () => {
            const q = host.lastPlain;
            expect(isLive(q) && isLive(form), "not asked");
            expect(q.setButton.text === "Set Master Password…" && q.plainButton.text === "Save as Plain Text", "buttons");
            press(q, Qt.Key_Escape, Qt.NoModifier, "");
        },
        () => {
            keptOpen("never1");
            form.accept();
        },
        () => {
            expect(isLive(host.lastPlain), "not asked again after Esc");
            host.lastPlain.close();
        },
        () => {
            keptOpen("never1");
            form.accept();
        },
        () => {
            host.lastPlain.buttons.standardButton(QQC2.DialogButtonBox.Cancel).click();
        },
        () => {
            keptOpen("never1");
            form.accept();
        },
        () => {
            enter(host.lastPlain); // the default: set a master password
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.title === "Set master password" && p.confirm, "set prompt " + p.title);
            press(p, Qt.Key_Escape, Qt.NoModifier, "");
        },
        () => {
            keptOpen("never1");
            // Save as plain text: stored, and not asked again.
            edit(formField("password"), "plain1");
            form.accept();
        },
        () => {
            host.lastPlain.plainButton.click();
        },
        () => {
            expect(!isLive(form) && stored().password === "plain1", "plain password not stored");
            expect(shell.controller.windowBool("plain_passwords_ok", false), "consent not kept");
            host.lastPlain = null;
            openForm();
            edit(formField("password"), "plain2");
            form.accept();
        },
        () => {
            expect(!isLive(form) && host.lastPlain === null && stored().password === "plain2", "asked in spite of the consent");
            shell.controller.setWindowBool("plain_passwords_ok", false);
            openForm();
            edit(formField("password"), "sealed1");
            form.accept();
        },
        // Set: the master password first, then the entry with its password sealed.
        () => {
            host.lastPlain.setButton.click();
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m1");
            typeInto(p, p.repeat, "m1");
            enter(p);
        },
        () => {
            if (isLive(form))
                return false;
            expect(status().text === "✔ Master password is set — 2 saved password(s) encrypted.", "status " + status().text);
            expect(backend.isSealed(stored().password) && opens("sealed1"), "password not sealed");
            // A changed user, unlocked: the password follows.
            openForm();
            expect(!plainWarning(), "plain text warning with a vault");
            edit(formField("user"), "user2");
            form.accept();
        },
        () => {
            expect(!isLive(form) && stored().user === "user2" && opens("sealed1"), "password lost with the changed user");
            // Locked: the master password is asked; Cancel keeps the form and the stored token.
            before = JSON.stringify(stored());
            backend.lock();
            openForm();
            edit(formField("password"), "x");
            edit(formField("password"), ""); // empty again: keep the saved one
            edit(formField("user"), "user3");
            form.accept();
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            expect(p.title === "Unlock saved passwords" && isLive(form), "unlock prompt " + p.title);
            press(p, Qt.Key_Escape, Qt.NoModifier, "");
        },
        () => {
            const why = inEditor ? form.error : host.lastMessage;
            expect(isLive(form) && why.startsWith("The saved password is tied to"), "no reason after Cancel: " + why);
            expect(JSON.stringify(stored()) === before, "stored in spite of Cancel");
            if (host.messageWindow)
                host.messageWindow.close();
        },
        () => {
            if (host.messageWindow)
                return false;
            form.accept();
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m1");
            enter(p);
        },
        () => {
            if (isLive(form))
                return false;
            expect(stored().user === "user3" && opens("sealed1"), "password lost with the changed user (locked)");
            // Two autostart tunnels over an entry with a saved password: one question.
            backend.lock();
            prompts = 0;
            shell.tools.autostart();
            expect(prompts === 1, prompts + " unlock dialogs for two tunnels");
        },
        () => {
            const p = nextPrompt();
            if (!p)
                return false;
            typeInto(p, p.field, "m1");
            enter(p);
        },
        () => {
            if (backend.needsUnlock())
                return false;
            expect(prompts === 1 && !isLive(host.lastPrompt), "asked again for the second tunnel");
            console.info("termigator vault smoke: plain run done");
            shell.requestQuit();
        }
    ]

    Timer {
        interval: 200
        repeat: true
        running: !check.failed && check.step < check.steps.length
        onTriggered: {
            const steps = check.steps;
            let result;
            try {
                result = steps[check.step]();
            } catch (e) {
                check.fail("step " + check.step + " threw: " + e);
                return;
            }
            if (result === false) {
                if (++check.waits > 100)
                    check.fail("timed out waiting");
                return;
            }
            check.waits = 0;
            ++check.step;
        }
    }
}
