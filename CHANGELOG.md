# Changelog

All notable changes to Termigator. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/);
versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.13.0] - 2027-01-02

### Added

- **A look of its own.** Settings > Appearance > Interface style: Termigator, with twelve themes (Termigator, the default, Neutral, Breeze, Black, Navy, Windows 11,
  Catppuccin, Rosé Pine, Tokyo Night, Kanagawa, Gruvbox, Vesper), most of them dark and light; they and the accent
  color change at once. The terminal stays dark and takes the theme's colors unless a color scheme is chosen. New
  installations start with it; an existing one keeps its look and is offered the new one once.
- Tool bar: the **New** arrow lists the local shells, **Split** has an arrow for right or down, and a **Connect** button
  stands beside Quick connect.
- The **Side panel** toolbar button shows or hides Hosts / Files, including in Commander.
- The line over the active pane of a split window can be turned off: Settings > Appearance.
- Termigator style: a connection's tab shows its state after the title: a green square when connected, a hollow amber
  one while it logs in, a red plug when the connection failed and a gray one when the session ended.
- Tool bar: Commander, Split, Tunnels and MultiExec are icons with tooltips, and their names are in the ☰ menu.
  MultiExec shows its name while it is on.
- **Connect side by side** in the menu of two to four selected hosts opens them in equal panes of the split window.
- Settings > Labels: **Ask before closing**, on for Production. Closing or reconnecting a running session with such a
  label always asks and names the host, even with the general questions off.
- Use Alt+Shift and an arrow key to focus the pane in that direction (#23).
- The host list shows a green status mark in a dedicated column while a session is open. An SSH
  session reported as lost, or one that never connected, shows red until its tab is closed or the host has a live session again.
- Hosts groups Docker and Podman containers and Proxmox VE guests under their SSH host, with status,
  a running count and a menu to open a shell or console or copy the name or ID. Expanded hosts refresh
  while Hosts is visible and the window is active, without opening a new SSH connection.
- Docker and Podman terminal tabs use the regular Files sidebar to browse and manage container files.
  Copy files and folders in either direction with the transfer queue.
  Bookmarks and the last folder are remembered per container name.
  **Edit** opens a file of the container in your editor and sends each save back.
- **Show Logs** in a container's menu follows its log in a window of its own, with search, saving to a file
  and **Open as Tab**. It also works for a container that has stopped or failed.
- **Open Shell** starts `bash` in a container that has it, otherwise `sh`.
- **Search hosts** and the Connect to… window (Ctrl+Shift+P) find the containers and Proxmox VE guests of connected hosts by name.
- Container and Proxmox VE tabs come back with the last session. A container is found by its name, so one
  recreated in the meantime opens too; a stopped one shows the engine's message.
- **Refresh containers** in a host's menu says why there is no list, for example on Windows with the resource footer off.
- The empty main pane offers recent hosts, a new local shell and Add host in the Termigator style.
- Pin a saved host to the top of the list from its context menu. Its original row stays in its folder.
- Settings > Connections can opt in to periodic TCP availability checks in the Hosts panel, with a
  separate ring from the open-session mark. The checks are off by default and skip routed entries.

### Changed

- Short animations: the Hosts / Files panel slides in and out, folders and container lists fold, menus and
  highlights fade. **Settings → Appearance → Animations** turns them off, and they are off when KDE or Windows has
  animations turned off.
- The host list is faster and takes less memory with hundreds of hosts, most of all in the Termigator style.
- Hosts has shorter right-click menus. Files and Commander stay on the SSH menu; one-shot transfers,
  clipboard actions and list organization move into submenus.
- Commander is no longer experimental: it is always available, without a switch in Settings.
- Commander queues copies and moves within one SSH host, so you can keep browsing, see item progress and cancel the job.
- The SSH, RDP, VNC, Telnet and Serial editors each use one page. Collapsible groups summarize what you’ve
  configured in SSH, RDP, VNC and Serial. Invalid jump hosts, forwards and missing SSH gateways are flagged
  before you connect.
- The resource footer now shows the active pane in the status bar. To restore a footer under each terminal or file list,
  choose **In every pane** under **Settings > Appearance > Footer shown**.
- Settings opens at the height of Appearance; longer pages scroll without resizing the window.
- The **Tunnels** toolbar button lists saved tunnels to start or stop; **Tools > Tunnels** still opens the manager.
- The MultiExec warning fits on one line and has a **Stop** button in main and detached windows.
- Files and Commander use matching rows, path bars and aligned Name, Size and Modified columns in
  the Termigator style. The Files tool bar there is one row of icons that stay in place (actions on a file are greyed
  out without one), with the rest and the view switches in the ⋮ menu.
- Termigator style, tool bar: a count of running tunnels, MultiExec greyed out while there is no remote session and
  marked in warning colors with the number of sessions while on; names stay longer in a narrow window.
- A theme with its own accent color also offers "Follow the desktop" again (`window.accent_color: desktop`).
- Termigator style, terminal tabs: the tab takes its label's colour (the accent without one) and the dot is gone;
  a labelled tab has a bar before its title, follows a label changed while it is open, and the label's name is in the tooltip. **Connect** is
  filled with the accent, and the text in the label pills is sharp again.
- Tool bar: Files moved to the menu.
- **Test connection** opens the same window from the host list, a tab and the editors.

### Fixed

- Files: two quick saves of a file open in an editor are sent one after the other. Sent together, the older one could end last and
  leave its text on the server.
- Files: a password typed for one host is no longer used on Retry for another entry with the same host, user and port whose extra SSH
  arguments (`HostName`, `ProxyCommand`, `-J`…) lead to a different server.
- Files: downloading a container's file whose name is not valid UTF-8 asks before it replaces a local file of that name, and Skip
  leaves the local file alone.
- New folder, Rename and the other windows with one field keep OK off until something is typed. Quick SSH says what is
  missing and stays open.
- Linux: an RDP login without a domain no longer sends the user name to MIT's Kerberos servers. FreeRDP 3 did that where
  `/etc/krb5.conf` is MIT's sample file, as on Arch and CachyOS. The password was never sent.
- Servers whose login shell is `sh` or `ash` (Alpine, routers with BusyBox): long commands no longer wrap 30 to 40 characters too early.
- Windows: the status bar shows a local folder as `C:\Users`, like the path field, not `/C:/Users`.
- The side buttons of a mouse no longer reach programs in the terminal (`mc`, `vim`) as a button that does not exist.
- Split panes keep their proportions when the side panel hides or the window changes size. The last pane took all of the room.
- The tooltip of the Tunnels and ☰ buttons no longer covers the first entries of the menu they opened.
- Windows: a saved SSH password works for accounts with a long name too (from about 11 letters it could fail).
- Closing Termigator during a copy between two hosts no longer leaves a temporary copy of the files on this computer.
- Files next to a local shell stays in the folder you opened. On Windows it kept jumping back to the shell's folder.
- The system icon of a host is reliable: Termigator reads the system's name from the server itself (`/etc/os-release`) when an
  SSH tab opens. The output of a command, such as `docker ps` listing an `ubuntu` image, no longer changes it.
- **Move to folder** takes the name at once, with no click into its field first.
- Commander: after a side's place is chosen with its button, the keyboard is in that side's list.
- Windows: a system tool that hangs (`icacls`, `whoami`, `taskkill`) is stopped after 5 seconds and no longer holds up the app.
- Windows: warnings in Files, such as the one asking for a password, are readable: a tinted background instead of full orange or red.
- Files shows the new size and date of a file as soon as a save from **Edit** has been uploaded.
- Windows: a transfer could show no progress until it ended, with Git's scp first in PATH and the console host of
  some Windows versions.
- Transfer progress is no longer one update (a second) behind.
- The transfer list in a sidebar of the usual width shows the file names again; the speed takes the place of the state
  while a job runs.
- Windows: Files no longer says "No shared connection to probe through." in the status bar.
- A tab opened from the connection picker (Ctrl+Shift+T on Windows, Ctrl+Shift+P) has the keyboard at once; it went back to
  the tab before it. ([#22](https://github.com/Ernold11/Termigator/issues/22))
- A session ending in a hidden tab while you use another program no longer takes the keyboard from the tab in front.
- Import keeps hosts with the same address behind different jump hosts, SSH gateways, RD Gateways or `ProxyCommand`s; it
  took all but the first for duplicates.
- Splitting a pane or detaching a tab no longer squeezes a running terminal to a few cells on the way, which left broken
  text on the screen on Windows.
- Commander shows selections as accent text with bold names, keeps the cursor distinct, and counts even one selection.
- `Alt+letter` typed in a terminal reaches the shell (readline's `Alt+B`, `Alt+F`, `Alt+D`) instead of pressing a
  button of the window, which KDE's style gives such a key. Your own `Alt` shortcuts, `Alt+1`…`Alt+9` and, while the
  menu bar shows, the letters of its menus stay with the window.
- The app could crash on choosing an entry of a menu, most easily Label > (a label) of a folder or host: entries of
  an open menu could be deleted by memory clean-up.
- **Add to Hosts > Update** no longer picks another server's entry just because the name matches.
- Imports keep RDP, VNC, Telnet and SSH entries of the same host and user apart, and every serial device.
- Retrying a transfer, and Files itself, use the password you typed instead of the one of the host's shared credential.
- Closing a tab asks about files opened with Edit here only while one was never saved or its last save is not on the
  server.
- Recent keeps different protocols and jump hosts separate even when the host, user and port match.
- **Resume** first checks that the partial download matches the file on the server; before, it could join parts of two
  different files. If they differ, nothing is touched and **Retry** is offered. After a lost connection Resume stays.
- Uploading a folder into one that exists on the server no longer writes through links inside that folder, to wherever they
  point. Nothing is uploaded then, and the message names the link. Also for moves and copies between two hosts.
- **Restore settings** refuses a backup without `session.yaml` when the current `session.yaml` cannot be read. The next
  change in the program could write over the restored settings.
- Commander: a copy within one host looks through the whole folder first and refuses to write through a link anywhere in the
  destination, or to replace a file with a folder.
- Container folder transfers report a file and a folder of the same name before anything in the destination changes.
- Container transfers no longer send the server's login shell commands of several lines, which csh and tcsh refuse, and
  end with `ssh` even when a program it started stays behind. Quitting cancels all running transfers at once and waits a second at most.
- A transfer that prints very long output without line breaks no longer takes more and more memory.
- Copying between two hosts is refused with a clear message while either side uses Files as another user.
- Files as another user waits until the login is over before it types anything. With a login banner or a server slow to
  ask for the password, its own first line was taken for the password and the attempt failed.
- Files as another user no longer reports an upload, delete, rename or permission change as done when the server's
  temporary folder is full.
- Synchronize compares again before it starts. If a selected file changed since **Compare**, it shows the new plan first.
- Commander refuses a file name that is not valid UTF-8 instead of acting on a name that only looks like it.
- Tabs of the last session no longer reopen through another saved entry with the same name and address but a different
  protocol or jump host.
- Windows: closing a tab in the middle of a flood of output could leave its reader waiting forever.
- A list of Proxmox VE guests that arrives incomplete keeps the fresh rows and no longer shows older ones in their place.
- A saved password is no longer sent to a server that asks for a new password.
- If saving new passwords fails halfway, no session file stays behind with passwords that cannot be opened. A password that
  could not be encrypted is reported.
- Restoring a backup locks the saved passwords, so the previous master password is not used for the restored settings. A
  restore that fails halfway puts the previous files back.
- Export as ssh_config writes commands and options of several words without quotes, which OpenSSH read as part of them.
- Import of an ssh_config file you pick also leaves out `SmartcardDevice` and `XAuthLocation`. PuTTY and Remmina files you
  pick no longer turn on agent or X11 forwarding; the result names what was left out.
- Duplicating a host twice gives "(copy)" and "(copy 2)". Two cut folders with the same name are no longer merged when
  pasted together, and a folder cannot be named "(top level)".
- A FreeRDP client that hangs on its version check no longer blocks the window.
- Windows: temporary output files are removed when a program does not start.
- Windows: an SSH key that others can read works again after the system was too busy to protect Termigator's private copy of it.

## [0.12.2] - 2026-12-28

### Added

- **Tools > Lock saved passwords** forgets the master password until a saved password is needed again; open sessions
  go on. The passwords also lock before the computer sleeps (Linux, Windows) and, if you turn it on, after a time
  without input: Settings > Application.
- Every release file carries a signed statement of the commit and workflow it was built from:
  `gh attestation verify <file> --repo Ernold11/Termigator`.

### Changed

- The CPU / RAM / disk / network row takes the background and opacity of the pane it is in. A new "Footer style" in Settings > Appearance can keep it grey until a value needs attention ("Quiet").
- KDE Plasma: with the interface theme on Automatic, Termigator takes the desktop's color scheme and icons with every
  application style (Darkly, Klassy, Kvantum, …), not only with Breeze. Pick Light or Dark for the former Breeze colors.
- Windows: the interface is drawn by KDE's Qt Quick Breeze style (LGPL); a saved "Breeze" choice carries over.
- Windows: the installer shows the terms of the Microsoft libraries it carries; an update from inside the app asks
  for them once.
- Windows: the buttons of the Settings window no longer end up behind the taskbar.
- The Settings window widens with its pages, so a large font no longer cuts off the right edge of the fields.
- With thousands of hosts the list, its search, editing a host and opening the connection editor respond faster.
- Hosts and Files: the icons, texts and keys of the context menus line up, every entry of a host's menu has its own
  icon, and a menu cut by a small window shows its scroll bar at once.

### Fixed

- Reconnect and Duplicate of an SSH tab ask for a new connection when the shared credential now uses another user,
  instead of sending that user's password to the old one.
- A connection whose login or domain changed while it was open no longer gets the new password with the old ones:
  Files, Commander and transfers ask to open the host again, RDP reconnects with the current login.
- Changing the master password no longer keeps the saved passwords from locking after the set time without input.
- Reconnect, Duplicate and the retry of a transfer work after the master password was changed; the open tabs and
  jobs kept a password that no longer opened. Tabs now also use a password changed in the entry meanwhile.
- Close pane asks before it drops a Files or Commander tab with unfinished transfers or files opened with Edit.
- Files and Commander: moving on a host whose login shell is csh or tcsh works.
- Synchronize: the "Why" column wraps, so the warning about replacing a newer file is read whole.
- Files: a `cd` typed in the terminal while a file operation runs is followed after it, not dropped.
- Files and Commander: an operation started while another one runs says "Busy" instead of doing nothing.
- Files: a Windows folder reported by the terminal (an ssh to a Windows machine inside the session) no longer
  switches a Linux host's panel to Windows mode.
- Commander: `F5` / `F6` no longer acts on another folder's files when the source side changed folders
  under the destination window.
- Closing a Files or Commander tab in which a file was opened with Edit, or quitting, asks first: later saves
  are not uploaded. The question names those files.
- Files: Permissions, Edit and New Folder refuse a path with a backslash, as delete and copy already do
  (with a `fish` login shell a crafted name could run a command on the host).
- Commander: names with `:` or a trailing dot or space copy between Linux / macOS sides instead of refusing
  the whole selection.
- Files: after a failed delete, move or copy on a host the folder lists again.
- Ubuntu 26.04 / Mint (Qt 6.10): a right click on the sidebar's Hosts / Files tabs only opens the menu,
  without switching the tab.
- Packages carry the licence notice of PyYAML, which part of the YAML code is ported from, and the macOS one
  the GPL text of KDE's Breeze widget style (it named only the LGPL).

## [0.12.1] - 2026-12-25
### Fixed

- Security: on a host whose login shell is fish, opening a folder with a specially made name (with a
  backslash) could run a command from that name.
- Security: on a Windows host, opening a folder whose name holds a typographic quote (`’`) could run a
  command from that name.
- Security: file names and link targets from a server are shown as plain text, never as markup.
- Synchronize no longer copies over a link or a special file, which wrote into the file it points to,
  and stops when a folder is too large to list instead of taking the rest for missing.
- Files: downloading, viewing or editing a file whose name ends in a space reached the file without it.
- Windows: a name with a backslash from a server cannot leave the download folder.
- Security: the key made from the master password is kept out of swap while Termigator runs, and more of the
  temporary copies of the key and the master password are wiped after use. The
  security guide says what this does not cover.

## [0.12.0] - 2026-12-23

### Added

- **A Commander tab with two file columns and one shared transfer queue.** File → New Commander Tab opens
  this computer and/or a host side by side (the first time it asks whether to turn the
  experimental feature on); `Tab` switches sides, and `F2` / `F5` / `F6` / `F7` / `F8` /
  `Ctrl+R` (or the F-key bar) rename, copy, move, create a folder, delete and refresh the active side.
  Copy and move go to the other side, also between two hosts (on one host with `cp` / `mv`, between
  hosts through a private folder on this computer). Between this computer and a host, or between two hosts,
  a move keeps the original if it changed during the copy, holds links or the copy fails; only a download is
  also compared by file names and sizes, an upload relies on scp's result. Experimental and off by default (also a switch in **Preferences → Application →
  Experimental**). `Insert` / `Space` select files and the status line counts them, `F3` views a file
  read-only (a host file downloads to a private temporary copy, never uploaded back; a folder opens like
  Enter), `F4` edits, and
  each column has folder bookmarks, a hidden-files switch and (on a host) `Permissions…`. Typing in a
  column jumps the cursor to the matching file (quick search); `Backspace` shortens it and `Escape`
  ends it. The status line shows the active side's free space, `Alt+I` opens the active folder in the
  other side when both show the same place, and `Ctrl+U` swaps the two sides' places and folders.
  `F5` and `F6` open a Copy / Move window with an editable destination folder and a file mask
  (folders always pass) before anything is copied or moved; `Shift+F5` copies the current file or
  folder in the same folder under a new name and refuses an existing, empty or separator name.
  Dragging rows between the columns copies them like `F5`, and files dropped from the file manager
  upload to a host column.
  `Ctrl+Shift+S` (or the Synchronize… button) compares and synchronizes the two columns when one is
  this computer and the other an SSH host; the preview comes first and both columns refresh afterwards.
- **A host resource footer** under the file lists and terminals: CPU, RAM, disk and network of the
  host (or this computer on Linux and Windows), with sizes in a tooltip.
  **On Windows, whose OpenSSH cannot share a connection, it opens one extra connection per host**, so
  the server's logs show one more login. It does so only after a session to that host is logged in, tries
  once per session, and closes it with the last session. Not shown for a password, key passphrase or
  2FA code typed by hand, for Windows hosts, and in tabs whose shell does not report its folder (folder tracking off, or
  a remote command of their own).
- **The resource footer can be turned off**: Preferences → Appearance, or `window.resource_footer: false`.
  Then nothing is read and no extra connection is opened.
- **The AppImage can update itself with AppImageUpdate**: it carries the update information, and each
  release has a `.zsync` file next to it, so only the changed parts are downloaded.
- **Files offers Unlock for a sealed saved password**: when a host's saved password is locked in the
  vault, the Files panel now shows the same vault banner and Unlock… as the Commander (before it only
  asked for the password once the terminal typed it).

- **Termigator asks before it saves the first password without a master password**: set a master password (the
  new password is then never written in plain text), save it as plain text, or cancel and keep the form open.
  The plain-text choice is remembered (`window.plain_passwords_ok`). Passwords saved earlier stay as they are, and
  nothing is asked at startup.

### Changed

- **Quick connect (`user@host`) now starts the shell like a saved entry**: it reports its folder, so Files
  follows it (Preferences → Terminal turns this off) and the server's "Last login" line is not shown.
- **The setup window offers only the programs found on this computer**: PuTTY, SuperPuTTY, MobaXterm (and on
  Linux Remmina) can be ticked only when the program is installed. On Windows it only looks for the program's
  `.exe`; no session or settings file and no registry key is touched before Finish.
  File → Import still takes an exported file from anywhere.
- **The local folder in Files works in the background**: a slow or large folder, or deleting one, no longer
  freezes the window, and changes made by other programs show up by themselves.
- **Files and the Commander share one file side**: the path bar, the vault banner, the file list and the
  context menu are now a single component for both panels and the local pane; the context menu is
  data-driven and its shortcuts are checked against the action table. No visible change except the
  Commander's Delete shortcut now also shows F8.

- **The plain-text notice under a password field is now a warning**, also in Tools → Credentials, and the Master
  password window names every file that holds plain-text passwords (`session.yaml`, `config.yaml`).

### Fixed

- **A double-click on Paste pasted the text twice** — in the "Paste multiline text" question, the
  terminal's right-click menu and Edit → Paste: the closing window took the second click. A question
  now pastes at most once, and menus close without a fade.
- **An encrypted password survives a change of host, port or user**: it was kept but no longer opened, also after
  any edit of an entry with an explicit `port: 22` (SSH) or a changed user in Credentials. It is now encrypted
  again for the new details; with the vault locked Termigator asks for the master password first. For an entry that
  already lost its password this way, type the password again.
- **One unlock question at a time**: several tunnels that start with Termigator and restored tabs each opened
  their own master password window.
- **Credentials: typing into the password field and clearing it again keeps the encrypted password**, as the field
  says.
- **A Commander copy or move no longer overwrites a file without asking** when the existing file is hidden or
  the destination you typed is a subfolder: the name check now lists the real destination folder (upload,
  download, host to host and on one host). If the folder cannot be listed nothing is copied.
- **The Commander's context menu shows its own keys** (F7 for New folder, Ctrl+R for Refresh).
- **The "Browse as another user" shell ends when the last tab using it closes.**
- **MobaXterm sessions with a saved credential log in as the right account**: a user field like `[cred]` (also as
  `CORP\[cred]`) is no longer taken literally — SSH falls back to MobaXterm's last user or the local account, SFTP
  to the local account, and RDP asks for it; the import lists those sessions.
- **The edit copy of a file is kept per machine**: the same path on two hosts with one address behind
  different jump hosts no longer shares a working copy.
- **A long copy, move or delete on a host is no longer cut off after 30 seconds.**
- **A navigation asked while the list is still reading is no longer lost**: Files and the Commander open
  the last folder asked for once the listing finishes (a user's navigation wins over following the
  terminal, and a navigation to another host in the meantime is dropped).
- **Commander: a side that changes its host while a copy or move is being checked stops it**: F5 / F6 could
  act on the newly opened host with the names chosen on the previous one.
- **Names differing only by letter case no longer overwrite each other silently on Windows hosts** (and on
  this computer under Windows and macOS): Files and the Commander ask as for the same name, and two
  selected files that would become one are refused.
- **Resume no longer corrupts a file that a download was replacing**: an interrupted download offers Resume
  only when nothing was there before it; otherwise Retry copies it again from the start.
- **Two queued transfers to the same place no longer overwrite each other silently**: the second one is
  refused with a message while the first has not finished.
- **F6 between a host and another place keeps the originals when the copy may not be whole**: a folder with
  names differing only by letter case (one file on Windows or macOS), or a download whose files or sizes do
  not match the host's.
- **The same private address behind different jump hosts is no longer taken for one machine**: the
  Commander copies between the two hosts instead of within one, and a password typed for one is not sent
  to the other.
- **Commander: a copy or move onto a name that is a link is refused** instead of writing through the link,
  and a move into the same folder reached through a link stops before it touches the files.

### Security

- **The folder a host-to-host copy passes through is private on Windows too** (only the current user), as it
  already was on Linux and macOS.
- **Remote file names can no longer reach outside the cache or relay folder** (Windows): the view/edit copies
  and the host-to-host relay refuse names with `\`, `:`, control characters or a trailing dot or space (a host
  could serve `..\..\x.bat` and have it written to the Startup folder).
- **F3 / F4 no longer start programs**: file types your system would run or install with its default
  application are not opened with it (Windows: programs, scripts and installers such as `.exe`, `.bat`,
  `.ps1`, `.js`, `.py`; macOS: `.app`, `.command`, `.pkg`, `.dmg` and similar; Linux: `.desktop`, `.appimage`,
  `.jar`, and the Windows types Wine takes: `.exe`, `.msi`, `.lnk`, `.bat`, `.cmd`, `.url`, `.reg`, `.scr`, `.cpl`). On Linux, scripts such as `.sh` or `.js` open for viewing and editing again; with a
  configured editor, F4 opens any host file. The temporary copy is private (0600).
- **Names with a backslash are refused in commands run through the host's login shell** (size of a folder,
  copy, move, delete, free space, Open terminal here): fish read `\` inside quotes as an escape and could be
  made to run a command from a file name. A folder name with control characters, or a Windows host, opens the
  terminal without the `cd`.
- **Shift+F5 (copy under a new name) refuses a colon in the name on Windows** (`C:x` would write outside the
  folder, `a:b` into an alternate data stream).
- **minisign-verify 0.3.2** for the Windows update signature check (from 0.3.1; adds Minisign 2 support, the
  release signatures stay as they are).

## [0.11.2] - 2026-12-18

### Fixed

- **The first-run window no longer reads other programs' sessions by itself.** It used to read PuTTY,
  SuperPuTTY and MobaXterm sessions as soon as it opened, just to count them; on managed (company) Windows
  computers security software could report that as "possible theft of remote session data". Now nothing is
  read until you tick a program and press Finish.
- **On Windows, Termigator asks before reading PuTTY, SuperPuTTY or MobaXterm sessions** (in the first-run
  window and in File → Import), and says that security software may report it. Passwords are never imported.
- **Clicking Paste in the "Paste multiline text" question pasted the text twice.** Enter pasted it once.
- **Searching a host list with thousands of entries is much faster.** With 1800 hosts on Windows, each key
  after the first takes about 15 ms instead of 180 ms. The first key is about twice as fast.
- **The connection test of the host list shows icons** instead of ✔ ✘ characters that some fonts lack.

### Added

- **An orange warning crocodile** for warnings, for the question before reading other programs' sessions, and
  for a connection test where the port is open but the server sent no SSH or VNC greeting.
- **The AppImage carries AppStream metadata** (description, screenshots, links) and a desktop file that older
  validators accept, for software centres and the AppImage catalog.

## [0.11.1] - 2026-12-17

### Fixed

- **Files: Delete, Rename and Permissions act on the entry the dialog named**, also when the list was read again
  while the dialog was open (an upload ended, the terminal's folder was followed). Before, another file of the
  list could be deleted. The same for downloads and uploads that ask first.
- **Renaming a host that has no name of its own** (only possible in a hand-written `config.yaml` or a nameless
  MobaXterm session) no longer makes it the SSH gateway of every entry without one. Since 0.3.0.
- **Renaming a host keeps the tunnels that go through it**, and renaming it in the edit window also keeps the
  RDP and VNC hosts that use it as their SSH gateway. Before, they kept the old name and stopped working, or
  went through another host of that name.
- **Cutting many hosts (Ctrl+X) no longer slows the list down** when there are thousands of them.
- **Quick connect never offers a host under a name that opens another one** (a host named like another host's
  "name — folder").
- **A saved tunnel without an SSH host** says so instead of starting through a host that has no name.
- **The keys of the file and host lists (arrows, Enter, F2, Delete…) always work.** After a slow start they
  could be dead until the list was opened again.
- **Searching and refreshing a host list with thousands of entries is about four times faster** (2000 hosts
  with labelled folders: about 40 ms a key instead of 150).
- **Renaming a host is fast with thousands of hosts**; with 10 000 it froze the window for seconds.

## [0.11.0] - 2026-12-17

### Added

- **A setup window on the first start** instead of the welcome message: it lists the sessions found on this
  computer (OpenSSH, PuTTY, Remmina, MobaXterm, SuperPuTTY) to import in one go, the look (colours,
  accent, side of the Hosts / Files panel, with a small preview), a few habits (paste with a right-click,
  New tab asks where to connect, reopening the last tabs, the local shell on Windows) and the update check.
  Skip it, or open it again from Settings → Set Up Termigator…. After an update from an older
  version a banner offers it once.
- **The SSH editor warns about a user name ssh would refuse** (spaces, control characters, a leading
  "-") under the User field while you type, instead of failing at connect.
- **The connection picker shows each host's label colour** (Ctrl+Shift+P, and Ctrl+Shift+T where a new tab
  asks where to connect), the same bar as in Hosts ([#16](https://github.com/Ernold11/Termigator/issues/16)).
- **The side panel can stay on the tab you chose.** Right-click Hosts or Files → Stay on the chosen tab
  (also in Settings → Appearance): opening a session no longer brings Files to the front. Off by default.

### Changed

- **Quick connect to the `user@host[:port]` of a saved SSH host opens that host**, with its label,
  password, key and gateway, instead of an unsaved session. Another user or port still opens one.
- **Saved hosts sharing a name are told apart in quick connect.** Each has its own row with its folder
  ("web — Production", "web — Staging"); before, one row stood for all of them and opened the first.
- **Buttons in one language, named after what they do.** On a system that is not in English, Qt's own
  buttons came translated ("Tak / Nie") under English questions; they are English now, like the rest of
  the app. Questions say "Close Tab", "Delete", "Reconnect" or "Import" instead of Yes, and Cancel
  instead of No. Dates and numbers keep the system's format.
- **Help → Host list tips is a small window that scrolls**, with the tips shortened and grouped under
  headings. The old message box filled a whole screen.
- **A new crocodile.** The connection test shows it with a question mark while probing, then with a tick
  or a cross; questions (closing a tab, deleting a tunnel…) have it instead of the theme's icon. The app
  icon and the logo are drawn in the same style.

### Fixed

- The welcome no longer comes back after a crash or a kill when everything was left at its defaults.
- **The AppImage (and the bundled .deb) starts on newer distributions** such as Fedora 45. The image
  no longer carries the build host's `libOpenGL` / `libGLESv2` (glvnd), whose different version next
  to the host's EGL / GL driver broke GL dispatch, and the bundled glibc / libstdc++ no longer shadows
  a newer host one (the host's Mesa/LLVM needs `GLIBC_2.44`, which the bundled glibc lacks). On a host
  with a newer glibc the app now runs against the host glibc; on older ones the bundled copy is used.
- **The AppImage's libraries stay in the app.** On a distribution with a glibc as new as the image's, the
  replaced 0.10.0 AppImage passed its library path on, so shells, ssh and the RDP / VNC viewers started
  from it loaded the image's libraries instead of the system's.
- **Uploads and downloads for a user name with a slash** (a Windows domain user written
  `domain/user`): scp took the target for a local path and the transfer failed with "cp: cannot create
  regular file". The user name now goes to scp and sftp as an option.
- **Windows: the home folder is found.** SSH keys looked in `.\.ssh` of the folder Termigator started
  from and offered to create keys there, local shells opened in `C:\`; both now use your user folder.
  Export → SSH hosts opens in `.ssh` (or your user folder) instead of `System32`.
- **Windows: a chosen radio button and a ticked checkbox are visible.** They were painted in the
  colour of the window, so Delete folder did not show which choice was active.
- **Windows: titles with a dash** no longer read "Test connection â€” web".
- **A detached tab's window opens at the size of its pane** (at least 480×320). It came up at the
  smallest possible size.
- **Windows: a detached tab keeps its text.** The terminal came up empty in the new window, and stayed
  empty when attached again.
- **The SSH and RDP editors keep their size when you switch tabs.** A window opened for the first time
  changed its size with every tab.
- **Settings: long texts wrap** instead of being cut off at the right edge, also with a large font.
- **The settings window keeps one size on every page**, its fields start on one line on all of them and are grouped in named sections, and the label colors sit inside their buttons.
- **Copy connection command, Test connection and the network tools are greyed out until a host is
  selected** in the list.
- **Windows: no more Linux-only hints in the editors.** Mosh and the FreeRDP arguments are shown only for
  an entry that already uses them; the examples are Windows ones.
- **Edit → Search hosts works from the Files tab** and with the side panel hidden: it shows Hosts first.

## [0.10.0] - 2026-12-12

### Added

- **Split a pane left or up, and move a tab into the neighbouring pane from the keyboard.** View →
  Split left / Split up (also in the tab menu), and View → Move tab Left / Right / Up / Down
  (Ctrl+Shift+arrows) send the current tab to the pane on that side without restarting its session,
  or split its own pane when it is at the edge ([#12](https://github.com/Ernold11/Termigator/issues/12)).
- **Several logins to one host connect once.** Terminal tabs, the Files panel, Synchronize and scp
  transfers that start while another login to the same host is still setting up the shared SSH
  connection (ControlMaster) now wait for it ("Waiting for another login to <host>…") and then run
  through it, so restoring two tabs to one host asks for the password once. After the wait limit they
  connect on their own. Fixes the "ControlSocket … already exists" warning.
- Files keeps its folder and its Follow state per terminal tab: switching tabs goes back to what Files
  showed on that tab.
- Pre-release versions (for example 0.10.0-beta.1) are understood by the updater and the packages; a
  beta updates to the final release.

### Changed

- Session logs, recordings and the output scanners (folder tracking, distribution detection) run off
  the window's thread, so a flood of output no longer slows the window down.
- Every platform reads the terminal output the same way (one PTY path). Input waiting for a shell that
  does not read it is limited to 4 MiB per tab (one paste is always taken whole); the tab says once
  when it had to drop some.
- The release check goes through Qt networking in C++: 30 s idle timeout, never redirected from HTTPS
  to HTTP.
- Internal architecture cleanup: application logic moved into the Qt-free core library with its own
  tests, the terminal engine is a separate crate (`termigator-term`), most QML views get structured
  data instead of JSON text. See `ARCHITECTURE.md`.

### Fixed

- The host list stays where it was scrolled when an entry is duplicated, renamed or moved, instead of
  jumping back to the top.
- Files: while browsing as the terminal's user, Follow its folder is still offered, so Files follows
  the terminal's folder after the switch too.
- Files no longer keeps showing a closed local shell's folder when no shell is left in front.
- Rearranging panes (splitting, docking, moving tabs) could rebuild the layout over and over until the
  window's script stack ran out; the layout is now rebuilt once.
- An automatic session log whose file-name template was set to an empty YAML value wrote to a file
  named `None`; it now uses the default template.
- The askpass socket is removed when Termigator exits.

## [0.9.1] - 2026-12-10

### Fixed

- Quick connect (Ctrl+Shift+T, File → Connect to…) opens a saved entry with the label it inherits from its
  folder, so the tab has the label's colour ([#11](https://github.com/Ernold11/Termigator/issues/11)).
- Windows: the SSH keys window shows the keys' fingerprints again and names the key file instead of its
  whole path.
- macOS: Files notices a user switch in an SSH tab (the process list also covers processes without a
  terminal).

### Changed

- Dependencies: zip 9.9, minisign-verify 0.3, windows-sys 0.101.

## [0.9.0] - 2026-12-05

### Added

- **Files notices a user switch in an SSH tab.** After `sudo su func`, `sudo -i` or `su - user` the Files
  panel says the terminal now runs as another user while Files still works as the login user (SFTP cannot
  switch users), and which folder the login user cannot open. **Follow its folder** types a one-line prompt
  hook into that shell (bash / zsh) so Files follows its `cd` again. Preferences → Terminal → *User switch*:
  ask (default), always follow, or do nothing. The check lists the host's processes over the tab's shared
  connection, so it needs OpenSSH ControlMaster (not on Windows) and never logs in again.
- **Files as another user (experimental).** An SSH connection can have a switch command (editor → Session →
  Experimental → *Files as another user*, e.g. `sudo su - func`). Files then offers **Browse as another
  user**: the command runs in a hidden shell of its own, a password question from the server is shown in
  the panel and the answer is sent once (never saved), and listing, new folder, rename, delete, permissions,
  single-file upload / download and Edit run as that user until **Stop**. Works on Linux and Windows,
  with classic sudo and sudo-rs. Recursive folder transfers, sync and resuming are not available in this
  mode yet; on Windows uploads are slow (about 17 kB/s).

### Changed

- The logo in an empty pane chomps once at startup and again on hover or click (not with animations off).

### Fixed

- In a narrow pane the last tab ran under the edge with its close button; tabs now share the tab bar,
  elide long titles and every tab keeps its close button.
- In the narrow side dock the Files panel's banners wrap their buttons instead of cutting them off.

## [0.8.1] - 2026-12-05

### Added

- **File → Import → Restore settings and connections (zip)…** puts a zip made by "Back up settings" back:
  `config.yaml` and `session.yaml` are checked before anything is written, the replaced files are kept
  beside them as `*.before-restore`, and Termigator restarts with its tabs to load them.

### Fixed

- "Back up settings" crashed Termigator after answering Yes to the question about passwords stored in plain
  text (the file dialog was opened while the question window was being closed).
- The backup zip always contains `session.yaml` (an empty connection list when there are no connections
  yet), so restoring it does not leave old connections behind. The menu entry is now
  "Back up settings and connections (zip)…".

### Changed

- **Update check every 3 hours** instead of once a day (at startup and while running). The request asks
  GitHub only whether the latest release changed (ETag, `If-None-Match`), so an unchanged answer is not
  downloaded again; after a failed check it retries sooner (10 minutes, doubling), and when GitHub's rate
  limit is reached it waits for the time GitHub gives.

## [0.8.0] - 2026-12-04

### Added

- **Connection picker**: File → Connect to… (Ctrl+Shift+P) opens a box over the terminals where you type a
  saved name or `user@host[:port]`; Up/Down pick from the saved entries and the quick-connect history, Enter
  connects, the first row is the local shell. On Windows New tab (Ctrl+Shift+T) opens it too, so a new tab
  asks where to go; Settings → Application → "New tab asks where to connect" turns that on or off on any
  system (`window.new_tab_picker`). ([#6](https://github.com/Ernold11/Termigator/issues/6))
- **SSH to Windows hosts** (Windows OpenSSH server): the Files panel lists, uploads, downloads, creates,
  renames and deletes there too (through PowerShell; paths look like `/C:/Users/me`, `/` lists the drives).
  With cmd as the server's SSH shell the terminal reports its folder, so Files follows `cd`. Changing
  permissions and folder sync are not available for Windows hosts.
- Settings → Appearance → Hosts / Files panel: the side panel can sit left or right of the terminals. The
  switch applies at once (open sessions and the panel's width stay) and is remembered.
- Distribution badges for KDE neon, Zorin OS, Proxmox VE, EndeavourOS, CachyOS, Garuda Linux, NixOS and FreeBSD.
  Oracle Linux, Amazon Linux and Garuda Linux show Tux (no logo under a free licence).

### Fixed

- SSH tabs to a Windows host ended at once with "'sh' is not recognized as an internal or external command".
  A host whose SSH shell cannot run the folder-tracking start (PowerShell, an unusual shell) now gets a plain
  SSH session automatically, also when the password is typed in the terminal.
- Split panes: a tab dropped anywhere on an empty pane now fills it (it used to split the empty pane
  again unless dropped in its middle), and an empty pane has a Close pane button next to New local shell.
  ([#7](https://github.com/Ernold11/Termigator/issues/7))
- The distribution badge in the host list shows the white logo again on every colour, as in 0.6.1 (0.7.0
  turned it black on Ubuntu, Arch, Red Hat and the light greens).
- The bottom edge of a field's frame is no longer cut off in dialogs (Move to folder, New folder, the
  editors), seen when a dialog sits on a half pixel or on a screen with fractional scaling.
- The RDP and VNC editors open at once with thousands of SSH entries (they took about 10 seconds on Windows
  with 1900 hosts): the SSH gateway is a field with suggestions instead of a list of every SSH entry. Type
  to filter, or click / press Down to list them; empty means direct.
- Expanding and collapsing folders in a large host list is instant again on Windows (about 0.6 s each with
  1900 hosts): the launch line is checked only for the entries shown, and where a client program lives
  (FreeRDP, telnet, a VNC viewer) is remembered until a folder on PATH changes, instead of searched for
  every RDP / telnet / VNC entry on every change.

## [0.7.0] - 2026-12-03

### Added

- **Your own keyboard shortcuts and mouse buttons**: Settings → Configure Keyboard Shortcuts… (Ctrl+Alt+,,
  in place of Help → Keyboard shortcuts) changes the keys of the menus, tab keys, terminal commands and
  detached windows: record a key or a mouse gesture (Ctrl/Shift/Alt + wheel, middle button, the side buttons
  Mouse 4 and 5), remove one, put one action or all of them back to the defaults. Conflicts show before
  saving, and a key the terminal needs (Ctrl+letter, Tab, Enter, Backspace, Esc) or a key on its own (a
  letter, an arrow, Delete…) is refused — F-keys may stand alone. Only the changes are stored (`shortcuts:`
  in config.yaml). The host list and Files keys stay fixed.
- **Folders stay open after a restart**: the host list remembers which folders (nested ones too) were
  expanded, and a collapsed Recent, and restores them; renamed, moved or deleted folders are followed. A
  collapsed Recent also stays shut when a host in it is dragged, moved or renamed.
  Settings → Application → "Remember which host folders and Recent are expanded" (on by default;
  `window.expanded_folders` / `window.recent_collapsed` in config.yaml).
- **Host list order**: right-click the empty space under the list → Sort: Manual (drag to reorder), Name
  A–Z or Z–A. In the manual order a folder dropped on the edge of another takes its place, and Move up /
  Move down (Alt+↑ / Alt+↓) moves it among its siblings (`group_order:` in config.yaml).
- **More terminal colour schemes**: MobaXterm, Dracula, Nord, Gruvbox Dark, Catppuccin Mocha and Latte,
  Tokyo Night, One Dark, Tango, XTerm and PuTTY, built in on Linux, Windows and macOS (Settings → Appearance).
- **VNC viewer choice and display options**: the VNC editor picks the viewer (the one from Settings, any
  found, or a typed path) and sets image quality, compression, colour depth, full screen, view only and
  keeping the remote desktop size — each only where the chosen viewer supports it (TigerVNC, TightVNC;
  KRDC and macOS Screen Sharing open with `vnc://`). Settings → Connections lists the viewers found.
- **Finding VNC viewers**: TigerVNC, TightVNC and RealVNC in Program Files on Windows, the TigerVNC app
  and the built-in Screen Sharing on macOS, KRDC and gvncviewer on Linux. With none, the tab says what
  to install for this system (apt, dnf, pacman, zypper, Homebrew or winget) and links tigervnc.org
  instead of running a missing program.

### Changed

- **Ctrl+mouse wheel zooms the terminal** (one step per notch), as in Konsole; it can be removed or moved to
  another gesture in Configure Keyboard Shortcuts.
- **A new RDP connection resizes the remote desktop with the window** (Resize the desktop with the window is
  on by default); saved connections keep their setting.
- **Dialogs grow with their content** up to the screen (popups up to the window) and then scroll, with OK /
  Cancel always visible below; a message shown in an open dialog no longer pushes the buttons off screen.

### Fixed

- **SSH with a saved password to a new host**: the tab now asks whether to trust the host key, as ssh does
  in Konsole (type yes or no); before, the connection failed until the key was in `known_hosts` (Linux:
  sshpass gave up on the question; Windows, macOS and jump hosts: the password helper refused it). A changed
  key is still refused. The Files panel, scp and tunnels cannot ask: connect in a tab first.
- The serial editor's Data / Parity / Stop row ends with the other fields, and a dialog made smaller no
  longer jumps back taller.
- An empty host list shows one welcome message instead of two.
- A saved password that cannot be decrypted (for example after it was changed by hand) says so in the Files
  panel, transfers and Synchronize, instead of claiming that the vault is locked.
- An RDP password with a line break is refused with a message (FreeRDP reads only its first line).
- The distribution badge in the host list uses black on light colours (Linux Mint, openSUSE, Manjaro…), where
  white was hard to read.
- **Windows, see-through terminal**: with a background opacity below 100 % the terminal was grey (not
  see-through) from the start, and only the parts redrawn after the window grew became see-through,
  leaving patches. It is see-through from the first frame now.
- **Windows, RDP in a tab**: a see-through setting let the desktop show through the remote desktop. The
  window is opaque while it shows a remote desktop and see-through again on a terminal tab;
  the message shown under an open menu is opaque too, and menus opening in turn over the remote desktop
  no longer make it flash.

## [0.6.1] - 2026-12-03

### Fixed

- **Named credentials with a master password**: an entry that uses a credential with a saved password
  failed to connect ("Cannot decrypt the saved password … does not match this entry") once a master
  password was set — in terminal tabs, the Files panel, scp transfers and tunnels. The credential's
  password is now opened as the credential and then lent to the entry.
- An encrypted password of the current format is never passed on as a password when the vault was
  not unlocked (the check knew only the older format).
- **RDP with a saved password and no domain** (Linux, macOS): FreeRDP asked for the domain first, took the
  password for it and stopped with `ERRCONNECT_CONNECT_CANCELLED`. The domain is now answered (empty) up front.
- **RDP with a saved password and a self-signed certificate** (Linux, macOS): with the password on its standard
  input FreeRDP could not ask whether to trust a certificate it had not seen, and gave up. Such a connection now
  trusts the first certificate and refuses a changed one (`/cert:tofu`, `/cert-tofu` for FreeRDP 2), unless the
  entry's extra arguments name a certificate option of their own.
- **RDP / VNC without a client installed**: instead of a terminal saying `xfreerdp3: command not found`,
  Termigator says that FreeRDP (or a VNC viewer) is missing and how to install it, or where to choose the
  program (Settings → Connections). A program set there that does not exist is named the same way, and on
  Windows a VNC entry without TigerVNC says so instead of failing in the terminal.
- **macOS: RDP uses FreeRDP's SDL client** (native window) before `xfreerdp`, which needs XQuartz; SDL3-only
  FreeRDP builds (`sdl3-freerdp3`, `sdl3-freerdp`) are found on Linux too.
- **macOS: install hints name Homebrew** (`brew install telnet`, `picocom`, `mosh`, `freerdp`, `tiger-vnc`)
  instead of `apt`.
- "Permission denied" when saving the configuration now says which directory belongs to another user
  (for example root) and how to give it back, or suggests `TERMIGATOR_CONFIG_DIR`.

### Added

- **Windows: RDP inside the tab** (the Remote Desktop control) instead of a separate mstsc window — tested against
  servers with a login screen of their own (xrdp) too: the screen shows at once, menus and dialogs of Termigator
  stay above the remote desktop, and nothing of the Windows desktop shows through it. "Open in a tab" in the RDP
  editor (Display) turns it off for an entry: it then opens in Remote Desktop Connection as before. The remote
  desktop follows the tab's size and scale across splits, detached windows and screen changes. Full screen,
  multiple monitors and shared drives still open mstsc.
- **Label names in the host list**: a folder or entry with its own label shows the label's name in a small
  pill in its color, so it reads without telling colors apart (Settings → Labels can turn it off). Entries
  that inherit it from their folder keep the colored bar, except in Recent, where no folder stands above
  them and they show the name too.
- An empty host list offers "New SSH connection…" and "Import ~/.ssh/config hosts…"; an empty pane after a
  split offers "New local shell".

### Changed

- **macOS: settings and sessions move to `~/Library/Application Support/Termigator`** (or
  `$XDG_CONFIG_HOME/termigator` when that variable is set). `~/.config` is often left owned by root by
  tools run under `sudo`, and Termigator could not save there. If you used Termigator 0.5 or 0.6 on a Mac,
  move the files once: `mv ~/.config/termigator/* ~/Library/Application\ Support/Termigator/` (before the
  first start of the new version, or with it closed).
- RDP's start size (`launch.rdp_resolution`) is now the pane the tab opens in by default, not the whole screen.
- Questions answer with what they do instead of Yes / No: “Overwrite / Skip” for files that already
  exist, “Update Entry / Add New” when a tab's connection is already in Hosts, “Delete Tunnel”, “Send”
  (broadcast), “Paste”, “Restart Now / Later” and “Close Anyway” when sessions are still running.
- Clearer messages: field names as the dialogs show them (“Use mosh”, Extra arguments, Remote command)
  instead of config keys, one wording for the same failure (“Could not build the ssh command.”), no
  leftover QTermWidget in the session-log notice, and `~/.ssh` instead of the full path in SSH keys.
  The editors' button reads “Test connection…” like the menu, and Settings → Labels talks about labels.
- Empty Credentials and Snippets windows show only what to do first, not a disabled form beside it.
- Test connection: the DNS row says why briefly (“No address associated with hostname”), and the results
  use theme icons instead of ✔ ✘.
- The built-in “Test” label is violet: blue was the selection color and looked like a selected row.
  Existing configurations keep their colors. Label names in the host list are never smaller than 8 pt.
- Windows, RDP in its own window (mstsc): it starts at the screen's size, and "Resize the desktop with the window"
  also scales the picture when the host cannot change its resolution, instead of scroll bars.
- Windows: changing the terminal's background opacity between 100 % and see-through asks for a restart (a
  see-through window let the desktop show through a remote desktop in a tab).
- FluentWinUI3 style: the tab's close button and the terminal icons ("New local shell", the "+" menu) show again
  instead of blank squares.
- Settings: Connections explains its fields in notes instead of hover-only tooltips; the Appearance note
  about restarts is one line; keyboard shortcuts list one section per menu.

### Packages

- New manual workflow **Clients** (`.github/workflows/clients.yml`): installs FreeRDP and TigerVNC the way the
  messages say (pacman, apt, Homebrew) and checks that Termigator finds and runs them; on Windows, without
  TigerVNC, that a VNC entry says to install it.
- The macOS and Windows sources archives retry `craft --fetch` when a download server fails for a moment.

### Known issues

- **Windows: a tab with a remote desktop cannot be detached to its own window yet** (Detach to window is greyed
  out for it): moved into another window the Remote Desktop control kept showing only a corner of the desktop.
  Planned for 0.7.0.

## [0.6.0] - 2026-11-30

Termigator on Windows updates itself; copy and paste in the terminal work as in Konsole and PuTTY.

### Added

- **Windows updates itself**: when a newer release is out, **Update Now** (in the update window, from the
  banner or **Help → Check for Updates**) downloads its installer with a progress bar (cancel and retry
  work), checks the installer's signature against the key built into Termigator, then closes Termigator,
  installs the update in the same folder and the same mode (this user / all users) and starts it again with
  your tabs. Settings and sessions stay where they are; if the installation fails or is cancelled, the
  previous version is put back and started, and the next start says what happened.
- **Help → Check for Updates** on every platform: the current and the available version with the release
  notes, **Remind Me Later** and **Skip This Version**. While Termigator runs, the daily check repeats
  itself, so a window left open for days still learns about a release. About shows whether a newer
  version is out.

### Embedded terminal

- **Copying a soft-wrapped line gives one line**: a long command or URL wrapped by the terminal width is
  copied without the line breaks the wrapping put in (block selections still give one line per row).
- **Konsole's clipboard keys**: Ctrl+Ins copies, Ctrl+Shift+Ins pastes the mouse selection (new
  **Edit → Paste selection**) and Ctrl+middle-click pastes the selection and presses Enter.
- **Windows and macOS**: the middle click pastes the clipboard, as in PuTTY and MobaXterm (it used to paste
  the last mouse selection, so text copied elsewhere with Ctrl+C never came out). On Windows a mouse
  selection is copied by default (Preferences → Clipboard). Linux is unchanged.

### Packages

- The sources archives retry a download from download.kde.org, whose mirrors are sometimes down.

## [0.5.0] - 2026-11-29

macOS (experimental) and Fedora join the platforms; the window follows the desktop's accent colour.

### macOS (experimental)

- **Termigator runs on macOS 13+ on Apple Silicon**: `Termigator-<version>-macos-arm64.dmg` with its own Qt,
  KF6 and the Breeze style (from KDE Craft), the same look as on Linux. Built and started on GitHub's macOS
  runners; not yet tested by people on a Mac — reports welcome. Ad-hoc signed, not notarized: the first time,
  right-click the app → Open.
- The embedded terminal, SSH (saved passwords through the built-in askpass helper, no `sshpass`), SFTP and the
  Files panel, tunnels, telnet and serial work as on Linux; the core's tests pass on macOS.
- The Control key works as Control in the terminal (Ctrl+C, Ctrl+R); the app's shortcuts use ⌘ and are shown
  the macOS way (⌘⇧T). Started from Finder or the Dock, Termigator still finds Homebrew's tools (FreeRDP,
  TigerVNC, picocom).
- Not on macOS: the external-terminal mode, the global show / hide shortcut and the Remmina import.

### Packages

- **Fedora 45**: a native package (`termigator-<version>-1.fc45.x86_64.rpm`, `scripts/make-rpm.sh`) on
  Fedora's own Qt 6 and KF6.

### Look

- **Accent colour**: the window follows the desktop's accent (KDE's accent colour, the macOS / Windows
  one) also with *Colours: Light / Dark* and outside Plasma, where it used to be Breeze's blue; Preferences →
  Appearance → *Accent colour* can set another one. Applied as Plasma applies an accent.
- With an interface style other than org.kde.desktop (Fusion, FluentWinUI3): the ☰ menu's Session, Tools,
  Settings, Help and More entries no longer have larger icons than the rest, the pages of the settings window
  have their icons (they were blank squares), and the tool bar and status bar no longer let the desktop show
  through while the terminal background is see-through.

## [0.4.1] - 2026-11-28

Fixes from an audit of the embedded terminal.

### Embedded terminal

- **Fixed a crash** of the whole application when searching without *Match case* in output that has a
  character whose lower case is longer or shorter (Turkish `İ`, the Kelvin sign) before a match.
- **Shift+Tab** reaches the program (reverse completion in shells, mc, dialog forms, vim); before, it sent
  nothing. `Ctrl+@` sends NUL, as in xterm.
- **Shift+PgUp / Shift+PgDn** page through the scrollback, and typing or pasting returns to the bottom, as in
  xterm and Konsole. In full-screen programs (the alternate screen) the program still gets these keys.
- htop's values, totals and thread counts are readable with the built-in Breeze scheme (its bright black was
  almost the background colour), and bold text in the eight ANSI colours is drawn in their bright twins.
- Faint text (`SGR 2`: zsh autosuggestions, git, systemd) is drawn dimmed.
- The selection shows over coloured cells (mc's panels, coloured lines) and over the empty cells a prompt
  skips; a single click clears it, and a **triple click** selects the whole line.
- Search highlights and Ctrl+click on links hit the right text after wide characters (CJK, emoji) and
  combining marks.
- The cursor is no longer drawn on the top-left cell while the view shows the scrollback.
- Text with Windows line ends (CRLF) is pasted as one Enter per line, not two.
- **Programs can copy to the clipboard** (OSC 52: vim, nvim, tmux, also over ssh). Settings → Clipboard →
  *Let programs copy to the clipboard* (on by default); programs can never read the clipboard.

## [0.4.0] - 2026-11-27

### Embedded terminal

- **See-through background**, as in Konsole: Settings → Appearance → *Background opacity* (30–100 %) and
  *Blur what shows through* (KDE). Only the terminal's default background lets the desktop show; text,
  coloured cells, tabs, toolbars and the side panel stay solid. Without a setting, the Konsole colour
  scheme's `Opacity` / `Blur` apply. One setting for every tab and detached window.
- Full-screen programs stay on the cell grid: a coloured blank cell (mc's panels) no longer shifts the
  rest of its row left, and box drawing and block elements are drawn as shapes, so frames meet their
  corners (k9s) whatever the font has.

### Window

- **One instance:** starting Termigator again (menu, desktop shortcut) brings the running window
  forward — from the tray, minimized or behind other windows — instead of a second copy; sessions,
  transfers and tunnels keep running. Several starts at once and a crashed instance are handled.
  Settings → Application → *Allow only one application instance* (on by default) allows several.
- The menu bar is hidden by default and its menus sit behind a **☰** button at the end of the toolbar,
  laid out as in KDE applications: frequent actions first (duplicate, reconnect, log, full screen, zoom),
  then Session, Tools, Settings and Help, and **More** with File, Edit and View. **View → Show menubar**
  (`Ctrl+Shift+M`) brings the classic menu bar back, as in Konsole; the terminal's context menu offers it
  too. Hiding the toolbar shows the menu bar, so the menus stay reachable.
- **MultiExec** moved to `Ctrl+Alt+M` (`Ctrl+Shift+M` now shows the menu bar).
- Windows: a lone `Alt` also shows the menu bar with its first menu open, as in Windows applications.
- The status bar is slimmer and hides with the side panel it describes. It shows the summary of the side
  tab in front: the host list, or the Files panel's status line (which no longer takes a line of the
  panel). Its right corner shows the version: *up to date*, or *Termigator X is available* with a link to
  the release page (from the last update check).
- The tray icon's menu no longer tries to open at start (a warning on Wayland).
- The main window loads again with Qt 6.10 (a type cycle in the settings dialog stopped it).

## [0.3.0] - 2026-11-26

### Hosts

- Folders are managed fully from the tree: rename only renames, **Move folder to…** picks a target, and
  **Delete folder…** asks where the entries and subfolders go (the parent, another folder, or deleted
  with it). An emptied folder stays.
- Keyboard in the tree: `F2` renames in place, `Delete` asks first, `Ctrl+C` / `Ctrl+X` / `Ctrl+V` copy
  and move hosts and folders (an in-memory clipboard, passwords never reach the system clipboard),
  `Ctrl+N` makes a folder, `Space` / `Left` / `Right` fold and move, `Esc` cancels. The menus show the keys.
- **Add to Hosts…** in a tab's context menu saves an open connection (without its secrets), or updates the
  entry it matches.

### Embedded terminal

- The multiline paste question fits its text instead of the window; `Enter` answers **Yes**, `Tab` moves
  between Yes and No.
- Dragging a selection past the top or bottom edge scrolls the terminal.
- The mouse wheel reaches programs on the alternate screen (vim, less, htop, k9s), as mouse reports or as
  arrow keys; `Shift` keeps it in the scrollback.
- Programs that track mouse buttons (vim `mouse=a`, tmux, mc) get drags; motions are reported once per
  cell; programs are told the real cell size in pixels (image tools such as chafa draw at the right size).
- The zoom stays with the tab through split, drag, move and detach.
- The text no longer touches the left edge or hides under the environment frame.
- A tab that ended after a bell or activity mark keeps its disconnect icon and tooltip.

### Connections

- The quick-connect field keeps a history (opens on click, `Down` or the dropdown button; `Shift+Delete`
  forgets an entry; length in Settings → Application, 0 = off). `user:password@host` is refused, so a
  password never reaches ssh's arguments or the history.
- A tunnel can have its own private key, and the jump host of an SSH entry its own key (**Jump host key**
  on the Forwarding tab); keys with a passphrase get **Add to agent…**. The SSH dialog tabs scroll.

### Files

- Both panes work from the keyboard: `Enter`, `Backspace` / `Alt+Up`, `Delete`, `F2`, `Ctrl+N`, `F5`,
  `Shift+F10`, and in the local pane the arrows, `Home` / `End`, `Page Up` / `Down` and `Ctrl+A`.

### Desktop

- With the tray icon on, closing the window asks: **Hide in Tray**, **Exit** or Cancel, with "Remember my
  choice" (Settings → Application → Close behavior). File → Quit and the tray's Exit always exit; a logout
  closes without asking. The tray menu has Show / Hide / Exit, and a double click restores the window.

### Fixes

- Windows: the tray shows Termigator's icon instead of a generic terminal prompt.
- With Qt 6.12.1, dragging the terminal's scroll handle no longer jumps towards the top.
- An incremental build could compile the QML against an older build's QObjects and crash; every build now
  compiles the QML like a clean one.

## [0.2.0] - 2026-11-22

First public release.

### Connections

- SSH (optionally over mosh), RDP (FreeRDP on Linux, `mstsc.exe` on Windows), VNC (TigerVNC), telnet and
  serial, plus favourite commands. Connection kinds without a client on the machine are greyed out.
- Saved connections in nested folders (`prod/web/eu`) with drag & drop, search (`Ctrl+Shift+H`),
  duplicate, quick connect (`Ctrl+Shift+O` or the toolbar field) and "copy the exact `ssh` command"
  (password masked).
- Labels for hosts and folders (inherited inside a folder), shown on the tab, with an optional coloured
  frame around the panel; one or two lines per host in the list.
- RDP starts with the screen's size by default; a host can override it.
- Test connection without logging in, network tools (ping, traceroute, DNS, port check, port scan).

### Embedded terminal

- Ghostty's VT engine (libghostty-vt) with tabs, nested split panes, detachable tabs, find, zoom,
  snippets, session logging, asciinema recording, MultiExec and broadcast to all live sessions.
- Follows your Konsole profile (colour scheme and font) unless you override it; every Ctrl+key
  combination reaches the program; middle-click pastes the mouse selection; bell sound.
- A stopped session keeps its tab and offers restart / close / save output; optional auto-reconnect with
  back-off, SSH keepalive and a disconnect notification.
- An external terminal (Konsole or any `launch.template`) per entry on Linux.

### Files

- SFTP-style sidebar that follows the active SSH tab and reuses its connection (OpenSSH ControlMaster, no
  second login), two-pane local / remote view, drag & drop transfers, a right-click menu in both panes,
  folder synchronisation with a plan you review first. Nothing is ever overwritten silently.

### SSH

- Jump hosts, local / remote / dynamic forwards, agent and X11 forwarding.
- Key manager: generate, copy, add to the agent, install on a host. The SSH editor warns about a public
  key or a PuTTY `.ppk` in the key field.
- A key that other users can read (a too open mode on Linux, an inherited ACL on Windows) still logs in:
  Termigator passes ssh a private copy, says how to fix the file and deletes the copy on exit.

### Secrets

- Saved passwords stay in plain text (files readable only by you) unless you set a master password
  (scrypt N=2^17 + AES-256-GCM); it is asked once per run and only when needed. Each encrypted password
  is bound to its connection, so it cannot be copied to another entry.
- The SSH and RDP editors say when a typed password will be saved without encryption.

### Import / export

- MobaXterm, PuTTY, SuperPuTTY (Windows), Remmina (Linux) and `~/.ssh/config`; backup export and an
  OpenSSH client config export.

### Desktop

- KDE look and feel (the same look on other desktops), global show / hide with `termigator --toggle`,
  `termigator --show`, `--version` and `--help`.
- Windows 11: ConPTY terminal, local shells (cmd, PowerShell, WSL), SSH password logins without
  `sshpass`, serial through `plink`, sounds; installer per user (no administrator rights) or for all users.
- Update check: once a day at startup a banner shows when a newer release is on GitHub (**Skip this
  version** hides it for good). Nothing is downloaded. Chosen in the welcome window on the first start,
  later in Settings → Configure Termigator… → Application.
- A configuration that cannot be read (a YAML error) shows the file, the line and an **Open folder**
  button instead of quitting; nothing is changed. Without a display it ends with an error message.

### Security

- Importing an `ssh_config` other than your own `~/.ssh/config` leaves out `ProxyCommand`,
  `LocalCommand` and the other options that run programs on connect, as well as `ForwardAgent` and
  `ForwardX11`, and lists the hosts it changed.
- Through a jump host the saved password is given only to the target host, never to the jump host's
  prompt (needs OpenSSH 8.4 or newer). Jump hosts with spaces and host names starting with `-` are refused;
  imported entries pass the same argument checks as typed ones.
- Configuration, session logs, recordings and runtime files are readable by your account only (Linux and
  Windows); SSH tunnels and transfers end together with Termigator, also after a crash.

### Packages

- Ubuntu 26.04 `.deb` (system Qt 6 / KF6), Linux Mint 22.x / Ubuntu 24.04 `.deb` (bundled Qt / KF6 in
  `/opt/termigator`), AppImage, Arch Linux, Windows 11 installer.
- Every package carries the licence texts of what it bundles; the sources of the bundled LGPL / GPL
  libraries are published with each release (`termigator-<version>-linux-sources.tar`,
  `termigator-<version>-windows-sources.tar`). Package builds check the checksums of every tool and source
  they download; the AppImage runtime is a pinned, checksummed release.
