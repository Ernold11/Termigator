---
title: Commander
description: Two file columns side by side, for copying between this computer and hosts.
---

# Commander

The Commander is a tab with two file columns. Each column shows this computer or an SSH host, and both share one
transfer queue. If you know Midnight Commander or Total Commander, you know the keys.

<figure>
<img src="../images/commander.png" width="1200" height="640" alt="The Commander with a local project folder on the left and web-01 on the right">
<figcaption>The left side is active. Two of its files are selected and would be copied to web-01 with F5.</figcaption>
</figure>

> The Commander is **experimental** and off by default. Check the result of important copies and moves.

## Turn it on

Click the Commander button on the toolbar, or choose **Commander…** in the **New**
button's menu or **New Commander Tab (experimental)…** in **File**, and answer **Turn On and Open**.

You can also tick **Commander tabs (two file columns)** under **Settings → Configure Termigator… →
Application → Experimental**, and turn it off there. Once it is on,
a host's right-click menu also has **Open in Commander**.

## Keys

| Key | Action |
|---|---|
| <kbd>Tab</kbd> | Switch sides |
| <kbd>Insert</kbd>, <kbd>Space</kbd> | Select a file |
| <kbd>F2</kbd> | Rename |
| <kbd>F3</kbd> | View a file, read-only |
| <kbd>F4</kbd> | Edit |
| <kbd>F5</kbd> | Copy to the other side |
| <kbd>Shift+F5</kbd> | Copy in the same folder under a new name |
| <kbd>F6</kbd> | Move to the other side |
| <kbd>F7</kbd> | New folder |
| <kbd>F8</kbd>, <kbd>Delete</kbd> | Delete |
| <kbd>Ctrl+R</kbd> | Refresh |
| <kbd>Ctrl+T</kbd> | Open a terminal in this folder |
| <kbd>Alt+I</kbd> | Show this folder on the other side too |
| <kbd>Ctrl+U</kbd> | Swap the two sides |
| <kbd>Ctrl+Shift+S</kbd> | Synchronize the two columns |

Start typing to jump to a file by name; <kbd>Esc</kbd> ends the search.

## Copy and move

<kbd>F5</kbd> and <kbd>F6</kbd> first show a window where you can change the destination and limit the files with a mask such as
`*.conf`. You can also drag files between the columns, or from your file manager into a host column.

- **Between this computer and a host** the files go over SSH.
- **Within one host** the copy runs on the host itself.
- **Between two hosts** the files pass through a private temporary folder on your computer.

Between this computer and a host, or between two hosts, a move deletes an original only after its copy has finished
without errors and the original is unchanged. A download is
also compared with the original by file names and sizes; an upload, and the second half of a move between two hosts,
rely on what `scp` reports. Within one host the move is done there with `mv`.

Termigator refuses to write through a link, and asks before it overwrites something: **Overwrite**, **Skip** or cancel,
one answer for all the names listed. For a folder that already exists:

- **Overwrite** merges into it: files with the same name are replaced, the others stay.
- **Skip** leaves the whole folder out. The exception is a move between two local folders, which still merges and keeps
  the skipped files in the source.

## Limits

- Synchronize works only between this computer and an SSH host.
- The [limits of the Files panel](files.md#limits) apply here too.
