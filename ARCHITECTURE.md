# Termigator architecture

Termigator is an SSH/RDP/VNC/telnet/serial launcher with an embedded terminal, built for KDE Plasma.
It is written in Rust (edition 2024) with Qt 6 through cxx-qt 0.10, QML (Kirigami, QQC2
`org.kde.desktop`) and KDE Frameworks 6. It runs on Linux and on Windows 11; macOS on Apple Silicon is
experimental.

ADR numbers in this document (ADR-n) are cited from code comments; keep them stable.

## 1. Principles

- All business logic is in Rust. C++ is limited to the terminal bridge, a few KDE APIs, and thin
  wrappers (`*_native.{h,cpp}` in the binary crate) around Qt APIs that cxx-qt does not expose
  (for example `QMessageBox`, `QIcon::fromTheme`, `QQuickStyle`). A wrapper only shows or reads
  something; decisions are made in Rust or QML.
- External tools do the protocol work (ADR-4); Termigator builds their command lines.
- Native look on KDE Plasma 6: Breeze light/dark, theme icons, native context menus and dialogs.
- Everything blocking runs off the GUI thread.

## 2. Repository layout

```
Cargo.toml                    workspace (edition 2024), shared dependencies and lints
crates/
  termigator-core/            all logic; no Qt; #![forbid(unsafe_code)]
    src/
      paths.rs                config dir (XDG / %APPDATA% / TERMIGATOR_CONFIG_DIR), private runtime dir
      platform/               mod.rs, unix.rs, windows.rs: the only OS-specific code in core
      shell.rs                shlex-compatible quote/join/split
      config/                 doc.rs (YAML 1.1 -> Value), save.rs (strip defaults, skip-if-unchanged,
                              atomic write, comment preservation), model.rs (typed accessors, defaults),
                              groups.rs
      vault.rs, credentials.rs
      proto/                  ssh, scp, rdp, gateway, vnc, telnet, serial, tunnels, nettools, ssh_keys,
                              konsole (external terminal template)
      connectivity.rs         endpoint_for, first_hop, DNS/ping/TCP/banner probe
      text/                   session_log, asciicast, osc7, distro, snippets
      remote/                 listing.rs (argv + byte-level ls/find parsers), transfers.rs (meter, queue),
                              sync.rs (planner + guards), panel.rs (generations, tabs, edit watcher),
                              files.rs (the Files service), follow.rs, windows.rs (Windows hosts),
                              commander.rs (route of a copy/move), host_move.rs (move between computer and host),
                              relay.rs (private folder of a host-to-host transfer),
                              local_list.rs, local_ops.rs, local_copy.rs (this computer's files),
                              footer_shell.rs (the resource footer's own connection on Windows),
                              terminal_user.rs (who runs the SSH terminal: ps over the ControlMaster),
                              as_user.rs (experimental: Files requests through a switch-command shell)
      import/                 moba, putty, remmina, ssh_config
      export.rs, bulk.rs
      konsole.rs              Konsole profile reader (konsolerc -> profile -> colour scheme/font), font fallback
      hosts/                  host list rows and tooltips, connection-editor forms (editor.rs)
      hosttree.rs             flattened host tree, filter, Recent, drop zones, mutations
      panes.rs                split/tab tree, `last_session` snapshot
      session_state.rs        session state machine: reconnect (backoff), attention, startup commands, close
      multiexec.rs            MultiExec targets, broadcast, per-target snippet expansion
      actions.rs              action table: menus, shortcuts, contexts, shortcuts dialog
      window.rs, close_action.rs  window state and size, dialogs, the close/quit steps
      tools/, quick_history.rs, terminal_background.rs, vault_config.rs
                              network tools, quick-connect history, terminal background, vault settings
      quick_connect.rs        `user@host` quick connect
      update_check.rs, update_install.rs  release check and the verified installer
      single_instance.rs      `toggle|show [TOKEN]` protocol, control socket server/client
      proc/                   pty.rs (spawn, env, secrets, resize, wait, kill), runner.rs (command with
                              timeout), transfer.rs (scp under a pty, sftp reget), tunnel.rs (ssh -N),
                              external.rs (external terminal, xdotool), supervisor.rs (ledger of
                              app-started ssh attempts, lifecycle events in decision order), sink_worker.rs (`SinkWorker`: the terminal
                              output tap on its own thread, section 5), tab_start.rs (a terminal tab's
                              PtySpec from the QML request and the launch options)
    src/bin/                  auxiliary binaries (termigator-import-moba)
    tests/                    integration tests (stub ssh/socat/sshpass; `live_*` use real OpenSSH)
  termigator-term/            terminal engine without Qt or cxx (`#![forbid(unsafe_code)]`): the
                              Engine/Snapshot facade over ghostty-vt, key and mouse encoders, history
                              search, URLs, paste, Konsole scheme palettes; depends only on
                              `ghostty-vt` and `regex`
  termigator-term-bridge/     C++/Qt glue + cxx FFI; depends on core and term (re-exports the engine)
    src/session.rs            SessionEngine (cxx): view snapshots, Qt key codes, schemes read from disk;
                              search, URLs, paste and palettes delegate to termigator-term
    src/                      ghostty_session.{h,cpp} (session QObject), terminal_item.{h,cpp} (QML view),
                              box_drawing.{h,cpp}, window_effects.{h,cpp}, multiexec.{h,cpp},
                              probe.{h,cpp} (smoke tests), kde.{h,cpp} (KGlobalAccel, activation token),
                              register.cpp (QML type registration), lib.rs (cxx bridge)
    color-schemes/            built-in colour schemes (original palettes, MIT), resource :/termigator/color-schemes
    build.rs                  cc + moc + rcc (no CMake)
  termigator/                 the binary
    src/main.rs               CLI (--toggle/--show before QApplication), startup, org.kde.desktop style
    src/lib.rs, platform.rs   application wiring; terminal I/O attach/detach/write (section 4.1)
    src/app/                  state that lives on the GUI thread, plain Rust without Qt types:
                              sessions.rs (session registry, key `(id, epoch)`), cm_gate.rs + gates.rs
                              (ControlMaster gate registry and its supervisor events)
    src/gate_start.rs         the one start pipeline of every gated process: begin the Supervisor attempt,
                              ask the gate (run / wait / failed), settle a parked start when it is released
    src/qml_variant.rs        `serde_json::Value` to QVariantMap/QVariantList for structured QML payloads
    src/*_qobj.rs             thin cxx-qt QObjects over core controllers (sidebar, panes, terminal, files,
                              transfers, shell, preferences, vault, import, tools, editors)
    src/*_native.{h,cpp}      Qt glue without business logic (shell, preferences, terminal, message, bell)
    src/rdp_windows.rs        RDP on Windows through mstsc.exe
    src/resources_windows.rs  this computer's resource footer sample on Windows
    qml/                      one directory per area (editors, files, import, panes, preferences, rdp,
                              shell, sidebar, terminal, tools, vault)
    tests/                    GUI smoke tests (*_smoke.rs, shared launcher in tests/common/mod.rs)
compat/golden/                golden JSON fixtures (plain test data)
scripts/, packaging/          packaging and maintenance scripts (section 9)
```

## 3. Layers and dependencies

```
            +----------------------------- termigator (bin) ------------------------------+
            |  qml/ (Kirigami, QQC2 org.kde.desktop, Qt.labs.platform, QtQuick.Dialogs)    |
            |        ^ properties/signals, QAbstractListModel, JSON                        |
            |  *_qobj.rs (cxx-qt, thin) -------------+                                     |
            +--------------+-------------------------+-------------------------------------+
                           | Rust calls              | cxx FFI
            +--------------v-------------+   +-------v--------------------------------+
            | termigator-core (no Qt)    |<--+ termigator-term-bridge (C++/Qt)        |
            | logic, models, processes,  |   | session object, terminal view,         |
            | PTY (portable-pty)         |   | MultiExec, KGlobalAccel,               |
            +----------------------------+   | activation token                       |
                                             +-------+--------------------------------+
                                                     | Rust calls
                                             +-------v--------------------------------+
                                             | termigator-term (no Qt, no cxx)        |
                                             | ghostty-vt engine facade, key/mouse,   |
                                             | colour scheme parsing                  |
                                             +----------------------------------------+
```

Dependencies point only downward.

- `termigator-core` depends on neither Qt nor the bridge and is fully tested with `cargo test`
  without a display.
- `termigator-term` depends only on `ghostty-vt` and `regex` (no Qt, no cxx, no core) and is
  `#![forbid(unsafe_code)]`. The bridge depends on it and on core; the binary depends on core and
  the bridge.
- `termigator-term-bridge` calls Rust only through a narrow `extern "Rust"` interface (terminal
  output tap, session end) and provides QML types (`Termigator.Terminal`).
- `termigator` owns `QApplication`, registers the QML modules and holds the core controllers.
  The state that lives on the GUI thread (session registry, gate registry) is in `src/app/`.

## 4. Key flows

### 4.1 Terminal

The emulation runs in Rust (Ghostty's VT engine, `ghostty-vt` crate wrapping libghostty-vt, pinned
exactly because its C ABI is unstable). The bridge session draws from engine snapshots.

```
  Rust: proc::pty::spawn(argv, env) --> Child + PTY        (bash -lc <cmd> | <shell> -l)
                                            |
  A Rust reader thread reads the pty and feeds the session
  (platform.rs: attach / detach / write); a writer thread serves
  the input the bridge hands back
                                            |  bytes
                                            +--> extern "Rust" on_output(id, &[u8])   (tap, see below)
                                            +--> engine -> snapshot -> terminal view (QML item)
  Replies from the program (DSR/DA, OSC 52 answers) come back from the engine and are
  queued to the writer thread.
```

- **Tap.** Every chunk goes to Rust first: session log, asciicast, distribution sniffing (first
  64 KiB), OSC 7 (cwd), the startup-command silence timer and the password/host-key prompt guard.
- **Input.** Keys and mouse are encoded by the engine and written to the pty. MultiExec: a C++ hub
  replays key events on the target sessions (reentrancy-protected; targets are chosen by
  `core::multiexec`).
- **Resize.** The view reports its size; the pty is resized by Rust (TIOCSWINSZ / ConPTY
  resize) and an `r` event is written to asciicast.
- **End.** `try_wait` every second plus EIO/EOF feed `session_state` (overlay "Session stopped",
  reconnect with backoff).
- **Feed mode.** The only mode, on every platform: a reader thread in `platform.rs` reads the
  pty and feeds the session (`feed_ghostty_pty`, back-pressure bounded to 8 in-flight chunks),
  input comes back through `PtyEvents::write` and is queued to a writer thread, never written
  on the GUI thread. ConPTY does not close the output pipe when the child exits, so `detach`
  (tab closed or child reaped) drops the writer, which closes its half and lets the reader see
  EOF.
- **Ownership.** The session (bridge session object plus Rust session) belongs to the tab
  controller. QML terminal views are created and destroyed by QML; split, detach and attach bind a
  new view to the existing session (`session` is a writable property), so scrollback and the
  process survive the move.

### 4.2 Configuration

```
load:  config.yaml + session.yaml -> event parser -> YAML 1.1 resolver -> Value (ordered maps)
       -> legacy migration -> merge_defaults -> typed accessors
save:  merge_defaults -> strip_defaults_for_save -> (vault configured?) drop plain-text passwords
       -> compare with the file on disk (skip-if-unchanged)
       -> session.yaml: emitter byte-compatible with PyYAML safe_dump (header, no anchors, allow_unicode)
       -> config.yaml: yaml-edit (maps synced key by key, lists/scalars replaced) | fallback: byte ranges
       -> atomic write: temp file in the same directory, fsync, keep mode/symlink, rename, fsync directory
```

### 4.3 Files panel and Commander

`core::remote::panel` keeps a target generation. Every command result, drag-and-drop payload and
post-upload refresh carries `(generation, cwd)` and is dropped when it no longer matches. Remote
names are `Vec<u8>` from listing through transfers and sync; QML sees only a row id and
`display_name`.

The Files panel, its local pane and the two Commander columns are one QML component
(`qml/files/FileSide.qml`: path bar, vault banner, list, resource footer, password prompt, file
actions) with a data-driven context menu
(`FileMenu.qml`). `core::remote::commander` picks the route of a Commander copy or move (on this
computer, upload, download, `cp`/`mv` on one host, or host to host through the private relay folder).
Copies on this computer and transfers go through one queue; `cp`/`mv` on one host is a command there. The resource footer, under the file lists and terminals, reads a host over
the shared SSH connection; Windows OpenSSH has none, so there `footer_shell.rs` holds one extra
connection per host, only while a logged-in terminal session or a Files panel that has listed a folder
there holds it.

## 5. Concurrency model

| Work | Where | Mechanism |
|---|---|---|
| Terminal I/O | reader thread feeding the session | feed threads (output) + bounded input lanes (§4.1) |
| PTY read (feed mode, every platform) | one `pty-read-<id>` thread per session | reads the pty and feeds the C++ session through a bounded queue; carries `(id, epoch)` captured at spawn |
| Output tap to Rust (`on_output`) | GUI thread | the session hands each parsed chunk to `TerminalCore`, which stamps it and passes it to its `SinkWorker` |
| Terminal tap side effects (output chunks, resize, log, asciicast, close) | `SinkWorker` thread (`termigator-sink`) | bounded channel; a full channel blocks the sender on purpose (no log or cast byte is dropped) |
| ControlMaster gate pump | `termigator-gate-pump` thread | wakes the GUI on supervisor events and on a periodic tick (overdue waiters, due probes) |
| Gate probes (`ssh -O check`) | short worker threads | result re-enters the GUI thread through the Qt queue |
| Session liveness, reconnect, startup commands | GUI thread | QTimer driven by `session_state` (clock injected in tests) |
| ssh listing, mkdir/rename/delete/chmod | worker thread | `proc::runner` (killable, timeout) -> `CxxQtThread::queue` |
| Local listing, file operations, folder size | worker thread | `remote::local_list` / `local_ops` -> `CxxQtThread::queue` |
| scp/sftp transfers | one thread per transfer (parallelism limit 2) | `proc::transfer` under a pty -> progress events |
| `ssh -N` tunnels | one supervisor thread per tunnel | `proc::tunnel` (stop does not block the GUI) |
| Connection probe, network tools, ssh-keygen/ssh-add, xdotool | worker thread | result through the Qt queue |
| `--toggle/--show` socket | listener thread | listener -> Qt queue |
| Edit watcher | GUI thread | QFileSystemWatcher on the QML/QObject side, 700 ms debounce |

There is no async runtime (ADR-6). Every result from a worker thread reaches QObjects only through
the Qt thread queue. Nothing blocking runs on the GUI thread, with these known exceptions:

- `ssh -G` (ControlPath query, up to 1 s) on the first start of a gated target (`gate_start.rs`);
  ssh's answer, also "no ControlPath", is cached for the life of the application. A failed or
  timed-out query is remembered for 60 s: those starts run ungated, after that the next one asks
  again (a slow `Match exec` in ssh_config costs at most one wait a minute).
- `Pty::close` (kill + wait) when a tab is closed: the wait follows a SIGKILL of our own child and
  returns at once unless the process is stuck in the kernel; moving it to a thread would reorder
  the attempt's settlement and the ConPTY close (stage B decision, 2026-12-11).
- A full tap channel: the tap `send` on the GUI thread blocks (ADR-3, decision P3-6).
- `SinkWorker::start_log` / `start_recording` wait for the worker's answer, behind at most the
  chunks already queued for it (decision P3-5: the path the user sees is the one that opened).
- `SinkWorker::close` joins the worker (tab close, a replaced session in `initialize()`): it ends
  after the queued writes, so a closed log is complete on disk.

## 6. Errors and diagnostics

- `termigator-core`: per-module error types (`thiserror`), functions return `Result`. User-facing
  messages are stable text (tests assert substrings such as `must not start with '-'`,
  `between 1 and 65535`, `Cannot reach`, `already exists`).
- No `unwrap()`/`expect()` outside tests and invariants documented in a comment (workspace lints
  deny `unwrap_used`, `todo`, `unimplemented`, `dbg_macro`, `unsafe_op_in_unsafe_fn`).
- Diagnostics: `tracing` to stderr, filter from `TERMIGATOR_LOG` (default `warn`). Secrets are never
  logged: `SSHPASS`, `TERMIGATOR_RDP_PW`, passwords, `enc:` tokens and the master password go through
  a `Secret` type whose `Debug`/`Display` print `****`.

## 7. Security guards

1. Argument guard: empty values or values starting with `-` are rejected (user, host, `-J` hops,
   `-L/-R/-D` forwards, tunnel forwards, ssh-copy-id host).
2. Target guard: user/host contain no whitespace or control characters; host contains no `@`
   (ssh, scp, ssh-copy-id). `user@host` from imports and config goes through `ssh_target_guard`.
3. Allowlists: `remote_locale` (`^[A-Za-z][A-Za-z0-9_.@-]{0,63}$`), StrictHostKeyChecking
   (yes/no/ask/accept-new/off), port 1-65535, remote command must parse as `shlex.split`.
4. scp: paths must not start with `-`; download sources are glob-escaped; IPv6 in brackets.
5. RDP/VNC: first character is not `/`, `-` or `+`; RDP sub-values contain no `,`; shared folders are
   absolute; resolution is validated by regex.
6. Secrets never in argv: `sshpass -e` + `SSHPASS`, `printf | /from-stdin` + `TERMIGATOR_RDP_PW`;
   `enc:` tokens are refused at spawn; clipboard copies are masked as `SSHPASS='****'`. On Windows
   the RDP password goes into a short-lived `.rdp` file encrypted with DPAPI, in the private runtime
   directory.
7. Telnet/serial: guards for a leading `-`, whitespace and commas; the device path is absolute.
8. Network tools: host matches `^[A-Za-z0-9_.:%\-]+$` and has no leading `-`.
9. `private_runtime_dir`: mode 0700, owned by the current uid, not a symlink (ControlPath, control
   socket).
10. Sync: `safe_rel` (no empty, `.`, `..`, leading `/`) and `local_target` (inside the root). Links and special
    files are never copied or copied over, nor anything below them; a listing cut at the output limit is refused.
11. `rm -rf` rejects `""`, `/`, `.`, `..`.
12. Every remote path is quoted for the shell that reads it: single quotes with a backslash kept outside
    them (fish reads it as an escape inside), doubled quotes including the typographic ones for PowerShell,
    `sftp_quote` for sftp batch files.
13. With a vault configured, plain-text passwords are stripped before writing to disk.
14. Key generation never overwrites an existing file; the name does not start with `-`.
15. The terminal opens only http/https/ftp/mailto/file links.
16. Commands run through the host's login shell (copy, move, delete, folder size, free space) refuse
    paths with a backslash (fish reads it as an escape).
17. Names written on this computer from a host must not contain `\`, `/`, `:` or control characters,
    nor end in a dot or space: Commander downloads and relays refuse them, view/edit copies are named
    `file` instead. A Files download refuses only a name that would leave the folder (`/`, `..`, on Windows
    also `\` and `:`). The relay folder and the temporary copies are private to the user.
18. Viewing or editing a file never opens an executable type with the default application.
19. The vault key is held in memory locked out of swap (`region`; when the system refuses, one warning on
    stderr and the key is kept unlocked) and wiped when replaced, forgotten or dropped. Pages do not count
    locks, so the old key is released before the new one is locked. `vault::lock()` is the only way to
    forget it: it also ends the askpass tokens and raises the generation, so an unlock still running cannot
    bring the key back. `VaultHost.lockNow()` (menu, sleep, idle) adds what the UI keeps: passwords typed into
    Files, environments of ended transfers and of command tabs. Whatever starts a login again (Reconnect,
    Retry) reads the password from the current entry; tabs keep none.
20. Text from a server (file names, link targets) is shown as plain text, never as markup.

Other attack surface: the cxx FFI (byte types and ids only, no raw pointers in the Rust API), the
C++ code (review security-sensitive changes), and `unsafe`, which is forbidden in `termigator-core`.

## 8. Data compatibility

| Item | Compatibility |
|---|---|
| `config.yaml`, `session.yaml` | same keys and defaults as files written by earlier versions; legacy aliases (`pyte_history`, `jumphost`, `jump_host`) and a legacy root `config.yaml` are still read; YAML 1.1 semantics |
| Comments in `config.yaml` | preserved (yaml-edit); `session.yaml` has a fixed header |
| Vault | `enc:v2:` (AAD binds the entry target); `enc:v1:` is still read and migrated; v1 has known-answer vectors in the golden fixtures |
| `last_session` | tree of `split`/`sizes`/`children`, `tabs`/`current`/`main`, `detached` |
| Control socket | `$TERMIGATOR_CONTROL_SOCKET` or `control.sock` in the private runtime directory; line protocol `toggle|show [TOKEN]` |
| Asciicast v2, session logs, edit cache | standard formats and stable paths |
| `window.dialogs.<Class>` | legacy key, read but never written; window sizes live in `window.dialog_sizes` |

Config location: `$XDG_CONFIG_HOME/termigator` when that variable is set; otherwise `~/.config/termigator`
on Linux, `%APPDATA%\termigator` on Windows and `~/Library/Application Support/Termigator` on macOS
(`paths::ConfigRule`; `~/.config` on a Mac is often root-owned by tools run under `sudo`).
`TERMIGATOR_CONFIG_DIR` overrides all of them. Examples:
`config/*.example.yaml`.

## 9. Platforms

OS-specific system calls live in `crates/termigator-core/src/platform/{mod,unix,windows}.rs`; domain
code uses `cfg` only where the behaviour itself differs per platform (the Windows `PROMPT` hook of a
local tab, pty and transfer details, the askpass transport). That module
exposes free functions (executable/readable checks, `PATH` lookup, current user and home, private
file/dir creation and permissions, uid/ownership checks, process groups and termination,
OS-string/bytes conversion, IPC endpoint detection, file locking, ...). `unix.rs` implements them
with POSIX calls (Linux and macOS); `windows.rs` implements them with Windows equivalents or reports
"unsupported" where there is none. The core must compile for Windows and macOS (`cargo check -p
termigator-core --target x86_64-pc-windows-msvc`, `--target aarch64-apple-darwin`).

| | Linux | Windows 11 | macOS (Apple Silicon, experimental) |
|---|---|---|---|
| Qt/KF6 | system packages | KDE Craft | KDE Craft |
| PTY | Unix pty; a Rust reader thread feeds the bridge (feed mode) | ConPTY; Rust reader thread feeds the bridge | as on Linux |
| SSH password | `sshpass -e` (askpass helper through a jump host) | askpass helper | askpass helper |
| RDP | FreeRDP | `mstsc.exe` with a temporary `.rdp` file (`rdp_windows.rs`) | FreeRDP (Homebrew) |
| Global shortcut | KGlobalAccel | not available | not available |
| External terminal | `launch.template` (Konsole) | not available | not available |
| Packaging | deb, bundled deb, AppImage, Arch package, Fedora RPM | Inno Setup installer | `.app` in a DMG |

Packaging scripts live in `scripts/` and `packaging/`:

- `scripts/make-deb.sh` builds a `.deb` in a container (Ubuntu 26.04); `--bundled` ships Qt, KF6
  and glibc under `/opt/termigator` for older distributions (Mint 22.x, Ubuntu 24.04).
- `scripts/make-appimage.sh` builds an AppImage; `scripts/test-appimage-distros.sh` checks it in
  containers of several distributions.
- `scripts/make-arch.sh` builds with `packaging/arch/PKGBUILD` in an Arch container.
- `scripts/make-rpm.sh` builds with `packaging/fedora/termigator.spec` in a Fedora 45 container.
- `scripts/make-macos.sh` builds `Termigator.app` and a DMG on macOS with KDE Craft (`packaging/macos/`);
  `.github/workflows/release.yml` runs it on GitHub's macOS runners.
- `.github/workflows/release.yml`, on a tag `v*`, runs these scripts on GitHub's runners, the Windows
  installer too (KDE Craft pinned to its binary cache), signs the installer for the updater (ADR-16) and
  puts the packages, the sources archives and `SHA256SUMS` in a draft Release.
- `scripts/make-windows-installer.ps1` stages the app and runs Inno Setup on
  `packaging/windows/termigator.iss`.
- `scripts/fetch-ghostty.sh` fetches libghostty-vt into a local cache so builds work offline.

## 10. Testing

- `crates/*/tests/`: integration tests with stub tools (ssh, socat, sshpass); `live_*` tests use a
  real OpenSSH with a local `sftp-server`.
- GUI smoke tests (`crates/termigator/tests/*_smoke.rs`, launcher in `tests/common/mod.rs`) run the
  real binary with `TERMIGATOR_SMOKE_TEST`, a private config directory and
  `--smoke-check=<area>/<File>.qml`; the QML file drives the UI through `Probe` (a bridge object).
  Run with `QT_QPA_PLATFORM=offscreen`.
- `crates/termigator-term/tests/vt_conformance.rs`: a table of VT byte streams and the screen, cursor
  or cell attribute each must leave (cursor moves, erase, insert/delete, scroll region, wrap, alt
  screen, wide and combined cells, SGR, modes).
- Rust/QML contracts (`src/qml_contract.rs`, test-only): the tests read the QML that consumes a
  payload and compare it with what Rust builds. Tab effects: every kind has its `case` in
  `TabSession.qml` and back, and each `case` reads only fields that effect sends. Pane plans, restore,
  quick connect, reopen and local shell: each guard of the consuming function (`PaneOpen.qml`,
  `PanesArea.qml`, `RdpHost.qml`) reads only fields of the variant that takes it, and the code after
  the last guard only fields of the default variant. A renamed field on either side fails `cargo test`.
  QML→Rust (stage F-c): every object QML builds and sends as `JSON.stringify` to a `*_json` invokable
  is checked the same way: the editors' `collect()` against `prepare()["form"]` and the reads in
  `hosts/editor.rs`, the tunnel form, the snippet `info`, the tab start `request`, the pane `records`,
  the bulk-edit `changes` and the vault credentials; Files' `terminalUser` fields against `UserProbed`.
  Not checked, on purpose: objects Rust sent and QML returns unchanged, and arrays or maps whose keys
  are data. The invokables keep their JSON string argument: a `QVariant` would change numbers (a JS
  integer arrives as a double) and `undefined` (a missing key becomes `null`) without catching a rename.
- `crates/termigator-term-bridge/examples/stale_generation_check.rs` runs in `cargo test` (`test = true,
  harness = false`): the C++ generation guards against stale pty output.
- Platform coverage: `local_shell_smoke` (the default shell echoes a marker through the pty, ConPTY on
  Windows) runs everywhere; the smoke tests that drive `/bin/sh` stubs or Unix file modes are
  `cfg(unix)` and say why in their header.
- `compat/golden/*.json` are golden fixtures (reference inputs and expected results).
- `scripts/qmllint.sh` checks QML against a baseline (`scripts/qmllint.baseline`);
  `scripts/secret-audit.sh` runs secret-detection heuristics.

## 11. Architecture decisions

### ADR-1: GUI toolkit is Qt 6 + cxx-qt + QML (Kirigami)

**Status:** Accepted.

**Context.** The target is KDE Plasma 6 / Wayland with a native look (Breeze, icons, menus,
dialogs). Logic should be Rust; C++ only for the terminal bridge and thin wrappers around Qt/KDE
APIs that cxx-qt does not expose (message boxes use `QMessageBox` because plasma-integration 6.6
provides no native `MessageDialog` for QtQuick.Dialogs).

**Decision.** Qt 6 + cxx-qt 0.10 + QML; Kirigami components and the QQC2 `org.kde.desktop` style;
context menus and tray through `Qt.labs.platform` (QMenu/QSystemTrayIcon under QApplication, SNI
tray); file and message dialogs through `QtQuick.Dialogs`; forms in `Kirigami.FormLayout`;
preferences in `kirigami-addons` ConfigurationView; mnemonics from qqc2-desktop-style.
On Windows the default style is KDE's `org.kde.breeze` (LGPL, built by `scripts/build-breeze-style.ps1`
with our patch): `org.kde.desktop` draws through the Breeze widget style, which is GPL and not shipped there.

**Alternatives.** QWidget + QQuickWidget hybrid (more C++, mixes two UI paradigms); GTK4 + VTE and
iced/egui (look foreign on Plasma, different terminal engine).

**Consequences.** Logic is testable without a GUI and there is one UI paradigm. Costs: QML has no
widget-scoped shortcuts (ADR-11), a QML MenuBar does not reach the Plasma global menu, and
`Qt.labs.platform` is "labs" (fallback: a QMenu helper in C++).

### ADR-2: Terminal engine (Superseded)

Superseded by ADR-15. The first design vendored QMLTermWidget (Konsole's emulator) with a patch
series. It was replaced by emulation in Rust on `ghostty-vt`; the vendored code and the patches are
gone.

### ADR-3: PTY and processes in Rust, terminal I/O reaches the engine on one thread

**Status:** Accepted.

**Decision.** Rust (portable-pty) spawns the process and owns the `Child` and the PTY. On every
platform the C++ session receives its output in feed mode: a Rust reader thread reads the pty
and feeds the session (`feed_ghostty_pty`, bounded back-pressure), forwards each chunk to Rust
synchronously (`on_output`) and into the engine; input and replies go back through `on_write`
to a writer thread. One code path everywhere (the reader-thread path measured within noise of
the old GUI-thread descriptor reads on Unix, and ConPTY has no
descriptor to poll at all). Session end: `try_wait` every second plus EIO/EOF.

The tap to Rust (logs, asciicast, OSC 7, distro detection) is processed by `SinkWorker`, a thread
behind a bounded channel; a full channel blocks the sender rather than dropping bytes.

**Consequences.** Logs, asciicast, distro detection, OSC 7 and startup commands work on raw bytes
(no charset round trip). Signals are sent only to Termigator's own `Child`, never to a recycled PID.

### ADR-4: External tools instead of protocol libraries

**Status:** Accepted. OpenSSH, sshpass, scp/sftp, mosh, FreeRDP, vncviewer, telnet,
picocom/tio/screen and network tools are run as processes. This keeps ControlMaster, ProxyJump,
`~/.ssh/config`, 2FA prompts in the terminal and predictable command lines (compared byte for byte
against golden fixtures). Rejected: russh/ssh2 (would change the semantics of the user's ssh
configuration).

### ADR-5: YAML 1.1 compatible with PyYAML, comments preserved

**Status:** Accepted.

**Context.** PyYAML `safe_load` applies YAML 1.1 (`yes/no/on/off` are booleans, `0777` is octal,
`1:30` is sexagesimal, dates). serde-based YAML crates apply 1.2. `config.yaml` must keep user
comments; `session.yaml` must not produce noisy diffs.

**Decision.** Event parser (libyaml-safer) + own YAML 1.1 resolver into an ordered `Value`; typed
accessors with loose coercion (`true == 1` in strip defaults); own emitter byte-compatible with
`safe_dump` for `session.yaml`; yaml-edit to update `config.yaml` (recursive over maps, lists and
scalars replaced whole, new keys appended); fallback: replace values in byte ranges. Writes are
always skip-if-unchanged and atomic.

**Alternatives.** serde_yaml_ng with typed structs (YAML 1.2, loses comments); yaml-edit for read and
write (no 1.1 resolver).

**Consequences.** More own code (resolver, emitter), checked by golden fixtures and cross-read tests.

### ADR-6: Concurrency without an async runtime

**Status:** Accepted. Plain `std` threads and channels for the command runner, transfers, tunnels
and probes; results reach QObjects through `CxxQtThread::queue`. No tokio; all blocking operations
stay off the GUI thread.

### ADR-7: Errors and diagnostics

**Status:** Accepted. `thiserror` + `Result`, stable user-facing messages, `tracing` to stderr with
the `TERMIGATOR_LOG` filter (default `warn`), a `Secret` type with masking `Debug`/`Display`.

### ADR-8: Build with cargo only

**Status:** Accepted. `cxx-qt-build` for QObjects and the QML module (QML in qrc); the bridge's
`build.rs` uses `cc` + moc + rcc and registers QML types statically. `cargo build/test/clippy/fmt`
are the standard workflow; Qt 6 and KF6 come from the system (pkg-config) on Linux and from KDE
Craft on Windows.

### ADR-9: KDE integration

**Status:** Accepted. KGlobalAccel provides a "Show/hide Termigator" action with no default
shortcut, configured in System Settings. `--toggle`/`--show` and the socket protocol are handled
before `QApplication` is created. The Wayland activation token is set before `requestActivate()`.
Tray through `Qt.labs.platform` SystemTrayIcon (SNI); attention alert through `QWindow.alert()`.
Rejected: ashpd (GlobalShortcuts portal needs an async runtime) and KDBusService (would change the
multi-instance semantics).
Single instance (`window.single_instance`, default on): before the app state and `QApplication`,
`single_instance::claim` either takes the control socket's `flock` (this process is the one; the
server is handed to `AppController`) or sends `show` to the holder and exits, retrying up to 10 s
while the holder is still starting; a holder that never answers gets a message box, not a second
instance. The kernel drops the lock of a crashed process and its stale socket is replaced. The
setting is read by each new start, so a change needs no restart. KDBusService stays rejected: it
would tie the check to a session bus (none on Windows, in containers or over ssh).

### ADR-10: Data models for QML

**Status:** Accepted. Only `QAbstractListModel` from cxx-qt. The host tree is flattened (roles
depth, kind, index, expanded) and reset on every change; drop zone (above/on/below) is computed in
plain Rust from the y position in the row. The pane tree is a Rust structure handed to QML as a
QVariantMap (`qml_variant.rs`) and QML builds `SplitView` recursively. Connection forms exchange JSON, so unknown keys survive an edit.
The local file pane lists folders in Rust (`remote::local_list`), like the remote one. Rejected: `QAbstractItemModel` from Rust and
`QFileSystemModel` (needless complexity).

### ADR-11: Keyboard and shortcuts

**Status:** Accepted. One action table in `core::actions` feeds menus, shortcuts, the "Keyboard
shortcuts" dialog and the uniqueness test. Widget-scoped shortcuts are `Keys.onPressed` in the
relevant FocusScope; application shortcuts win over the focused terminal, except that the terminal
claims Alt+letter and Alt+digit (`Keys.onShortcutOverride` in `TerminalView.qml`), because
qqc2-desktop-style gives every button such a key. It runs the action bound to the key itself and leaves
the letters of a menu bar that shows to the menus.
Zoom and R/Enter/S use `Keys.priority: Keys.BeforeItem`. Key routing is covered by tests (Ctrl+L,
Ctrl+_, terminal-focus shortcuts, Alt+letter).

### ADR-12: Remote names are bytes

**Status:** Accepted. `Vec<u8>` through listing, transfers and sync, so names that are not valid
UTF-8 survive; QML receives only a row id and `display_name` (lossy decoding for display only).

### ADR-13: Separate config directory (Superseded)

Superseded. A separate `termigator-rust` config directory and control socket were used during
development; the app uses the normal `termigator` directory and socket (section 8).

### ADR-14: Licences

**Status:** Accepted. All code (Rust, QML, C++ glue) is MIT and so is the binary as a whole; the
terminal engine (ghostty-vt / libghostty-vt) is permissively licensed. Built-in colour schemes in
`color-schemes/` are original palette definitions (MIT). `LICENSES/README.md` tabulates licences and
`cargo-deny` (`deny.toml`) checks dependency licences with no GPL exception, and advisories: in CI and weekly
(`.github/workflows/dependencies.yml`, which also opens a pull request with a full `cargo update`).

### ADR-15: Terminal engine on ghostty-vt

**Status:** Accepted. Emulation is done in Rust by Ghostty's VT engine through the `ghostty-vt`
crate (libghostty-vt, version pinned exactly). `termigator-term` (no Qt) wraps it with the screen
snapshot, key/mouse encoding, history search, URL detection, paste safety and colour palettes; the
bridge provides the session QObject, the QML view that draws the snapshots, Qt key codes and the colour
schemes read from disk. This
replaced the vendored QMLTermWidget (ADR-2).

### ADR-16: Windows self-update through the Inno Setup installer

**Status:** Accepted. Windows installations update themselves from GitHub Releases with the same
`termigator-<version>-setup.exe` people install by hand; no update framework (Squirrel, MSIX,
WinSparkle) and no second package format. The check stays as before (GitHub `releases/latest`, Qt's
network stack); the download is `UpdateDownload` (C++, QNetworkAccessManager, HTTPS-only redirects);
authenticity is a minisign (Ed25519) signature of the installer, checked in `termigator-core`
`update_install` against a public key compiled into the app, with the file name in the signed comment
(no Authenticode certificate needed; `minisign-verify` has no dependencies). The app quits like a
restart (tabs kept) and starts the installer silently in the same folder and mode; the installer's
`[Code]` waits for the old process, keeps the old `bin\`/`share\` until the new ones are in place and
puts them back on failure, then starts the new or the old version. Linux and macOS only check and
point to the release page: their package managers update them. Details: `packaging/windows/UPDATES.md`.

### ADR-17: Pure logic in core, adapters in the binary, `app/` holds GUI-thread state

**Status:** Accepted. Services (hosts and the connection editor's forms, files, vault, tools, update check,
panes/actions, close action) are plain Rust in `termigator-core`, testable without a display (decision P5a-1 of the
refactor). `crates/termigator/src/app/` holds only state that lives on the GUI thread: the session
registry (`sessions.rs`) and the ControlMaster gate (`cm_gate.rs`, `gates.rs`). The cxx-qt QObjects are
adapters over these. `AppState` is in `shell_qobj.rs`; `run()` hands it over once (`inject::hand_over`,
which returns the handle `run()` keeps for the release pump at exit), and every QObject takes it once, in
`initialize()`, as one typed field `deps: Injected` (`Injected::from_root()`: the shared handle and one
`Arc<Supervisor>` clone) and borrows it per call (`deps.state(owner)`); every accessor fails loudly with the
owner's name when nothing was injected. `inject.rs` is the composition root and the only reader of the
hand-over cell (`APP`, a thread-local): QML constructs the QObjects without constructor arguments, so a
GUI-thread root is the one place injection can happen. Rejected (stage F-a): a context QObject passed to
each QObject as a QML property (40+ files, the state would arrive after `initialize()`, and the singleton
would still need a root) and a C++ `qmlRegisterSingletonInstance` bridge (same reach, a new bridge). Run-wide GUI state lives in
`AppState` too (the transfer queues `queue_scp` finds by name, the lines that had to start without
folder tracking). The session registry also stores each registration's delivery
address (the owning core's thread handle), so retiring a session also unroutes it. Structured payloads for QML are `serde_json::Value` converted to QVariant
(`qml_variant.rs`); there is no typed schema (decision 7a): the tab effects and the pane plans are held
field by field by tests against the QML that reads them (§10). The rule for new code: a decision that needs no Qt, no
GUI-thread state and no process handle goes to core with a test; the adapter reads the environment and
the clock, calls it and carries out the answer. The update transport stays in C++.

## 12. Deliberate behaviour choices

Behaviour chosen on purpose (also noted in module comments); do not "restore" an older behaviour.

- `sftp_resume_argv_with` rejects `\n`, `\r` and `\0`; the `ssh_config` export replaces newlines in
  values with spaces.
- Backup zips are created with mode 0600 from the start (no umask window).
- Imports skip files larger than 16 MiB; XML is read as a stream without entity expansion.
- Serial with `screen` 5.x: `8N1` becomes `115200,cs8,-ixon,-ixoff` (screen 5 accepts no
  `-parenb,-cstopb` in any form).
- Closing a live tab asks for confirmation (`window.confirm_close`); a detached window is not
  transient, so application shortcuts do not escape to the main window.
- `window.modern_style` is dead: the style is chosen in Preferences; `follow_konsole` and
  `follow_poll_ms` are wired to the UI.
- `user@host` from imports and config passes `ssh_target_guard` (no leading `-`, whitespace, control
  characters or `@` in the host).
- The old repo-checkout config mode (`<repo>/config`) does not exist.

## 13. Known limits and next steps

What the architecture still owes, roughly in order; none of it changes behaviour.

- Rust/QML contracts: checked field by field in both directions for the payloads listed in §10; a
  payload read through an alias or a helper function is outside what the text-based check sees.
- Size: the shell window's QObject is still over 1000 lines; the terminal, Files and transfers
  adapters are split into submodules (some Files and transfers parts are over 700 lines), and the
  shell window, hosts panel, panes area and Files panel QML views are split into components.
- Process-global state left in the binary (`AppState` holds the rest, including the restart flag and the
  armed and verified installer that `run()` takes from it after the event loop): the
  window-transparency flag read before QML loads (`lib.rs`), the hand-over cell `APP` (thread-local in
  `inject.rs`) and the control server (thread-local in `shell_qobj.rs`), the session router (`terminal_qobj/router.rs`), the last
  bell time (`terminal_qobj/look.rs`), the terminal core token counter, the pty writer table
  (`platform.rs`) and, on Windows, the job object and the RDP counter.
- GUI-thread exceptions from section 5 (`ssh -G` once per target, again after 60 s when it gave no
  answer; the reap in `Pty::close`) stay until a stall is reported.
- Windows: several smoke tests drive `/bin/sh` stubs or Unix file modes and run on Unix only.
