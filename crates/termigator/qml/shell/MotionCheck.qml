pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import Termigator.Look
import Termigator.Terminal.Probe
import "keys.js" as KeyNames

// Drive the toolbar, the real splitter handle and tab changes with desktop motion enabled.
Item {
    id: check

    required property var shell
    readonly property var area: shell.panesArea
    readonly property var split: shell.contentArea
    readonly property var panel: shell.side
    readonly property bool panelRight: shell.sidebarRight
    readonly property var terms: split.itemAt(panelRight ? 0 : 1)
    readonly property var slot: split.itemAt(panelRight ? 1 : 0)
    property var button
    property var terminalTab
    property var term
    property var commander
    property real panelWidth
    property int dockedColumns
    property int wideColumns
    property var columnChanges: []
    property int step: 0
    property int waited: 0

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

    function expect(ok, message) {
        if (!ok)
            throw new Error(message);
    }

    function buttonState(shown, shortcut) {
        const tip = (shown ? "Hide side panel" : "Show side panel") + " (" + KeyNames.text(shortcut) + ")";
        const icon = Look.ownIcon(panelRight ? "tg-panel-right" : "tg-panel-left");
        expect(button.checked === shown && button.action.checked === shown && shell.sidebarVisible === shown, "logical / checked state");
        expect(button.icon.name === icon && button.QQC2.ToolTip.text === tip, "button icon or tooltip: " + button.icon.name + " / " + button.QQC2.ToolTip.text);
        if (Look.styled) {
            expect(Qt.colorEqual(button.icon.color, shown ? Look.readableAccent(Look.accent, Look.bar) : Look.text), "icon ink: " + button.icon.color);
            expect(button.background.color.a === 0, "checked button has a fill");
        }
    }

    function near(a, b) { return Math.abs(a - b) < 1; }

    // The grid snapshot can lag behind the item after resizing the splitter.
    function gridSettled() {
        return term.columns > 0 && term.columns === Math.floor(term.width / term.cellWidth);
    }

    function interior() {
        if (shell.reveal <= 0.1 || shell.reveal >= 0.98)
            return false;
        // The split view lays itself out just before a frame is drawn; a tick can come first.
        if (!slot.visible && !near(terms.width, split.width))
            return false;
        const edge = panelRight ? split.width - panel.x : panel.x + panel.width;
        const x = terms.mapToItem(split, 0, 0).x;
        expect(!slot.visible && panel.visible && near(panel.width, panelWidth), "slot or moving panel width");
        expect(edge > 0 && edge < panelWidth, "panel not partly on screen");
        expect(near(x, panelRight ? 0 : edge) && near(terms.width, split.width), "gap or content resize during slide");
        return true;
    }

    function resting(shown) {
        if (shell.reveal !== (shown ? 1 : 0))
            return false;
        expect(slot.visible === shown && panel.visible === shown && near(panel.width, panelWidth), "settled panel or slot");
        if (shown) {
            expect(near(panel.x, slot.x), "panel does not cover its slot");
            const x = terms.mapToItem(split, 0, 0).x;
            const grip = panelRight ? panel.x - (x + terms.width) : x - panel.width;
            expect(near(grip, 8), "gap at the splitter: " + grip);
        }
        return true;
    }

    readonly property var steps: [
        () => {
            if (!area || !shell.openCommanderTab)
                return false;
            expect(Look.motion === 1 && shell.reveal === 1 && panel.visible, "startup panel was animated");
            button = find("tb_view.sidebar", shell.header);
            expect(button && button.visible, "missing toolbar button");
            buttonState(true, "Ctrl+Shift+B");
            area.newLocalShell("");
            terminalTab = area.activeTab;
            term = area.activeView.term;
        },
        // Drag the actual handle on each side before toggling; the overlay must follow the slot.
        () => {
            if (!gridSettled() || !term.activeFocus)
                return false;
            dockedColumns = term.columns;
            panelWidth = panel.width + 32;
            const p = split.mapToItem(null, panelRight ? panel.x - 4 : panel.width + 4, split.height / 2);
            Probe.drag(shell, p.x, p.y, p.x + (panelRight ? -32 : 32), p.y, Qt.LeftButton, 0);
        },
        () => {
            if (!near(panel.width, panelWidth) || !gridSettled() || term.columns >= dockedColumns || !resting(true))
                return false;
            dockedColumns = term.columns;
            columnChanges = [];
            const search = find("hostsPanel", panel).search;
            search.forceActiveFocus();
            expect(search.activeFocus, "could not focus the side panel");
            button.click();
            buttonState(false, "Ctrl+Shift+B");
            expect(term.activeFocus, "focus did not return to the terminal immediately");
        },
        () => {
            // The slot has already released its width; the Ghostty snapshot follows on its next frame.
            if (!interior() || term.columns === dockedColumns)
                return false;
            expect(term.columns > dockedColumns && columnChanges.length === 1, "hide did not resize once at the start: " + columnChanges);
            wideColumns = term.columns;
        },
        () => {
            if (!resting(false))
                return false;
            expect(term.columns === wideColumns && columnChanges.length === 1, "extra resize after hide: " + columnChanges);
            shell.shortcuts = Object.assign({}, shell.shortcuts, {
                keys: Object.assign({}, shell.shortcuts.keys, {"view.sidebar": ["Ctrl+Alt+B"]})
            });
            buttonState(false, "Ctrl+Alt+B");
            columnChanges = [];
            button.click();
            buttonState(true, "Ctrl+Alt+B");
        },
        () => {
            if (!interior())
                return false;
            expect(term.columns === wideColumns && columnChanges.length === 0, "resized during show: " + columnChanges);
        },
        () => {
            if (term.columns !== dockedColumns || !resting(true))
                return false;
            expect(columnChanges.length === 1, "show did not resize exactly once: " + columnChanges);
            commander = shell.openCommanderTab();
            expect(area.activeTab === commander && !shell.sidebarVisible, "Commander did not take its own state");
        },
        () => interior(),
        () => {
            if (!resting(false))
                return false;
            buttonState(false, "Ctrl+Alt+B");
            area.gotoTab(1);
            expect(area.activeTab === terminalTab && shell.sidebarVisible, "return to the terminal did not restore its state");
        },
        () => {
            if (!interior())
                return false;
            const x = panel.x;
            button.click();
            buttonState(false, "Ctrl+Alt+B");
            expect(near(panel.x, x), "reversing the slide snapped the panel");
        },
        () => {
            if (!resting(false) || term.columns !== wideColumns)
                return false;
            columnChanges = [];
            button.click();
        },
        () => {
            if (term.columns !== dockedColumns || !resting(true))
                return false;
            expect(columnChanges.length === 1, "resize after reversal: " + columnChanges);
            area.gotoTab(2);
            expect(area.activeTab === commander && !shell.sidebarVisible, "Commander lost its state");
        },
        () => interior(),
        () => {
            if (!resting(false))
                return false;
            area.gotoTab(1);
            buttonState(true, "Ctrl+Alt+B");
        },
        () => interior(),
        () => {
            if (term.columns !== dockedColumns || !resting(true))
                return false;
            // Settings > Appearance > Animations, without a restart.
            shell.controller.setWindowBool("animations", false);
            expect(shell.controller.persist() && Look.motion === 0, "the setting did not stop the motion: " + Look.motion);
            button.click();
            expect(shell.reveal === 0 && !panel.visible && !slot.visible, "the panel moved with animations off");
            shell.controller.setWindowBool("animations", true);
            expect(shell.controller.persist() && Look.motion === 1, "the setting did not bring the motion back");
            button.click();
        },
        () => interior(),
        () => {
            if (term.columns !== dockedColumns || !resting(true))
                return false;
            console.log("side panel motion checked");
            Qt.exit(0);
        }
    ]

    Connections {
        target: check.term ?? null

        function onColumnsChanged() {
            check.columnChanges.push(check.term.columns);
        }
    }

    Timer {
        interval: 16
        repeat: true
        running: true
        onTriggered: {
            try {
                if (check.steps[check.step]() !== false) {
                    check.step++;
                    check.waited = 0;
                } else {
                    check.expect(++check.waited < 250, "timed out at reveal " + check.shell.reveal);
                }
            } catch (e) {
                console.error("motion check step " + check.step + ": " + e);
                Qt.exit(1);
            }
        }
    }
}
