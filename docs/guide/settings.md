---
title: Settings
description: What each settings page controls, and the options worth knowing.
---

# Settings

Open the settings with **Settings → Configure Termigator…** or <kbd>Ctrl+,</kbd>.

<figure class="dialog">
<img src="../images/settings.png" width="600" height="709" alt="The settings window on the Appearance page, with terminal font, colour scheme, opacity, panel side, interface colours and accent">
<figcaption>The Appearance page. Changes that need a restart say so, and Termigator offers to restart for you.</figcaption>
</figure>

| Page | What it controls |
|---|---|
| **Appearance** | Terminal font, colour scheme and transparency; side of the Hosts / Files panel; light or dark interface and accent colour |
| **Terminal** | Scrollback, bell, folder tracking for Files, the local shell and the external terminal |
| **Clipboard** | Copy on select, right-click and middle-click paste, the question before a multi-line paste |
| **Logging** | Automatic session logs: file name, plain text, timestamps |
| **Connections** | Timeouts, RDP and VNC programs, the editor for remote files |
| **Labels** | Names and colours of labels, the frame around the terminal |
| **Application** | Start-up, tabs, tray, close button, update check, experimental features |

## Worth knowing

- **Reopen the last session's tabs and splits on start** (Application) brings your workspace back. Remote sessions
  connect again; local shells start fresh.
- **New tab asks where to connect** (Application) shows your hosts when you press <kbd>Ctrl+Shift+T</kbd>, instead of opening
  a local shell.
- **Let programs copy to the clipboard** (Clipboard) is on. Programs on a remote host can then set your clipboard, but
  never read it.
- **Scrollback** (Terminal) can be unlimited. A very chatty session then uses a lot of memory.
- **Resource footer under terminals and file lists** (Appearance) is on. Off, nothing is measured and no
  [extra connection](resource-footer.md) is opened.
- A host can override font, colour scheme and keepalive on the **Session** tab of its entry.

## Tray and window

With **Show an icon in the system tray (a click shows / hides the window)** turned on, the close button asks whether to hide the window in the
tray or exit. Sessions, transfers and tunnels keep running while the window is hidden. <kbd>Ctrl+Shift+Q</kbd> always quits.

To show and hide Termigator with a global key, bind this command in your desktop's shortcut settings (on KDE:
**System Settings → Shortcuts**):

```bash
termigator --toggle
```

`termigator --show` brings the running window to the front.

## Updates

Termigator asks GitHub for a newer release at startup and every three hours, and shows a banner when there is one.
Nothing is downloaded until you ask. Turn the check off with **Check for new versions on GitHub (at startup and every
few hours)** on the Application page. **Help → Check for Updates…** works either way.

A Windows installation made by the installer can update itself. It checks the signature of the download first; see
[how updates work](https://github.com/Ernold11/Termigator/blob/main/packaging/windows/UPDATES.md).
