// Benchmark: two visible ExternalSession + QMLTermWidget pairs side by side (ids 1 and 2),
// the same session path the app uses; the views paint (offscreen or a real window). Rust
// drives everything; this file owns the session objects, the views and the exit rule: the
// bench kills both children when it is done, and both sessions' EOFs (finished) quit.
import QtQuick
import Termigator.Terminal

Window {
    id: root

    width: 1000
    height: 620
    visible: true
    color: "black"
    title: "PTY latency benchmark"

    ExternalSession {
        id: ext1

        sessionId: 1
        historySize: 2000
        monitorActivity: true
    }

    ExternalSession {
        id: ext2

        sessionId: 2
        historySize: 2000
        monitorActivity: true
    }

    Row {
        anchors.fill: parent

        QMLTermWidget {
            id: term1

            width: parent.width / 2
            height: parent.height
            session: ext1
            font.family: "JetBrainsMono Nerd Font"
            font.pointSize: 11
            focus: true

            Component.onCompleted: forceActiveFocus()
        }

        QMLTermWidget {
            id: term2

            width: parent.width / 2
            height: parent.height
            session: ext2
            font.family: "JetBrainsMono Nerd Font"
            font.pointSize: 11
        }
    }

    function maybeQuit() {
        if (ext1.finished && ext2.finished)
            Qt.quit();
    }

    Connections {
        target: ext1

        function onFinishedChanged() {
            root.maybeQuit();
        }
    }

    Connections {
        target: ext2

        function onFinishedChanged() {
            root.maybeQuit();
        }
    }
}
