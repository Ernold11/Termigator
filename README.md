<div align="center">

<img src="assets/termigator-banner.png" alt="Termigator: Open a shell, I don't bite" width="800">

**A free, open-source alternative to MobaXterm for Linux, Windows 11 and, experimentally, macOS.**<br>
Your SSH, RDP, VNC, telnet and serial connections in one list, with a built-in terminal, the files of your hosts and their containers.

[Download](https://github.com/Ernold11/Termigator/releases/latest) ·
[Documentation](https://ernold11.github.io/Termigator/) ·
[Changelog](CHANGELOG.md) ·
[Report a problem](https://github.com/Ernold11/Termigator/issues)

[![Latest release](https://img.shields.io/github/v/release/Ernold11/Termigator?label=release&logo=github)](https://github.com/Ernold11/Termigator/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Ernold11/Termigator/total?label=downloads&logo=github&color=blue)](https://github.com/Ernold11/Termigator/releases)
[![Stars](https://img.shields.io/github/stars/Ernold11/Termigator?style=flat&label=stars&logo=github&color=blue)](https://github.com/Ernold11/Termigator)
[![Platforms: Linux, Windows 11, macOS (experimental)](https://img.shields.io/badge/platforms-Linux%20%7C%20Windows%2011%20%7C%20macOS%20%28experimental%29-lightgrey?logo=linux&logoColor=white)](https://ernold11.github.io/Termigator/guide/install.html)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

[![CI](https://github.com/Ernold11/Termigator/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Ernold11/Termigator/actions/workflows/ci.yml?query=branch%3Amain)
[![CodeQL](https://github.com/Ernold11/Termigator/actions/workflows/github-code-scanning/codeql/badge.svg?branch=main)](https://github.com/Ernold11/Termigator/actions/workflows/github-code-scanning/codeql)
[![Rust test coverage: 94%](https://img.shields.io/badge/Rust%20coverage-94%25-brightgreen?logo=rust&logoColor=white)](https://ernold11.github.io/Termigator/guide/building.html#tests-and-coverage)
[![QML test coverage: 92%](https://img.shields.io/badge/QML%20coverage-92%25-brightgreen?logo=qt&logoColor=white)](https://ernold11.github.io/Termigator/guide/building.html#tests-and-coverage)

</div>

<p align="center">
  <img src="docs/images/termigator-0.13.0.gif" width="900" alt="Termigator 0.13.0 demo: an SSH host with its Docker containers in the host list, a shell and files of one container, a copy to a server in Commander, a tab dragged into a split and typing into both servers with MultiExec"><br>
  <sub>Containers under their host, the two-column Commander, split tabs and typing into two servers at once.</sub>
</p>

There is no paid version, no account and no telemetry. Apart from your own hosts, the only server Termigator contacts is
GitHub, to check for updates, and you can [turn that off](https://ernold11.github.io/Termigator/guide/security.html#what-connects-where).

<p align="center">
  <a href="#highlights">Highlights</a> ·
  <a href="#new-in-0130">New in 0.13.0</a> ·
  <a href="#everything-else-it-does">Features</a> ·
  <a href="#install">Install</a> ·
  <a href="#faq">FAQ</a>
</p>

## Highlights

### Containers live under their host

Connect to a server and its Docker and Podman containers and Proxmox VE guests appear under it, with their state. Open a
shell with a double-click, follow a log in its own window, or browse, edit and copy a container's files. Nothing is
installed on the server. [Containers and Proxmox VE](https://ernold11.github.io/Termigator/guide/containers.html)

<p align="center">
  <img src="docs/images/containers.png" width="900" alt="The host list shows the Docker containers of web-01 with their status, next to a shell opened in one of them">
</p>

<table>
<tr>
<td width="50%"><img src="docs/images/container-logs.png" alt="A log window with the container's name and state in its top bar and colored log lines below"><br><sub>A log in its own window, with search and saving.</sub></td>
<td width="50%"><img src="docs/images/container-files.png" alt="The Files panel lists /srv/app inside the api container, next to the shell of the same container"><br><sub>The files inside a container, next to its shell.</sub></td>
</tr>
</table>

### Files follow your shell

Type `cd` in an SSH session and the Files panel goes to the same folder. Open a remote file in your own editor and every
save is uploaded. On Linux and macOS there is no second login. [Files](https://ernold11.github.io/Termigator/guide/files.html)

<p align="center">
  <img src="docs/images/files.png" width="900" alt="The Files panel lists /home/demo/site on web-01 beside the SSH session that is in the same folder"><br>
  <sub>After <code>cd site</code> on web-01, the panel on the left shows the same folder.</sub>
</p>

### Commander: two columns for bigger jobs

Copy and move files between your computer and a host, or between two hosts, with the keys of Midnight Commander. A queue shows the progress, and you can keep browsing while it works.
[Commander](https://ernold11.github.io/Termigator/guide/commander.html)

<p align="center">
  <img src="docs/images/commander.png" width="900" alt="The Commander with a local project folder on the left, two files selected, and the same project on web-01 on the right"><br>
  <sub>A project on this computer on the left, its copy on web-01 on the right.</sub>
</p>

### Many servers at once, production in red

Select two to four hosts and open them side by side. With MultiExec every key goes to all remote sessions. Colored labels
mark the list and the tabs, and a session labelled Production asks before it closes.
[Terminal](https://ernold11.github.io/Termigator/guide/terminal.html) · [Labels](https://ernold11.github.io/Termigator/guide/connections.html#labels)

<p align="center">
  <img src="docs/images/main.png" width="900" alt="Termigator with a folder tree of hosts on the left, an SSH session to web-01 in the middle, and a local shell above a session to web-02 on the right"><br>
  <sub>Two production servers with red labels, and a local shell without one.</sub>
</p>

> [!CAUTION]
> MultiExec types into **every** remote session that is open, also into tabs you cannot see. A banner with a **Stop** button shows
> while it is on, and you can exclude single tabs.

## New in 0.13.0

- **Containers:** the list under each host, shells, consoles, logs and files, all described above.
- **A look of its own:** twelve themes, most of them dark and light, and short animations you can turn off.
- **Commander** is no longer experimental, and copies within one server now run in the queue.
- **Side by side:** open up to four selected hosts in equal panes, and move between panes with <kbd>Alt+Shift</kbd> and
  an arrow key.
- **Safer closing:** labels that ask before a session is closed or reconnected.
- **State at a glance:** marks for open, lost and failed sessions in the host list and on the tabs. A ring can
  also show which hosts answer on their port; this is off until you turn it on.

<p align="center">
  <img src="docs/images/themes.png" width="900" alt="The same Termigator window in four themes, two dark and two light"><br>
  <sub>Four of the variants. The terminal stays dark in the light themes too.</sub>
</p>

The [changelog](CHANGELOG.md) has the full list, with the fixes.

## Everything else it does

<table>
<tr>
<td width="50%" valign="top">

**Connections**

- Nested folders, labels, tags, search, pinned hosts
- [Imports](https://ernold11.github.io/Termigator/guide/import-export.html) from MobaXterm, PuTTY, SuperPuTTY, Remmina (Linux) and `~/.ssh/config`
- RDP and VNC on Linux too, also through an SSH gateway ([how](https://ernold11.github.io/Termigator/guide/other-protocols.html))
- Telnet, and serial lines on Linux and macOS

</td>
<td width="50%" valign="top">

**Terminal**

- Built on Ghostty's engine
- Tabs, split panes, detachable windows
- Search, snippets, session logs and recordings
- The last session's tabs and splits come back on start

</td>
</tr>
<tr>
<td valign="top">

**SSH**

- Your own OpenSSH: keys, agent, `known_hosts` and `~/.ssh/config` work as on the command line
- Jump hosts, port forwards and a key manager
- [Tunnels](https://ernold11.github.io/Termigator/guide/ssh.html#tunnels-in-the-background) that run without a terminal tab

</td>
<td valign="top">

**Files and monitoring**

- Transfer queue with cancel, retry and resume
- Folder synchronization with a plan you approve first
- [Host status](https://ernold11.github.io/Termigator/guide/resource-footer.html): CPU, memory, disk and network of the active Linux host

</td>
</tr>
<tr>
<td valign="top">

**Passwords**

- Encrypted with scrypt and AES-256-GCM once you set a [master password](https://ernold11.github.io/Termigator/guide/passwords.html)
- One login shared between entries
- Lock the saved passwords by hand or after a while

</td>
<td valign="top">

**Configuration**

- Plain YAML: `session.yaml` for connections, `config.yaml` for settings
- Backup and restore as one zip file
- Every default key is [listed](https://ernold11.github.io/Termigator/guide/shortcuts.html), and most can be changed

</td>
</tr>
</table>

> [!TIP]
> Set a **master password** (**Tools → Master password…**) to encrypt the passwords you save. Keep it somewhere safe: it
> cannot be recovered. [How passwords are stored](https://ernold11.github.io/Termigator/guide/security.html)

## Who it is for

- Admins who look after many servers and want them in folders, with production clearly marked.
- DevOps engineers who go from a host into its containers.
- People moving from Windows and MobaXterm to Linux who want to keep their session list.

Look elsewhere if you need a password vault shared by a team, a central audit trail of who connected where, a built-in
X server on Windows, or a tool that starts and stops containers. Termigator is a desktop program without a server part.

## Quick start

1. [Install](#install) the package for your system and start Termigator.
2. Add a host with <kbd>Ctrl+Shift+N</kbd>.
3. Double-click it. Open the **Files** tab to see its files.

> [!TIP]
> Coming from MobaXterm, PuTTY, SuperPuTTY or Remmina? **File → Import** brings your sessions over. Passwords are not
> imported.

The menus are behind the **☰** button. [Getting started](https://ernold11.github.io/Termigator/guide/getting-started.html) has the full walk-through.

## Install

Download the file for your system from the [latest release](https://github.com/Ernold11/Termigator/releases/latest):

| System | File |
|---|---|
| Ubuntu 26.04 | `termigator_<version>_ubuntu26.04_amd64.deb` |
| Linux Mint 22.x, Ubuntu 24.04 | `termigator_<version>_mint22.3_amd64.deb` |
| Arch Linux | `termigator-<version>-1-x86_64.pkg.tar.zst` |
| Fedora 45 | `termigator-<version>-1.fc45.x86_64.rpm` |
| Other Linux distributions | `Termigator-<version>-x86_64.AppImage` |
| Windows 11 (x64) | `termigator-<version>-setup.exe` |
| macOS 13+ (Apple Silicon, experimental) | `Termigator-<version>-macos-arm64.dmg` |

> [!NOTE]
> The Windows installer and the macOS image are not signed with a certificate those systems trust, so both warn before
> the first start. The [install guide](https://ernold11.github.io/Termigator/guide/install.html) has the commands, the checksum check and the programs needed for
> RDP, VNC and serial lines.

> [!IMPORTANT]
> **The AUR package [`termigator-bin`](https://aur.archlinux.org/packages/termigator-bin) is a community package. It is
> NOT prepared, maintained or checked by the author of Termigator.** It repackages the release file; report problems
> with the package to its AUR maintainer, and read its `PKGBUILD` before you install it.
>
> The author's own official package will be added to the AUR once the AUR reopens registration of new accounts.

## FAQ

<details>
<summary><b>Which systems does it run on?</b></summary>

x86-64 Linux, Windows 11 and, experimentally, macOS 13+ on Apple Silicon. KDE Plasma is the main desktop for
development. The macOS build has had little real-world use: one user has reported that it works. On Windows, Files and
the host status log in separately and serial lines are not supported yet.

</details>

<details>
<summary><b>How is it different from MobaXterm?</b></summary>

Termigator also runs on Linux and, experimentally, on macOS. It is free, with no limit on saved sessions or tunnels; the
free edition of MobaXterm allows [12 sessions and 2 SSH tunnels](https://mobaxterm.mobatek.net/download.html) (December
2026). MobaXterm has a built-in X server, Termigator does not. **File → Import** brings your MobaXterm sessions over,
without the passwords.

</details>

<details>
<summary><b>Does it work with my <code>~/.ssh/config</code> and SSH agent?</b></summary>

Yes. Termigator runs the OpenSSH client of your system.

</details>

<details>
<summary><b>Where are my passwords?</b></summary>

In `session.yaml`, and in `config.yaml` for shared credentials. They are plain text until you set a master password.
Then they are encrypted with AES-256-GCM, with a key derived by scrypt.

</details>

<details>
<summary><b>Can my host list live in git?</b></summary>

Yes, `session.yaml` is a text file. Set a master password first, because plain-text passwords stay in the git history.
Encrypted passwords need the `vault` section of `config.yaml` to open. Host and user names are always readable.
`config.yaml` also holds recent targets and window state, and the app rewrites both files, so quit it before you change
them from outside. Comments in `session.yaml` are not kept.

</details>

## Documentation

- [Getting started](https://ernold11.github.io/Termigator/guide/getting-started.html): from the first start to an open session
- [Use cases](https://ernold11.github.io/Termigator/guide/use-cases.html): many hosts, a database behind a bastion, moving from MobaXterm
- [Keyboard shortcuts](https://ernold11.github.io/Termigator/guide/shortcuts.html): all default keys
- [Configuration files](https://ernold11.github.io/Termigator/guide/configuration.html): `config.yaml` and `session.yaml`
- [Troubleshooting](https://ernold11.github.io/Termigator/guide/troubleshooting.html): common problems and known limits

The same pages are in [`docs/`](docs/index.md) in this repository.

## Build and develop

[![Rust 1.99+](https://img.shields.io/badge/Rust-1.99%2B-CE412B?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Qt 6.10+](https://img.shields.io/badge/Qt-6.10%2B-41CD52?logo=qt&logoColor=white)](https://www.qt.io/)

You need Rust 1.99+, Qt 6.10+, KDE Frameworks 6 and Zig 0.17.x.

```bash
scripts/fetch-ghostty.sh      # once: downloads the pinned terminal engine
cargo build --release
./target/release/termigator
```

[Build from source](https://ernold11.github.io/Termigator/guide/building.html) covers packages and installers,
[ARCHITECTURE.md](ARCHITECTURE.md) the structure of the code. Bug reports and pull requests are welcome: read
[CONTRIBUTING.md](CONTRIBUTING.md) and the [Code of Conduct](CODE_OF_CONDUCT.md) first. Report security problems
privately, as described in [SECURITY.md](SECURITY.md).

## License

Termigator's own code is [MIT licensed](LICENSE).

<details>
<summary><b>Third-party code and logos</b></summary>

The binary also links permissively licensed third-party
code: Ghostty's terminal engine (libghostty-vt, MIT; its Rust wrapper `ghostty-vt`, Apache-2.0), other
Rust crates (MIT, Apache-2.0, BSD, ISC, Zlib, one MPL-2.0) — every package carries their texts in
`THIRD-PARTY-RUST.txt`. Its YAML code is ported in part from PyYAML (MIT, © Ingy döt Net, Kirill Simonov).
Qt and the KDE Frameworks (LGPL) are linked dynamically. The AppImage, the Mint package, the macOS image and the
Windows installer carry them, the first three also KDE's Breeze widget style (GPL-2.0-or-later), the Windows one
`qqc2-breeze-style` (LGPL) and Microsoft's Visual C++ runtime (terms: `packaging/windows/MICROSOFT-RUNTIME.txt`).
They include the licences, and the sources are published with each release (`SOURCES.txt`). The logo was
made for this project with an image generator (ChatGPT). Distribution logos come from Simple Icons
(CC0-1.0; the NixOS logo CC-BY-4.0). See `LICENSES/README.md` and `ARCHITECTURE.md` (ADR-14).

</details>

MobaXterm, PuTTY, SuperPuTTY, Remmina, Konsole and the distribution names and logos are trademarks or
names of their respective owners. Termigator is not affiliated with or endorsed by them; it names them
only to say which session files it can import and which programs it works with.
