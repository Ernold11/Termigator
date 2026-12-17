import QtQuick
import org.kde.kirigami as Kirigami

PrefPage {
    title: qsTr("Logging")

    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Session logs")
    }
    PrefCheck {
        key: "session_log_auto"
        text: qsTr("Log every remote session automatically")
    }
    PrefField {
        key: "session_log_template"
        placeholderText: "~/termigator-logs/{label}/{date}_{time}.log"
        Kirigami.FormData.label: qsTr("Log file:")
    }
    PrefHint {
        text: qsTr("Placeholders: {label} {host} {user} {date} {time}")
    }
    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Format")
    }
    PrefCheck {
        key: "session_log_strip_ansi"
        text: qsTr("Plain text — strip colors and escape codes")
    }
    PrefCheck {
        key: "session_log_timestamps"
        text: qsTr("Timestamp every line")
    }
}
