import QtQuick
import Termigator

// Vault, credentials and SSH keys.
// One instance in ShellWindow. It
//   - sets shell.unlockVault(retry, cancelled): asks for the master password once per run, lazily;
//     PanesArea.unlockVault follows it, and so does the restore of tabs;
//   - handles Tools → Master password…, Credentials… and SSH keys…;
//   - saves again after the user entered the master password for new plain-text passwords
//     (controller.sealNeeded);
//   - offers ensureUnlocked / passwordEnv to the other areas (Files, tunnels, scp).
//
// The slow work (scrypt, ssh-keygen -l) runs in the backend's worker thread: start(begin, done)
// calls begin(token) and done(result) with the parsed answer of the signal for that token.
// Passwords typed here go straight to the backend; they are never kept, logged or shown.
Item {
    id: host

    required property var shell
    readonly property alias backend: vaultBackend
    // The message or question window that is open, else null; the text of the last one.
    property var messageWindow: null
    property string lastMessage: ""
    // The windows opened last (the smoke check follows them).
    property var lastPrompt: null
    // The change-master confirmation is privileged: a lock invalidates it and its input.
    property var rekeyPrompt: null
    property var masterDialog: null
    property var credentialsDialog: null
    property var sshKeys: null
    property var lastGenerate: null
    property var lastChoice: null
    property var lastPlain: null
    property int sequence: 0
    // Answers of the backend still to come.
    property int pending: 0
    property bool lockOnSleep: vaultBackend.lockOnSleep()
    property int lockIdleMinutes: vaultBackend.lockIdleMinutes()
    readonly property alias lockWatch: watcher
    // Not under a running transfer (Retry would need the password again) or while the master
    // password is being changed; the lock follows once that is over.
    readonly property bool idleLock: watcher.idleNow && shell.activeTransfers === 0 && pending === 0

    // Later: locking changes what the binding reads.
    onIdleLockChanged: if (idleLock)
        Qt.callLater(() => {
            if (idleLock)
                lockNow();
        })
    property var waiting: ({})
    property bool sealing: false
    // The callers waiting for the open unlock question: [{done, cancelled}].
    property var unlockWaiters: []

    // The saved passwords were locked on purpose (lockNow): whoever keeps one in memory drops it.
    // Not `backend.lockedChanged`: changing the master password locks for a moment too.
    signal passwordsLocked

    // Tools → Lock saved passwords, a sleep, no input for a while. Open sessions go on; the next use of a saved password asks.
    function lockNow() {
        if (rekeyPrompt) {
            const prompt = rekeyPrompt;
            rekeyPrompt = null;
            prompt.accepting = false;
            prompt.field.clear();
            prompt.repeat.clear();
            prompt.reject();
        }
        vaultBackend.lock();
        passwordsLocked();
    }

    // `conn` without a password in plain text (typed, or from before there was a master password).
    function withoutPlainPassword(conn) {
        if (!conn?.password || vaultBackend.isSealed(String(conn.password)))
            return conn;
        const out = Object.assign({}, conn);
        delete out.password;
        return out;
    }

    // The action is greyed out while there is nothing to lock.
    function updateLockAction() {
        shell.shellActions.handle("tools.lock_passwords", vaultBackend.unlocked ? lockNow : null);
    }

    function openMessage(title, text, parentWindow, texts, yes, croc) {
        const dlg = messageComponent.createObject(shell, {
            "host": host,
            "title": title,
            "text": text,
            "question": texts !== null,
            "yesText": texts ? texts[0] : "",
            "noText": texts ? texts[1] || qsTr("Cancel") : "",
            "croc": croc || "",
            "transientParent": parentWindow || shell
        });
        if (yes)
            dlg.accepted.connect(yes);
        lastMessage = text;
        messageWindow = dlg;
        dlg.show();
    }

    // QMessageBox.warning / information.
    function message(title, text, parentWindow) {
        openMessage(title, text, parentWindow, null, null);
    }

    // A question: yes() runs on the `yesText` button; the other one says `noText` (default Cancel).
    // `croc`: a status crocodile beside it ("warning"), else none.
    function ask(title, text, parentWindow, yesText, yes, noText, croc) {
        openMessage(title, text, parentWindow, [yesText, noText], yes, croc);
    }

    function start(begin, done) {
        const token = ++sequence;
        waiting[token] = done;
        ++pending;
        begin(token);
    }

    function answer(token, json) {
        const done = waiting[token];
        delete waiting[token];
        --pending;
        if (done)
            done(JSON.parse(json));
    }

    // Asks for a password: onEntered(password), onCancelled() on Cancel.
    function askPassword(title, prompt, confirm, parentWindow, onEntered, onCancelled, error) {
        const dlg = passwordComponent.createObject(shell, {
            "host": host,
            "title": title,
            "prompt": prompt,
            "error": error || "",
            "confirm": confirm,
            "transientParent": parentWindow || shell
        });
        dlg.entered.connect(onEntered);
        if (onCancelled)
            dlg.rejected.connect(onCancelled);
        lastPrompt = dlg;
        dlg.show();
        return dlg;
    }

    // Ensures the vault is unlocked: done() when sealed passwords can be used (no vault, the key
    // is in memory, or the right master was just typed), else cancelled() (Cancel; also when the
    // vault itself is unusable, which is reported). A call while the question is open (or its
    // answer is being checked) joins it: one dialog, the same answer for everybody.
    function ensureUnlocked(reason, done, cancelled, parentWindow) {
        if (!vaultBackend.needsUnlock()) {
            done();
            return;
        }
        unlockWaiters.push({
            "done": done,
            "cancelled": cancelled
        });
        if (unlockWaiters.length === 1)
            askUnlock(reason, parentWindow, "");
    }

    function askUnlock(reason, parentWindow, error) {
        const prompt = (reason ? reason + "\n\n" : "") + qsTr("Master password:");
        askPassword(qsTr("Unlock saved passwords"), prompt, false, parentWindow, master => {
            start(t => vaultBackend.startUnlock(t, master), r => {
                if (r.ok) {
                    unlockAnswered(true);
                } else if (r.fatal) {
                    message(qsTr("Termigator"), r.error, parentWindow);
                    unlockAnswered(false);
                } else {
                    askUnlock(reason, parentWindow, r.error);
                }
            });
        }, () => unlockAnswered(false), error);
    }

    // The list is emptied first: a callback may ask again (the next restored tab after Cancel).
    function unlockAnswered(ok) {
        const all = unlockWaiters;
        unlockWaiters = [];
        for (const w of all) {
            const f = ok ? w.done : w.cancelled;
            if (f)
                f();
        }
    }

    // Asks for a new master password (twice), then creates the vault and seals every saved
    // password; done(result) as `masterFinished` gives it, saving is the caller's.
    function setMaster(parentWindow, started, done, cancelled) {
        askPassword(qsTr("Set master password"), qsTr("New master password:"), true, parentWindow, master => {
            started();
            start(t => vaultBackend.startSet(t, master), done);
        }, cancelled);
    }

    // What the editors and the Credentials dialog do with an answer of checkEntry /
    // checkCredentials that is not "ready": asks the user, then answered(null) to check again, or
    // answered(reason) to keep the form open ("" after Cancel). A new master password is set and
    // saved before the entry is, so the entry's password never reaches the disk in plain text.
    function resolvePassword(check, parentWindow, answered) {
        if (check.state === "error") {
            answered(check.text);
            return;
        }
        if (check.state === "locked") {
            ensureUnlocked(qsTr("This change needs the saved password."), () => answered(null), () => answered(check.text), parentWindow);
            return;
        }
        const dlg = lastPlain = plainComponent.createObject(shell, {
            "host": host,
            "transientParent": parentWindow
        });
        dlg.rejected.connect(() => answered(""));
        dlg.accepted.connect(() => {
            if (dlg.plain) {
                shell.controller.setWindowBool("plain_passwords_ok", true);
                answered(null);
                return;
            }
            setMaster(parentWindow, () => {}, r => {
                if (!r.ok)
                    message(qsTr("Termigator"), r.warning, parentWindow);
                answered(r.ok && shell.controller.persist() ? null : "");
            }, () => answered(""));
        });
        dlg.show();
    }

    // The environment (SSHPASS) for a command that needs the entry's saved password, after the
    // unlock; done(env) with env null when there is none or it could not be read (the password is
    // then typed in the terminal).
    function passwordEnv(entryJson, done, parentWindow) {
        const r = JSON.parse(vaultBackend.passwordEnv(entryJson));
        if (r.state === "env") {
            done(r.env);
        } else if (r.state === "locked") {
            ensureUnlocked(qsTr("This connection uses a saved password."), () => passwordEnv(entryJson, done, parentWindow), () => done(null), parentWindow);
        } else {
            if (r.state === "error")
                message(qsTr("Termigator"), r.warning, parentWindow);
            done(null);
        }
    }

    // Runs a command of the SSH keys window: the command in an embedded terminal tab.
    function run(command, env) {
        if (!shell.openInner)
            return;
        const hasEnv = env && Object.keys(env).length > 0;
        shell.openInner(command.inner, command.title, "embedded", hasEnv ? JSON.stringify(env) : "");
    }

    function copyText(text) {
        clipboard.text = text;
        clipboard.selectAll();
        clipboard.copy();
    }

    function openGenerate(parentWindow) {
        const dlg = lastGenerate = generateComponent.createObject(shell, {
            "host": host,
            "transientParent": parentWindow || shell
        });
        dlg.show();
        return dlg;
    }

    function openChoice(title, label, choices, parentWindow) {
        const dlg = lastChoice = choiceComponent.createObject(shell, {
            "host": host,
            "title": title,
            "label": label,
            "choices": choices,
            "transientParent": parentWindow || shell
        });
        dlg.show();
        return dlg;
    }

    function openMasterPassword() {
        masterDialog = masterComponent.createObject(shell, {
            "host": host,
            "transientParent": shell
        });
        masterDialog.show();
        return masterDialog;
    }

    // Edit the named credentials, then follow renames / user changes / deletes into the entries
    // that use them; saving seals new passwords (the vault).
    function openCredentials() {
        const dlg = credentialsDialog = credentialsComponent.createObject(shell, {
            "host": host,
            "transientParent": shell,
            "creds": JSON.parse(vaultBackend.credentialsJson())
        });
        dlg.accepted.connect(() => {
            vaultBackend.applyCredentials(dlg.checked, JSON.stringify(dlg.renames()));
            shell.controller.persist();
        });
        dlg.show();
        return dlg;
    }

    function openSshKeys() {
        if (sshKeys === null)
            sshKeys = sshKeysComponent.createObject(shell, {
                "host": host,
                "transientParent": shell
            });
        sshKeys.show();
        sshKeys.raise();
        sshKeys.requestActivate();
        return sshKeys;
    }

    Component {
        id: passwordComponent

        PasswordDialog {}
    }
    Component {
        id: choiceComponent

        ChoiceDialog {}
    }
    Component {
        id: generateComponent

        GenerateKeyDialog {}
    }
    Component {
        id: masterComponent

        MasterPasswordDialog {}
    }
    Component {
        id: plainComponent

        PlainPasswordDialog {}
    }
    Component {
        id: credentialsComponent

        CredentialsDialog {}
    }
    Component {
        id: messageComponent

        MessageBoxDialog {}
    }
    Component {
        id: sshKeysComponent

        SshKeysDialog {}
    }

    VaultBackend {
        id: vaultBackend
    }

    // QML's way to the clipboard.
    TextEdit {
        id: clipboard

        visible: false
    }

    Connections {
        target: vaultBackend

        function onUnlockFinished(token, json) {
            host.answer(token, json);
        }

        function onUnlockedChanged() {
            host.updateLockAction();
        }

        function onMasterFinished(token, json) {
            host.answer(token, json);
        }

        function onKeysListed(token, json) {
            host.answer(token, json);
        }
    }

    LockWatch {
        id: watcher

        // Also while the master password is being checked: the answer must not open the vault
        // for whoever wakes the computer.
        watchSleep: host.lockOnSleep && (vaultBackend.unlocked || host.pending > 0)
        idleMinutes: vaultBackend.unlocked ? host.lockIdleMinutes : 0
        onAboutToSleep: host.lockNow()
    }

    // New plain-text passwords were left out of the saved file because the vault is locked: ask,
    // save again; on Cancel say so instead of failing silently.
    Connections {
        target: host.shell.controller

        function onConfigChanged() {
            host.lockOnSleep = vaultBackend.lockOnSleep();
            host.lockIdleMinutes = vaultBackend.lockIdleMinutes();
        }

        function onSealNeeded() {
            if (host.sealing)
                return;
            host.sealing = true;
            host.ensureUnlocked(qsTr("Unlock to save the new password encrypted."), () => {
                host.sealing = false;
                host.shell.controller.persist();
            }, () => {
                host.sealing = false;
                host.message("Termigator", qsTr("The new password was not saved to disk — saved passwords are encrypted and the master password was not entered.\nIt works until you quit; enter the master password on the next save or connect to keep it."), host.shell);
            }, host.shell);
        }
    }

    Component.onCompleted: {
        shell.unlockVault = (retry, cancelled) => ensureUnlocked(qsTr("This connection uses a saved password."), retry, cancelled, shell);
        const a = shell.shellActions;
        a.handle("tools.master_password", openMasterPassword);
        updateLockAction();
        a.handle("tools.credentials", openCredentials);
        a.handle("tools.ssh_keys", openSshKeys);
    }
}
