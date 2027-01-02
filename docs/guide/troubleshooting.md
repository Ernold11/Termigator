---
title: Troubleshooting
description: Common problems and their fixes, known limitations, and how to report a problem.
---

# Troubleshooting

## Termigator does not start

### "The configuration could not be read"

`config.yaml` or `session.yaml` has a YAML error. The window names the file and the line. Fix the line or move the
file away, then start again. Nothing has been overwritten.

### The AppImage says "cannot mount" or mentions FUSE

Install FUSE 2: `libfuse2t64` on Ubuntu 24.04 and newer, `fuse2` on Arch. Or use a package for your
[distribution](install.md).

## Connections and passwords

### "Password is set but sshpass is not in PATH"

On Linux, files and tunnels need `sshpass` for a saved password. Install it with your package manager, or use an SSH
key.

### "UNPROTECTED PRIVATE KEY FILE"

Other users can read your private key, so OpenSSH refuses it. Termigator works around this with a private copy and
tells you. To fix the file itself, run `chmod 600` on it. On Windows, leave only your own account under **Properties →
Security**.

### I forgot the master password

The saved passwords cannot be recovered. Your connections are still there; enter the passwords again.

## Files

### Files or the connection test fails, but the terminal works

- **The key has a passphrase.** Only a terminal tab can ask for it. Add the key to your agent with `ssh-add`, or with
  **Tools → SSH keys… → Add to agent…**.
- **You have never connected to this host.** Only a terminal tab can ask whether to trust its key. Connect there first.

### Files shows the login user's files after `sudo su`

SFTP cannot switch users. See [After sudo or su](files.md#after-sudo-or-su).

### Folders cannot be synchronized

The server needs GNU `find`. BusyBox, common on routers and in containers, does not have the needed option.

## Containers

### No containers under a host

Choose **Refresh containers** in the host's menu; it says why. See [Containers](containers.md#when-there-is-no-list).

## Window

### The menu bar is missing

It is hidden by default. Its menus are behind the **☰** button in the toolbar. <kbd>Ctrl+Shift+M</kbd> shows the menu bar.

### The global show / hide shortcut does nothing

On Wayland only the desktop can assign global keys. Bind the command `termigator --toggle` in your desktop's
shortcut settings. On KDE that is **System Settings → Shortcuts**.

## Report a problem

Start Termigator from a terminal with `termigator`, repeat the problem and attach the output to an
[issue on GitHub](https://github.com/Ernold11/Termigator/issues), together with the output of
`termigator --version` and your system. Remove host names, user names and passwords first.

Report security problems privately, as described in
[SECURITY.md](https://github.com/Ernold11/Termigator/blob/main/SECURITY.md).

## Known limitations

- Mosh entries cannot use a saved password.
- Packages exist only for x86-64 Linux and Windows, and for Apple Silicon Macs.
- Linux desktops other than KDE Plasma get less testing.
- The macOS build and browsing files as another user are experimental.
- Limits of single features are on their pages: [Files](files.md#limits), [Commander](commander.md#limits),
  [Containers](containers.md),
  [Windows and macOS](windows-macos.md).
