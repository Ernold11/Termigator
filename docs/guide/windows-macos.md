---
title: Windows and macOS
description: What differs from Linux.
---

# Windows and macOS

Termigator is developed on Linux. This page lists what is different elsewhere.

| | Linux | Windows 11 | macOS (experimental) |
|---|---|---|---|
| Sessions in an external terminal | Yes | No | No |
| Files share the terminal's login | Yes | No, a separate login | Yes |
| Notice after `sudo su` in Files | Yes | No | Yes |
| Saved passwords for files and tunnels | Needs `sshpass` | Built in | Built in |
| [Container list](containers.md) | Terminal's connection | Footer's connection | Terminal's connection |
| Serial connections | Yes | Not yet | Yes |
| Port scan in the network tools | Yes | No | Yes |
| Installs its own updates | No | Yes | No |
| [Resource footer](resource-footer.md) for this computer | Yes | Yes | No |

## Windows 11

- The configuration is in `%APPDATA%\termigator\`.
- RDP uses Microsoft's Remote Desktop. It can open in a tab, but full screen, all monitors and shared drives always
  use a separate window.
- Pressing <kbd>Alt</kbd> on its own shows the menu bar.
- The installer is not signed for SmartScreen. [Install](install.md#windows-11) explains how to check it.

## macOS

The build for Apple Silicon is made and started automatically on GitHub's Macs. So far **one user has
reported that it works** on a Mac. One report does not cover much, so expect rough edges and please
[tell us how it goes](https://github.com/Ernold11/Termigator/issues).

- It needs macOS 13 or newer.
- The configuration is in `~/Library/Application Support/Termigator/`.
- RDP and VNC need clients from Homebrew; see [Install](install.md#macos-experimental).
- There is no global show / hide shortcut.
