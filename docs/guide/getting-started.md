---
title: Getting started
description: From the first start to a saved host, an open session and its files.
---

# Getting started

This page takes you from the first start to a saved host with a terminal and its files open.
[Install Termigator](install.md) first.

## 1. The setup window

On the first start a window offers to bring in sessions from other programs and asks for colours and a few habits.

<figure class="dialog">
<img src="../images/setup.png" width="606" height="723" alt="The setup window: import from OpenSSH, choose colours, accent and panel side, and habits such as paste with a right-click">
<figcaption>Nothing is read from another program until you tick it and press Finish. Passwords are not imported.</figcaption>
</figure>

You can cancel it and open it later with **Settings → Set Up Termigator…**.

## 2. Find the menus

The menu bar is hidden at first. Its menus are behind the **☰** button at the right end of the toolbar, and
<kbd>Ctrl+Shift+M</kbd> shows the menu bar permanently. This documentation writes menu paths as **File → New connection**.

## 3. Add a host

1. Choose **File → New connection → SSH…** or press <kbd>Ctrl+Shift+N</kbd>.
2. Fill in **Name**, **Host** and **User**. Everything else is optional.
3. Pick an **SSH key** if you do not use the default one.
4. Press **Test connection…** to see whether the host answers. This does not log in.
5. Press **OK**.

<figure class="dialog">
<img src="../images/ssh-editor.png" width="574" height="609" alt="The SSH editor with a name, host, user, key, folder, tags and a Production label filled in">
<figcaption>Jump hosts and port forwards are on the Forwarding tab, less common options on the Session tab.</figcaption>
</figure>

## 4. Connect

Double-click the host, or select it and press <kbd>Enter</kbd>. The session opens in a tab. The first time, OpenSSH asks
whether to trust the host's key; answer in the terminal.

To connect without saving, type `user@host` or `user@host:port` into the **Quick connect** field of the toolbar and
press <kbd>Enter</kbd>.

## 5. Open its files

Click the **Files** tab beside **Hosts**. It shows the folder your shell is in and follows you when you `cd`.
Right-click a file to download or edit it, or drag files into the list from your file manager.

## Next steps

- Set a master password when Termigator offers it at the first saved password, or earlier with **Tools → Master
  password…**: [Passwords and keys](passwords.md).
- Sort hosts into folders and give them labels: [Connections and folders](connections.md).
- Learn the split and tab keys: [Keyboard shortcuts](shortcuts.md).
- See complete examples: [Use cases](use-cases.md).
