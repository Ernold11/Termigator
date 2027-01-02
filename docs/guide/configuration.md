---
title: Configuration files
description: Where session.yaml and config.yaml live, and what their keys mean.
---

# Configuration files

You can set almost everything in the app, so you rarely need to edit these files. This page is for backups,
scripting and repairs.

## Where they are

| System | Folder |
|---|---|
| Linux | `~/.config/termigator/` |
| Windows | `%APPDATA%\termigator\` |
| macOS | `~/Library/Application Support/Termigator/` |

- `TERMIGATOR_CONFIG_DIR` names another folder, used as it is.
- Otherwise, if `XDG_CONFIG_HOME` is set (on any system), the folder is `$XDG_CONFIG_HOME/termigator`.
- **File → Open config folder** shows the folder in use.

The two main files are `session.yaml` (connections) and `config.yaml` (everything else).

> [!IMPORTANT]
> **Quit Termigator before you edit a file by hand**, or it may overwrite your change.

Comments in `config.yaml` survive when the app saves it. `session.yaml` is written anew, so comments there are
lost. If a file has a YAML error, Termigator does not start and names the file and line.

## session.yaml

A list of connections:

```yaml
- label: web-01
  host: web-01.example.com
  user: admin
  port: 22
  group: Production/Web
  environment: production
  proxy_jump: bastion.example.com
  identity_file: ~/.ssh/id_ed25519
  local_forwards:
    - "8080:127.0.0.1:80"

- label: office PC
  protocol: rdp            # rdp, vnc, telnet, serial; without it: ssh
  host: 192.0.2.20
  user: alice
  domain: EXAMPLE

- label: switch console
  protocol: serial
  device: /dev/ttyUSB0
  baud: 115200
```

### Keys of an SSH entry

| Key | Meaning |
|---|---|
| `label`, `host`, `user`, `port` | name and target |
| `group` | folder path, `/` between levels |
| `environment` | id of a label (see `environments` below) |
| `tags` | list of words the host search matches |
| `terminal` | `embedded` or `external` (Linux only) |
| `password`, `credential` | a saved password, or the name of a credential |
| `identity_file` | private key |
| `proxy_jump`, `jump_identity_file` | jump hosts (comma-separated) and their key |
| `local_forwards`, `remote_forwards`, `dynamic_forward` | `ssh -L`, `-R`, `-D` |
| `forward_agent`, `x11_forwarding`, `compression` | on / off |
| `strict_host_key_checking` | `accept-new`, `ask`, `yes`, `no` or `off` |
| `extra_ssh_args`, `remote_command`, `startup_commands` | extra options and commands |
| `remote_locale` | sets `LANG` / `LC_ALL` |
| `use_mosh`, `auto_reconnect`, `files_only` | on / off |
| `files_switch_command` | experimental: browse files as the user this switches to |
| `pinned` | kept at the top of the list |
| `icon` | icon chosen with **Set icon** |

The commented template
[`session.example.yaml`](https://github.com/Ernold11/Termigator/blob/main/config/session.example.yaml) shows
more, including the RDP options.

## config.yaml

Only values that differ from the default are normally written, so a missing key means the default.

```yaml
window:
  default_terminal: embedded    # or external (Linux only)
  check_updates: false          # default true
  close_action: ask             # ask, tray or exit
  quick_history_limit: 0        # default 20; 0 remembers nothing
  vault_lock_on_sleep: true     # forget the master password before a sleep; default true
  vault_lock_idle_minutes: 15   # and when idle: 5, 15, 30 or 60; default 0, never
  quick_style: Termigator.Style # interface style; the program's own look
  theme: termigator             # theme of that style
  ui_theme: auto                # auto, light or dark
  accent_color: ""              # "#rrggbb", "desktop", or empty: the theme's
  session_restore: true         # reopen tabs and splits; default false

launch:
  ssh_keepalive_seconds: 15
  ssh_control_master: true
  confirm_multiline_paste: true
  allow_clipboard_write: false  # default true
  session_log_auto: false
  host_status_poll: false       # TCP availability checks of listed hosts
  host_status_interval: 300     # seconds, 60 to 3600
  session_log_template: "~/termigator-logs/{label}/{date}_{time}.log"

credentials:
  - name: ops
    user: admin

tunnels:
  - name: db
    via: web-01                 # label of a saved SSH entry
    forwards:
      - "L 5432:db.example.com:5432"
    autostart: false

snippets:
  - name: disk usage
    command: df -h
    enter: true
```

| Section or key | Holds |
|---|---|
| `window` | window size and behaviour, look, tray, update check, confirmations |
| `launch` | terminal, shell (empty: `$SHELL`), editor, clipboard, logging, SSH and client programs (`rdp_client`, `vnc_client`, `serial_client`) |
| `favorites` | favorite commands |
| `credentials` | shared logins: `name`, `user`, `password`, `domain` |
| `environments` | the labels: `id`, `name`, `color`, and optional `ask_close`. A live session with this label asks before closing or reconnecting even when general confirmations are off. Defaults to `true` for the `production` id (case-insensitive) and `false` for other labels. |
| `group_environments`, `group_order` | labels of folders and the manual folder order |
| `tunnels`, `snippets` | **Tools → Tunnels…** and **Edit → Snippets** |
| `shortcuts` | changed keyboard shortcuts |
| `quick_history` | recent Quick connect targets (passwords are never kept) |
| `vault` | master password parameters. Do not edit |

The app also keeps state there (such as the last session's tabs, recent targets and expanded folders) and in other
files in the same folder, such
as `update-check.json`.

## Passwords in these files

Without a [master password](passwords.md), `password:` values are plain text. With one they look like
`enc:v2:…` (older ones `enc:v1:…`). An `enc:v2:` value only opens for the same protocol, host, port, user and
serial device, so changing those by hand, or copying the value to another entry, makes it unusable. Enter the
password again in the app instead.

## Backups

[Import and backup](import-export.md#back-up-and-restore) describes the backup in the app. If you copy the files
yourself, copy both: encrypted passwords need the `vault` section of `config.yaml`, and the master password alone
cannot open them without it.
