---
title: Termigator
description: Saved SSH, RDP, VNC, telnet and serial connections with a built-in terminal and file transfers, for Linux and Windows 11.
---

# All your servers in one window, with a terminal and their files

<p class="lead">Termigator keeps your SSH, RDP, VNC, telnet and serial connections in a folder tree and opens them in
tabs and split panes. The files of the host you are working on sit next to its terminal. It is free, open source and
runs on Linux and Windows 11, with an experimental build for macOS.</p>

<div class="actions" markdown="1">

[Install Termigator](guide/install.md)
[Getting started](guide/getting-started.md)

</div>

<figure>
<img src="images/main.png" width="1200" height="640" alt="Termigator with a folder tree of hosts on the left, an SSH session to web-01 in the middle, and a local shell above a session to web-02 on the right">
<figcaption>Two SSH sessions and a local shell in split panes. Coloured labels mark production, staging and development hosts.</figcaption>
</figure>

## What you can do with it

**Keep connections in order.** Nested folders, coloured labels, tags and search. Import what you already have
from MobaXterm, PuTTY, SuperPuTTY, Remmina or `~/.ssh/config`. [Connections and folders](guide/connections.md)

**Work in a proper terminal.** The terminal is built on Ghostty's engine and starts with your Konsole font and
colours. Tabs split, move between panes and detach into their own windows while the session keeps running.
[Terminal](guide/terminal.md)

**Move files without a second tool.** The Files panel follows the folder your shell is in. Edit a remote file in
your own editor and every save is uploaded. [Files](guide/files.md)

<figure>
<img src="images/files.png" width="1200" height="640" alt="The Files panel lists /home/demo/site on web-01 beside the SSH session that is in the same folder">
<figcaption>The Files panel shows the folder the SSH session is in. The row under the terminal is the host's CPU, memory, disk and network.</figcaption>
</figure>

**Copy between machines.** The Commander puts two file columns side by side, each of them this computer or a
host. It is experimental and off by default. [Commander](guide/commander.md)

<figure>
<img src="images/commander.png" width="1200" height="640" alt="The Commander with a local project folder on the left, two files selected, and the same project on web-01 on the right">
<figcaption>A local project on the left, the copy on web-01 on the right, two files selected for copying.</figcaption>
</figure>

**Reach hosts behind other hosts.** Jump hosts, port forwards, background tunnels and an SSH key manager, all
running on the OpenSSH you already have. [SSH and tunnels](guide/ssh.md)

## Before you rely on it

- Saved passwords are stored in plain text until you set a master password.
  [Passwords and keys](guide/passwords.md) explains how to do that, and [Security](guide/security.md) what it
  protects.
- The macOS build has had little real-world use: one user has reported that it works.
- Termigator is most tested on KDE Plasma. Other Linux desktops work but see less use.

This documentation describes version 0.12.0. The [changelog](https://github.com/Ernold11/Termigator/blob/main/CHANGELOG.md)
lists what changed in each release.
