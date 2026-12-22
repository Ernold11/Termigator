import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// One settings page: a bold title over a form. Children go
// into the form; label them with Kirigami.FormData.label. It scrolls when the window is lower
// than the page, so nothing ends up under the dialog's buttons.
QQC2.ScrollView {
    id: page

    property string title
    default property alias content: form.data
    // The form every page twins its form to (PreferencesDialog hands each page the Appearance
    // page's one): the label and field columns then line up across all pages.
    property Kirigami.FormLayout sharedForm
    // The page's form, for the dialog to hand to every other page as their twin.
    readonly property alias form: form
    // What the page needs to show without scrolling (PreferencesDialog sizes itself to it).
    readonly property real neededWidth: column.implicitWidth + Kirigami.Units.largeSpacing
    readonly property real neededHeight: column.implicitHeight

    clip: true
    // The scroll bar lies over the form's side margin: taking width would move this page's fields
    // off the line they share with the other pages.
    contentWidth: width
    // The page fills its stack: a ScrollView implicitWidth follows contentWidth (= width), which
    // loops with TabPages' implicitWidth (the largest of its pages).
    implicitWidth: 0
    QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff

    ColumnLayout {
        id: column

        x: Kirigami.Units.largeSpacing
        width: page.width - Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        QQC2.Label {
            text: page.title
            font.bold: true
            font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.25
            Accessible.role: Accessible.Heading
        }

        Kirigami.FormLayout {
            id: form

            wideMode: true
            Layout.fillWidth: true
            // FormLayout adds this form back to the shared one's twins by itself.
            twinFormLayouts: page.sharedForm && page.sharedForm !== form ? [page.sharedForm] : []
        }
    }
}
