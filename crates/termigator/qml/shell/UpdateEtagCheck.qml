import QtQuick
import Termigator

// Smoke-only check (tests/update_smoke.rs, etag_*): TERMIGATOR_UPDATE_URL is a local HTTP server that
// answers 200 with an ETag, then 304 when If-None-Match matches, then 403 with GitHub's rate-limit
// headers. The banner shows 9.9.9 after the first answer and again after the 304 (from the stored
// answer); two start() calls in a row send one request; the 403 shows nothing. Prints "etag: ok".
Item {
    id: check

    required property var shell
    readonly property var banner: shell.updates
    property int answers: 0

    function fail(msg) {
        console.error("etag: " + msg);
        Qt.exit(1);
    }

    Connections {
        target: check.banner

        // Emitted before the banner takes the release: look once its handler is done.
        function onChecked() {
            Qt.callLater(check.step);
        }
    }

    function step() {
        const b = check.banner;
        check.answers++;
        if (check.answers === 1) {
            // The automatic check at startup: 200 with an ETag.
            if (b.version !== "9.9.9" || !b.offer || b.offer.version !== "9.9.9")
                return check.fail("200: " + b.version);
            b.version = "";
            b.start();
            b.start(); // still in flight: no second request
        } else if (check.answers === 2) {
            if (b.version !== "9.9.9" || !b.offer || b.offer.version !== "9.9.9")
                return check.fail("304 did not reuse the stored answer: " + b.version);
            b.version = "";
            b.start();
        } else if (check.answers === 3) {
            if (b.version !== "")
                return check.fail("rate limit shown as a release: " + b.version);
            console.log("etag: ok");
            Qt.exit(0);
        }
    }

    Timer {
        interval: 30000
        running: true
        onTriggered: check.fail("timed out after " + check.answers + " answers")
    }
}
