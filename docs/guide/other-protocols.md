---
title: RDP, VNC, telnet and serial
description: Remote desktops, network devices and serial consoles.
---

# RDP, VNC, telnet and serial

These connections live in the same list as your SSH hosts. Termigator starts a client program for each of them.

## RDP

| System | Client |
|---|---|
| Linux | FreeRDP: the first found of `xfreerdp3`, `xfreerdp`, `wlfreerdp` |
| Windows | Microsoft's Remote Desktop, in its own window or in a tab (**Open in a tab**) |
| macOS | FreeRDP: `sdl-freerdp` or `xfreerdp` |

The editor covers the resolution, full screen and all monitors, clipboard, sound, microphone, shared folders and an
RD Gateway. Set the default window size and another client under **Settings → Configure Termigator… → Connections**.

With a saved password FreeRDP cannot ask about the server's certificate. The first certificate is trusted, and a
different one later is refused.

## VNC

Termigator uses the first VNC viewer it finds, or the one you name in the entry or under **Settings → Configure
Termigator… → Connections**. Options the chosen viewer does not support are greyed out. The viewer asks for the
password; Termigator does not save it.

## Reach a desktop through SSH

If a desktop is only visible from a server you can reach with SSH, open **Gateway** in the RDP or VNC entry and
choose that server under **SSH gateway**. Termigator opens a port forward for as long as the session runs. This is
also the way to encrypt a VNC connection.

## Telnet

Telnet sends everything unencrypted, passwords included. Use it only for devices on a network you trust. On
Windows, turn on the Windows feature "Telnet Client" first.

## Serial

Set the device, speed and line settings in the entry. Termigator uses `picocom`, `tio` or `screen`. On Linux, the
names in `/dev/serial/by-id/` stay the same when you plug the
adapter in again.

Serial connections are not supported on Windows yet.
