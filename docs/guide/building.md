---
title: Build from source
description: Requirements, a local build, and the scripts that make the packages.
---

# Build from source

## Requirements

- Rust 1.99 or newer
- Qt 6.10 or newer with Quick Controls and QML
- KDE Frameworks 6: Kirigami, qqc2-desktop-style, Breeze, Notifications, GlobalAccel, WindowSystem, ColorScheme,
  IconThemes
- `lld` or another linker
- Zig 0.17.x, which builds the terminal engine from a pinned release

If your distribution ships an older Qt, build a package in a container instead, as shown below.

## Build and run

```bash
git clone https://github.com/Ernold11/Termigator.git
cd Termigator
scripts/fetch-ghostty.sh        # once: downloads the pinned terminal engine
cargo build --release
./target/release/termigator
```

To install the last commit for your user, with a menu entry, run `./install.sh`. `./install.sh --uninstall` removes
it again and keeps your configuration.

## Make a Linux package

These scripts need podman or docker and put the result under `target/`.

| Package | Command |
|---|---|
| Ubuntu 26.04 | `scripts/make-deb.sh` |
| Linux Mint 22.x, Ubuntu 24.04 | `scripts/make-deb.sh --bundled` |
| AppImage | `scripts/make-deb.sh --appimage` |
| Arch Linux | `scripts/make-arch.sh` |
| Fedora 45 | `scripts/make-rpm.sh` |

`scripts/install-appimage.sh` installs a built AppImage into `~/.local/bin` with a menu entry and icons;
`--uninstall` removes it.

## Windows installer

You need Rust (MSVC), the MSVC Build Tools, Inno Setup 6 and
[KDE Craft](https://community.kde.org/Craft) with `kde/frameworks/tier1/kirigami` and
`kde/frameworks/tier3/qqc2-desktop-style`. Colour schemes, fonts, icons and licence texts are collected on an Arch
Linux machine first, which needs breeze-icons, Qt's `rcc` and `python3`:

```bash
scripts/windows-share.sh share      # then copy the share folder to Windows
```

```powershell
powershell -ExecutionPolicy Bypass -File scripts\make-windows-installer.ps1 -Share C:\path\to\share
```

The installer appears in `target\windows\`.

## macOS image

You need Rust, the Xcode command line tools and KDE Craft with `qttools`, `kirigami`, `qqc2-desktop-style`,
`kcolorscheme`, `kiconthemes`, `breeze-icons` and `kde/plasma/breeze`. As for Windows, some files come from an Arch
Linux machine:

```bash
scripts/windows-share.sh share --macos                               # on Arch Linux
SHARE=/path/to/share CRAFT_ROOT=~/CraftRoot scripts/make-macos.sh    # on the Mac
```

The DMG appears in `target/macos/`. It is ad-hoc signed and not notarized.

The [release workflow](https://github.com/Ernold11/Termigator/blob/main/.github/workflows/release.yml) builds all
packages on GitHub's machines in the same way.

## Tests and coverage

`cargo test --workspace` runs the tests of the logic and starts the real program offscreen for the tests of the
interface. `scripts/e2e-sshd.sh` starts an OpenSSH server in a container for the end-to-end tests, and
`scripts/rdp-server.sh` an RDP server for `live_rdp_tab`, which you run by hand on Windows.
[CONTRIBUTING.md](https://github.com/Ernold11/Termigator/blob/main/CONTRIBUTING.md) lists every check.

| Code | Covered | What counts | Measured on |
|---|---|---|---|
| Rust | 93.8% | Lines outside the tests that ran at least once | Linux |
| Rust | 88.6% | The same; many tests need Unix tools and do not run there | Windows 11 |
| QML | 92.2% | Functions and signal handlers that ran at least once | Windows 11 |

The badges in the README show the first and the last number. All were measured by hand before 0.13.0, on 1 January 2027, with the
end-to-end tests included. The C++ code that connects Rust to Qt is not measured.

## Contribute

[CONTRIBUTING.md](https://github.com/Ernold11/Termigator/blob/main/CONTRIBUTING.md) has the checks to run before a
pull request, and [ARCHITECTURE.md](https://github.com/Ernold11/Termigator/blob/main/ARCHITECTURE.md) explains how the
code is organised.
