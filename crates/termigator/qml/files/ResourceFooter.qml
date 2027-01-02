pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Controls.impl as QQCImpl
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import Termigator.Look

// A thin static footer row under a file list or terminal: CPU (percent + 12-sample sparkline),
// RAM and disk (percent + bar; sizes in the tooltip) and network rates (`FilesCore.resourceStats`). Threshold colours
// come from `level(pct)`; network is blue (down) and purple (up). In the quiet style
// (window.resource_footer_quiet) everything healthy is muted instead. It refreshes every 5 s
// while on screen and the core keeps at most one request in flight.
Rectangle {
    id: root

    required property var core
    // Called before each refresh (the terminal footer updates this computer's cwd here).
    property var prepare: null
    property bool windowRow: false
    property string tabTitle: ""
    property bool on: false
    // window.resource_footer_quiet.
    property bool quiet: false
    readonly property var hostWindow: Window.window
    function appController() {
        const w = root.hostWindow;
        if (!w)
            return null;
        if (w.controller)
            return w.controller;
        if (w.area && w.area.shell)
            return w.area.shell.controller;
        return null;
    }
    function readSetting() {
        const c = root.appController();
        const w = root.hostWindow;
        const perPane = c ? c.windowBool("resource_footer_per_pane", false) : false;
        root.on = (!c || c.windowBool("resource_footer", true)) && (root.windowRow ? !perPane : perPane || !!(w && w.area && !w.controller));
        root.quiet = c ? c.windowBool("resource_footer_quiet", false) : false;
    }
    onHostWindowChanged: readSetting()
    // Really on screen: the row and every ancestor shown, the window neither hidden nor minimized.
    readonly property bool live: {
        if (!root.on || !root.visible)
            return false;
        let p = root.parent;
        while (p) {
            if (p.visible === false)
                return false;
            p = p.parent;
        }
        const w = Window.window;
        return w !== null && w.visibility !== Window.Minimized && w.visibility !== Window.Hidden;
    }
    readonly property bool targetReady: root.core !== null && root.core !== undefined && root.core.hasTarget === true
    readonly property var stats: parseStats(root.core && root.core.resourceStats ? root.core.resourceStats : "")
    readonly property bool hasData: root.stats !== null
    readonly property int cpuPct: root.stats ? clampPct(Math.round(root.stats.cpu)) : 0
    readonly property int ramPct: root.stats && root.stats.ramTotal > 0 ? clampPct(Math.round(100 * root.stats.ramUsed / root.stats.ramTotal)) : 0
    readonly property int diskPct: root.stats && root.stats.diskTotal > 0 ? clampPct(Math.round(100 * (1 - root.stats.diskFree / root.stats.diskTotal))) : 0
    readonly property real netRx: root.stats ? root.stats.netRx : 0
    readonly property real netTx: root.stats ? root.stats.netTx : 0
    readonly property string cpuLevel: root.stats ? level(root.cpuPct) : "none"
    readonly property string ramLevel: root.stats ? level(root.ramPct) : "none"
    readonly property string diskLevel: root.stats ? level(root.diskPct) : "none"
    // What the row is drawn with. The terminal sets these to suit its colour scheme.
    property color ink: Kirigami.Theme.textColor
    // KDE's "neutral" role is its warning colour and follows the light / dark scheme.
    property color warnColor: Kirigami.Theme.neutralTextColor
    property color critColor: Kirigami.Theme.negativeTextColor
    property color okColor: Kirigami.Theme.positiveTextColor
    property color netDownColor: "#378ADD"
    property color netUpColor: "#b875dc"
    property bool separator: true
    readonly property color muted: Qt.alpha(root.ink, 0.7)
    // What fits: the side panel is narrow, so graphs go first, then network, then icons.
    readonly property bool showGraphs: root.width >= Kirigami.Units.gridUnit * 28
    readonly property bool showNet: root.width >= Kirigami.Units.gridUnit * 21
    // Healthy values stay in the text colour; only a warning or worse colours the label.
    function textColor(lvl) {
        return lvl === "ok" && !root.quiet ? root.ink : root.levelColor(lvl);
    }
    function netColor(down) {
        return root.quiet ? root.muted : down ? root.netDownColor : root.netUpColor;
    }
    readonly property string details: root.stats ? (root.tabTitle !== "" ? root.tabTitle + "\n" : "") + [
        qsTr("CPU %1%").arg(root.cpuPct),
        qsTr("RAM %1 of %2 GB used").arg(root.stats.ramUsed.toFixed(1)).arg(root.stats.ramTotal.toFixed(1)),
        qsTr("Disk %1 of %2 GB free").arg(root.stats.diskFree.toFixed(1)).arg(root.stats.diskTotal.toFixed(1)),
        qsTr("Network: down %1, up %2").arg(formatRate(root.netRx)).arg(formatRate(root.netTx))
    ].join("\n") : ""
    // The last ~12 CPU samples (5 s apart = 60 s), padded on the left with -1 (empty slots).
    property var cpuHistory: []
    readonly property var sparkValues: {
        const h = root.cpuHistory.slice(-12);
        const out = [];
        for (let i = 0; i < 12 - h.length; ++i)
            out.push(-1);
        for (let i = 0; i < h.length; ++i)
            out.push(h[i]);
        return out;
    }

    // Threshold: <= 80 ok (green), 81-90 warn (yellow), > 90 crit (red).
    function level(pct) {
        if (pct > 90)
            return "crit";
        if (pct > 80)
            return "warn";
        return "ok";
    }

    // Name of the metric only where there is room; the icon carries it in the narrow panel.
    component MetricIcon: QQCImpl.IconImage {
        required property string metric
        required property string level
        // A second cue beside the colour: the metric's icon turns into a warning triangle.
        source: "qrc:/qt/qml/Termigator/qml/assets/footer/" + (level === "warn" || level === "crit" ? "warning" : metric) + ".svg"
        color: root.textColor(level)
        sourceSize: Qt.size(Kirigami.Units.iconSizes.small, Kirigami.Units.iconSizes.small)
        Accessible.ignored: true
    }

    // Our look: a bar says how much is used, colour is for a warning.
    function barColor(lvl) {
        return Look.styled && lvl === "ok" ? root.muted : root.levelColor(lvl);
    }

    function levelColor(lvl) {
        if (lvl === "crit")
            return root.critColor;
        if (lvl === "warn")
            return root.warnColor;
        if (lvl === "ok")
            return root.quiet ? root.muted : root.okColor;
        return Kirigami.Theme.disabledTextColor;
    }

    function clampPct(v) {
        return Math.max(0, Math.min(100, v));
    }

    function parseStats(json) {
        if (!json)
            return null;
        let s;
        try {
            s = JSON.parse(json);
        } catch (e) {
            return null;
        }
        if (!s || typeof s !== "object")
            return null;
        const keys = ["cpu", "ramUsed", "ramTotal", "diskFree", "diskTotal", "netRx", "netTx"];
        for (let i = 0; i < keys.length; ++i) {
            const v = s[keys[i]];
            if (typeof v !== "number" || !Number.isFinite(v) || v < 0)
                return null;
        }
        if (s.ramTotal <= 0 || s.diskTotal <= 0 || s.diskFree > s.diskTotal)
            return null;
        return s;
    }

    // Bytes per second as "1.2M/s" / "512B/s".
    function formatRate(bytes) {
        if (typeof bytes !== "number" || !Number.isFinite(bytes) || bytes < 0)
            return "—";
        const units = ["B/s", "K/s", "M/s", "G/s"];
        let v = bytes;
        let i = 0;
        while (v >= 1024 && i < units.length - 1) {
            v /= 1024;
            ++i;
        }
        return (i === 0 ? Math.round(v).toString() : v.toFixed(1)) + units[i];
    }

    function recordSample() {
        const s = parseStats(root.core && root.core.resourceStats ? root.core.resourceStats : "");
        if (!s) {
            root.cpuHistory = [];
            return;
        }
        const next = root.cpuHistory.slice(-11);
        next.push(s.cpu);
        root.cpuHistory = next;
    }

    function refresh() {
        if (!root.live || !root.targetReady)
            return;
        if (root.prepare)
            root.prepare();
        if (typeof root.core?.refreshResourceStats === "function")
            root.core.refreshResourceStats();
    }

    Layout.fillWidth: true
    // Nothing to show (no shared connection yet, or a system without /proc): take no room.
    implicitHeight: root.hasData ? content.implicitHeight + 2 * Kirigami.Units.smallSpacing : 0
    color: "transparent"
    clip: true

    Kirigami.Separator {
        visible: root.separator
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
    }

    HoverHandler {
        id: hover
    }
    QQC2.ToolTip.visible: hover.hovered && root.details !== ""
    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
    QQC2.ToolTip.text: root.details

    TextMetrics {
        id: rateWidth

        font: Kirigami.Theme.smallFont
        text: "↓ 999.9M/s"
    }

    Connections {
        target: root.appController()

        function onConfigChanged() {
            root.readSetting();
        }
    }

    Connections {
        target: root.core

        function onResourceStatsChanged() {
            root.recordSample();
        }
    }

    RowLayout {
        id: content

        objectName: "resourceFooterContent"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Kirigami.Units.smallSpacing
        anchors.rightMargin: Kirigami.Units.smallSpacing
        anchors.verticalCenter: parent.verticalCenter
        visible: root.hasData
        spacing: Kirigami.Units.largeSpacing

        Item {
            visible: root.windowRow
            Layout.fillWidth: true
        }

        QQC2.Label {
            visible: root.tabTitle !== "" && root.width >= 16 * Kirigami.Units.gridUnit
            Layout.maximumWidth: 10 * Kirigami.Units.gridUnit
            Layout.minimumWidth: 0
            text: root.tabTitle
            textFormat: Text.PlainText
            elide: Text.ElideRight
            font: Kirigami.Theme.smallFont
            color: root.muted
        }

        // CPU: icon, percent and the 12-sample sparkline.
        RowLayout {
            Layout.fillWidth: false
            spacing: 2

            MetricIcon {
                metric: "cpu"
                level: root.cpuLevel
            }
            QQC2.Label {
                objectName: "resourceFooterCpuText"
                text: (root.showGraphs || root.cpuLevel !== "ok" ? qsTr("CPU ") : "") + root.cpuPct + "%"
                color: root.textColor(root.cpuLevel)
                font: Kirigami.Theme.smallFont
                textFormat: Text.PlainText
                Accessible.role: Accessible.StaticText
                Accessible.name: qsTr("CPU %1%").arg(root.cpuPct)
            }
            Row {
                id: spark

                objectName: "resourceFooterSparkline"
                visible: root.showGraphs
                Layout.preferredWidth: 12 * 2 + 11
                Layout.preferredHeight: 12
                spacing: 1
                Accessible.ignored: true

                Repeater {
                    model: root.sparkValues

                    Rectangle {
                        required property var modelData
                        width: 2
                        height: modelData >= 0 ? Math.max(1, Math.round(spark.height * Math.min(100, Math.max(0, modelData)) / 100)) : 0
                        y: spark.height - height
                        color: modelData >= 0 ? root.levelColor(root.cpuLevel) : "transparent"
                    }
                }
            }
        }

        // RAM: icon, percent and a proportion bar.
        RowLayout {
            Layout.fillWidth: false
            spacing: 2

            MetricIcon {
                metric: "ram"
                level: root.ramLevel
            }
            QQC2.Label {
                objectName: "resourceFooterRamText"
                text: (root.showGraphs || root.ramLevel !== "ok" ? qsTr("RAM ") : "") + root.ramPct + "%"
                color: root.textColor(root.ramLevel)
                font: Kirigami.Theme.smallFont
                textFormat: Text.PlainText
                Accessible.role: Accessible.StaticText
                Accessible.name: qsTr("RAM %1%").arg(root.ramPct)
            }
            Rectangle {
                objectName: "resourceFooterRamBar"
                visible: root.showGraphs
                Layout.preferredWidth: 24
                Layout.preferredHeight: 5
                Layout.alignment: Qt.AlignVCenter
                radius: 1
                color: Qt.alpha(root.ink, 0.18)
                Accessible.ignored: true

                Rectangle {
                    width: parent.width * root.ramPct / 100
                    height: parent.height
                    radius: 1
                    color: root.barColor(root.ramLevel)
                }
            }
        }

        // Disk: icon, percent used and a proportion bar.
        RowLayout {
            Layout.fillWidth: false
            spacing: 2

            MetricIcon {
                metric: "disk"
                level: root.diskLevel
            }
            QQC2.Label {
                objectName: "resourceFooterDiskText"
                text: (root.showGraphs || root.diskLevel !== "ok" ? qsTr("Disk ") : "") + root.diskPct + "%"
                color: root.textColor(root.diskLevel)
                font: Kirigami.Theme.smallFont
                textFormat: Text.PlainText
                Accessible.role: Accessible.StaticText
                Accessible.name: qsTr("Disk %1%").arg(root.diskPct)
            }
            Rectangle {
                objectName: "resourceFooterDiskBar"
                visible: root.showGraphs
                Layout.preferredWidth: 24
                Layout.preferredHeight: 5
                Layout.alignment: Qt.AlignVCenter
                radius: 1
                color: Qt.alpha(root.ink, 0.18)
                Accessible.ignored: true

                Rectangle {
                    width: parent.width * root.diskPct / 100
                    height: parent.height
                    radius: 1
                    color: root.barColor(root.diskLevel)
                }
            }
        }

        Item {
            visible: !root.windowRow
            Layout.fillWidth: true
        }

        // Network: download and upload, no thresholds.
        RowLayout {
            Layout.fillWidth: false
            visible: root.showNet
            spacing: 2

            // No thresholds for the network: the icon stays in the text colour.
            MetricIcon {
                metric: "net"
                level: "ok"
            }

            QQC2.Label {
                objectName: "resourceFooterNetDownText"
                Layout.preferredWidth: rateWidth.width
                text: qsTr("↓ ") + root.formatRate(root.netRx)
                color: root.netColor(true)
                font: Kirigami.Theme.smallFont
                textFormat: Text.PlainText
                Accessible.role: Accessible.StaticText
                Accessible.name: qsTr("Download %1").arg(root.formatRate(root.netRx))
            }
            QQC2.Label {
                objectName: "resourceFooterNetUpText"
                Layout.preferredWidth: rateWidth.width
                text: qsTr("↑ ") + root.formatRate(root.netTx)
                color: root.netColor(false)
                font: Kirigami.Theme.smallFont
                textFormat: Text.PlainText
                Accessible.role: Accessible.StaticText
                Accessible.name: qsTr("Upload %1").arg(root.formatRate(root.netTx))
            }
        }
    }

    Timer {
        // No data yet: the check behind it is local and cheap, so the row appears soon after login.
        interval: root.hasData ? 5000 : 2000
        repeat: true
        running: root.live && root.targetReady
        onTriggered: root.refresh()
    }

    onCoreChanged: {
        cpuHistory = [];
        if (live && targetReady)
            refresh();
    }
    onLiveChanged: if (live) refresh()
    onTargetReadyChanged: if (targetReady && live) refresh()
    Component.onCompleted: {
        root.readSetting();
        root.recordSample();
        if (root.live)
            root.refresh();
    }
}
