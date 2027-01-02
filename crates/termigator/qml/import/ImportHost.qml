import QtQuick
import QtQuick.Dialogs
import QtCore
import Termigator

// File → Import / Export. One instance in ShellWindow. It handles file.import.mobaxterm|putty|
// ssh_config|remmina|restore, file.export.ssh_config and file.export.backup; "Open config folder" is the
// shell's. The parsing and merging is ImportBackend (import_qobj.rs): an action returns
// {text, changed, warn}; when the config changed `finish` saves it, which also brings the host list
// back (controller.configChanged), then shows the text in a message box (vault host).
//
// Smoke checks drive the *Path / run* functions directly and read `lastMessage`, `lastSaved`;
// the pickers (`pickers.<name>`) are the file dialogs the actions opened.
Item {
    id: host

    required property var shell
    readonly property alias backend: importBackend
    readonly property var vault: shell.vaultHost
    property string lastMessage: ""
    property string lastSaved: ""
    readonly property alias pickers: pickerSet

    // file: URLs and local paths, right for Windows drive paths too (file:///C:/dir <-> C:/dir).
    function localPath(url) {
        const p = decodeURIComponent(url.toString().replace(/^file:\/\//, ""));
        return /^\/[A-Za-z]:/.test(p) ? p.slice(1) : p;
    }

    function fileUrl(p) {
        const s = /^[A-Za-z]:/.test(p) ? "/" + p.replace(/\\/g, "/") : p;
        return "file://" + s.split("/").map(x => /^[A-Za-z]:$/.test(x) ? x : encodeURIComponent(x)).join("/");
    }

    // Shows an ImportBackend result; saves the config when it changed. Returns the parsed result.
    function finish(json) {
        const res = JSON.parse(json);
        if (res.changed)
            shell.controller.persist();
        lastMessage = res.text;
        vault.message("Termigator", res.text, shell);
        return res;
    }

    // Windows: reading other programs' saved sessions is what endpoint security on managed machines
    // reports as "possible theft of remote session data", so it is said before anything is read
    // (also no count in the question: counting is reading).
    function readNote(programs) {
        return qsTr("Termigator will now read the sessions saved by %1 on this computer (passwords are not imported).\nSecurity software on managed (company) computers may report this as access to remote session data.").arg(programs);
    }

    // Windows: this machine's MobaXterm (Yes), else an exported .ini / .mxtsessions (No).
    function importMoba() {
        if (Qt.platform.os !== "windows") {
            pickerSet.moba.open();
            return;
        }
        vault.ask(qsTr("Import MobaXterm sessions"), readNote("MobaXterm") + "\n\n" + qsTr("(Choose File… picks an exported .ini / .mxtsessions file instead.)"), shell, qsTr("Import"), () => finish(importBackend.importMoba("")), qsTr("Choose File…"), "warning");
        vault.messageWindow.rejected.connect(() => pickerSet.moba.open());
    }

    // SuperPuTTY's Sessions.xml where SuperPuTTY keeps it (Yes), else a file to pick.
    function importSuperPutty() {
        const path = importBackend.superputtyPath();
        if (path === "") {
            pickerSet.superputty.open();
            return;
        }
        vault.ask(qsTr("Import SuperPuTTY sessions"), readNote("SuperPuTTY") + "\n" + path + "\n\n" + qsTr("(Choose File… picks another sessions .xml file.)"), shell, qsTr("Import"), () => finish(importBackend.importPutty(path)), qsTr("Choose File…"), "warning");
        vault.messageWindow.rejected.connect(() => pickerSet.superputty.open());
    }

    // Windows: PuTTY's registry key (Yes), else a .reg / SuperPuTTY .xml (No). Elsewhere the local
    // sessions folder first when it has any.
    function importPutty() {
        if (Qt.platform.os === "windows") {
            vault.ask(qsTr("Import PuTTY sessions"), readNote("PuTTY") + "\n\n" + qsTr("(Choose File… picks a .reg / .xml file instead.)"), shell, qsTr("Import"), () => finish(importBackend.importPutty("")), qsTr("Choose File…"), "warning");
            vault.messageWindow.rejected.connect(() => pickerSet.putty.open());
            return;
        }
        const n = importBackend.puttyLocalCount();
        if (n <= 0) {
            pickerSet.putty.open();
            return;
        }
        vault.ask(qsTr("Import PuTTY sessions"), qsTr("Found %1 SSH session(s) in %2.\nImport them?\n\n(Choose File… picks a .reg / .xml file instead.)").arg(n).arg(importBackend.puttySessionsDir()), shell, qsTr("Import"), () => finish(importBackend.importPutty("")), qsTr("Choose File…"));
        vault.messageWindow.rejected.connect(() => pickerSet.putty.open());
    }

    // ~/.ssh/config when there is one, else a file to pick.
    function importSshConfig() {
        const path = importBackend.sshConfigPath();
        if (path !== "")
            finish(importBackend.importSshConfig(path));
        else
            pickerSet.sshConfig.open();
    }

    function importRemmina() {
        if (importBackend.remminaFound())
            finish(importBackend.importRemmina("[]"));
        else
            pickerSet.remmina.open();
    }

    function exportSshConfig() {
        if (importBackend.sshExportCount() === 0) {
            finish(importBackend.exportSshConfig(""));
            return;
        }
        const target = fileUrl(importBackend.defaultExportPath());
        // Windows takes only the name from currentFile and would open the working directory.
        pickerSet.exportSsh.currentFolder = target.slice(0, target.lastIndexOf("/"));
        pickerSet.exportSsh.currentFile = target;
        pickerSet.exportSsh.open();
    }

    // Unencrypted passwords go into the zip as they are: ask first.
    function backupSettings() {
        const plain = importBackend.plaintextPasswords();
        if (plain === 0) {
            pickerSet.backup.currentFile = fileUrl(importBackend.defaultBackupPath());
            pickerSet.backup.open();
            return;
        }
        vault.ask(qsTr("Back up settings and connections"), qsTr("%1 saved password(s) are stored in plain text and would be in the zip as they are.\nSet a master password first (Tools → Master password…) to have them encrypted.\n\nCreate the backup anyway?").arg(plain), shell, qsTr("Back Up"), () => {
            pickerSet.backup.currentFile = fileUrl(importBackend.defaultBackupPath());
            pickerSet.backup.open();
        });
    }

    // The zip holds what is on screen now: save first.
    function writeBackup(path) {
        shell.controller.persist();
        const res = JSON.parse(importBackend.backup(path));
        lastMessage = res.text;
        if (res.warn)
            vault.message("Termigator", res.text, shell);
        else {
            lastSaved = path;
            shell.notify(res.text);
        }
        return res;
    }

    // Restore: the zip, a confirmation, then the files and a restart (the open tabs come back).
    property bool restartAfterRestore: true

    function restoreSettings() {
        pickerSet.restore.open();
    }

    function askRestore(path) {
        vault.ask(qsTr("Restore settings and connections"), qsTr("Replace the current settings and connections with the ones in\n%1?\n\nThe current files are kept as *.before-restore in the config folder. Termigator restarts to load them.").arg(path), shell, qsTr("Restore"), () => restoreFrom(path));
    }

    function restoreFrom(path) {
        const res = JSON.parse(importBackend.restore(path));
        lastMessage = res.text;
        // The backend dropped the key already; this brings the window along.
        if (res.restored)
            vault.lockNow();
        if (!res.changed)
            vault.message("Termigator", res.text, shell);
        else if (restartAfterRestore)
            shell.restart();
        else
            shell.notify(res.text);
        return res;
    }

    ImportBackend {
        id: importBackend
    }

    QtObject {
        id: pickerSet

        readonly property FileDialog moba: FileDialog {
            title: qsTr("Import MobaXterm sessions")
            currentFolder: StandardPaths.writableLocation(StandardPaths.HomeLocation)
            nameFilters: [qsTr("MobaXterm config (*.ini *.mxtsessions)"), qsTr("All files (*)")]
            onAccepted: host.finish(importBackend.importMoba(host.localPath(selectedFile)))
        }
        readonly property FileDialog putty: FileDialog {
            title: qsTr("Import PuTTY sessions")
            currentFolder: StandardPaths.writableLocation(StandardPaths.HomeLocation)
            nameFilters: [qsTr("PuTTY exports (*.reg *.xml)"), qsTr("All files (*)")]
            onAccepted: host.finish(importBackend.importPutty(host.localPath(selectedFile)))
        }
        readonly property FileDialog superputty: FileDialog {
            title: qsTr("Import SuperPuTTY sessions")
            currentFolder: StandardPaths.writableLocation(StandardPaths.DocumentsLocation)
            nameFilters: [qsTr("SuperPuTTY sessions (*.xml)"), qsTr("All files (*)")]
            onAccepted: host.finish(importBackend.importPutty(host.localPath(selectedFile)))
        }
        readonly property FileDialog sshConfig: FileDialog {
            title: qsTr("Import OpenSSH client config")
            currentFolder: StandardPaths.writableLocation(StandardPaths.HomeLocation)
            onAccepted: host.finish(importBackend.importSshConfig(host.localPath(selectedFile)))
        }
        readonly property FileDialog remmina: FileDialog {
            title: qsTr("Import Remmina profiles")
            fileMode: FileDialog.OpenFiles
            currentFolder: StandardPaths.writableLocation(StandardPaths.HomeLocation)
            nameFilters: [qsTr("Remmina profiles (*.remmina)"), qsTr("All files (*)")]
            onAccepted: host.finish(importBackend.importRemmina(JSON.stringify(selectedFiles.map(u => host.localPath(u)))))
        }
        readonly property FileDialog exportSsh: FileDialog {
            title: qsTr("Export SSH hosts")
            fileMode: FileDialog.SaveFile
            nameFilters: [qsTr("ssh config (*.conf)"), qsTr("All files (*)")]
            onAccepted: host.finish(importBackend.exportSshConfig(host.localPath(selectedFile)))
        }
        readonly property FileDialog restore: FileDialog {
            title: qsTr("Restore settings and connections")
            currentFolder: StandardPaths.writableLocation(StandardPaths.HomeLocation)
            nameFilters: [qsTr("Zip (*.zip)"), qsTr("All files (*)")]
            onAccepted: host.askRestore(host.localPath(selectedFile))
        }
        readonly property FileDialog backup: FileDialog {
            title: qsTr("Back up settings and connections")
            fileMode: FileDialog.SaveFile
            nameFilters: [qsTr("Zip (*.zip)")]
            defaultSuffix: "zip"
            onAccepted: host.writeBackup(host.localPath(selectedFile))
        }
    }

    Component.onCompleted: {
        const a = shell.shellActions;
        a.handle("file.import.mobaxterm", () => importMoba());
        a.handle("file.import.putty", () => importPutty());
        a.handle("file.import.superputty", () => importSuperPutty());
        a.handle("file.import.ssh_config", () => importSshConfig());
        a.handle("file.import.remmina", () => importRemmina());
        // Remmina is a Linux program: nothing of it to import on Windows.
        if (Qt.platform.os === "windows") {
            const remmina = a.actions["file.import.remmina"];
            remmina.enabled = false;
            remmina.text = remmina.text + " " + qsTr("(Linux only)");
        }
        a.handle("file.export.ssh_config", () => exportSshConfig());
        a.handle("file.export.backup", () => backupSettings());
        a.handle("file.import.restore", () => restoreSettings());
    }
}
