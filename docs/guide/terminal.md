---
title: Terminal
description: Tabs, split panes, copy and paste, session logs and what happens when a session ends.
---

# Terminal

The built-in terminal uses Ghostty's terminal engine. On Linux it starts with the font of your default Konsole profile.
In the Termigator style the colours come from the [theme](settings.md#themes); in other styles they come from that
profile. You can choose a font and a colour scheme, and make the background see-through, under **Settings → Configure
Termigator… → Appearance**.

## Tabs and panes

| Key | Action |
|---|---|
| <kbd>Ctrl+Shift+T</kbd> | New tab with a local shell |
| <kbd>Ctrl+Shift+W</kbd> | Close the tab |
| <kbd>Ctrl+Tab</kbd>, <kbd>Ctrl+Shift+Tab</kbd> | Next and previous tab |
| <kbd>Alt+1</kbd> to <kbd>Alt+8</kbd>, <kbd>Alt+9</kbd> | Go to that tab, to the last tab |
| <kbd>Ctrl+Shift+E</kbd> | Split to the right |
| <kbd>Ctrl+Shift+D</kbd> | Split downwards |
| <kbd>Ctrl+Shift</kbd> + arrow key | Move the tab to the next pane, or split at the edge |
| <kbd>Alt+Shift</kbd> + arrow key | Focus the next pane in that direction, without wrapping |
| <kbd>Ctrl+Shift+X</kbd> | Close the pane and its tabs |
| <kbd>Ctrl+Shift+L</kbd> | Detach the tab into its own window |
| <kbd>Ctrl+Alt+S</kbd> | Rename the tab |

You can also drag tabs between panes. Sessions keep running when a tab moves, splits off or detaches. A line marks the
active pane of a split window.

In the Termigator style, the tab of a connection also shows its state after the title: a green square when connected, a
hollow amber one while it logs in, a red plug when the connection failed and a grey one when the session ended.

The toolbar has **Connect** next to the **Quick connect** field, arrows on **New** for a local shell or a new
connection and on **Split** for right or down, and icons for the Commander, tunnels and MultiExec. Point at an icon to
see its name.

## Copy, paste and search

| Key | Action |
|---|---|
| <kbd>Ctrl+Shift+C</kbd> | Copy |
| <kbd>Ctrl+Shift+V</kbd> | Paste |
| <kbd>Ctrl+Shift+Ins</kbd> | Paste the text last selected with the mouse |
| <kbd>Ctrl+Shift+F</kbd> | Find in the output |
| <kbd>Ctrl++</kbd>, <kbd>Ctrl+-</kbd>, <kbd>Ctrl+0</kbd> | Larger, smaller and normal text |

- Pasting several lines asks first, because the shell may run each line.
- In programs that use the mouse, such as vim, tmux and mc, hold <kbd>Shift</kbd> to select or paste.
- To paste with a right-click as in PuTTY, turn it on under **Settings → Configure Termigator… → Clipboard**. The
  menu then opens with <kbd>Ctrl</kbd> and a right-click.

## When a session ends

The tab stays open and shows **Session stopped**. Press <kbd>R</kbd> to start it again, <kbd>Enter</kbd> to close the tab or
<kbd>S</kbd> to save its output.

For connections that drop often, tick **Auto-reconnect when the session ends** in the SSH entry. It tries again after
a short pause and gives up after a few attempts. A connection that dies silently, for instance when
the laptop was asleep, is noticed after 15 seconds by default.

## Record what happens

- **Session → Log output to file** appends the tab's output to a text file.
- **Settings → Configure Termigator… → Logging** logs every remote session automatically, with a file name
  built from the host, date and time.
- **Session → Record (asciinema)** makes a `.cast` recording that `asciinema play` can replay.

Logs and recordings are not encrypted and contain everything the terminal showed.

## Send text to sessions

- **Edit → Snippets** keeps commands you type often.
- **Session → Broadcast line…** sends one line to all open remote sessions.
- **Session → MultiExec — type into all remote sessions** (<kbd>Ctrl+Alt+M</kbd>) sends every key to all of them. A
  one-line banner with a **Stop** button shows while it is on. Sessions opened later stay out until you include them
  from their tab menu.

> [!CAUTION]
> Both reach every open remote session, also in tabs you cannot see. For MultiExec you can exclude a tab in its menu.

## Use an external terminal instead

On Linux an SSH entry can open in Konsole or another terminal: set **Terminal** in the entry to the external window.
The program is set in **External terminal** under **Settings → Configure Termigator… → Terminal**. Features of the
built-in terminal, such as splits, logging and the Files panel following the shell, do not apply there.
