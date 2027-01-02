import QtQuick

// Smoke-only check (tests/editors_smoke.rs, 1908 hosts): each editor opens without a control that
// holds every entry. A ComboBox with ~1900 SSH entries measured each one when the RDP / VNC
// editor opened (4 s on Windows); the gateway field must create only the list rows it shows.
// Counts, not times: the CI machines' timing varies too much to catch that reliably.
Item {
    id: check

    required property var shell
    property var kinds: ["ssh", "rdp", "vnc"]
    property int at: 0
    property var dlg: null

    function all(item, pred, out) {
        out = out || [];
        if (!item)
            return out;
        if (pred(item))
            out.push(item);
        for (const c of item.children)
            all(c, pred, out);
        return out;
    }

    function fail(msg) {
        console.log("termigator smoke: FAIL " + msg);
        Qt.exit(3);
    }

    Timer {
        interval: 500
        repeat: true
        running: true
        onTriggered: {
            if (!check.shell.openEditor)
                return;
            const d = check.dlg;
            if (d) {
                const kind = check.kinds[check.at - 1];
                const combos = check.all(d.contentItem, i => "textRole" in i && "count" in i).map(i => i.count);
                if (combos.some(n => n > 200))
                    return check.fail(kind + " editor: a combo box with " + JSON.stringify(combos) + " items");
                const gw = check.all(d.contentItem, i => i.objectName === "sshGateway")[0];
                if (kind !== "ssh") {
                    if (!gw || gw.names.length < 1881)
                        return check.fail(kind + " editor: gateway names " + (gw ? gw.names.length : "missing"));
                    if (!gw.popup.visible) {
                        d.foldGroups.find(section => section.fields.sshGateway === gw).opened = true;
                        gw.text = ""; // every SSH entry, not the one typed
                        gw.showList(); // the rows are counted on the next tick
                        return;
                    }
                    const rows = gw.list.contentItem.children.length;
                    if (gw.list.count < 1881 || rows > 100)
                        return check.fail(kind + " gateway list: " + rows + " rows made for " + gw.list.count);
                    console.log("termigator smoke: " + kind + " gateway list " + rows + " rows for " + gw.list.count);
                }
                d.close();
                check.dlg = null;
                return;
            }
            if (check.at >= check.kinds.length) {
                console.log("termigator smoke: large editors ok");
                Qt.exit(0);
                return;
            }
            const kind = check.kinds[check.at++];
            check.dlg = check.shell.openEditor(kind, JSON.stringify({
                "label": kind + "-x",
                "protocol": kind,
                "host": "10.0.0.1",
                "user": "u",
                "ssh_gateway": kind === "ssh" ? undefined : "ssh-0005"
            }), "", () => {});
        }
    }

    Timer {
        interval: 50000
        running: true
        onTriggered: Qt.exit(4)
    }
}
