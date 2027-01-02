pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import Termigator
import Termigator.Look
import "workloads.js" as Workloads

Column {
    id: tree

    required property var host
    property var records: Object.create(null)

    function updateRows() {
        const groups = {docker: [], podman: [], proxmox: []};
        const next = Object.create(null);
        for (const row of host.workloads) {
            const group = row.runtime || "proxmox";
            const key = row.runtime ? "ctr:" + row.id : row.kind + ":" + row.node + ":" + row.vmid;
            groups[group].push(key);
            next[key] = row;
        }
        const order = [];
        for (const group of Object.keys(groups)) {
            const keys = groups[group];
            if (!keys.length)
                continue;
            keys.sort((a, b) => Number(dim(next[a])) - Number(dim(next[b]))
                || next[a].name.localeCompare(next[b].name) || a.localeCompare(b));
            order.push(group, ...keys);
        }
        records = next;
        // Move keys instead of replacing the model: a running row can become the last row in
        // its group without closing its popup or losing keyboard focus.
        const included = new Set(order);
        for (let i = keysModel.count - 1; i >= 0; --i) {
            if (!included.has(keysModel.get(i).entryKey))
                keysModel.remove(i);
        }
        for (let i = 0; i < order.length; ++i) {
            let at = i;
            while (at < keysModel.count && keysModel.get(at).entryKey !== order[i])
                ++at;
            if (at === keysModel.count)
                keysModel.insert(i, {entryKey: order[i]});
            else if (at !== i)
                keysModel.move(at, i, 1);
        }
    }

    function dim(row) {
        return row.state === "stopped" || row.state === "unknown";
    }

    function groupName(key) {
        switch (key) {
        case "docker": return qsTr("Docker");
        case "podman": return qsTr("Podman");
        case "proxmox": return qsTr("Proxmox VE");
        default: return "";
        }
    }

    function issueText(issue) {
        const source = groupName(issue.source);
        switch (issue.code) {
        case "denied": return qsTr("No access to %1 for this user").arg(source);
        case "offline": return qsTr("%1 is not running").arg(source);
        case "incomplete": return qsTr("Workload list is incomplete");
        case "no_connection": return "";
        default: return source ? qsTr("Could not list %1 workloads").arg(source)
                               : qsTr("Could not refresh workloads over the existing connection");
        }
    }

    function focusNear(from, step) {
        for (let i = from + step; i >= 0 && i < repeater.count; i += step) {
            const item = repeater.itemAt(i) as WorkloadItem;
            if (item?.workload) {
                item.forceActiveFocus(Qt.ShortcutFocusReason);
                return true;
            }
        }
        return false;
    }

    function focusEdge(first) {
        return focusNear(first ? -1 : repeater.count, first ? 1 : -1);
    }

    Component.onCompleted: updateRows()
    Connections {
        target: tree.host
        function onWorkloadsChanged() { tree.updateRows(); }
    }

    ListModel { id: keysModel }

    Repeater {
        id: repeater
        model: tree.host.workloadsExpanded || tree.host.workloadsClosing ? keysModel : null
        delegate: WorkloadItem {
            required property string entryKey
            required property int index
            objectName: workload ? "workloadRow" : "workloadGroup"
            workload: tree.records[entryKey] ?? null
            heading: tree.groupName(entryKey)
            onStepRequested: step => {
                if (!tree.focusNear(index, step))
                    tree.host.workloadNavigate(step < 0 ? 0 : 1);
            }
        }
    }

    readonly property real issueHeight: issueLine.height

    Item {
        id: issueLine
        width: tree.width
        visible: issueLabel.text !== ""
        height: issueLabel.text === "" ? 0 : issueLabel.implicitHeight + 8

        Text {
            id: issueLabel
            objectName: "workloadIssues"
            width: parent.width
            y: 4
            textFormat: Text.PlainText
            text: {
                const info = tree.host.workloadInfo;
                const messages = (info?.issues ?? []).map(issue => tree.issueText(issue)).filter(Boolean);
                if (info?.stale)
                    messages.push(qsTr("Workload list is out of date"));
                return [...new Set(messages)].join(" · ");
            }
            wrapMode: Text.Wrap
            font: tree.host.subFont
            color: Kirigami.Theme.negativeTextColor
            Accessible.name: text
        }
    }

    component WorkloadItem: QQC2.ItemDelegate {
        id: item

        property var workload: null
        property string heading: ""
        property QQC2.Menu contextMenu: null
        readonly property string shortStatus: workload ? Workloads.shortStatus(workload) : ""
        readonly property string unavailableReason: {
            if (!workload || workload.available)
                return "";
            switch (workload.state) {
            case "running": return qsTr("No console");
            case "busy": return shortStatus;
            case "stopped": return qsTr("Stopped");
            default: return qsTr("Not running");
            }
        }
        readonly property bool selected: !!workload && (activeFocus || (contextMenu?.visible ?? false))
        readonly property color ink: selected ? tree.host.selectedInk : Kirigami.Theme.textColor
        signal stepRequested(int step)

        function openWorkload() {
            if (workload?.available)
                tree.host.workloadRequested(workload);
        }

        function add(menu, label, action, enabled) {
            const entry = menuItem.createObject(menu.contentItem, {text: label, run: action, enabled: enabled});
            menu.addItem(entry);
        }

        function showMenu() {
            if (!workload)
                return;
            forceActiveFocus(Qt.PopupFocusReason);
            if (!contextMenu) {
                contextMenu = menuComponent.createObject(item);
                add(contextMenu, Qt.binding(() => {
                    const verb = workload?.runtime ? qsTr("Open Shell") : qsTr("Open Console");
                    return unavailableReason ? qsTr("%1 (%2)").arg(verb).arg(unavailableReason) : verb;
                }), () => item.openWorkload(), Qt.binding(() => !!item.workload?.available));
                if (workload.runtime)
                    add(contextMenu, qsTr("Show Logs"),
                        () => tree.host.workloadRequested(Object.assign({}, item.workload, {logs: true})), true);
                add(contextMenu, qsTr("Copy Name"), () => tree.host.workloadCopy(item.workload.name), true);
                add(contextMenu, qsTr("Copy ID"), () => tree.host.workloadCopy(item.workload.id || String(item.workload.vmid)), true);
                add(contextMenu, qsTr("Refresh"), () => tree.host.workloadsRefresh(), true);
            }
            contextMenu.popup();
        }

        width: tree.width
        padding: 0
        horizontalPadding: 0
        // 7 px around the icon and the mark, up to the right edge of the host's own background.
        leftInset: -3
        rightInset: 3 - tree.host.hPad
        implicitHeight: Math.max(20, nameLabel.implicitHeight + 6)
        hoverEnabled: !!workload
        focusPolicy: workload ? Qt.ClickFocus : Qt.NoFocus
        text: workload?.name ?? heading
        Accessible.role: workload ? Accessible.ListItem : Accessible.Heading
        Accessible.name: workload ? qsTr("%1 — %2").arg(text).arg(shortStatus) : heading
        Accessible.selected: selected
        Accessible.onPressAction: openWorkload()
        onActiveFocusChanged: if (activeFocus && workload) tree.host.workloadFocused(item)
        onDoubleClicked: openWorkload()
        Keys.onReturnPressed: openWorkload()
        Keys.onEnterPressed: openWorkload()
        Keys.onUpPressed: stepRequested(-1)
        Keys.onDownPressed: stepRequested(1)
        Keys.onLeftPressed: tree.host.workloadNavigate(0)
        Keys.onPressed: event => {
            if (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && event.modifiers === Qt.ShiftModifier)) {
                showMenu();
                event.accepted = true;
            }
        }

        TapHandler {
            enabled: !!item.workload
            acceptedButtons: Qt.RightButton
            onTapped: item.showMenu()
        }

        background: Rectangle {
            visible: item.selected || item.hovered
            radius: Look.styled ? Look.radius : 6
            color: Look.styled ? (item.selected ? Look.selected : Look.hover)
                 : item.selected ? Kirigami.Theme.highlightColor
                 : Qt.alpha(Kirigami.Theme.highlightColor, 0.15)
            border.width: Look.styled && item.selected ? 1 : 0
            border.color: Look.accent
        }

        contentItem: Item {
            readonly property bool faded: !!item.workload && (tree.dim(item.workload) || !!tree.host.workloadInfo?.stale)
            opacity: faded && !item.selected ? 0.6 : 1

            Kirigami.Icon {
                id: icon
                x: 4
                width: 16
                height: 16
                anchors.verticalCenter: parent.verticalCenter
                visible: !!item.workload
                source: !item.workload ? "" : item.workload.kind === "qemu" ? "computer" : "package-x-generic"
                fallback: item.workload?.kind === "qemu" ? "network-server" : "folder"
            }

            Text {
                id: nameLabel
                anchors.left: parent.left
                anchors.leftMargin: item.workload ? icon.x + icon.width + 6 : 4
                anchors.right: item.workload ? statusLabel.left : parent.right
                anchors.rightMargin: 6
                anchors.verticalCenter: parent.verticalCenter
                color: item.ink
                font: item.workload ? tree.host.subFont : Qt.font({
                    family: tree.host.subFont.family, pointSize: tree.host.subFont.pointSize, weight: Font.DemiBold
                })
                textFormat: Text.PlainText
                text: item.text
                elide: Text.ElideRight
            }

            Text {
                id: statusLabel
                objectName: "workloadStatus"
                // The mark tells the state too: in a narrow panel the name goes first.
                readonly property real room: Math.min(implicitWidth, parent.width * 0.45)
                visible: !!item.workload && mark.x - tree.host.gap - room - nameLabel.x - 6 >= tree.host.minTitle
                width: visible ? room : 0
                anchors.right: mark.left
                anchors.rightMargin: tree.host.gap
                anchors.verticalCenter: parent.verticalCenter
                textFormat: Text.PlainText
                text: item.shortStatus
                color: item.ink
                font: tree.host.subFont
                elide: Text.ElideRight
            }

            Rectangle {
                id: mark
                objectName: "workloadMark"
                visible: !!item.workload
                x: tree.width - width
                anchors.verticalCenter: parent.verticalCenter
                width: tree.host.sessionMarkSize
                height: width
                radius: 2
                color: {
                    switch (item.workload?.state) {
                    case "running": return tree.host.markColor(Kirigami.Theme.positiveTextColor);
                    case "busy": return tree.host.markColor(Kirigami.Theme.neutralTextColor);
                    case "bad": return tree.host.markColor(Kirigami.Theme.negativeTextColor);
                    default: return "transparent";
                    }
                }
                border.width: item.selected && !Look.styled || color.a === 0 ? 1 : 0
                border.color: item.selected ? tree.host.selectedInk : tree.host.mutedColor
            }
        }

        Loader {
            active: item.hovered && !!item.workload?.status
            sourceComponent: QQC2.ToolTip {
                id: tip
                visible: true
                delay: Kirigami.Units.toolTipDelay
                text: item.workload?.status ?? ""
                contentItem: Text {
                    text: tip.text
                    textFormat: Text.PlainText
                    font: tip.font
                    color: tip.palette.toolTipText
                }
            }
        }

        Component {
            id: menuComponent
            QQC2.Menu { objectName: "workloadMenu" }
        }

        Component {
            id: menuItem
            AppMenuItem {}
        }
    }
}
