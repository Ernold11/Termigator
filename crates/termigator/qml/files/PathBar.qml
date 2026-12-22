import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// The folder bar shared by the Files panel, a Commander side and the local pane:
// Up, Home, an optional middle slot, the path field, Bookmarks and an optional trailing slot.
RowLayout {
    id: root

    required property string upName
    required property string homeName
    required property string pathName
    required property string bookmarksName
    property bool showBookmarks: true
    required property string cwd
    required property string placeholder
    property string bookmarksTip: qsTr("Bookmarked folders")
    property Component leading
    property Component middle
    property Component trailing
    property real middleMaximumWidth: Infinity
    required property var goUp
    required property var goHome
    required property var goTo
    required property var bookmarks

    readonly property alias pathField: pathInput
    readonly property alias bookmarkButton: bookmarkBtn
    readonly property var middleItem: middleLoader.item
    readonly property var trailingItem: trailingLoader.item

    spacing: 2

    Component.onCompleted: pathInput.text = root.cwd
    onCwdChanged: if (pathInput)
        pathInput.text = root.cwd

    Loader {
        id: leadingLoader

        sourceComponent: root.leading
        // qmllint disable missing-property
        Layout.preferredWidth: item && item.visible ? item.implicitWidth : 0
        // qmllint disable missing-property
        Layout.preferredHeight: item && item.visible ? item.implicitHeight : 0
    }
    QQC2.ToolButton {
        objectName: root.upName
        icon.name: "go-up"
        text: qsTr("Parent folder")
        display: QQC2.AbstractButton.IconOnly
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.text: text
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        onClicked: root.goUp()
    }
    QQC2.ToolButton {
        objectName: root.homeName
        icon.name: "go-home"
        text: qsTr("Home folder")
        display: QQC2.AbstractButton.IconOnly
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.text: text
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        onClicked: root.goHome()
    }
    Loader {
        id: middleLoader

        sourceComponent: root.middle
        Layout.maximumWidth: root.middleMaximumWidth
        // qmllint disable missing-property
        Layout.preferredWidth: item && item.visible ? item.implicitWidth : 0
        // qmllint disable missing-property
        Layout.preferredHeight: item && item.visible ? item.implicitHeight : 0
    }
    QQC2.TextField {
        id: pathInput

        objectName: root.pathName
        Layout.fillWidth: true
        placeholderText: root.placeholder
        placeholderTextColor: Qt.alpha(Kirigami.Theme.textColor, 0.65)
        onAccepted: root.goTo(text)
    }
    QQC2.ToolButton {
        id: bookmarkBtn

        objectName: root.bookmarksName
        visible: root.showBookmarks
        icon.name: "bookmarks"
        text: root.bookmarksTip
        display: QQC2.AbstractButton.IconOnly
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.text: text
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        onClicked: root.bookmarks()
    }
    Loader {
        id: trailingLoader

        sourceComponent: root.trailing
        // qmllint disable missing-property
        Layout.preferredWidth: item && item.visible ? item.implicitWidth : 0
        // qmllint disable missing-property
        Layout.preferredHeight: item && item.visible ? item.implicitHeight : 0
    }
}
