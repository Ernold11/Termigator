pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami

// The content of a dialog frame (VaultDialog, ToolDialog, EditorDialog) or of a popup dialog,
// between whatever is above it and the footer with the buttons. Content that grows (a message, a
// note, a longer list) grows the window, up to the screen; what still does not fit scrolls. The footer stays below and is
// never drawn over a field (R11). Children go into a ColumnLayout as before; a child with
// Layout.fillHeight still takes the spare height. In a popup (`window: null`, anchors.fill) the
// popup sizes itself from implicitWidth / implicitHeight (contentWidth / contentHeight) and caps
// its own height to the window; then this scrolls.
QQC2.ScrollView {
    id: scroll

    property Window window: null
    // Opening optional content can add scrollable height without asking for a larger window.
    property real extraHeight: 0
    readonly property real scrollBarWidth: QQC2.ScrollBar.vertical.implicitWidth
    readonly property real fittedHeight: inner.implicitHeight + 2 * edge - extraHeight
    // Room above and below the content: the clip of the scroll area would cut a field's frame that
    // touches it when the dialog sits on a half pixel (a centred popup, a fractional scale).
    readonly property int edge: 2
    default property alias content: inner.data
    readonly property alias column: inner
    // The tallest a dialog window gets; the frames cap their height binding with it.
    readonly property int screenHeight: Screen.desktopAvailableHeight > 0 ? Screen.desktopAvailableHeight - 80 : 100000

    // The height fit() last asked for. Resizes arrive later, one by one and sometimes twice (a
    // message animates its height in), and Qt raises a window to a grown minimum on its own: only
    // shrinking, or growing past both, is the user's.
    property real askedHeight: -1
    property real lastWidth: 0
    property real lastHeight: 0

    // Grow the window by what the content misses, not past the screen: when it opens (also at a
    // restored, smaller size) and when content grows on its own (a message, a longer list).
    function fit() {
        const missing = Math.ceil(fittedHeight - availableHeight);
        if (missing <= 0 || !window || !window.visible)
            return;
        const want = Math.min(window.height + missing, Math.max(screenHeight, window.minimumHeight));
        if (want > window.height) {
            askedHeight = want;
            window.height = want;
        }
    }

    Layout.fillWidth: true
    Layout.fillHeight: true
    // Explicit sizes: the implicit ones of ScrollView follow contentWidth, which follows the width.
    Layout.preferredWidth: inner.implicitWidth + leftPadding + rightPadding
    Layout.minimumWidth: inner.Layout.minimumWidth + leftPadding + rightPadding
    Layout.preferredHeight: fittedHeight
    // Small enough that a short screen still shows the footer; a short form never scrolls.
    Layout.minimumHeight: Math.min(fittedHeight, Kirigami.Units.gridUnit * 8)
    implicitWidth: inner.implicitWidth + leftPadding + rightPadding
    implicitHeight: fittedHeight + topPadding + bottomPadding
    contentWidth: availableWidth
    contentHeight: inner.height + 2 * edge
    QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff

    ColumnLayout {
        id: inner

        y: scroll.edge
        width: scroll.availableWidth
        height: Math.max(implicitHeight, scroll.availableHeight - 2 * scroll.edge)
        spacing: Kirigami.Units.largeSpacing

        // Growing that follows the user's resize (wrapping, or a form switching to labels above the
        // fields when a scroll bar takes room) scrolls instead of growing the window back.
        onImplicitHeightChanged: {
            if (!resized.running)
                Qt.callLater(scroll.fit);
        }
    }

    Timer {
        id: resized

        interval: 300
    }

    Connections {
        target: scroll.window

        function onVisibleChanged() {
            scroll.lastWidth = scroll.window.width;
            scroll.lastHeight = scroll.window.height;
            Qt.callLater(scroll.fit);
        }

        function onWidthChanged() {
            const w = scroll.window.width;
            const user = w < scroll.lastWidth || w > Math.max(scroll.lastWidth, scroll.window.minimumWidth);
            scroll.lastWidth = w;
            if (scroll.window.visible && user)
                resized.restart();
        }

        function onHeightChanged() {
            const h = scroll.window.height;
            const user = h < scroll.lastHeight || h > Math.max(scroll.lastHeight, scroll.askedHeight, scroll.window.minimumHeight);
            scroll.lastHeight = h;
            if (scroll.window.visible && user)
                resized.restart();
        }
    }
}
