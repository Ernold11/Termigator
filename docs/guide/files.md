---
title: Files
description: Browse, edit, transfer and synchronize the files of the host you are connected to.
---

# Files

The **Files** tab beside **Hosts** shows the files of the SSH session in front. With a local shell in front it shows
this computer, and with a container's shell the [files of the container](containers.md#files-of-a-container).

<figure>
<img src="../images/files.png" width="1200" height="640" alt="The Files panel lists /home/demo/site on web-01 beside the SSH session">
<figcaption>The panel is in the same folder as the shell on the right.</figcaption>
</figure>

On Linux and macOS it uses the terminal's own connection, so there is no second login. On Windows it logs in
separately.

## Work with files

Use the toolbar or the right-click menu, or drop files from your file manager into the list. In the Termigator style the
toolbar is one row of icons, and synchronize, hidden files, following the terminal and the local folder are in the **⋮**
menu. Transfers run in a queue below the
list, where you can cancel or retry them. **Resume** continues an interrupted download of a single file from a Linux, BSD or macOS host. It first checks that the part
you have matches the file on the server; if it does not, or cannot be checked, choose **Retry**. If only the connection
was lost, Resume stays.

| Key | Action |
|---|---|
| <kbd>Enter</kbd> | Open the folder |
| <kbd>Backspace</kbd>, <kbd>Alt+Up</kbd> | Parent folder |
| <kbd>F2</kbd> | Rename |
| <kbd>F5</kbd> | Refresh |
| <kbd>Delete</kbd> | Delete, after a question |
| <kbd>Ctrl+A</kbd> | Select all |
| <kbd>Ctrl+N</kbd> | New folder |

**Local folder beside** shows a local folder next to the remote one, so you can drag between them.

## Edit a remote file

Choose **Edit (auto-upload on save)** in the right-click menu. Termigator downloads a copy, opens it in your editor
and uploads it every
time you save. If the file changed on the server in the meantime, it asks before overwriting it.

Set the program with **Editor for remote files** under **Settings → Configure Termigator… → Connections**. Without
one, the desktop's default application opens the file.

## Follow the terminal

When you `cd` in the session, Files goes to the same folder. This works with bash, zsh, fish and sh. If you
browse somewhere else in the panel, following pauses until you press **Follow terminal folder** or `cd` again.

In a shell that was started another way, right-click the terminal and choose **Enable folder tracking in this
shell**. To switch the feature off, clear **Track the folder of SSH sessions** under **Settings → Configure
Termigator… → Terminal**.

## Synchronize folders

**Synchronize…** compares a local folder with a remote one, including subfolders, by size and modification
time.

1. Choose the two folders and a direction. **Both ways** keeps the newer file.
2. Press **Compare** to see the plan.
3. Press **Synchronize** to carry it out. Termigator compares once more first: if a selected file changed in the
   meantime, it copies nothing and shows the new plan. A change made later, while a copy waits in the queue, is not noticed.

Files are never deleted. Links and special files are never copied or replaced, and a folder too large to list
completely is refused. The server needs GNU `find`, so this does not work with BusyBox or Windows servers.

## After sudo or su

If you switch users in the terminal, Files keeps working as the user you logged in as, because SFTP cannot
switch. A banner says so and offers **Follow its folder**, which follows the new shell as far as your login user may
read. The banner does not appear on Windows.

### Browse as another user (experimental)

For accounts nobody can log in to directly, set **Files as another user** under **Advanced** in the SSH entry,
for example to `sudo su - deploy`. Files then offers **Browse as another user**. If the server asks for a password,
you type it in the panel; it is sent once and not saved. The server has to run the command as given: an account
whose logins are tied to one fixed command (`ForceCommand`) does not work here.

In this mode there are no recursive folder transfers, no copies to or from another host, no synchronize and no resume. Uploads from Windows run at
about 17 kB/s.

## Files without a terminal

Right-click an SSH host and choose **Open files (SFTP)** to open its files in a tab. To make that the default for an
entry, tick **Open as a file browser only (SFTP) — no terminal** under **Session**.

## Limits

- Before a folder is uploaded into one that exists, Termigator looks for links inside it on the server. If a file would go
  through one, nothing is uploaded and the message names the link. A link made during the upload is not noticed.
- The panel cannot ask for a key's passphrase. Load the key into your [SSH agent](ssh.md#keys) first.
- It cannot ask about a new host key either. Connect in a terminal tab first.
- On Windows servers, permissions and synchronize are not available.
