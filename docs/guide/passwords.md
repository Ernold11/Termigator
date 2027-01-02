---
title: Passwords and keys
description: Set a master password, share logins between entries, and decide between passwords and SSH keys.
---

# Passwords and keys

> [!WARNING]
> **Saved passwords are plain text until you set a master password.** Termigator asks before it saves the first one.

SSH keys are the better choice wherever the server accepts them. [SSH and tunnels](ssh.md#keys) shows how to create
one and install it on a host.

## Save the first password

When you save a new password and no master password is set, Termigator asks what to do:

- **Set Master Password…** sets one first, then saves your entry with its password encrypted. Passwords saved
  earlier are encrypted too.
- **Save as Plain Text** saves the password without encryption. Anyone who gets a copy of your configuration or a
  backup can read it. Termigator remembers this answer and does not ask again.
- **Cancel** saves nothing and returns to the form.

You can set a master password at any time later. Passwords you saved before this question existed stay as they are.

## Set a master password

1. Open **Tools → Master password…**.
2. Press **Set master password…** and type it twice.

<figure class="dialog">
<img src="../images/master-password.png" width="562" height="237" alt="The master password window says that saved passwords are stored in plain text because no master password is set">
<figcaption>Without a master password the window warns that saved passwords are not encrypted.</figcaption>
</figure>

Passwords you saved earlier are encrypted too. From then on Termigator asks for the master password once per run, the
first time it needs a saved password.

**If you forget the master password, the saved passwords are lost.** It is not stored anywhere and cannot be
recovered. The connections themselves stay.

An encrypted password is tied to the host, port and user it was saved with. When you change one of them, Termigator
asks for the master password, if you have not entered it yet, and encrypts the password again for the new details.
If you do not have the master password at hand, type the password again.

Removing the master password writes the saved passwords back as plain text.

## Lock the saved passwords

**Tools → Lock saved passwords** makes Termigator forget the master password, as if you had just started it. The
next time a saved password is needed, it asks again. The passwords also lock on their own:

- **Before the computer sleeps** (Linux with systemd-logind, and Windows). On by default.
- **When idle:** after 5, 15, 30 or 60 minutes without a key press or mouse move in Termigator. Off by default. A running
  transfer is waited for.

Both are under **Settings → Configure Termigator… → Application**.

Open sessions, tunnels and the transfers already running go on. A transfer still waiting in the queue, or the second
half of one between two hosts, may fail where the built-in helper hands over the password (Windows, macOS, jump
hosts): retry it. A tab that reconnects by itself waits and says that the saved passwords
are locked; unlock once and all of them connect. Passwords you typed into the Files panel are forgotten too.

A master password does not replace disk encryption. On a laptop, or wherever someone else could get hold of the
disk, encrypt the whole disk and the swap too: [Security](security.md#saved-passwords) says why.

## Share one login between entries

**Tools → Credentials…** stores a named login. Pick it under **Credential** in an SSH or RDP entry. When the password
changes, you change it in one place.

## Where saved passwords work

| Connection | Saved password |
|---|---|
| SSH terminal, files, tunnels | Yes. On Linux, files and tunnels need `sshpass` |
| RDP | Yes |
| Mosh | No, use a key |
| VNC, telnet | No, the viewer or device asks |

[Security](security.md) describes how the passwords are encrypted and handed to the programs that need them.
