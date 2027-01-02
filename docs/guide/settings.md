---
title: Settings
description: What each settings page controls, and the options worth knowing.
---

# Settings

Open the settings with **Settings → Configure Termigator…** or <kbd>Ctrl+,</kbd>.

<figure class="dialog">
<img src="../images/settings.png" width="792" height="905" alt="The settings window on the Appearance page, with terminal font, colour scheme, opacity, panel side, interface colours and accent">
<figcaption>The Appearance page. Changes that need a restart say so, and Termigator offers to restart for you.</figcaption>
</figure>

| Page | What it controls |
|---|---|
| **Appearance** | Terminal font, colour scheme, transparency and cursor; side of the Hosts / Files panel; interface style, theme, light or dark, accent colour; host list, active pane line, animations and resource footer |
| **Terminal** | Scrollback, bell, folder tracking for Files, the local shell and the external terminal |
| **Clipboard** | Copy on select, right-click and middle-click paste, the question before a multi-line paste |
| **Logging** | Automatic session logs: file name, plain text, timestamps |
| **Connections** | Timeouts, host availability checks, RDP and VNC programs, the editor for remote files |
| **Labels** | Names and colours of labels, **Ask before closing**, the frame around the terminal, the label's name in the host list |
| **Application** | Start-up, hosts and tabs, tray, close button, update check, locking of saved passwords |

## Themes

**Settings → Configure Termigator… → Appearance → Interface style: Termigator** is the program's own look. New
installations start with it; an existing one keeps its look and is offered the new one once.

It has twelve themes: Termigator (the default), Neutral, Breeze, Black, Navy, Windows 11, Catppuccin, Rosé Pine, Tokyo
Night, Kanagawa, Gruvbox and Vesper. The last four are dark only; the others have a light half too. The **accent
colour** is the theme's own, the desktop's or one you pick. Themes, light or dark and the accent change at once. Another
interface style needs a restart. The terminal stays dark in every theme, unless you choose a colour scheme for it.

<figure>
<img src="../images/themes.png" width="1200" height="640" alt="The main window shown in several themes of the Termigator style, dark and light">
<figcaption>The same window in different themes.</figcaption>
</figure>

## Worth knowing

- **Reopen the last session's tabs and splits on start** (Application) brings your workspace back. Remote sessions
  connect again; local shells start fresh.
- **New tab asks where to connect** (Application) shows your hosts when you press <kbd>Ctrl+Shift+T</kbd>, instead of opening
  a local shell.
- **Let programs copy to the clipboard** (Clipboard) is on. Programs on a remote host can then set your clipboard, but
  never read it.
- **Scrollback** (Terminal) can be unlimited. A very chatty session then uses a lot of memory.
- **Line over the active pane when the window is split** (Appearance) shows where you type. It is on by default.
- **Animations** (Appearance) can be turned off. With animations off in KDE or Windows there are none in Termigator either.
- **Ask before closing** (Labels) is set per label and is on for Production.
- **Resource footer (CPU, RAM, disk, network)** (Appearance) is on. **Footer shown:** defaults to **Once, for
  the active pane** in the status bar; choose **In every pane** for a row under each terminal or file list.
  **Footer style** is **Colorful** or **Quiet**, which colours only warnings. With the footer off, nothing is measured
  and no [extra connection](resource-footer.md) is opened.
- An SSH entry can override the font and colour scheme under **Appearance**, and keepalive under **Jump host and network**.

## Tray and window

With **Show an icon in the system tray (a click shows / hides the window)** turned on, the close button asks whether
to hide the window in the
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
