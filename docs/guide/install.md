---
title: Install
description: Packages for Ubuntu, Linux Mint, Arch Linux, Fedora, other Linux distributions, Windows 11 and macOS.
---

# Install

Every [release on GitHub](https://github.com/Ernold11/Termigator/releases) carries these files:

| System | File |
|---|---|
| Ubuntu 26.04 | `termigator_<version>_ubuntu26.04_amd64.deb` |
| Linux Mint 22.x, Ubuntu 24.04 | `termigator_<version>_mint22.3_amd64.deb` |
| Arch Linux | `termigator-<version>-1-x86_64.pkg.tar.zst` |
| Fedora 45 | `termigator-<version>-1.fc45.x86_64.rpm` |
| Other Linux distributions | `Termigator-<version>-x86_64.AppImage` |
| Windows 11 (x64) | `termigator-<version>-setup.exe` |
| macOS 13 or newer (Apple Silicon) | `Termigator-<version>-macos-arm64.dmg` |

There are no packages for 32-bit or ARM Linux, ARM Windows or Intel Macs.

> [!IMPORTANT]
> The AUR package [`termigator-bin`](https://aur.archlinux.org/packages/termigator-bin) is a community package. It is
> **not** prepared, maintained or checked by the author of Termigator. Read its `PKGBUILD` before you install it, and
> report problems with it to its AUR maintainer.

## Check the download

Download `SHA256SUMS` from the same release into the same folder, then run:

```bash
sha256sum -c SHA256SUMS --ignore-missing
```

On Windows, compare the output of `Get-FileHash .\termigator-0.13.0-setup.exe` in PowerShell with the line in
`SHA256SUMS` (use the name of the file you downloaded).

From version 0.12.2 you can also check that a file was built by this repository's release workflow and not
replaced later. This needs the [GitHub CLI](https://cli.github.com/), signed in; give it the file you downloaded, for
example:

```bash
gh attestation verify termigator-0.13.0-setup.exe --repo Ernold11/Termigator
```

Starting with 0.13.0, you can also download `termigator.intoto.jsonl` from the same
release and pass `--bundle termigator.intoto.jsonl` to verify using the downloaded bundle.

## Linux

### Ubuntu and Linux Mint

```bash
sudo apt install ./termigator_*_ubuntu26.04_amd64.deb   # Ubuntu 26.04
sudo apt install ./termigator_*_mint22.3_amd64.deb      # Mint 22.x, Ubuntu 24.04
```

The Mint package brings its own Qt and KDE libraries in `/opt/termigator`, because those systems ship older ones.

### Arch Linux

```bash
sudo pacman -U termigator-*-x86_64.pkg.tar.zst
```

### Fedora 45

```bash
sudo dnf install ./termigator-*.fc45.x86_64.rpm
```

### AppImage

```bash
chmod +x Termigator-*-x86_64.AppImage
./Termigator-*-x86_64.AppImage
```

The AppImage needs FUSE 2: `libfuse2t64` on Ubuntu 24.04 and newer, `fuse2` on Arch.

### Programs it uses

Termigator starts other programs for the connections. Only OpenSSH is always needed; packages do not install
everything in this list.

| For | Install |
|---|---|
| SSH, files, tunnels | OpenSSH 9.0 or newer (`ssh`, `scp`, `sftp`) |
| Files and tunnels with a saved password | `sshpass` |
| RDP | FreeRDP (`xfreerdp3` or `xfreerdp`) |
| VNC | a viewer such as TigerVNC |
| Telnet | `telnet` |
| Serial lines | `picocom`, `tio` or `screen` |
| Mosh | `mosh`, also on the server |
| Network tools | `mtr`, `nmap`, `dig` |
| Sessions in an external window | Konsole, or any terminal you configure |

## Windows 11

Run `termigator-<version>-setup.exe`. It installs for your account without administrator rights, or for all users.

> [!NOTE]
> The installer is not signed with a Microsoft-trusted certificate, so SmartScreen warns before the first start.
> Check the file against `SHA256SUMS`, then choose **More info** and **Run anyway**.

SSH uses the OpenSSH client of Windows. VNC needs a viewer such as TigerVNC, and
telnet the Windows feature "Telnet Client". Serial connections are not supported on Windows yet.
Some features differ from Linux: see [Windows and macOS](windows-macos.md).

## macOS (experimental)

The DMG is built and started on GitHub's build machines, and one user has reported that it works on their Mac.
One report does not cover much, so [tell us how it goes](https://github.com/Ernold11/Termigator/issues).

> [!NOTE]
> The app is not notarized, so the first time right-click it and choose **Open**.

RDP and VNC need clients from [Homebrew](https://brew.sh):

```bash
brew install freerdp tiger-vnc
```

## Update

Termigator tells you when GitHub has a newer release. On Windows, **Help → Check for Updates…** can download,
verify and install it. On Linux and macOS, install the new package over the old one. Your connections and
settings stay.

## Build it yourself

See [Build from source](building.md).
