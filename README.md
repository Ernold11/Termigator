<div align="center">

<img src="assets/termigator-banner.png" alt="Termigator — Open a shell, I don't bite" width="800">

**Manage SSH, RDP, VNC, telnet and serial connections in one window.**<br>
Split terminals into panes and transfer files alongside your SSH sessions.

[Download](https://github.com/Ernold11/Termigator/releases/latest) ·
[Documentation](https://ernold11.github.io/Termigator/) ·
[Changelog](CHANGELOG.md) ·
[Report a problem](https://github.com/Ernold11/Termigator/issues)

[![CI](https://github.com/Ernold11/Termigator/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Ernold11/Termigator/actions/workflows/ci.yml?query=branch%3Amain)
[![CodeQL](https://github.com/Ernold11/Termigator/actions/workflows/github-code-scanning/codeql/badge.svg?branch=main)](https://github.com/Ernold11/Termigator/actions/workflows/github-code-scanning/codeql)
[![Latest release](https://img.shields.io/github/v/release/Ernold11/Termigator?label=release&logo=github)](https://github.com/Ernold11/Termigator/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Ernold11/Termigator/total?label=downloads&logo=github&color=blue)](https://github.com/Ernold11/Termigator/releases)
[![Stars](https://img.shields.io/github/stars/Ernold11/Termigator?style=flat&label=stars&logo=github&color=blue)](https://github.com/Ernold11/Termigator)

[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Platforms: Linux, Windows 11, macOS (experimental)](https://img.shields.io/badge/platforms-Linux%20%7C%20Windows%2011%20%7C%20macOS%20%28experimental%29-lightgrey?logo=linux&logoColor=white)](https://ernold11.github.io/Termigator/guide/install.html)

</div>

<p align="center">
  <img src="docs/images/main.png" width="900" alt="Termigator with a folder tree of hosts on the left, an SSH session to web-01 in the middle, and a local shell above a session to web-02 on the right"><br>
  <sub>Two SSH sessions and a local shell in split panes, with labels for production, staging and development hosts.</sub>
</p>

<p align="center">
  <img src="docs/images/demo.gif" width="900" alt="Animated demo: opening an SSH session from the host list, the Files panel following cd, a second tab, splitting the window by dragging a tab, and typing one command into two sessions with MultiExec"><br>
  <sub>Connect, browse files, split the window and type into two sessions at once.</sub>
</p>

Termigator keeps your servers in a folder tree and opens them in tabs and split panes. It uses the OpenSSH you already
have, so your keys, agent and `~/.ssh/config` keep working. It is written in Rust with Qt 6 and runs on Linux and
Windows 11, with an experimental build for macOS.

## Features

- **Connections:** nested folders, coloured labels, tags, search and quick connect. Import from MobaXterm, PuTTY,
  SuperPuTTY, Remmina and `~/.ssh/config`.
- **Terminal:** built on Ghostty's engine. Tabs, splits, detachable windows, search, session logs, recordings, and
  typing into several sessions at once.
- **SSH:** jump hosts, port forwards, tunnels in the background, a key manager, mosh.
- **Files:** browse, edit, transfer and synchronize next to the terminal, without a second login on Linux and macOS.
- **Passwords:** encrypted with a master password (scrypt and AES-256-GCM) once you set one.
- **Host status:** CPU, memory, disk and network of each host under its terminal.

### Files follow your shell

The Files panel shows the folder your session is in. Open a remote file in your own editor and every save is uploaded.

<p align="center">
  <img src="docs/images/files.png" width="900" alt="The Files panel lists /home/demo/site on web-01 beside the SSH session that is in the same folder"><br>
  <sub>After <code>cd site</code> on web-01, the panel on the left shows the same folder.</sub>
</p>

### Two columns for bigger jobs

The Commander copies and moves files between your computer and a host, or between two hosts, with the keys known from
Midnight Commander. It is experimental and off by default; its toolbar button (or **New Commander Tab** in the menus) asks before turning it on.

<p align="center">
  <img src="docs/images/commander.png" width="900" alt="The Commander with a local project folder on the left, two files selected, and the same project on web-01 on the right"><br>
  <sub>A project on this computer on the left, its copy on web-01 on the right.</sub>
</p>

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

> [!IMPORTANT]
> **The AUR package [`termigator-bin`](https://aur.archlinux.org/packages/termigator-bin) is a community package. It is
> NOT prepared, maintained or checked by the author of Termigator.** It repackages the release file; report problems
> with the package to its AUR maintainer, and read its `PKGBUILD` before you install it.
>
> The author's own official package will be added to the AUR once the AUR reopens registration of new accounts.

The Windows installer and the macOS image are not signed with a certificate those systems trust, so both warn before the
first start. The [install guide](https://ernold11.github.io/Termigator/guide/install.html) has the commands, the checksum
check and the programs needed for RDP, VNC and serial lines.

## Good to know

- Saved passwords are **plain text until you set a master password** (**Tools → Master password…**). See
  [Security](https://ernold11.github.io/Termigator/guide/security.html).
- The macOS build has had little real-world use: one user has reported that it works.
- KDE Plasma is the main desktop for development. Others work but get less testing.
- On Windows, OpenSSH cannot share a connection, so Files and the host status log in separately.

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

Termigator's own code is MIT (`LICENSE`). The binary also links permissively licensed third-party
code: Ghostty's terminal engine (libghostty-vt, MIT; its Rust wrapper `ghostty-vt`, Apache-2.0), other
Rust crates (MIT, Apache-2.0, BSD, ISC, Zlib, one MPL-2.0) — every package carries their texts in
`THIRD-PARTY-RUST.txt`. Its YAML code is ported in part from PyYAML (MIT, © Ingy döt Net, Kirill Simonov).
Qt and the KDE Frameworks (LGPL) are linked dynamically. The AppImage, the Mint package, the macOS image and the
Windows installer carry them, the first three also KDE's Breeze widget style (GPL-2.0-or-later), the Windows one
`qqc2-breeze-style` (LGPL) and Microsoft's Visual C++ runtime (terms: `packaging/windows/MICROSOFT-RUNTIME.txt`).
They include the licences, and the sources are published with each release (`SOURCES.txt`). The logo was
made for this project with an image generator (ChatGPT). Distribution logos come from Simple Icons
(CC0-1.0; the NixOS logo CC-BY-4.0). See `LICENSES/README.md` and `ARCHITECTURE.md` (ADR-14).

MobaXterm, PuTTY, SuperPuTTY, Remmina, Konsole and the distribution names and logos are trademarks or
names of their respective owners. Termigator is not affiliated with or endorsed by them; it names them
only to say which session files it can import and which programs it works with.
