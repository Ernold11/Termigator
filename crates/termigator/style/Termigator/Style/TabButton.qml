import QtQuick
import QtQuick.Controls.impl
import QtQuick.Templates as T
import Termigator.Look

// The tab in front looks like the chosen row of the host list: a tint and a frame. The frame only
// where the keyboard is: a terminal's tab in a pane without the focus has a weaker tint alone. A
// labelled terminal's tab takes its label's colour in place of the accent.
T.TabButton {
    id: control

    // Set on a terminal's tab (PaneView.qml).
    readonly property var self: control // var: the property is not the style's own
    readonly property var paneActive: self.activePane
    readonly property bool strong: checked && paneActive === true
    // Hosts / Files, segments of one switch (ShellWindow.qml).
    readonly property bool section: self.sectionTab === true
    // {fill} of the tab's label (PaneView.qml), undefined without one.
    readonly property var paint: self.labelPaint
    readonly property color tone: paint ? paint.fill : Look.accent
    readonly property bool framed: strong || section && checked
    // Its title and close button read it.
    readonly property color ink: checked ? Look.text : Look.muted

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: Math.max(implicitContentHeight + topPadding + bottomPadding, 32)
    padding: 6
    horizontalPadding: 14
    spacing: 7
    hoverEnabled: true
    // Only the pointer coming and going fades.
    property real hoverMix: hovered ? 1 : 0
    Behavior on hoverMix {
        enabled: Look.motion > 0
        NumberAnimation {
            duration: Look.ms(80)
        }
    }
    icon.width: 16
    icon.height: 16
    icon.color: ink
    font.weight: checked ? Font.DemiBold : Font.Normal

    contentItem: IconLabel {
        spacing: control.spacing
        mirrored: control.mirrored
        display: control.display
        icon: control.icon
        text: control.text
        font: control.font
        color: control.ink
    }

    background: Item {
        Rectangle {
            anchors.fill: parent
            anchors.leftMargin: 2
            anchors.rightMargin: 2
            radius: Look.radius
            color: control.framed ? Look.tint(control.tone, 0.26)
                : control.checked ? Look.tint(control.tone, 0.14)
                : Qt.alpha(Look.hover, Look.hover.a * control.hoverMix)
            border.width: control.framed ? 1 : 0
            border.color: control.tone

            FocusRing {
                owner: control
                // The frame has the tone already.
                border.color: control.framed ? Look.text : control.tone
            }
        }
    }
}
