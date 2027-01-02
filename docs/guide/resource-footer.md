---
title: Resource footer
description: The row with CPU, memory, disk and network for the active pane.
---

# Resource footer

The main window's status bar shows how busy the active pane's machine is, with the tab's title
(in Commander, the active side's machine) beside the numbers and in the tooltip. It stays available when the side panel is hidden.

<figure>
<img src="../images/footer.png" width="488" height="22" alt="The footer names web-02 and shows its CPU, RAM and disk use and the network download and upload rates">
<figcaption>CPU, memory, disk, and network down and up. Point at it for sizes in GB.</figcaption>
</figure>

It refreshes every 5 seconds while it is visible. Above 80% a value turns to the warning colour and its icon becomes a
triangle; above 90% it turns red. In a narrow window the graphs disappear first, then the network rates, then the tab title.

## Where it appears

By default only the active pane's machine is read in the main window. To show a row under each terminal
or file list instead, choose **In every pane** under **Settings → Configure Termigator… → Appearance → Footer shown:**
(or set `window.resource_footer_per_pane: true`). Detached windows keep their own footers in either mode.

| Machine | From Linux | From Windows | From macOS |
|---|---|---|---|
| This computer | Yes | Yes | No |
| SSH host (Linux) | Yes | Yes, with an extra connection | Yes |
| SSH host (other systems) | No | No | No |

The row is hidden whenever there is no data, for example on a host without Linux's `/proc`.

**Footer style** on the same page is **Colorful** or **Quiet (color only on warnings)**.

## Turn it off

Untick **Settings → Configure Termigator… → Appearance → Resource footer (CPU, RAM, disk, network)**, or set
`resource_footer: false` under `window` in the configuration. Nothing is read then, no extra connection is opened, and
connections the footer had are closed.

## The extra connection on Windows

On Linux and macOS the footer reads its numbers through the terminal's existing connection. OpenSSH on Windows cannot
share a connection, so the footer **opens one more per host**. You will see an additional login in the server's logs.

- It connects only after a session to the host has logged in or Files has listed a folder there.
- It closes when the last session and Files view for that host are closed.
- If the server refuses the login, it does not try again while sessions to that host stay open.
- It is not shown if you type the password, key passphrase or 2FA code by hand, or if the shell does not report its
  folder (folder tracking off, or an entry with its own remote command).

The [container list](containers.md) on Windows is read over this connection too.
