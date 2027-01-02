import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
// qmllint disable import
import Termigator
import Termigator.Look
import Termigator.Terminal

// A terminal tab's view: the terminal over the tab's
// session, the find bar, the "Session stopped" overlay, the context menu and the key handling that
// belongs to the pane (zoom, the overlay's R / Enter / S, the clipboard keys in a window that has
// no window shortcuts of its own). Views are disposable (termigator-term-bridge): PanesArea makes a
// new one wherever the tab is shown and destroys the old; the session is `tab.session`.
FocusScope {
    id: view

    required property var tab
    property var host: null
    // In a log's window: no resource footer, and the window tells itself how the log ended.
    property bool plain: false
    readonly property var session: tab.session
    property var term: null
    readonly property alias findBar: findBar
    readonly property alias menu: menu
    readonly property alias pasteDialog: pasteDialog
    // Opens an allowed link; the smoke check replaces it (no xdg-open).
    property var openExternally: url => Qt.openUrlExternally(url)
    // The user looks at it: the tab is current in its pane / window and the window is active.
    readonly property bool seen: visible && Window.window !== null && Window.window.active
    readonly property var area: host ? host.panes : null
    // The footer's own FilesCore (this tab's host, or this computer for a local shell).
    property var resourceConn: null
    property string resourceLocalDir: "-"
    readonly property var footerCore: session && !session.finished ? resourceCore : null

    function configureResourceCore() {
        if (!view.session)
            return;
        const conn = view.tab.conn;
        if (conn !== null && typeof conn === "object") {
            // `tab.conn` re-serializes to a fresh object on every read, so compare the JSON
            // value, not the object identity — otherwise we re-target (and blank the footer)
            // on every 5 s refresh.
            const json = JSON.stringify(conn);
            if (view.resourceConn !== json) {
                view.resourceConn = json;
                if (resourceHelper.isSsh(json))
                    resourceCore.setTarget(json, view.tab.text || "");
                else
                    resourceCore.setTarget("", ""); // not SSH: no data, the footer shows "—"
            }
        } else {
            const dir = view.session.localCwd();
            if (view.resourceLocalDir !== dir || view.resourceConn !== null) {
                view.resourceConn = null;
                view.resourceLocalDir = dir;
                resourceCore.setLocalTarget(dir, qsTr("This computer"));
            }
        }
    }

    function copy() {
        if (term)
            term.copyClipboard();
    }

    function paste() {
        if (term)
            term.pasteClipboard();
    }

    function pasteSelection() {
        if (term)
            term.pasteSelection();
    }

    // The zoom belongs to the tab (tab.zoom), not to this view: the view is made anew on every move.
    function zoomIn() {
        if (session)
            session.zoomIn();
    }

    function zoomOut() {
        if (session)
            session.zoomOut();
    }

    function resetZoom() {
        if (session)
            session.resetZoom();
    }

    // The draggable scroll indicator: moves the scrollback to `value` (bounded). The wheel and
    // the keys still reach the terminal itself; this is only for the thumb's MouseArea.
    function scrollToValue(value) {
        if (!term)
            return;
        const min = term.scrollbarMinimum;
        const max = term.scrollbarMaximum;
        term.setScrollbarValue(Math.max(min, Math.min(max, Math.round(value))));
    }

    function toggleFind() {
        findBar.toggle();
    }

    // Not while the paste question is open: Enter must stay its answer.
    function focusTerminal() {
        if (term && !pasteDialog.visible)
            term.forceActiveFocus();
    }

    // A session dying in another pane must not steal the keys being typed (the next "r" or
    // Enter would restart or close it): take the focus only if it was here, or nowhere and this
    // is the tab in use. An inactive window has no focus item, whichever tab the keys return to.
    function takeFocusIfHere() {
        const w = Window.window;
        const inUse = visible && (!area || w !== area.shell || area.activeView === view);
        if (term && (w === null || view.activeFocus || (w.activeFocusItem === null && inUse)))
            term.forceActiveFocus();
    }

    // A pasted script would run line by line — ask first (Konsole's own question).
    function confirmPaste(text, appendReturn) {
        pasteDialog.text = text;
        pasteDialog.appendReturn = appendReturn;
        pasteDialog.unanswered = true;
        pasteDialog.open();
    }

    // Only ordinary schemes: terminal output is untrusted, and a custom handler must not be
    // reachable by printing text and getting a Ctrl+click.
    function openLink(url) {
        const m = /^([A-Za-z][A-Za-z0-9+.-]*):/.exec(url);
        if (m && ["http", "https", "ftp", "mailto", "file"].indexOf(m[1].toLowerCase()) >= 0)
            openExternally(url);
    }

    // "Alt+B" / "Shift+Alt+B" for Alt with a letter or digit, "" for any other key. Not Ctrl+Alt:
    // that is AltGr on Windows; nor Shift with a digit: some layouts (AZERTY) type Alt+1 that way, and
    // Qt matches it.
    function altLetter(event) {
        const shift = (event.modifiers & Qt.ShiftModifier) !== 0;
        const c = event.key < 0x10000 ? String.fromCharCode(event.key) : "";
        const letterOrDigit = (!shift && /\d/.test(c)) || c.toLowerCase() !== c.toUpperCase();
        const altOnly = (event.modifiers & ~(Qt.ShiftModifier | Qt.KeypadModifier)) === Qt.AltModifier;
        return altOnly && letterOrDigit ? (shift ? "Shift+Alt+" : "Alt+") + c : "";
    }

    // The window's action bound to that key, "" for none.
    function altAction(key) {
        const s = host.shell.shortcuts;
        return (Window.window === host.shell ? s.altLetters : s.detachedAltLetters)[key] || "";
    }

    // KDE's style gives every button with a text an Alt+letter of its own, which would win over the
    // shell's Alt+B / F / D and make an action's key ambiguous (neither runs). So the terminal takes
    // them all, except the letters of a menu bar that shows, and handleKey runs the actions.
    function claimAltLetter(event) {
        const key = altLetter(event);
        const shell = host.shell;
        const menus = Window.window === shell && shell.menuBar.visible ? shell.shellActions.table.menus : [];
        const opensMenu = menus.some(title => title.toUpperCase().includes("&" + key.slice(-1)));
        event.accepted = key !== "" && (altAction(key) !== "" || !opensMenu);
    }

    function handleKey(event) {
        const m = event.modifiers;
        const ctrl = (m & Qt.ControlModifier) !== 0;
        const alt = (m & Qt.AltModifier) !== 0;
        const meta = (m & Qt.MetaModifier) !== 0;
        const shift = (m & Qt.ShiftModifier) !== 0;
        // The "Session stopped" keys on a dead session: R restarts, Enter exits the tab,
        // S saves the output. Only this terminal takes them — the find bar's field is another item.
        if (!plain && session && session.overlayActive && session.finished && !ctrl && !alt && !meta) {
            let key = "";
            if (event.key === Qt.Key_R)
                key = "r";
            else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                key = "enter";
            else if (event.key === Qt.Key_S)
                key = "s";
            if (key !== "") {
                session.core.overlayKey(key, false);
                event.accepted = true;
                return;
            }
        }
        const action = altAction(altLetter(event));
        if (action !== "") {
            Window.window.run(action);
            event.accepted = true;
            return;
        }
        if (!alt && !meta && event.key === Qt.Key_Insert && (ctrl || shift)) {
            // As in Konsole: Ctrl+Ins copies, Shift+Ins pastes the clipboard, Ctrl+Shift+Ins the
            // mouse selection.
            if (ctrl && shift)
                pasteSelection();
            else if (ctrl)
                copy();
            else
                paste();
            event.accepted = true;
        } else if (ctrl && !alt && !meta) {
            // Zoom before the terminal sees the key (ADR-11); Ctrl+- but not Ctrl+_: that is undo
            // in readline and go-to-line in nano.
            if (event.key === Qt.Key_Plus || event.key === Qt.Key_Equal) {
                zoomIn();
                event.accepted = true;
            } else if (event.key === Qt.Key_Minus) {
                zoomOut();
                event.accepted = true;
            } else if (event.key === Qt.Key_0) {
                resetZoom();
                event.accepted = true;
            } else if (shift && event.key === Qt.Key_C) {
                copy();
                event.accepted = true;
            } else if (shift && event.key === Qt.Key_V) {
                paste();
                event.accepted = true;
            } else if (shift && event.key === Qt.Key_F) {
                toggleFind();
                event.accepted = true;
            }
        }
    }

    // ---- the context menu

    function menuEntries(x, y) {
        const s = session;
        const out = [];
        const url = term.hotspotUrlAt(x, y);
        if (url !== "") {
            const mail = url.toLowerCase().startsWith("mailto:");
            out.push({
                "text": mail ? qsTr("Send Email To…") : qsTr("Open Link"),
                "fn": () => openLink(url)
            }, {
                "text": mail ? qsTr("Copy Email Address") : qsTr("Copy Link Address"),
                "fn": () => host.copyText(mail ? url.slice(7) : url)
            }, "-");
        }
        // As Konsole: with the menu bar hidden, the way to bring it back.
        const shell = area ? area.shell : null;
        const menubar = shell && Window.window === shell ? shell.shellActions.actions["view.menubar"] : null;
        if (menubar && !menubar.checked)
            out.push({
                "text": qsTr("Show menubar"),
                "fn": () => menubar.trigger()
            }, "-");
        const hasSelection = term.selectedText(false).trim() !== "";
        out.push({
            "text": qsTr("Copy"),
            "enabled": hasSelection,
            "tip": qsTr("Copy selection to the system clipboard"),
            "fn": () => copy()
        }, {
            "text": qsTr("Paste"),
            "tip": qsTr("Paste from the system clipboard"),
            "fn": () => paste()
        });
        // Windows and macOS have no mouse selection apart from the clipboard: Paste is all there is.
        if (term.hasPrimarySelection())
            out.push({
                "text": qsTr("Paste Selection"),
                "tip": qsTr("Paste the text last selected with the mouse, in any program"),
                "fn": () => pasteSelection()
            });
        if (view.tab.workload?.logs !== true)
            out.push("-", {
                "text": qsTr("Enable folder tracking in this shell"),
                "tip": qsTr("Types a one-line prompt hook (bash / zsh) into this session so it reports its\ncurrent directory — the Files panel then follows every cd."),
                "fn": () => s.ext.sendText(" " + s.core.osc7Snippet() + "\n") // a leading space keeps it out of the history
            });
        out.push("-", {
            "text": qsTr("Find…"),
            "fn": () => toggleFind()
        }, "-", {
            "text": qsTr("Zoom in"),
            "fn": () => zoomIn()
        }, {
            "text": qsTr("Zoom out"),
            "fn": () => zoomOut()
        }, {
            "text": qsTr("Reset zoom"),
            "fn": () => resetZoom()
        }, "-", {
            "text": qsTr("Clear"),
            "fn": () => s.ext.clear()
        }, "-");
        if (s.logOn)
            out.push({
                "text": qsTr("Stop session log"),
                "fn": () => s.core.stopLog()
            });
        else
            out.push({
                "text": qsTr("Log output to file…"),
                "tip": qsTr("Append this terminal’s output to a file (audit / debug)"),
                "fn": () => view.askLog()
            });
        return out;
    }

    function askLog() {
        host.askSave(qsTr("Session log file"), session.core.homeFile("termigator-session.log"), [qsTr("Log files (*.log)"), qsTr("All files (*)")], path => {
            const err = session.core.startLog(path);
            if (err !== "")
                area.message(err);
        });
    }

    function showMenu(x, y) {
        while (menu.count > 0)
            menu.takeItem(0).destroy();
        let afterSep = true;
        for (const e of menuEntries(x, y)) {
            if (e === "-") {
                if (!afterSep)
                    menu.addItem(separatorComponent.createObject(menu.contentItem));
                afterSep = true;
                continue;
            }
            menu.addItem(itemComponent.createObject(menu.contentItem, {
                "text": e.text,
                "enabled": e.enabled !== false,
                "tip": e.tip || "",
                "fn": e.fn
            }));
            afterSep = false;
        }
        if (afterSep && menu.count > 0)
            menu.takeItem(menu.count - 1).destroy();
        menu.popup(term, x, y);
    }

    onSeenChanged: {
        if (seen && session)
            session.core.tabSeen();
    }

    Component.onCompleted: {
        host.ensureSession(tab);
        if (seen && session)
            session.core.tabSeen();
        view.configureResourceCore();
        if (resourceFooter.live)
            resourceFooter.refresh();
    }

    Component.onDestruction: resourceCore.shutdown()

    Connections {
        target: view.host?.shell.vaultHost ?? null

        function onPasswordsLocked() {
            resourceCore.forgetPasswords();
        }
    }

    Connections {
        target: view.session

        function onOverlayActiveChanged() {
            if (view.session.overlayActive)
                view.takeFocusIfHere();
        }
    }

    // Inside the environment frame, not under it: the frame would cover the first column and row.
    ColumnLayout {
        anchors.fill: parent
        anchors.margins: envFrame.shown ? envFrame.frameWidth : 0
        spacing: 0

        Item {
            id: screen

            // The text's distance from the left edge; the scroll bar keeps it from the right one.
            readonly property int textPad: Kirigami.Units.smallSpacing

            Layout.fillWidth: true
            Layout.fillHeight: true

            // The padding beside the terminal shows its background, in every colour scheme, and as
            // see-through as it (Preferences → Terminal). Only beside it: the terminal paints its
            // own, and two see-through layers would be more opaque than the padding.
            readonly property color padColor: view.term ? Qt.alpha(view.term.fillColor, view.term.backgroundOpacity) : "transparent"

            Rectangle {
                objectName: "termPadLeft"
                width: screen.textPad
                height: parent.height
                color: screen.padColor
            }
            Rectangle {
                objectName: "termPadRight"
                anchors.right: parent.right
                width: thumb.width
                height: parent.height
                color: screen.padColor
            }

            Loader {
                anchors.left: parent.left
                anchors.top: parent.top
                anchors.bottom: parent.bottom
                anchors.right: parent.right
                anchors.leftMargin: screen.textPad
                // The bar sits beside the terminal, not over its text, and is always there (like Konsole:
                // a full-length handle with nothing to scroll), so the terminal's width never changes with it.
                anchors.rightMargin: thumb.width
                active: view.session !== null
                focus: true
                sourceComponent: termComponent
            }

            // The scroll bar is the style's own: always shown, and it highlights on hover like
            // the file lists' (on the terminal's background above).
            QQC2.ScrollBar {
                id: thumb

                objectName: "termScrollThumb"
                readonly property int total: view.term ? view.term.lines + view.term.scrollbarMaximum : 0

                anchors.right: parent.right
                anchors.top: parent.top
                anchors.bottom: parent.bottom
                orientation: Qt.Vertical
                policy: QQC2.ScrollBar.AlwaysOn
                // org.kde.breeze: a see-through background with only a line in the window's colours,
                // bright on a dark terminal.
                Component.onCompleted: {
                    if (background instanceof Rectangle && background.color.a === 0)
                        background.visible = false;
                }
                // Below 1 even with nothing to scroll: the desktop style hides a bar of size 1, Konsole
                // shows a full-length handle.
                size: view.term ? Math.min(0.999, view.term.lines / Math.max(1, total - view.term.scrollbarMinimum)) : 0.999
                // Not a binding on `position`: dragging the handle sets it, which would break one.
                onPositionChanged: {
                    if (pressed && view.term)
                        view.scrollToValue(view.term.scrollbarMinimum + position * total);
                }

                // The Termigator style's handle: readable on the terminal, not on the window.
                Binding {
                    target: thumb
                    property: "ink"
                    value: screen.padColor.hslLightness < 0.5 ? "#ffffff" : "#000000"
                    when: Look.styled
                }
                Binding {
                    target: thumb
                    property: "position"
                    value: view.term ? (view.term.scrollbarCurrentValue - view.term.scrollbarMinimum) / Math.max(1, thumb.total) : 0
                    when: !thumb.pressed
                    // Keep the handle where it is when a press turns the binding off: the default
                    // restore put back an old position, so on Qt 6.12.1 the drag started from it.
                    restoreMode: Binding.RestoreNone
                }
            }

            // Restart hint: a floating label over the dead session, near the top edge
            // (the freshest output sits at the bottom). Mouse events go through to the terminal
            // (the error text stays selectable); the text is plain ("<Enter>" is literal).
            Rectangle {
                id: overlay

                readonly property int pad: 14
                readonly property string overlayMessage: view.session ? view.session.overlayText : ""

                visible: view.session !== null && view.session.overlayActive && !(view.plain && view.session.finished)
                width: Math.min(Math.ceil(overlayMeasure.implicitWidth) + pad * 2, Math.max(120, screen.width - 24))
                height: overlayText.implicitHeight + pad * 2
                x: (screen.width - width) / 2
                y: 8
                radius: 6
                color: Qt.rgba(20 / 255, 20 / 255, 20 / 255, 210 / 255)
                border.width: 1
                border.color: Qt.rgba(1, 204 / 255, 102 / 255, 130 / 255)

                Text {
                    id: overlayText

                    x: overlay.pad
                    y: overlay.pad
                    width: overlay.width - overlay.pad * 2
                    text: overlay.overlayMessage
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    lineHeight: 1.22
                    color: "#ffcc66"
                    font.weight: Font.DemiBold
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                // Unwrapped copy: its implicitWidth is the widest line (TextMetrics would add the lines up).
                Text {
                    id: overlayMeasure

                    visible: false
                    text: overlay.overlayMessage
                    textFormat: Text.PlainText
                    font: overlayText.font
                }
            }
        }

        TerminalFindBar {
            id: findBar

            Layout.fillWidth: true
            term: view.term
            onClosed: view.focusTerminal()
        }

        ResourceFooter {
            id: resourceFooter

            // The terminal's last row: its background (as see-through as it) and colours that
            // read on that scheme, whatever the desktop's theme is.
            readonly property bool darkBg: !view.term || view.term.fillColor.hslLightness < 0.5

            objectName: "terminalResourceFooter"
            color: screen.padColor
            separator: false
            ink: darkBg ? "#eff0f1" : "#232629"
            warnColor: darkBg ? "#f67400" : "#9a4800"
            critColor: darkBg ? "#ed5a66" : "#b5212f"
            okColor: darkBg ? "#27ae60" : "#17733d"
            netDownColor: darkBg ? "#4a9be8" : "#1b64b0"
            netUpColor: darkBg ? "#b875dc" : "#843a9e"
            core: resourceCore
            visible: on && !view.plain && view.session !== null && view.session.finished !== true
            prepare: () => view.configureResourceCore()
        }
    }

    // A marked session is framed in its environment's colour.
    EnvMark {
        id: envFrame

        objectName: "envFrame"
        width: view.width
        height: view.height
        z: 100
        frame: true
        environment: view.tab.environment
    }

    Component {
        id: termComponent

        QMLTermWidget {
            id: terminal

            // Set at creation and never again: a view stays on the session it was made for.
            session: view.session.ext
            font.family: view.session.fontFamily
            font.pointSize: view.session.pointSize
            colorScheme: view.session.scheme
            blinkingCursor: view.session.look.blinking_cursor
            bracketedPasteDisabled: !view.session.look.bracketed_paste
            confirmMultilinePaste: view.session.look.confirm_multiline
            copyOnSelect: view.session.look.copy_on_select
            pasteOnRightClick: view.session.look.paste_on_right_click
            pasteOnMiddleClick: view.session.look.paste_on_middle_click
            backgroundOpacity: view.session.look.opacity ?? 1
            blurBehind: (view.session.look.blur ?? false) && backgroundOpacity < 1
            focus: true
            Accessible.role: Accessible.Terminal
            Accessible.name: view.tab.text

            Keys.priority: Keys.BeforeItem
            Keys.onPressed: event => view.handleKey(event)
            Keys.onShortcutOverride: event => view.claimAltLetter(event)
            onMultilinePasteRequested: (text, appendReturn) => view.confirmPaste(text, appendReturn)
            onLinkActivated: url => view.openLink(url)
            // A right click without paste-on-right-click, or Ctrl+right click with it.
            onConfigureRequest: position => view.showMenu(position.x, position.y)

            // The terminal does not take the focus on a click by itself.
            TapHandler {
                acceptedButtons: Qt.AllButtons
                onPressedChanged: if (pressed)
                    terminal.forceActiveFocus()
            }

            Component.onCompleted: {
                view.term = terminal;
            }
        }
    }

    QQC2.Menu {
        id: menu

        // No fade-out: a closing menu still takes a second click (a double-click pasted twice).
        exit: null
    }

    // qmllint disable unresolved-type
    FilesCore {
        id: resourceCore
    }

    FilesHelper {
        id: resourceHelper
    }

    Component {
        id: itemComponent

        QQC2.MenuItem {
            property var fn
            property string tip

            QQC2.ToolTip.visible: hovered && tip !== ""
            QQC2.ToolTip.text: tip
            QQC2.ToolTip.delay: 700
            onTriggered: {
                fn();
                view.focusTerminal();
            }
        }
    }

    Component {
        id: separatorComponent

        QQC2.MenuSeparator {}
    }

    QQC2.Dialog {
        id: pasteDialog

        property string text
        property bool appendReturn
        // One question, one answer: the closing dialog still takes a second click or Enter and
        // emits accepted again (a double-click on Paste pasted twice).
        property bool unanswered
        // Preview is a read-only TextArea (not the button box): width from content, not the window.
        readonly property int pasteColumnWidth: Math.min(
            Math.max(Math.ceil(Math.max(pastePreview.contentWidth, pasteQuestion.implicitWidth)),
                Kirigami.Units.gridUnit * 28),
            parent ? parent.width - Kirigami.Units.gridUnit * 4 : Kirigami.Units.gridUnit * 56)

        title: qsTr("Paste multiline text")
        modal: true
        parent: QQC2.Overlay.overlay
        anchors.centerIn: parent
        width: Math.max(pasteColumnWidth + padding * 2, Kirigami.Units.gridUnit * 30)
        padding: Kirigami.Units.largeSpacing
        onAccepted: {
            if (view.term && unanswered)
                view.term.pasteText(text, appendReturn);
            unanswered = false;
        }
        onRejected: unanswered = false
        onClosed: view.focusTerminal()
        // The popup takes the focus as it starts to show, long before `opened` (the enter
        // transition): the body must already be the focus inside it, so Enter answers Yes right
        // away and the first Tab goes to Yes, the second to No.
        onAboutToShow: pasteBody.forceActiveFocus()

        footer: QQC2.DialogButtonBox {
            id: pasteFooter

            standardButtons: QQC2.DialogButtonBox.Yes | QQC2.DialogButtonBox.No
            // Verbs, not Yes / No (the roles, Tab order and Enter handling stay those of Yes / No).
            Component.onCompleted: {
                standardButton(QQC2.DialogButtonBox.Yes).text = qsTr("Paste");
                standardButton(QQC2.DialogButtonBox.No).text = qsTr("Cancel");
            }
            // No onAccepted / onRejected here: a Dialog's footer box already accepts or rejects it
            // (calling accept() again pasted a clicked Paste twice).
            // Quick buttons click on Space only; Enter answers with the focused one, like a QMessageBox.
            Keys.onReturnPressed: pasteFooter.answer()
            Keys.onEnterPressed: pasteFooter.answer()
            Keys.onTabPressed: pasteFooter.cycle()
            Keys.onBacktabPressed: pasteFooter.cycle()

            function answer() {
                const no = standardButton(QQC2.DialogButtonBox.No);
                if (no && no.activeFocus)
                    pasteDialog.reject();
                else
                    pasteDialog.accept();
            }

            // Tab stays on Yes / No: the window's own chain would leave the dialog.
            function cycle() {
                const yes = standardButton(QQC2.DialogButtonBox.Yes);
                const no = standardButton(QQC2.DialogButtonBox.No);
                const next = yes && yes.activeFocus ? no : yes;
                if (next)
                    next.forceActiveFocus(Qt.TabFocusReason);
            }
        }

        contentItem: ColumnLayout {
            id: pasteBody

            spacing: Kirigami.Units.smallSpacing

            Keys.onReturnPressed: pasteDialog.accept()
            Keys.onEnterPressed: pasteDialog.accept()
            Keys.onTabPressed: pasteFooter.cycle()
            Keys.onBacktabPressed: pasteFooter.cycle()

            QQC2.Label {
                id: pasteQuestion

                Layout.preferredWidth: pasteDialog.pasteColumnWidth
                wrapMode: Text.WordWrap
                text: qsTr("Paste this text into the terminal?")
            }

            QQC2.ScrollView {
                id: pasteScroll

                Layout.preferredWidth: pasteDialog.pasteColumnWidth
                Layout.preferredHeight: Math.min(
                    Math.max(Kirigami.Units.gridUnit * 8, pastePreview.contentHeight + Kirigami.Units.gridUnit),
                    Kirigami.Units.gridUnit * 18,
                    (pasteDialog.parent ? pasteDialog.parent.height * 0.55 : 420))
                clip: true

                QQC2.TextArea {
                    id: pastePreview

                    readOnly: true
                    text: pasteDialog.text
                    font: Kirigami.Theme.fixedWidthFont
                    wrapMode: TextEdit.NoWrap
                    selectByMouse: true
                    activeFocusOnTab: false
                    Accessible.name: qsTr("Text to paste")

                    Kirigami.WheelHandler {
                        target: pasteScroll.contentItem
                    }
                }
            }
        }
    }
}
