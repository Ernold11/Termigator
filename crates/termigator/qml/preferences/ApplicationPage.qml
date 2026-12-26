import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// The Application preferences page.
PrefPage {
    title: qsTr("Application")

    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Startup")
    }
    PrefCheck {
        key: "session_restore"
        text: qsTr("Reopen the last session's tabs and splits on start")
        tip: qsTr("Passwords are never stored for this — saved / encrypted entries are reused.")
    }
    // window.single_instance: read by each new start (src/lib.rs), so it applies from the next
    // start without restarting this one.
    PrefCheck {
        key: "single_instance"
        text: qsTr("Allow only one application instance")
        tip: qsTr("Starting Termigator again brings this window forward — also from the system tray or\nminimized — instead of opening a second one. Sessions, transfers and tunnels keep running.")
    }
    PrefHint {
        text: qsTr("Applies from the next start, no restart needed. Termigator windows already open stay open.")
    }
    PrefCheck {
        key: "check_updates"
        text: qsTr("Check for new versions on GitHub (at startup and every few hours)")
        tip: qsTr("Asks GitHub for the latest release; a newer one shows a banner with a link. Nothing is downloaded.")
    }
    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Hosts and tabs")
    }
    PrefCheck {
        key: "show_recent"
        text: qsTr("Show Recent connections above the host list")
    }
    PrefCheck {
        key: "remember_folders"
        text: qsTr("Remember which host folders and Recent are expanded")
    }
    // No form label: the spin box and its text sit in the check boxes' column, like they do.
    RowLayout {
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        spacing: Kirigami.Units.smallSpacing

        PrefSpin {
            key: "quick_history_limit"
            from: 0
            to: 200
            special: qsTr("Off")
            Layout.maximumWidth: 160
            tip: qsTr("How many targets the toolbar's Quick connect field remembers (newest first).\nPasswords are never stored; 0 keeps none.")
            Accessible.name: historyLabel.text
        }
        QQC2.Label {
            id: historyLabel

            objectName: "quick_history_label"
            Layout.fillWidth: true
            Layout.preferredWidth: Kirigami.Units.gridUnit * 12
            wrapMode: Text.Wrap
            text: qsTr("Quick connect history (targets remembered)")
        }
    }
    PrefCheck {
        key: "new_tab_picker"
        text: qsTr("New tab asks where to connect")
        tip: qsTr("File → New tab shows saved hosts and recent targets to pick from; Enter on the\nempty field opens the local shell. Off: New tab opens the local shell right away.")
    }
    PrefCheck {
        key: "notify_on_disconnect"
        text: qsTr("Notify when a session ends on its own")
        tip: qsTr("A window with the host's reachability and a Reconnect button. Off by default: the\ndead tab itself shows “Session stopped” (R restart, Enter close, S save output).")
    }
    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Window")
    }
    PrefCheck {
        key: "always_on_top"
        text: qsTr("Keep the window always on top")
    }
    PrefCheck {
        key: "tray_icon"
        text: qsTr("Show an icon in the system tray (a click shows / hides the window)")
    }
    PrefCheck {
        key: "confirm_close"
        text: qsTr("Confirm closing the window while sessions are running")
    }
    PrefCheck {
        key: "confirm_close_tab"
        text: qsTr("Confirm closing a tab with a running session")
    }
    // window.close_action (termigator_core::close_action); also what "Don't ask again" in the
    // close dialog sets, so "Always ask" brings that dialog back.
    PrefCombo {
        id: closeActionCombo

        key: "close_action"
        enabled: draft["tray_icon"] === true
        model: [
            {
                "text": qsTr("Always ask"),
                "value": "ask"
            },
            {
                "text": qsTr("Always hide in the system tray"),
                "value": "tray"
            },
            {
                "text": qsTr("Always exit the application"),
                "value": "exit"
            }
        ]
        Kirigami.FormData.label: qsTr("Close button:")
    }
    PrefHint {
        // Not the box's `enabled`: that is false while the page is hidden, and the window is sized then.
        text: closeActionCombo.draft["tray_icon"] === true ? qsTr("In the tray, sessions, transfers and tunnels keep running. File → Quit and the tray's Exit always end them. Choose “Always ask” to bring back the question you told not to ask again.") : qsTr("Without the tray icon the close button always exits.")
    }
    // Both work once there is a master password (VaultHost, LockWatch).
    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Saved passwords")
    }
    PrefCheck {
        key: "vault_lock_on_sleep"
        visible: Qt.platform.os !== "osx"
        text: qsTr("Lock saved passwords before the computer sleeps")
        tip: qsTr("With a master password set: it is asked for again after the sleep, when a saved\npassword is needed. Open sessions are not closed.")
    }
    PrefCombo {
        key: "vault_lock_idle_minutes"
        model: [
            {
                "text": qsTr("Never"),
                "value": "0"
            },
            {
                "text": qsTr("5 minutes"),
                "value": "5"
            },
            {
                "text": qsTr("15 minutes"),
                "value": "15"
            },
            {
                "text": qsTr("30 minutes"),
                "value": "30"
            },
            {
                "text": qsTr("60 minutes"),
                "value": "60"
            }
        ]
        Kirigami.FormData.label: qsTr("Lock when idle:")
    }
    PrefHint {
        text: qsTr("Idle: no key press or mouse move in Termigator. Running transfers are waited for. Without a master password there is nothing to lock.")
    }
    Kirigami.Separator {
        Kirigami.FormData.isSection: true
        Kirigami.FormData.label: qsTr("Experimental")
    }
    PrefCheck {
        key: "commander_experimental"
        text: qsTr("Commander tabs (two file columns)")
        tip: qsTr("Experimental and not finished. While off, New Commander Tab asks before turning it on; on, the host menu also has Open in Commander.")
    }
}
