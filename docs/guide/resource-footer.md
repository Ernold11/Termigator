---
title: Resource footer
description: The row with CPU, memory, disk and network under terminals and file lists.
---

# Resource footer

The row under a terminal or file list shows how busy that machine is.

<figure>
<img src="../images/footer.png" width="770" height="22" alt="Footer with CPU 1%, RAM 41%, disk 41%, and network download and upload rates">
<figcaption>CPU, memory, disk, and network down and up. Point at it for sizes in GB.</figcaption>
</figure>

It refreshes every 5 seconds while it is visible. Above 80% a value turns to the warning colour and its icon becomes a
triangle; above 90% it turns red. In a narrow panel the graphs disappear first, then the network rates.

## Where it appears

| Machine | From Linux | From Windows | From macOS |
|---|---|---|---|
| This computer | Yes | Yes | No |
| SSH host (Linux) | Yes | Yes, with an extra connection | Yes |
| SSH host (other systems) | No | No | No |

The row is hidden whenever there is no data, for example on a host without Linux's `/proc`.

## Turn it off

Untick **Settings → Configure Termigator… → Appearance → Resource footer under terminals and file lists**, or set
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
