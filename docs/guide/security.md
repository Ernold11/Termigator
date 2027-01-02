---
title: Security
description: What Termigator protects, what it does not, and which connections it makes.
---

# Security

This page says what Termigator protects and what it does not. To report a vulnerability, follow
[SECURITY.md](https://github.com/Ernold11/Termigator/blob/main/SECURITY.md); please do not open a public issue.

In short:

- Saved passwords are plain text until you set a master password.
- The connections are as secure as OpenSSH, FreeRDP and the other programs that make them. Keep those up to date.
- Anyone who can run programs as your user can reach what you can reach.
- Apart from your own hosts, the only server Termigator contacts is GitHub, to look for updates. You can turn that off.

## Trust model

Termigator runs as your user and starts other programs: OpenSSH, FreeRDP, a VNC viewer and so on. It trusts two things:

- **Your user account.** Anything running as you, or as an administrator or root, can read your files and the
  app's memory and environment. Termigator does not defend against that.
- **Its configuration files.** They can define commands to run (favorites, terminal template, client programs,
  extra SSH arguments, startup commands). Whoever can change them can run code as you, so do not load a
  configuration or backup from someone you do not trust.

On start Termigator makes its config folder and the two main YAML files accessible to your user only, where
the system allows it.

## Saved passwords

- **Without a master password they are plain text** in `session.yaml` (and in `config.yaml` for credentials).
  Termigator asks before it saves the first password this way and remembers your consent as
  `window.plain_passwords_ok` in `config.yaml`. Set it to `false` to be asked again.
- With one (**Tools → Master password…**), each password is encrypted with AES-256-GCM. The key comes from
  your master password with scrypt. The master password is not stored and cannot be recovered.
- For entries, the encrypted value is tied to protocol, host, port, user and serial device, so it cannot be
  moved to another target by editing the file. Changing the entry in Termigator encrypts the password again for
  the new target, which needs the master password.
- Only `password` values are encrypted. Host names, user names, commands, snippets and the rest of the
  configuration stay readable.
- After unlocking, the key stays in memory while Termigator runs. Its memory is locked, so the system does not
  write it to swap; if the system refuses the lock, Termigator says so on its standard error output and works on.
- **Tools → Lock saved passwords** wipes the key, and so does a coming sleep or, if you turn it on, a time without
  input ([how](passwords.md#lock-the-saved-passwords)). It also drops the passwords typed into Files and those kept for
  finished transfers. It does not end what is connected: an open session stays open, and while OpenSSH keeps a
  shared connection to a host, Files still reaches that host. Copies the interface made of a password you typed are
  released, not overwritten.
- On macOS nothing locks before a sleep. On Windows computers with Modern Standby Termigator asks to be told about
  a sleep, but Microsoft does not promise that every one is announced.
- Keeping the key out of swap does not cover hibernation (all memory goes to disk), crash dumps, the short-lived copies made while
  a password is opened, the master password in the text field you typed it into, or the opened passwords.
- **Encrypt the whole disk, swap included**, if someone else could get hold of the computer or its disk. That
  covers what reaches the disk in these cases, and also passwords saved as plain text. It protects a computer
  that is switched off or hibernated, not one that is running and unlocked.
- A weak master password can be guessed by someone who has a copy of the files.
- Setting a master password does not change older backups or `*.before-restore` files. Delete those, or keep
  them as secret as the passwords in them.

VNC and telnet entries do not store passwords. Mosh entries cannot use one.

## How a password reaches the program

Passwords are not put on command lines.

| Case | Way |
|---|---|
| SSH terminal tab | OpenSSH asks Termigator's built-in helper (askpass) over a private local channel |
| SSH in the background (files, copies, tunnels) on Linux | `sshpass`, through the `SSHPASS` environment variable |
| The same on Windows and macOS, or through a jump host | the built-in helper |
| RDP with FreeRDP | piped to its standard input from an environment variable |
| RDP with Windows Remote Desktop | encrypted for your Windows account in a temporary `.rdp` file, deleted after 20 seconds (it can stay if Termigator quits first) |
| RDP in a tab (Windows) | handed to the Windows Remote Desktop control inside the app |

With the helper, the environment holds a channel name and a token, not the password; a process running as you
could use them to ask for it. Environment variables are readable by your own processes and by root.

A saved password through a jump host needs OpenSSH 8.4 or newer. It is answered only to the target's own
prompt, not the jump host's.

## Host keys and certificates

- SSH host key checking is OpenSSH's own, with your `~/.ssh/config` and `known_hosts`. A new key is asked
  about in the terminal tab. The Files panel cannot ask: connect in a tab first.
- `strict_host_key_checking: no` or `off` on an entry weakens this protection.
- RDP with a saved password through FreeRDP cannot ask about a certificate, so the first one seen is
  trusted and a changed one is refused. A certificate option of your own in the extra arguments replaces this.
- Telnet, and VNC depending on your viewer and server, are not encrypted. Use them only on networks you trust
  or through an SSH tunnel.

## What connects where

- **Your hosts**, when you open a session, a file panel, a tunnel, a connection test or a network tool.
- **Container lists:** while the Hosts list is visible, Termigator runs `docker`, `podman` or `pvesh` on connected hosts
  over the existing connection (on Windows, the resource footer's). See [Containers](containers.md).
- **Availability checks**, only if you turn them on: a TCP connection to the port of listed hosts, without a login.
- **At startup:** tunnels set to **Start with Termigator**, and restored tabs if you turned on reopening the
  last session.
- **One login is shared** between terminal and files on Linux and macOS (OpenSSH ControlMaster). The shared
  connection stays open for 60 seconds after its last use.
- **Windows:** OpenSSH cannot share it, so the files panel connects separately, and the
  [resource footer](resource-footer.md) **opens one extra connection per host** after a session there has
  logged in. The server's logs show these logins.
- **GitHub:** the update check asks `api.github.com` for the latest release at startup and every three hours.
  GitHub sees your IP address and the Termigator version. Turn it off under **Settings → Configure
  Termigator… → Application**; **Help → Check for Updates…** still works when you ask.

The installed Windows version can download and install an update after you choose it. It checks the
installer's signature against a key built into the app
([details](https://github.com/Ernold11/Termigator/blob/main/packaging/windows/UPDATES.md)). The installer
itself is not Authenticode-signed, so [check your first download](install.md#check-the-download).

## Other things to know

- **Session logs and recordings** contain whatever the terminal showed, including any secret printed there.
  They are not encrypted.
- **Clipboard:** by default a program in the terminal, also on a remote host, can set your clipboard
  (OSC 52). Turn it off in the Clipboard settings, or with `launch.allow_clipboard_write: false`.
  A container's log can never set it.
- **Agent forwarding** lets the remote host's administrator use your SSH keys while you are connected. Enable
  it only for hosts you trust.
