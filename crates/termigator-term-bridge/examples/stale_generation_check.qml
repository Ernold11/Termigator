import QtQuick
import Termigator.Terminal.Spike

// Deterministic test driver for the generation-gated bridge (plan rev. 8 §9, commit 3): the
// real GhosttySession objects the stale_generation_check example drives through the test-only
// debug seams. Every test owns its session id, so the proof counter (staleDrops) never
// interferes. All sessions are attached in feed mode (no pty needed); id 20 lives in a Loader
// so T20 can destroy and re-create the incarnation that holds it.
//
// The handlers below are the reentrant actors the deterministic tests bind:
// - s17 onAttachedChanged: sendText — T19's "enqueue input while detached" step (while
//   attached it flushes through the live transport, while detached it is refused by the
//   pre-existing attached() guard, which the test asserts too).
// - s14 onTitleChanged: a reentrant attachFeed inside drainEvents (T16).
// - s18 onAttachedChanged: a reentrant attachFeed during the attach signals themselves (U2).
// - t20Loader: destroy and re-create the id-20 incarnation after its own EOF (T20, E2/E3).
Window {
    id: root

    visible: false
    width: 100
    height: 60
    title: "stale_generation_check"

    // One-shot guards: each reentrant actor fires at most once, ever (the recursion stays at
    // depth two; the guard is set *before* the nested call).
    property bool t16Armed: true
    property bool u2Armed: true

    GhosttySession { id: s7;  sessionId: 7 }
    GhosttySession { id: s8;  sessionId: 8 }
    GhosttySession { id: s9;  sessionId: 9 }
    GhosttySession { id: s10; sessionId: 10 }
    GhosttySession { id: s11; sessionId: 11 }
    GhosttySession { id: s12; sessionId: 12 }
    GhosttySession { id: s13; sessionId: 13 }
    GhosttySession { id: s14; sessionId: 14 }
    GhosttySession { id: s15; sessionId: 15 }
    GhosttySession { id: s16; sessionId: 16 }
    GhosttySession { id: s17; sessionId: 17 }
    GhosttySession { id: s18; sessionId: 18 }
    // T21: the view lays out its grid before the first attach (a tab parked at the ControlMaster
    // gate); the attach must apply that grid, not the 80x24 default.
    GhosttySession {
        id: s21
        sessionId: 21

        Component.onCompleted: resizeTerminal(100, 30, 8, 16)
    }

    // T19: input "enqueued while detached" is the plan's step; the session refuses it (the
    // sendText guard), and the flush the test then invokes must touch nothing.
    Connections {
        target: s17

        function onAttachedChanged() {
            s17.sendText("T19");
        }
    }

    // T16: the reentrant attach happens during a signal emitted inside drainEvents (between
    // its iterations), not inside on_write — the old context is rejected at the next loop top.
    Connections {
        target: s14

        function onTitleChanged() {
            if (root.t16Armed) {
                root.t16Armed = false;
                s14.attachFeed(90);
            }
        }
    }

    // U2: a nested attach during the attach signals themselves. Bounded by the one-shot
    // guard: the nested attach's generation wins, the outer continuation only emits.
    Connections {
        target: s18

        function onAttachedChanged() {
            if (root.u2Armed) {
                root.u2Armed = false;
                s18.attachFeed(88);
            }
        }
    }

    // T20: the id-20 incarnation is destroyed and the id claimed again after its own EOF.
    Loader {
        id: t20Loader

        active: true
        sourceComponent: t20Incarnation
    }
    Component {
        id: t20Incarnation

        GhosttySession {
            sessionId: 20
        }
    }
    Connections {
        target: t20Loader.item

        function onFinishedChanged() {
            // Deferred: never destroy a session while its EOF handler is on the stack.
            Qt.callLater(root.reincarnate);
        }
    }
    function reincarnate() {
        t20Loader.active = false;
        Qt.callLater(function () {
            t20Loader.active = true;
        });
    }
}
