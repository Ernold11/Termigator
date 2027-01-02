---
title: Termigator
description: Free, open-source alternative to MobaXterm for Linux, Windows 11 and, experimentally, macOS. SSH, RDP, VNC, telnet and serial with a terminal, files and containers.
---

# All your servers in one window, with a terminal and their files

<p class="lead">Termigator is a free, open-source alternative to MobaXterm for Linux, Windows 11 and, experimentally,
macOS. It keeps your SSH, RDP, VNC, telnet and serial connections in one window, with a built-in terminal and the files
of your hosts and their containers.</p>

It is MIT licensed, with no paid version, no account and no telemetry. Apart from your own hosts, the only server it
contacts is GitHub, to check for updates, and you can [turn that off](guide/security.md#what-connects-where).

<div class="actions" markdown="1">

[Install Termigator](guide/install.md)
[Getting started](guide/getting-started.md)

</div>

<figure>
<img src="images/main.png" width="1200" height="640" alt="Termigator with a folder tree of hosts on the left, an SSH session to web-01 in the middle, and a local shell above a session to web-02 on the right">
<figcaption>Two SSH sessions and a local shell in split panes. Coloured labels mark production, staging and development hosts.</figcaption>
</figure>

## Who it is for

Admins with many servers, DevOps engineers who work inside containers, and people moving from Windows and MobaXterm who
want to keep their session list.

Look elsewhere if you need a password vault shared by a team, a central audit trail, a built-in X server on Windows, or
a tool that starts and stops containers.

## What you can do with it

**Files that follow your shell.** The Files panel shows the folder your SSH session is in. Edit a remote file in your
own editor and every save is uploaded. On Linux and macOS there is no second login. [Files](guide/files.md)

<figure>
<img src="images/files.png" width="1200" height="640" alt="The Files panel lists /home/demo/site on web-01 beside the SSH session that is in the same folder">
<figcaption>The Files panel shows the folder the SSH session is in.</figcaption>
</figure>

**Docker, Podman and Proxmox guests under their host.** Open a shell or console, follow a container's log, and browse
and copy a container's files. [Containers and Proxmox VE](guide/containers.md)

<figure>
<img src="images/containers.png" width="1200" height="640" alt="The host list shows Docker containers under an SSH host, and the Files panel lists the folder of one of them next to its shell">
<figcaption>Containers under their host, with a shell and the files of one of them.</figcaption>
</figure>

**MultiExec.** Type into all remote sessions at once, or send them one line. A banner with a **Stop** button shows
while it is on. [Terminal](guide/terminal.md#send-text-to-sessions)

**Two-column Commander.** Copy and move files between your computer and a host, or between two hosts, with the keys of
Midnight Commander. [Commander](guide/commander.md)

<figure>
<img src="images/commander.png" width="1200" height="640" alt="The Commander with a local project folder on the left, two files selected, and the same project on web-01 on the right">
<figcaption>A local project on the left, the copy on web-01 on the right, two files selected for copying.</figcaption>
</figure>

**RDP and VNC on Linux too.** Linux and macOS use FreeRDP for RDP, VNC uses an installed viewer, and Windows uses
Microsoft's Remote Desktop. Either can go through an SSH gateway. [RDP, VNC, telnet, serial](guide/other-protocols.md)

**Imports.** Bring sessions from MobaXterm, PuTTY, SuperPuTTY, Remmina (Linux) or `~/.ssh/config`. Passwords are not
imported. [Import and backup](guide/import-export.md)

**Tunnels and SSH.** Jump hosts, port forwards, background tunnels and a key manager on the OpenSSH you already have,
so your keys, agent and `~/.ssh/config` keep working. [SSH and tunnels](guide/ssh.md)

**Host status.** CPU, memory, disk and network of the active pane's machine in the status bar, for this computer (not
on macOS) and Linux hosts. [Resource footer](guide/resource-footer.md)

**Encrypted passwords and plain YAML files.** With a master password, saved passwords are encrypted with scrypt and
AES-256-GCM. Connections and settings are YAML files. [Passwords and keys](guide/passwords.md)

**Folders, labels and themes.** Coloured labels that can ask before closing, tags, search, pinned hosts and twelve
themes, over a terminal built on Ghostty's engine with tabs, splits and detachable windows.
[Connections](guide/connections.md), [Settings](guide/settings.md#themes)

<figure>
<img src="images/themes.png" width="1200" height="640" alt="The same Termigator window in four themes, two dark and two light">
<figcaption>Four of the variants. The terminal stays dark in the light themes too.</figcaption>
</figure>

> [!WARNING]
> Saved passwords are **plain text until you set a master password**, and encrypted after that.
> [Security](guide/security.md#saved-passwords)

## Quick start

1. [Install](guide/install.md) the package for your system.
2. Bring in your sessions with **File → Import**, or add one with <kbd>Ctrl+Shift+N</kbd>.
3. Double-click a host. Open the **Files** tab to see its files.

> [!TIP]
> In a list of many hosts, <kbd>Ctrl+Shift+P</kbd> opens one by typing part of its name.

## Questions

**What does it cost?** Nothing. There is no paid edition.

**How does it differ from MobaXterm?** It runs on Linux as well as Windows and has no limit on saved sessions or
tunnels. It has no built-in X server.

**Does it import passwords?** No. It imports the sessions.

**Can my host list live in git?** Yes, but set a master password first, because plain-text passwords stay in the
history. Host and user names are always readable. [Configuration files](guide/configuration.md)

**Does it use my `~/.ssh/config` and agent?** Yes.

## Before you rely on it

- The macOS build has had little real-world use: one user has reported that it works.
- Termigator is most tested on KDE Plasma. Other Linux desktops work but see less use.
- On Windows, OpenSSH cannot share a connection, so Files and the host status log in separately, and serial
  lines are not supported there yet.

This documentation describes version 0.13.0. The [changelog](https://github.com/Ernold11/Termigator/blob/main/CHANGELOG.md)
lists what changed in each release.
