---
title: Connections and folders
description: Save, sort, label, find and open connections.
---

# Connections and folders

The **Hosts** tab lists your saved connections. Press **+** above the list, or use **File → New connection**, to add
one: SSH, RDP, VNC, telnet, serial, a favorite command to run on this computer, or a folder.

## Folders

Drag entries and folders to arrange them, or use **Move to folder…** in the right-click menu. Folders can contain
folders; in an entry's **Folder** field, write the path with slashes, such as `Production/Web`.

To change the order, right-click empty space below the list and choose **Sort**: **Manual (drag to reorder)**,
**Name A–Z** or **Name Z–A**.

## Labels

A label is a coloured mark on a folder or an entry. The colour shows in the list and on the tab, so you can tell a
production session from a test one at a glance.

- Set it with **Label** in the right-click menu. A folder passes its label on to everything inside.
- Rename, recolour or add labels under **Settings → Configure Termigator… → Labels**.
- **Frame the whole terminal in the label color**, on the same page, draws a border around the session.

## Find and open

| To | Do this |
|---|---|
| Open a connection | Double-click it, or press <kbd>Enter</kbd> |
| Search the list | <kbd>Ctrl+Shift+H</kbd> from anywhere; matches name, host, user, tags and command |
| Pick a host by typing | <kbd>Ctrl+Shift+P</kbd> (**File → Connect to…**) |
| Connect without saving | Type `user@host[:port]` in the **Quick connect** field, or press <kbd>Ctrl+Shift+O</kbd> |
| Save an open connection | Right-click its tab and choose **Add to Hosts…** |
| Check that a host answers | **Test connection…** in the right-click menu; it does not log in |
| Copy the command line | **Copy SSH command** in the right-click menu; a password is masked |

## Change several entries at once

Select entries with <kbd>Ctrl</kbd> or <kbd>Shift</kbd> and a click, or all of them with <kbd>Ctrl+A</kbd>. The right-click menu then
connects, edits, moves or deletes the whole selection.

## Keys in the host list

| Key | Action |
|---|---|
| <kbd>Enter</kbd> | Connect |
| <kbd>F2</kbd> | Rename |
| <kbd>Delete</kbd> | Delete, after a question |
| <kbd>Ctrl+C</kbd>, <kbd>Ctrl+X</kbd>, <kbd>Ctrl+V</kbd> | Copy, cut and paste entries or folders |
| <kbd>Ctrl+N</kbd> | New folder |
| <kbd>Alt+Up</kbd>, <kbd>Alt+Down</kbd> | Move up or down (manual order only) |
| <kbd>Shift+F10</kbd>, <kbd>Menu</kbd> | Open the right-click menu |

These keys are fixed. **Help → Host list tips** shows a summary in the app.

## Where they are stored

Connections are saved in `session.yaml` in the [configuration folder](configuration.md). To move them to another
computer, make a [backup](import-export.md#back-up-and-restore).
