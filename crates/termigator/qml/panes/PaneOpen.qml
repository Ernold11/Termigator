import QtQuick

// Opening sessions in tabs (embedded) or the external terminal, quick connect and the shell's
// local-shell hooks. PanesArea forwards its opening functions here.
Item {
    id: paneOpen

    required property var area

    visible: false

    // `error` is shown instead; embedded → a tab with `props` (conn…), else
    // the external terminal.
    function openTab(inner, title, mode, env, error, props) {
        if (error) {
            area.message(error);
            return;
        }
        if (inner.trim() === "") {
            area.message(qsTr("No command for this entry."));
            return;
        }
        const hasEnv = env && Object.keys(env).length > 0;
        if (area.controller.isExternal(mode || "")) {
            const err = area.controller.spawnExternal(inner, hasEnv ? JSON.stringify(env) : "");
            if (err !== "")
                area.message(err);
            return;
        }
        area.addTab(Object.assign({
            "title": title,
            "inner": inner.trim(),
            "extraEnv": hasEnv ? env : null
        }, props));
    }

    function openInner(inner, title, mode, extraEnvJson) {
        openTab(inner, title, mode, extraEnvJson ? JSON.parse(extraEnvJson) : null, "", {});
    }

    // "WxH" in device pixels of the display this window is on, and of the active pane's tab
    // area: the start size of an RDP session (launch.rdp_resolution `screen` / `pane`).
    function screenSize() {
        const ratio = Screen.devicePixelRatio || 1;
        return Screen.width > 0 ? Math.round(Screen.width * ratio) + "x" + Math.round(Screen.height * ratio) : "";
    }

    function paneSize() {
        const pv = area.paneViews[area.activePane];
        const s = pv ? pv.contentSize() : Qt.size(0, 0);
        const ratio = Screen.devicePixelRatio || 1;
        return s.width > 0 && s.height > 0 ? Math.round(s.width * ratio) + "x" + Math.round(s.height * ratio) : "";
    }

    // A saved connection or favorite (open at an index).
    function openConnection(entryJson) {
        const p = area.controller.connectionPlan(entryJson, screenSize(), paneSize());
        if (p.files) {
            if (area.shell.openFilesTab)
                area.shell.openFilesTab(entryJson);
            return;
        }
        if (p.locked && area.unlockVault) {
            area.unlockVault(() => openConnection(entryJson));
            return;
        }
        if (p.stop !== undefined) {
            area.message(p.stop);
            return;
        }
        if (p.rdp) {
            area.shell.controller.persist(); // the plan put it first in Recent
            area.rdpHost.openTab(p, entryJson);
            return;
        }
        if (p.inner === undefined)
            return; // not an entry
        if (p.recent)
            area.shell.controller.persist();
        if (p.notice)
            area.message(p.notice);
        openTab(p.inner, p.title, p.mode, p.env, p.error, {
            "conn": p.conn ? JSON.parse(entryJson) : null,
            "detectDistro": p.distro,
            "sshUser": p.sshUser !== undefined ? p.sshUser : null
        });
    }

    // The toolbar's quick connect (quick connect): "" once a tab opened, else the error.
    function quickConnect(text) {
        const p = area.controller.quickPlan(text);
        if (p.entry) {
            area.shell.controller.persist(); // the plan put the name first in the history
            openConnection(JSON.stringify(p.entry));
            return "";
        }
        if (p.error)
            return p.error;
        openTab(p.inner, p.title, p.mode, null, "", {
            "conn": p.conn
        });
        area.shell.controller.persist();
        return "";
    }

    function newLocalShell(shellPath) {
        const s = area.controller.localShell(shellPath || "");
        openInner(s.inner, s.title, s.mode, "");
    }

    // A local shell starting in `cwd` ("" = home).
    function newLocalShellAt(shellPath, cwd) {
        const s = area.controller.localShell(shellPath || "");
        openTab(s.inner, s.title, s.mode, null, "", {
            "cwd": cwd || ""
        });
    }

    // Ctrl+Shift+T in a detached window — the default shell, embedded, in that window.
    function newShellIn(windowId) {
        const s = area.controller.localShell("");
        area.addTab({
            "title": s.title,
            "inner": s.inner
        }, {
            "window": windowId
        });
    }
}
