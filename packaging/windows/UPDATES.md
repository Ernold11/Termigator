# Updates on Windows

Termigator installed with `termigator-<version>-setup.exe` updates itself from GitHub Releases. Other
platforms only check for a newer release and point to the release page (the package manager updates them).

## How it works

1. **Check.** At startup and every three hours while running (`window.check_updates`, on by default), or at once
   with **Help → Check for Updates**, the app asks `https://api.github.com/repos/Ernold11/Termigator/releases/latest`
   over HTTPS. Drafts and pre-releases are never "latest". A newer version (plain `x.y.z` numbers compared
   numerically) shows the banner; the update window shows the current and the new version and the release
   notes (the release text, i.e. its CHANGELOG section) with **Update Now**, **Remind Me Later** (until the
   next start or the next check) and **Skip This Version** (`update-check.json` in the config folder).
2. **Download.** **Update Now** appears only when the app was installed by the installer (`unins000.exe`
   next to `bin\`) and the release has both `termigator-<version>-setup.exe` and
   `termigator-<version>-setup.exe.minisig`. Both are downloaded with Qt's network stack from
   `https://github.com/Ernold11/Termigator/releases/download/…` (links elsewhere are ignored; redirects only
   to HTTPS) into `%TEMP%\termigator-update`, with progress, **Cancel** and **Retry**. A broken or cancelled
   download leaves no file behind.
3. **Verify.** The installer must carry a [minisign](https://jedisct1.github.io/minisign/) signature
   (Ed25519 over BLAKE2b-512) made with the release key whose public half is built into the app
   (`packaging/windows/update-signing.pub`), and the signed comment must name this very file
   (`file:termigator-<version>-setup.exe`), so an older, correctly signed installer cannot be passed off as
   the new one. The size must match the release. Anything else: the file is deleted and nothing is installed.
4. **Install.** **Install and Restart** closes Termigator as for a restart (a question first if sessions or
   transfers are running; the open tabs are remembered) and starts the installer with
   `/SILENT /SP- /NORESTART /CLOSEAPPLICATIONS /CURRENTUSER|/ALLUSERS /DIR=<installation> /LOG=<file>
   /WAITPID=<pid> /RELAUNCH=1`:
   - same folder, same mode: an installation for this user needs no administrator rights; one for all
     users (Program Files) gets the usual Windows elevation prompt;
   - the installer waits until Termigator has quit, moves the old `bin\` and `share\` aside, installs the
     new ones and deletes the old ones only when everything is in place;
   - if the installation fails or is cancelled, the old `bin\` and `share\` are put back and the old
     version is started again;
   - otherwise the new version starts with the tabs (`--restore-session`).
5. **Report.** `update-pending.json` in the config folder tells the next start how it ended: "Termigator
   was updated to X" in the status bar, or a warning with the installer's log
   (`%TEMP%\termigator-update\install-<version>.log`).

The user's data is never touched: settings, hosts, saved passwords and the session layout live in
`%APPDATA%\termigator`, which neither the installer nor its uninstaller changes.

## Publishing a release

See the header of `.github/workflows/release.yml`:

1. Bump the version, write the CHANGELOG section, push the tag `v<version>`: CI builds every package, the
   Windows installer too (KDE Craft pinned to its binary cache, `scripts/make-windows-installer.ps1`), signs
   the installer with the repository secret `TERMIGATOR_UPDATE_KEY` (`scripts/sign-windows-update.sh`) and
   makes a **draft** release with the installer, its `.minisig`, the sources archives, `SHA256SUMS` and the
   CHANGELOG notes. Without the secret the draft job stops with an error.
2. Check the draft and **Publish**. From then on Windows installations offer the update.

A Windows installer built by hand (from the same tag, on Windows) is signed on the machine that holds the
key: copy `termigator-<version>-setup.exe` and `termigator-<version>-windows-sources.tar` into
`target/windows/` and run `scripts/publish-windows.sh`, which signs the installer and makes a `SHA256SUMS`
listing every file. With the GitHub CLI (`gh`, logged in) it uploads the four files to the draft; without
it, download the draft's `SHA256SUMS` into `target/windows/` first, then add the files from
`target/windows/upload/` in the browser (delete the draft's old `SHA256SUMS` first).

Releases without the `.minisig` (or published as pre-release) are not offered as an in-app update; the
window then points to the release page.

## The signing key

- Public key: `packaging/windows/update-signing.pub` (compiled into the app).
- Secret key: kept off the repository, by default `~/.minisign/termigator-update.key`
  (`TERMIGATOR_UPDATE_KEY` for another place); the release workflow reads it from the repository secret of
  the same name (without a password, as the workflow cannot type one). Back it up offline: without it, existing installations
  cannot be updated in place any more (they keep working; the release page still works).
- Signing uses the `minisign` tool when installed (`minisign -C -s <key>` puts a password on the key), else
  `scripts/minisign.py` (Python 3 with `cryptography`; keys without a password).
- **Rotating** the key: generate a new pair (`scripts/minisign.py generate -p new.pub -s new.key` or
  `minisign -G`), add the new public key to `KEYS` in `crates/termigator-core/src/update_install.rs`
  next to the old one and release that version signed with the **old** key; sign later releases with the
  new key and drop the old public key once the old versions are gone.
- If the secret key leaks: remove its public key from `KEYS`, release a version signed with a new key and
  tell users to install that version by hand.

No Authenticode certificate is needed for the updater; one would only remove Windows SmartScreen's warning
on the first, manual installation.
