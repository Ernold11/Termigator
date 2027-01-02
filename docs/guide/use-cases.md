---
title: Use cases
description: Worked examples, from managing many hosts to reaching a database behind a bastion.
---

# Use cases

Complete examples that combine several features. Each links to the page with the details.

## Manage many hosts

You look after production, staging and development servers and do not want to mix them up.

1. Create the folders `Production`, `Staging` and `Development` with **File → New connection → Folder…**. Type a
   `/` to nest them: `Production/Web`.
2. Right-click each folder and choose a colour under **Label**. Everything inside inherits it, in the list and on
   the tab.
3. To make production stand out more, turn on **Frame the whole terminal in the label color** under
   **Settings → Configure Termigator… → Labels**.
4. If many hosts share one login, define it once in **Tools → Credentials…** and pick it in each entry.
5. Jump to a host with <kbd>Ctrl+Shift+H</kbd>, which searches names, addresses, users and tags.

More: [Connections and folders](connections.md).

## Run one command on several hosts

1. Open a session to each host.
2. Choose **Session → Broadcast line…** to send a single line to all of them, or
   **Session → MultiExec — type into all remote sessions** (<kbd>Ctrl+Alt+M</kbd>) to send every key you type.
   To see them next to each other, select two to four hosts and choose **Connect side by side**.
3. Turn MultiExec off again as soon as you are done.

> [!CAUTION]
> Both reach every open remote session, including tabs you cannot see. The exceptions are tabs you excluded from
> MultiExec and, while it is on, tabs opened later. Close the ones that should not receive the command first.

## Look into a failing container

1. Connect to the Docker or Podman host. Its containers appear under it.
2. Right-click the container and choose **Show Logs**.
3. If it is still running, choose **Open Shell** to look inside, and open **Files** to edit its configuration file.

More: [Containers and Proxmox VE](containers.md).

## Reach a database behind a bastion

The database `db-1.example.com:5432` is only reachable from `bastion.example.com`.

1. Save the bastion as an SSH entry.
2. Open **Tools → Tunnels…** and press **Add…**.
3. Under **Through SSH entry** choose the bastion. Under **Forwards** enter `L 15432:db-1.example.com:5432`.
4. Tick **Start with Termigator** if you need it every day, then start the tunnel.
5. Point your database client at `127.0.0.1`, port `15432`.

<figure>
<img src="../images/tunnels.png" width="780" height="340" alt="The Tunnels window with a running database tunnel through the bastion and a stopped SOCKS proxy">
<figcaption>The database tunnel is running. The web proxy uses the same bastion as a SOCKS proxy.</figcaption>
</figure>

More: [SSH and tunnels](ssh.md).

## Change a configuration file on a server

1. Connect and `cd` to the folder. The **Files** tab follows.
2. Right-click the file and choose **Edit (auto-upload on save)**. A copy opens in your editor.
3. Save as often as you like. Each save is uploaded.
4. Reload the service in the terminal next to it.

More: [Files](files.md).

## Bring a local folder and a server in line

1. Connect to the host, open **Files** and go to the remote folder.
2. Choose **Synchronize…** (in the **⋮** menu in the Termigator style) and pick the local folder.
3. Choose a direction: to the server, from the server, or both ways with the newer file winning.
4. Press **Compare** and read the plan. Nothing has been copied yet.
5. Press **Synchronize**. Files are never deleted.

More: [Synchronize folders](files.md#synchronize-folders).

## Copy between two servers

1. Choose **File → New Commander Tab** and pick a host for each column.
2. Select files with <kbd>Insert</kbd>, press <kbd>F5</kbd> and confirm the destination.

The data passes through your computer, so it needs the disk space and the bandwidth. More:
[Commander](commander.md).

## Move from MobaXterm or PuTTY

1. Choose **File → Import** and the program you come from.
2. Check the imported entries before connecting, especially if the file came from someone else.
3. Set a master password, then enter the passwords you want to save. They are not imported.

More: [Import and backup](import-export.md).
