---
title: Import and backup
description: Bring in sessions from other programs, and move or restore your configuration.
---

# Import and backup

## Import from other programs

Choose the source under **File → Import**:

| Menu item | Reads |
|---|---|
| **MobaXterm sessions…** | An exported `.mxtsessions` or `.ini` file; on Windows also MobaXterm's own sessions |
| **PuTTY sessions…** | The saved sessions of PuTTY, or a `.reg` export |
| **SuperPuTTY sessions…** | `Sessions.xml` |
| **Remmina profiles…** | SSH, SFTP, RDP and VNC profiles (Linux) |
| **~/.ssh/config hosts…** | Every `Host` alias |

Passwords are not imported. MobaXterm sessions that log in with one of its saved credentials lose that link, so
check their user name; the import lists them.

From a file you pick, Termigator leaves out what could run a program on this computer or hand the server your SSH agent
or display: such options of an `ssh_config`, and agent and X11 forwarding of PuTTY, SuperPuTTY and Remmina sessions. The
result lists them, so you can add them back if you trust the file.

On Windows, Termigator asks before it reads the sessions of PuTTY, SuperPuTTY or MobaXterm. Security software on
company computers may report such access as an attempt to steal remote session data.

## Back up and restore

**File → Export → Back up settings and connections (zip)…** saves `config.yaml` and `session.yaml` in one file.

To put a backup back, or move to another computer, choose **File → Import → Restore settings and connections
(zip)…**. It replaces the current files, keeps them as `*.before-restore` and restarts Termigator. If one of the files cannot be
written, both go back to what they were.

> [!WARNING]
> A backup holds passwords the way they are stored: plain text if you have no
> [master password](passwords.md). Restore only backups you trust, because a configuration can contain commands to run.

## Export to OpenSSH

**File → Export → SSH hosts as ssh_config…** writes your SSH entries to a file, without passwords. Add an `Include`
line for it to `~/.ssh/config` to use the same host names on the command line.
