---
title: Containers and Proxmox VE
description: Docker and Podman containers and Proxmox VE guests under their SSH host, with shells, logs and files.
---

# Containers and Proxmox VE

The **Hosts** list shows the Docker and Podman containers and the Proxmox VE guests of a connected SSH host under that
host. Termigator asks the host with the `docker`, `podman` or `pvesh` command over SSH. Nothing is installed on it.

<figure>
<img src="../images/containers.png" width="1200" height="640" alt="The host list shows the Docker containers of web-01 with their status, next to a shell opened in one of them">
<figcaption>Containers under their host, with a shell in one of them.</figcaption>
</figure>

## When the list appears

1. Connect to the host in a terminal tab and sign in.
2. Wait for the prompt. The list is read after the shell has reported its folder, so **Track the folder of SSH
   sessions** (**Settings → Configure Termigator… → Terminal**) must be on. Entries that use mosh or their own
   remote command report no folder.

The host then shows how many of them run. The list opens by itself when it has up to 8 entries; otherwise unfold the
host. It refreshes every 15 seconds while **Hosts** is visible and the window is active. **Refresh** in an entry's menu
reads it at once.

You need:

- a Linux or other POSIX host;
- for Docker and Podman, a login user that may use the engine. Termigator lists what `docker ps -a` and `podman ps -a`
  show to that user;
- for Proxmox VE, a login as `root` on the node.

On Linux and macOS the list uses the terminal's connection. On Windows, and with connection sharing turned off, it uses
the [resource footer's](resource-footer.md) connection. The footer must be on, and a password typed by hand is not
enough.

## Docker and Podman

Running containers come first. A coloured mark shows the state, and pointing at an entry shows what the engine says.
Right-click a container:

| Menu item | What it does |
|---|---|
| **Open Shell** | Opens `bash` in a tab, or `sh` if the container has no `bash`. Double-click and <kbd>Enter</kbd> do the same |
| **Show Logs** | Follows the log in a window of its own |
| **Copy Name**, **Copy ID** | Copies it to the clipboard |
| **Refresh** | Reads the list again |

> [!NOTE]
> Termigator does not start, stop, restart or remove containers. Use the shell of the host for that.

## Logs

**Show Logs** shows the last 500 lines and then new ones as they come. It also works for a container that has stopped or
failed.

<figure class="dialog">
<img src="../images/container-logs.png" width="900" height="500" alt="A log window with a container's name and state in its top bar, Find, Save to File and Open as Tab buttons, and the log below">
<figcaption>The log of one container in its own window.</figcaption>
</figure>

- **Find** searches the window, **Save to File…** saves what it holds, and **Latest** returns to the newest lines after
  you scroll up.
- **Open as Tab** moves the log into the main window without restarting it.
- When the log ends, **Follow Again** starts it anew.

A log window is not reopened with the last session; a log tab is.

## Files of a container

<figure>
<img src="../images/container-files.png" width="1200" height="640" alt="The Files panel lists /srv/app inside the api container, next to the shell of the same container">
<figcaption>The files of a container next to its shell.</figcaption>
</figure>

With a container's shell in front, the **Files** tab shows the container's files. You can browse, create, rename and
delete, and copy files and folders in both directions through the transfer queue, with cancel and retry. **Edit
(auto-upload on save)** opens a file in your editor and writes each save back. Bookmarks and the last folder are kept
per container name.

The container needs a shell, and copying folders also needs `tar`. In a copied
folder, a link to a file is uploaded as that file. Other links, and all links in a downloaded folder, are skipped and
counted. If a file stands where a folder should go, or the other way round, nothing is copied.

Container files do not support:

- synchronizing folders;
- following the folder of the terminal;
- browsing as another user;
- resuming a transfer;
- editing a symbolic link;
- the [Commander](commander.md).

## Proxmox VE

The guests of a node appear under **Proxmox VE**. **Open Console** runs `pct enter` for an LXC container and
`qm terminal` for a virtual machine. A virtual machine needs a serial port, `serial0: socket`, or it shows **No
console**. Guests have no log view and no file panel. A guest that runs SSH can also be saved as a host of its own.

## Find and reopen

- **Search hosts** (<kbd>Ctrl+Shift+H</kbd>) finds a host by the name of one of its containers or guests.
- **Connect to…** (<kbd>Ctrl+Shift+P</kbd>) lists the running ones and opens them.

Both know only connected hosts whose list has been read.

With **Reopen the last session's tabs and splits on start**, container and guest tabs come back too. A container is
found by its name, so one that was recreated opens again. A stopped one shows the engine's message.

## When there is no list

If a host has an open session, choose **Refresh containers** in its right-click menu. It says why there is no list: no
shell has reported its folder yet, or there is no connection to ask over. A row under the host says when the user has no
access or the engine is not running.
