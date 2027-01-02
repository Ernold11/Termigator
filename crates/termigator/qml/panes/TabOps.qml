import QtQuick
import QtQuick.Window

// Creating, closing, moving and detaching terminal tabs. PanesArea keeps the state and forwards
// its tab functions here; every change goes through `area.controller` and `area.sync()`.
Item {
    id: ops

    required property var area

    visible: false

    function newTab(id, props) {
        return area.tabComponent.createObject(area, Object.assign({
            "tabId": id,
            "controller": area.shell.controller,
            "text": area.shortTitle(props.title || "")
        }, props));
    }

    function makeTab(id, props) {
        const tab = newTab(id, props);
        area.tabList = area.tabList.concat([tab]);
        return tab;
    }

    function addTab(props, where, at) {
        where = where || {};
        let pos = at === undefined ? -1 : at;
        let id = 0;
        if (where.window !== undefined && area.windows[where.window])
            id = area.controller.addWindowTab(where.window, pos);
        if (id === 0) {
            // A new split need not have a view yet; a pane gone by now means the active one.
            if (where.pane !== undefined)
                id = area.controller.addTab(where.pane, pos);
            if (id === 0)
                id = area.controller.addTab(area.activePane, -1);
        }
        const tab = makeTab(id, props);
        area.sync();
        area.viewOf(tab).focusCurrent();
        return tab;
    }

    // ---- a container's log in its own window (LogWindow.qml)

    function openLog(props) {
        const v = area.paneViews[area.activePane];
        const w = area.logWindowComponent.createObject(area, {
            "area": area,
            "width": Math.min(900, Math.max(480, v.width)),
            "height": Math.min(500, Math.max(320, v.height))
        });
        area.logWindows = area.logWindows.concat([w]);
        w.follow(newTab(0, props));
        w.showNormal();
        reveal(w.tab);
    }

    // For good: ends the session.
    function closeLog(w) {
        area.logWindows = area.logWindows.filter(x => x !== w);
        w.hide();
        endLog(w.tab);
        w.destroy();
    }

    function endLog(tab) {
        tab.closingByUser = true;
        tab.closing();
        tab.destroy(); // after its view, like finishClose
    }

    // The same tab object, now one of the active pane's: its session goes on.
    function logToTab(w) {
        const tab = w.tab;
        area.syncSizes();
        area.logWindows = area.logWindows.filter(x => x !== w);
        tab.tabId = area.controller.addTab(area.activePane, -1);
        area.tabList = area.tabList.concat([tab]);
        area.sync();
        w.hide();
        w.destroy();
        reveal(tab);
    }

    // Brings a tab to the front, with its window.
    function reveal(tab) {
        const view = area.viewOf(tab);
        const w = area.logWindowOf(tab) ?? (view.windowId > 0 ? area.windows[view.windowId] : area.shell);
        if (w.visibility === Window.Minimized)
            w.showNormal();
        w.raise();
        w.requestActivate();
        if (!view)
            return w.view.forceActiveFocus();
        if (view.windowId === 0)
            setActive(view.paneId);
        select(view, view.tabIds.indexOf(tab.tabId));
    }

    function isOpen(tab) {
        return area.tabList.indexOf(tab) >= 0 || area.logWindowOf(tab) !== null;
    }

    function select(view, index) {
        if (view.windowId > 0)
            area.controller.setWindowCurrent(view.windowId, index);
        else
            area.controller.setCurrent(view.paneId, index);
        area.sync();
        view.focusCurrent();
    }

    function setActive(pane) {
        if (pane === area.activePane || !area.paneViews[pane])
            return;
        area.controller.setActive(pane);
        area.sync();
    }

    function closeTab(tab, keepPane, sure) {
        const log = area.logWindowOf(tab);
        if (log)
            return closeLog(log);
        if (!tab || area.tabList.indexOf(tab) < 0)
            return;
        let q = tab.closeQuestion ? tab.closeQuestion() : "";
        if (!sure) {
            const sessionQuestion = area.controller.closeTabQuestion(tab.working, tab.embedded && !q, tab.title, tab.environment);
            if (sessionQuestion !== "" && sessionQuestion !== q)
                q = [q, sessionQuestion].filter(s => s !== "").join("\n\n");
        }
        if (q)
            area.ask(q, qsTr("Close Tab"), () => finishClose(tab, keepPane));
        else
            finishClose(tab, keepPane);
    }

    function finishClose(tab, keepPane) {
        if (area.tabList.indexOf(tab) < 0)
            return;
        // The keyboard was in the closing tab's pane / window (or nowhere): the tab shown there
        // next takes it. Focus elsewhere (another pane, the host list) stays where it is.
        const l = area.tabLoc[tab.tabId];
        const pv = area.viewOf(tab);
        const w = pv ? pv.Window.window : null;
        const refocus = pv !== null && (pv.activeFocus || w === null || w.activeFocusItem === null);
        tab.closingByUser = true;
        tab.closing();
        area.syncSizes();
        area.controller.removeTab(tab.tabId, !!keepPane);
        area.tabList = area.tabList.filter(t => t !== tab);
        area.sync();
        tab.destroy(); // after its views (destroyed in sync)
        if (!refocus)
            return;
        if (l.window !== undefined && area.windows[l.window])
            area.windows[l.window].view.focusCurrent();
        else if (l.pane !== undefined && area.paneViews[l.pane])
            area.paneViews[l.pane].focusCurrent();
        else if (l.window === undefined && area.paneViews[area.activePane])
            area.paneViews[area.activePane].focusCurrent();
    }

    function closePane(sure) {
        const closing = area.paneViews[area.activePane].tabIds.map(area.tabById).filter(t => t);
        const live = closing.filter(t => t.embedded && t.working).length;
        // One chord must not end running sessions unasked (window.confirm_close_tab), nor drop
        // what a tab of its own says it would lose (transfers, edits still watched).
        if (!sure) {
            const q = closing.filter(t => !(t.embedded && t.live)).map(t => t.closeQuestion ? t.closeQuestion() : "")
                .concat(area.controller.closePaneQuestion(live, area.runningLabels(closing))).filter(s => s !== "").join("\n\n");
            if (q !== "") {
                area.ask(q, qsTr("Close Pane"), () => closePane(true));
                return;
            }
        }
        for (const t of closing) {
            t.closingByUser = true;
            t.closing();
        }
        area.syncSizes();
        area.controller.closePane(area.activePane);
        area.tabList = area.tabList.filter(t => closing.indexOf(t) < 0);
        area.sync();
        closing.forEach(t => t.destroy());
    }

    // `dock`: "left", "right", "top" or "bottom" (a new pane on that side).
    function split(dock) {
        const v = area.paneViews[area.activePane];
        area.syncSizes();
        const horizontal = dock === "left" || dock === "right";
        area.controller.split(dock, Math.round(horizontal ? v.width : v.height));
        area.sync();
        area.paneViews[area.activePane].focusCurrent();
    }

    function focusPaneToward(dock) {
        area.syncSizes();
        const pane = area.controller.neighbour(dock);
        if (pane < 0)
            return;
        area.setActive(pane);
        area.paneViews[pane].focusCurrent();
    }

    // Ctrl+Shift+arrows: the current tab into the neighbour on that side, else a split there.
    function moveTabToward(dock) {
        const v = area.paneViews[area.activePane];
        if (!v || v.current < 0)
            return;
        area.syncSizes();
        const horizontal = dock === "left" || dock === "right";
        if (!area.controller.moveTabToward(dock, Math.round(horizontal ? v.width : v.height)))
            return;
        area.sync();
        const tab = area.activeTab;
        if (tab)
            area.viewOf(tab).focusCurrent();
    }

    function cycleTab(step) {
        const v = area.paneViews[area.activePane];
        const i = area.controller.cycleIndex(v.current, v.tabIds.length, step);
        if (i < 0)
            return;
        area.controller.setCurrent(area.activePane, i);
        area.sync();
        v.focusCurrent();
    }

    // Alt+1..8 = that tab, Alt+9 = the last one.
    function gotoTab(n) {
        const v = area.paneViews[area.activePane];
        const i = area.controller.gotoIndex(n, v.tabIds.length);
        if (i < 0)
            return;
        area.controller.setCurrent(area.activePane, i);
        area.sync();
        v.focusCurrent();
    }

    function renameTab(tab) {
        area.viewOf(tab).rename(tab);
    }

    function applyRename(tab, text) {
        const t = text.trim();
        if (t !== "" && area.tabList.indexOf(tab) >= 0) {
            tab.text = t;
            tab.title = t; // restart / duplicate rebuild the tab from it
        }
    }

    function duplicateTab(tab) {
        const refusal = area.controller.duplicateRefusal(!!tab && tab.embedded, !!tab && tab.inner.trim() === "");
        if (refusal !== "") {
            area.message(refusal);
            return null;
        }
        const login = loginOf(tab, () => duplicateTab(tab));
        if (!login)
            return null;
        const l = area.tabLoc[tab.tabId] ?? {}; // none: a log in its own window
        return addTab(Object.assign(copyOf(tab), login), l.window !== undefined ? {
            "window": l.window
        } : {
            "pane": l.pane
        });
    }

    // What starts `tab`'s session again: {inner, extraEnv}, or {stop, locked}. A connection's
    // password is read again from its entry (the tab does not keep it, TabSession.begin).
    function readLogin(tab) {
        if (tab.loginLost)
            return {
                "stop": qsTr("Start this operation again: its password was locked."),
                "locked": false
            };
        if (!tab.conn)
            return {
                "inner": tab.inner,
                "extraEnv": tab.extraEnv
            };
        const p = typeof tab.sshUser === "string" ? area.controller.tabLoginAs(JSON.stringify(tab.conn), tab.sshUser, area.screenSize(), area.paneSize()) : area.controller.tabLogin(JSON.stringify(tab.conn), area.screenSize(), area.paneSize());
        return p.stop !== undefined ? p : {
            "inner": p.inner || tab.inner,
            "extraEnv": Object.keys(p.env).length > 0 ? p.env : null
        };
    }

    // readLogin for the user's own command. null = not now: the reason was shown, or the master
    // password is asked for first and `again` runs after it.
    function loginOf(tab, again) {
        const p = readLogin(tab);
        if (p.stop === undefined)
            return p;
        if (p.locked && area.unlockVault)
            area.unlockVault(() => {
                if (isOpen(tab))
                    again();
            });
        else
            area.message(p.stop);
        return null;
    }

    function copyOf(tab) {
        return {
            "title": tab.title || "Session",
            "cwd": tab.cwd,
            "conn": tab.conn,
            "workload": tab.workload,
            "sshUser": tab.sshUser,
            "content": tab.content,
            "zoom": tab.zoom
        };
    }

    // Session → Reconnect, tab menu → Reconnect (reconnect an embedded tab).
    function reconnectTab(tab, sure) {
        const refusal = area.controller.reconnectRefusal(!!tab && tab.embedded);
        if (refusal !== "") {
            area.message(refusal);
            return null;
        }
        // Reconnecting ends the running session first.
        if (!sure) {
            const q = area.controller.reconnectQuestion(tab.working, tab.title, tab.environment);
            if (q !== "") {
                area.ask(q, qsTr("Reconnect"), () => reconnectTab(tab, true));
                return null;
            }
        }
        return reopen(tab, false);
    }

    // `login`: readLogin's answer when the caller has it (TabSession.replace).
    function restartTab(tab, login) {
        return tab && isOpen(tab) ? reopen(tab, true, login) : null;
    }

    function reopen(tab, keepPane, known) {
        if (tab.inner.trim() === "")
            return null;
        const login = known || loginOf(tab, () => reopen(tab, keepPane));
        if (!login)
            return null;
        const props = Object.assign(copyOf(tab), login);
        const w = area.logWindowOf(tab);
        if (w) {
            const next = newTab(0, props);
            w.follow(next);
            endLog(tab);
            area.tabReopened(tab, next);
            return next;
        }
        const l = area.tabLoc[tab.tabId];
        finishClose(tab, keepPane);
        const fresh = addTab(props, l.window !== undefined ? {
            "window": l.window
        } : {
            "pane": l.pane
        }, l.index);
        area.tabReopened(tab, fresh);
        return fresh;
    }

    // Windows: a remote desktop in a tab (the RDP control, RdpSession) stays in the main window — moved
    // into another top-level it keeps its old frame, refuses display updates and shows a corner of
    // the desktop (BACKLOG R12, to be fixed for 0.7.0).
    function canDetach(tab) {
        return !(tab && tab.session && typeof tab.session.setShown === "function");
    }

    function detachTab(tab) {
        const v = area.viewOf(tab);
        if (!v || !canDetach(tab))
            return;
        area.pendingWindowSize = Qt.size(Math.max(480, v.width), Math.max(320, v.height));
        area.syncSizes();
        area.controller.detachTab(tab.tabId);
        area.sync();
        area.viewOf(tab).focusCurrent();
    }

    function attachTab(tab) {
        if (!tab)
            return;
        area.controller.attachTab(tab.tabId);
        area.sync();
        area.shell.raise();
        area.shell.requestActivate();
        area.viewOf(tab).focusCurrent();
    }

    function closeWindow(id) {
        const w = area.windows[id];
        const closing = w.view.tabIds.map(area.tabById).filter(t => t);
        const live = closing.filter(t => t.embedded && t.working).length;
        const q = area.controller.closeWindowQuestion(live, area.runningLabels(closing));
        if (q !== "") {
            w.closeBox.text = q;
            w.closeBox.open();
            return;
        }
        closeWindowTabs(id);
    }

    function closeWindowTabs(id) {
        const w = area.windows[id];
        if (w)
            w.view.tabIds.map(area.tabById).forEach(t => closeTab(t, false, true));
    }
}
