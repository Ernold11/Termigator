pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami

// A check box bound to one key of the dialog's draft.
QQC2.CheckBox {
    id: box

    required property string key
    // The settings window these controls live in, typed so qmllint checks draft / edit() / ok().
    readonly property PrefWindow prefsWindow: Window.window as PrefWindow
    property string tip
    readonly property var draft: prefsWindow ? prefsWindow.draft : ({})

    objectName: key
    // A long label wraps inside the form instead of widening it past the page.
    Layout.fillWidth: true
    Layout.minimumWidth: 0
    Layout.preferredWidth: Kirigami.Units.gridUnit * 8
    checked: draft[key] === true
    onToggled: prefsWindow.edit(key, checked)
    // The KDE style wraps by itself, the others do not.
    Component.onCompleted: {
        const label = contentItem as Text;
        if (label)
            label.wrapMode = Text.Wrap;
        else // org.kde.breeze: an icon and label layout that only elides
            contentItem = wrappedLabel.createObject(box);
    }

    Component {
        id: wrappedLabel

        QQC2.Label {
            leftPadding: box.mirrored ? 0 : box.indicator.width + box.spacing
            rightPadding: box.mirrored ? box.indicator.width + box.spacing : 0
            text: box.text
            wrapMode: Text.Wrap
            verticalAlignment: Text.AlignVCenter
            Accessible.ignored: true
        }
    }
    QQC2.ToolTip.text: tip
    QQC2.ToolTip.visible: tip !== "" && hovered
    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
}
