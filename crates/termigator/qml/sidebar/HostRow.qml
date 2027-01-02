pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Window
import org.kde.kirigami as Kirigami
import Termigator
import Termigator.Look

// One host-list row: icon · title (DemiBold) over a muted subtitle
// (red for an entry error) · a right-aligned chip, dropped before it squeezes the title; the
// tree arrow sits in the indentation as in the QTreeWidget. Mouse handling is the list's
// (`arrowHit` tells it a press hit the arrow). While `editing` (F2) a field over the title edits
// the name: Enter asks for `commitRequested`, Escape for `cancelRequested`, leaving the field
// commits too (`blur`); the list shows a refused name in `renameError`.
Item {
    id: row

    required property int index
    required property int depth
    required property string kind
    required property string label
    required property string subtitle
    required property string badge
    required property string iconName
    required property string distroColor
    required property string distroGlyph
    required property string distroLogo
    required property bool error
    required property bool expanded
    required property bool hasChildren
    required property string tooltip
    // Recent and pinned shortcuts are no drag source.
    required property bool draggable
    required property bool pinnedShortcut
    // The environment id, its display name and colour; all "" when none.
    required property string environment
    required property string environmentName
    required property string environmentColor
    // The environment comes from a folder above (the name is then drawn only on that folder).
    required property bool environmentInherited

    // One line (a smaller icon and tighter padding, no subtitle or chip; the tooltip has the rest).
    property bool compact: false
    // Draw the label's name (Settings → Labels); off leaves only the colored bar.
    property bool labelBadge: true
    property bool sessionOpen: false
    property bool sessionLost: false
    property bool availabilityEnabled: false
    property var availability: null
    property var workloadInfo: null
    property bool workloadsExpanded: true
    // How much of the row shows, and how far its folder's arrow has turned (0 closed, 1 open):
    // the list animates both while a folder folds.
    property real fold: 1
    property real turn: expanded ? 1 : 0
    // The same for the workloads under a host, folded by the user.
    property real workloadFold: 1
    property bool workloadsClosing: false
    // The search text; the containers it finds are the ones shown, also in a collapsed list.
    property string workloadNeedle: ""
    readonly property var allWorkloads: workloadInfo?.rows ?? []
    readonly property var foundWorkloads: workloadNeedle === "" ? [] : allWorkloads.filter(workload => workload.name.toLowerCase().includes(workloadNeedle))
    readonly property var workloads: foundWorkloads.length > 0 ? foundWorkloads : allWorkloads
    readonly property int runningWorkloads: allWorkloads.filter(workload => workload.state === "running").length
    property bool selected: false
    property bool current: false
    // -1 none, 0 above, 1 on, 2 below (SidebarTree's drop indicator).
    property int dropZone: -1
    // Waiting to be moved by Paste (Ctrl+X): drawn faded, as file managers do.
    property bool cut: false
    property bool editing: false
    property string renameError: ""
    readonly property bool hovered: hover.hovered
    readonly property alias renameField: renameSlot.item
    readonly property HostWorkloadRows workloadTree: workloadRows.item as HostWorkloadRows

    signal commitRequested(string text, bool blur)
    signal cancelRequested
    signal workloadRequested(var workload)
    signal workloadsToggled(bool expanded)
    signal workloadsRefresh
    signal workloadCopy(string text)
    signal workloadNavigate(int delta)
    signal workloadFocused(Item child)

    // The Termigator look: folders as headings without an icon, a filled
    // row.
    readonly property bool own: Look.styled
    // A folder or the Recent header, also an empty one; every other row is a host.
    readonly property bool folder: hasChildren || kind === "group" || kind === "recent"
    readonly property bool heading: own && folder

    readonly property int indentation: 14
    readonly property int hPad: 10
    readonly property int vPad: compact ? 4 : 8
    readonly property int iconSize: compact ? 20 : 24
    // One small size for every host's icon, so the names at a depth line up.
    readonly property bool smallIcons: own
    readonly property int glyphSize: smallIcons ? 16 : iconSize
    readonly property int gap: 9
    readonly property int sessionMarkSize: 8

    // A state's colour as our style draws a small mark: KDE's green is too pale on a light window.
    function markColor(state) {
        return own ? Look.readableAccent(state, Look.side) : state;
    }

    readonly property int minTitle: 46
    readonly property int contentX: indentation * (depth + 1)
    // Keep the label mark clear of every icon, including the edge of a distro badge.
    readonly property int iconLeft: contentX + hPad + (own ? 5 : 0)
    readonly property color selectedInk: own ? Look.selectedText : Kirigami.Theme.highlightedTextColor
    readonly property color titleColor: selected ? selectedInk : heading ? Look.heading : Kirigami.Theme.textColor
    // On our tinted row the full ink: a faded one is weak there.
    readonly property color mutedColor: own && selected ? selectedInk : Qt.rgba(titleColor.r, titleColor.g, titleColor.b, 160 / 255)
    readonly property font baseFont: Kirigami.Theme.defaultFont
    readonly property font titleFont: Qt.font({
        family: baseFont.family,
        pointSize: baseFont.pointSize,
        weight: row.heading ? Font.DemiBold : row.smallIcons ? Font.Medium : row.compact ? Font.Normal : Font.DemiBold
    })
    readonly property font subFont: Qt.font({
        family: baseFont.family,
        pointSize: Math.max(7.5, baseFont.pointSize - 1)
    })
    // A step below the list font, never under 8 pt (the smallest size KDE treats as readable).
    // Not Kirigami.Theme.smallFont: outside Plasma it is the full-size default and overflows the pill.
    readonly property font badgeFont: Qt.font({
        family: baseFont.family,
        pointSize: Math.max(8, baseFont.pointSize - 1.5)
    })
    readonly property bool showSubtitle: !compact && subtitle !== ""
    readonly property int textHeight: fm.height + (showSubtitle ? sfm.height + 2 : 0)
    // The chip only while the title keeps MIN_TITLE pixels. Whole pixels here and in the chip's and
    // the pill's x: native text between two pixels blurs.
    readonly property real chipWidth: Math.ceil(bfm.advanceWidth(badge.trim())) + 14
    // The usual icon (another one was chosen or tells the kind).
    readonly property bool defaultIcon: distroColor === "" && (iconName === "" || /^(network-server|utilities-terminal)(-symbolic)?$/.test(iconName))
    // No icon: a folder.
    readonly property bool plain: heading
    // A labelled folder makes room for its mark before the name.
    readonly property real textLeft: !plain ? iconLeft + glyphSize + gap
                                            : contentX + (environment === "" ? 9 : 15)
    readonly property string sessionDescription: sessionOpen ? qsTr("Open session") : sessionLost ? qsTr("Connection lost") : ""
    readonly property string availabilityDescription: {
        if (!availabilityEnabled || sessionOpen || sessionLost)
            return "";
        if (!availability)
            return qsTr("Availability not checked");
        switch (availability.reason) {
        case "route":
            return qsTr("Availability not checked: reached through a gateway or proxy");
        case "options":
            return qsTr("Availability not checked: custom connection options");
        case "unknown":
            return qsTr("Availability not checked: no direct TCP endpoint");
        default:
            return availability.millis === null ? qsTr("TCP connection to %1 failed").arg(availability.endpoint)
                : qsTr("%1 accepted a TCP connection (%2 ms)").arg(availability.endpoint).arg(Math.round(availability.millis));
        }
    }
    // Reserve the rightmost slot even without a session, so nothing moves when the state changes.
    readonly property real sessionColumnLeft: width - hPad - (kind === "connection" ? sessionMarkSize + gap : 0)
    readonly property real availabilityColumnLeft: sessionColumnLeft - (availabilityEnabled ? availabilityMark.width + gap : 0)
    readonly property real metadataRight: (workloadSlot.visible ? workloadSlot.x - gap : availabilityColumnLeft)
        - (pinnedShortcut ? pinnedMark.width + gap : 0)
    readonly property bool chipShown: !compact && badge.trim() !== "" && metadataRight - chipWidth - gap - textLeft >= minTitle
    // The label's name where it is set, so it does not hang on colour alone; same rule as the chip.
    readonly property real textRight: chipShown ? metadataRight - chipWidth - gap : metadataRight
    readonly property real pillWidth: Math.ceil(bfm.advanceWidth(environmentName)) + 14
    readonly property bool pillShown: labelBadge && (!own || selected || hovered) && environmentName !== "" && !environmentInherited && (textRight - pillWidth - gap) - textLeft >= minTitle

    // On a heading clear of the fill's edge.
    readonly property int arrowShift: heading ? 5 : 0

    NumberAnimation {
        id: workloadAnim

        target: row
        property: "workloadFold"
        duration: Look.ms(120)
        easing.type: Easing.OutCubic
        onFinished: row.finishWorkloadFold()
    }

    function finishWorkloadFold() {
        workloadAnim.stop();
        workloadsClosing = false;
        workloadFold = 1;
    }

    // The user's own toggle: the only one that is animated.
    function setWorkloadsOpen(open) {
        finishWorkloadFold();
        if (Look.motion > 0 && allWorkloads.length <= 60 && foundWorkloads.length === 0 && open !== workloadsExpanded) {
            workloadsClosing = !open;
            workloadFold = open ? 0 : 1;
            workloadAnim.from = workloadFold;
            workloadAnim.to = open ? 1 : 0;
            workloadAnim.start();
        }
        workloadsToggled(open);
    }

    onWorkloadNeedleChanged: finishWorkloadFold()

    function arrowHit(px) {
        return hasChildren && px >= indentation * depth && px < contentX + arrowShift;
    }

    // The attached vertical scroll bar overlays the view: keep the badge out from under it.
    width: ListView.view ? ListView.view.width - (ListView.view.rightMargin || 0) : implicitWidth
    readonly property real bodyHeight: Math.max(textHeight + 2 * vPad, iconSize + 2 * vPad - 2) + (own ? 5 : 0)
    implicitHeight: (bodyHeight + workloadBox.height) * fold
    opacity: fold
    clip: fold < 1

    function focusWorkload(first) {
        // Rows of a closing list are about to go.
        return workloadsExpanded && (workloadTree?.focusEdge(first) ?? false);
    }

    Accessible.role: Accessible.ListItem
    Accessible.name: label
    Accessible.description: [subtitle, environmentName, sessionDescription, availabilityDescription, pinnedShortcut ? qsTr("Pinned") : ""].filter(text => text !== "").join(" — ")
    Accessible.selected: selected

    onEditingChanged: {
        renameError = "";
        // The list is a focus scope: it would hand its focus back to the empty slot.
        if (!editing)
            renameSlot.focus = false;
    }

    FontMetrics {
        id: fm

        font: row.titleFont
    }
    FontMetrics {
        id: sfm

        font: row.subFont
    }
    FontMetrics {
        id: bfm

        font: row.badgeFont
    }

    Item {
        id: body
        width: row.width
        height: row.bodyHeight

        HoverHandler {
            id: hover
        }
    }

    QQC2.ToolTip.visible: hovered && QQC2.ToolTip.text !== "" && row.dropZone < 0
    QQC2.ToolTip.text: [tooltip, sessionDescription, availabilityDescription].filter(text => text !== "").join("\n")
    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

    // The environment's colour down the row's left edge.
    EnvMark {
        objectName: "envMark"
        environment: row.environment
        colorHint: row.environmentColor
        // Ringed on a row filled with the accent, like the dot of a tab.
        x: row.contentX + (row.own ? 5 : 0)
        y: (row.bodyHeight - height) / 2
        z: 1
        width: 4
        height: Math.max(row.bodyHeight - 2 * (row.own ? 8 : 5),
                                       row.distroColor !== "" ? distroBadge.height + 4 : 0)
        radius: width / 2
    }

    Rectangle {
        id: background

        // A folder's covers its arrow too, or the name would touch the edge.
        x: row.heading ? row.indentation * row.depth + 2 : row.contentX + 3
        y: 2
        width: row.width - x - 3
        height: row.bodyHeight - 4
        radius: row.own ? Look.radius : 9
        // Only the pointer coming and going fades.
        property real hoverMix: row.hovered ? 1 : 0
        Behavior on hoverMix {
            enabled: Look.motion > 0
            NumberAnimation {
                duration: Look.ms(80)
            }
        }

        visible: row.selected || hoverMix > 0
        color: row.own ? (row.selected ? Look.selected : Qt.alpha(Look.hover, Look.hover.a * hoverMix)) : row.selected ? Kirigami.Theme.highlightColor : Qt.alpha(Kirigami.Theme.highlightColor, 38 / 255 * hoverMix)
        border.width: row.own && row.selected ? 1 : 0
        border.color: Look.accent
    }

    // Keyboard focus on a row that is not selected.
    Rectangle {
        anchors.fill: background
        radius: background.radius
        visible: row.current && !row.selected
        color: "transparent"
        border.width: 1
        border.color: Kirigami.Theme.focusColor
    }

    Kirigami.Icon {
        id: arrow
        objectName: "folderArrow"

        x: row.indentation * row.depth + (row.indentation - width) / 2 + row.arrowShift
        anchors.verticalCenter: body.verticalCenter
        width: 12
        height: 12
        visible: row.hasChildren
        isMask: row.heading && row.selected
        color: isMask ? row.selectedInk : "transparent"
        source: row.LayoutMirroring.enabled ? "arrow-left" : "arrow-right"
        rotation: (row.LayoutMirroring.enabled ? -90 : 90) * row.turn
    }

    Kirigami.Icon {
        opacity: row.cut ? 0.5 : quiet && !row.selected ? 0.65 : 1
        x: row.iconLeft
        anchors.verticalCenter: body.verticalCenter
        width: row.glyphSize
        height: row.glyphSize
        visible: !row.plain && (row.iconName !== "" || row.smallIcons)
        source: row.iconName || (row.smallIcons ? "network-server" : "")
        fallback: "network-server"
        selected: row.selected && !row.own
        // The usual icon stands back; on the chosen row it takes the ink.
        readonly property bool quiet: row.smallIcons && row.defaultIcon
        // A terminal's picture is a filled square: as a mask it would be a block.
        isMask: quiet && row.selected && !row.iconName.startsWith("utilities-terminal")
        color: isMask ? row.selectedInk : "transparent"
    }

    // A distro badge: rounded brand colour, white logo or initial.
    Rectangle {
        id: distroBadge

        objectName: "distroBadge"
        opacity: row.cut ? 0.5 : 1
        x: row.iconLeft + (row.smallIcons ? 1 : row.iconSize * 0.06)
        anchors.verticalCenter: body.verticalCenter
        width: row.smallIcons ? 14 : row.iconSize * 0.88
        height: width
        radius: row.glyphSize * 0.22
        visible: row.distroColor !== ""
        color: row.distroColor || "transparent"

        Image {
            anchors.centerIn: parent
            width: row.smallIcons ? 10 : row.iconSize * 0.6
            height: width
            sourceSize.width: width * Screen.devicePixelRatio
            sourceSize.height: height * Screen.devicePixelRatio
            visible: row.distroLogo !== ""
            source: row.distroLogo
            fillMode: Image.PreserveAspectFit
        }

        Text {
            anchors.centerIn: parent
            visible: row.distroLogo === ""
            text: row.distroGlyph
            color: "#ffffff"
            font.bold: true
            font.pixelSize: Math.round(row.glyphSize * 0.54)
        }
    }

    Rectangle {
        objectName: "sessionMark"
        visible: row.sessionOpen || row.sessionLost
        opacity: row.cut ? 0.5 : 1
        width: row.sessionMarkSize
        height: width
        radius: 2
        x: row.width - row.hPad - width
        anchors.verticalCenter: body.verticalCenter
        color: row.markColor(row.sessionLost ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.positiveTextColor)
        border.width: row.selected && !row.own ? 1 : 0
        border.color: row.selectedInk
    }

    // Only for a host with containers: a button in each of thousands of rows is slow to make.
    Loader {
        id: workloadSlot

        z: 1
        active: row.allWorkloads.length > 0
        // As the chip: only while the title keeps its room (Left and Right still fold the list).
        visible: active && x - row.gap - row.textLeft >= row.minTitle
        x: row.availabilityColumnLeft - width
        anchors.verticalCenter: body.verticalCenter
        sourceComponent: QQC2.ToolButton {
            id: workloadToggle
            objectName: "workloadToggle"
            enabled: row.foundWorkloads.length === 0
            width: implicitContentWidth + 4
            height: 22
            padding: 2
            horizontalPadding: 2
            focusPolicy: Qt.NoFocus
            text: qsTr("%1 / %2").arg(row.runningWorkloads).arg(row.allWorkloads.length)
            Accessible.name: (row.workloadsExpanded ? qsTr("Collapse workloads") : qsTr("Expand workloads"))
                + " — " + qsTr("%1 of %2 running").arg(row.runningWorkloads).arg(row.allWorkloads.length)
            onClicked: row.setWorkloadsOpen(!row.workloadsExpanded)
            contentItem: Row {
                spacing: 3
                Kirigami.Icon {
                    width: 12
                    height: 12
                    anchors.verticalCenter: parent.verticalCenter
                    source: row.workloadsExpanded ? "arrow-down" : (row.LayoutMirroring.enabled ? "arrow-left" : "arrow-right")
                    isMask: row.selected
                    color: row.selected ? row.selectedInk : "transparent"
                }
                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    text: workloadToggle.text
                    textFormat: Text.PlainText
                    color: row.mutedColor
                    font: row.badgeFont
                }
            }
            background: Rectangle {
                visible: workloadToggle.hovered
                radius: 3
                color: Qt.alpha(row.titleColor, 0.12)
            }
        }
    }

    Rectangle {
        id: availabilityMark

        objectName: "availabilityMark"
        visible: row.availabilityEnabled && !row.sessionOpen && !row.sessionLost && !!row.availability && !row.availability.reason
        x: row.sessionColumnLeft - width
        anchors.verticalCenter: body.verticalCenter
        width: 7
        height: width
        radius: width / 2
        color: "transparent"
        border.width: 1
        border.color: row.availability && row.availability.millis !== null
            ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.negativeTextColor
    }

    Kirigami.Icon {
        id: pinnedMark

        visible: row.pinnedShortcut
        x: row.availabilityColumnLeft - width
        anchors.verticalCenter: body.verticalCenter
        width: 12
        height: width
        source: "pin"
        color: row.mutedColor
    }

    Rectangle {
        id: chip

        visible: row.chipShown
        width: row.chipWidth
        height: Math.ceil(bfm.height) + 2
        radius: height / 2
        x: Math.round(row.metadataRight - width)
        anchors.verticalCenter: body.verticalCenter
        // Ours, on a filled row: an outline, a tint of the ink would cost the text its contrast.
        border.width: row.own && row.selected ? 1 : 0
        border.color: Qt.alpha(row.selectedInk, 0.5)
        color: row.own && row.selected ? "transparent" : row.selected ? Qt.alpha(row.selectedInk, 40 / 255) : Qt.rgba(Kirigami.Theme.highlightColor.r, Kirigami.Theme.highlightColor.g, Kirigami.Theme.highlightColor.b, 28 / 255)

        Text {
            anchors.centerIn: parent
            text: row.badge.trim()
            font: row.badgeFont
            color: row.selected ? row.selectedInk : row.mutedColor
        }
    }

    Rectangle {
        id: pill

        objectName: "labelPill"
        visible: row.pillShown && !row.editing
        opacity: row.cut ? 0.5 : 1
        width: row.pillWidth
        height: Math.ceil(bfm.height) + 2
        radius: height / 2
        x: Math.round(row.textRight - width)
        anchors.verticalCenter: body.verticalCenter
        color: Qt.alpha(row.environmentColor || "transparent", row.own ? 0 : 0.18)
        border.width: row.own ? 0 : 1
        border.color: row.environmentColor || "transparent"

        Text {
            anchors.centerIn: parent
            text: row.environmentName
            font: row.badgeFont
            color: row.titleColor
        }
    }

    Column {
        opacity: row.cut ? 0.5 : 1
        visible: !row.editing
        x: row.textLeft
        width: Math.max(0, (row.pillShown ? pill.x - row.gap : row.textRight) - x)
        anchors.verticalCenter: body.verticalCenter
        spacing: 2

        Text {
            width: parent.width
            height: Math.ceil(fm.height)
            objectName: "hostName"
            text: row.label
            font: row.titleFont
            color: row.titleColor
            elide: Text.ElideRight
            verticalAlignment: Text.AlignVCenter
        }

        Text {
            width: parent.width
            height: Math.ceil(sfm.height)
            visible: row.showSubtitle
            text: row.subtitle
            font: row.subFont
            color: row.selected ? row.selectedInk : (row.error ? Kirigami.Theme.negativeTextColor : row.mutedColor)
            elide: Text.ElideRight
            verticalAlignment: Text.AlignVCenter
        }
    }

    // F2: the name in place. The field is made for the one row that needs it: it is heavy in some styles.
    Loader {
        id: renameSlot

        active: row.editing
        sourceComponent: QQC2.TextField {
            objectName: "renameField"
            x: row.textLeft - leftPadding
            width: Math.max(row.minTitle, row.width - row.hPad - x)
            y: (row.bodyHeight - height) / 2
            font: row.titleFont
            Accessible.name: qsTr("New name")
            QQC2.ToolTip.visible: row.editing && row.renameError !== ""
            QQC2.ToolTip.text: row.renameError
            Component.onCompleted: {
                text = row.label;
                selectAll();
                forceActiveFocus(Qt.ShortcutFocusReason);
            }
            onTextEdited: row.renameError = ""
            // Handled here, so Enter neither reaches the list (it would connect) nor Escape the panel.
            Keys.onReturnPressed: event => {
                event.accepted = true;
                row.commitRequested(text, false);
            }
            Keys.onEnterPressed: event => {
                event.accepted = true;
                row.commitRequested(text, false);
            }
            Keys.onEscapePressed: event => {
                event.accepted = true;
                row.cancelRequested();
            }
            onActiveFocusChanged: {
                if (!activeFocus && row.editing)
                    row.commitRequested(text, true);
            }
        }
    }

    Item {
        id: workloadBox
        objectName: "workloadBox"

        y: row.bodyHeight
        width: row.width
        // The line about an engine that could not be listed stays through the fold.
        readonly property real issueHeight: row.workloadTree?.issueHeight ?? 0
        height: issueHeight + (workloadRows.height - issueHeight) * row.workloadFold
        clip: row.workloadFold < 1

        Loader {
            id: workloadRows
            active: row.workloadInfo !== null
            x: row.smallIcons ? row.textLeft - 4 : row.contentX + row.indentation + row.hPad
            y: workloadBox.height - height
            width: Math.max(0, row.width - x - row.hPad)
            sourceComponent: HostWorkloadRows {
                host: row
            }
        }
    }

    // Drop indicator: a line above / below, a frame around the row for "on".
    Rectangle {
        x: background.x
        width: background.width
        height: 2
        y: row.dropZone === 0 ? 0 : row.height - height
        visible: row.dropZone === 0 || row.dropZone === 2
        color: Kirigami.Theme.highlightColor
    }

    Rectangle {
        anchors.fill: background
        radius: background.radius
        visible: row.dropZone === 1
        color: "transparent"
        border.width: 2
        border.color: Kirigami.Theme.highlightColor
    }
}
