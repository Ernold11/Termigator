//! Action table: menus, shortcuts and their contexts (ADR-11).
//!
//! One static table ([`ACTIONS`]) is the single source of truth for the menu bar, the window's
//! shortcuts, Settings → Configure Keyboard Shortcuts and the uniqueness test. It covers the menus, host-list
//! shortcuts, detached-window shortcuts and terminal keys.
//!
//! Key sequences use Qt's portable text (`Ctrl+Shift+T`, `Shift+Ins`). Entries of the same menu keep
//! table order; a submenu is an entry with [`Action::submenu`] whose children have
//! `menu == "<parent>/<submenu>"` (plain names, no `&`). Actions with `menu == ""` are not in a menu.
//!
//! Key routing: Ctrl+letter and the C0 keys always go to the
//! terminal ([`terminal_claims`]); every other combination fires application shortcuts first.
//!
//! The user may rebind every [`editable`] action ([`Bindings`], `shortcuts:` in config.yaml, only
//! the differences from this table). A key list may hold mouse gestures too ([`MOUSE_GESTURES`],
//! e.g. `Ctrl+WheelUp`), which the windows' input filter fires instead of the key shortcuts.

use std::collections::BTreeMap;

use serde_json::json;

use crate::config::doc::Value;
use crate::config::model::value_str;
use crate::credentials::{remove_key, set_key};

/// Where a shortcut is live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    /// Anywhere in the main window.
    Window,
    /// Only while the host list has focus.
    HostList,
    /// Only while a terminal has focus (handled by the terminal itself, not in a menu).
    Terminal,
    /// Only in a detached tab window (the main window's shortcuts are not active there).
    DetachedWindow,
    /// Shown in a menu for discoverability; the terminal binds the keys itself.
    DisplayOnly,
}

/// One menu entry or shortcut.
#[derive(Clone, Copy, Debug)]
pub struct Action {
    /// Stable identifier, `<area>.<name>`.
    pub id: &'static str,
    /// Plain menu path, e.g. `"File"` or `"File/New connection"`; `""` = not in a menu.
    pub menu: &'static str,
    /// Display text with `&` mnemonics, (empty for bare shortcuts).
    pub text: &'static str,
    /// freedesktop icon name; `a|b` = first theme icon that exists.
    pub icon: &'static str,
    /// Primary key sequence first, alternatives after.
    pub keys: &'static [&'static str],
    pub context: Context,
    /// A separator precedes this entry in its menu.
    pub sep_before: bool,
    pub checkable: bool,
    /// This entry opens the submenu `<menu>/<plain text>`.
    pub submenu: bool,
    /// The terminal may consume these keys before the application sees them.
    pub terminal_consumes: bool,
    /// Tooltip / status tip.
    pub tip: &'static str,
}

const fn act(
    id: &'static str,
    menu: &'static str,
    text: &'static str,
    icon: &'static str,
    keys: &'static [&'static str],
) -> Action {
    Action {
        id,
        menu,
        text,
        icon,
        keys,
        context: Context::Window,
        sep_before: false,
        checkable: false,
        submenu: false,
        terminal_consumes: false,
        tip: "",
    }
}

impl Action {
    const fn sep(mut self) -> Self {
        self.sep_before = true;
        self
    }
    const fn check(mut self) -> Self {
        self.checkable = true;
        self
    }
    const fn sub(mut self) -> Self {
        self.submenu = true;
        self
    }
    const fn tip(mut self, tip: &'static str) -> Self {
        self.tip = tip;
        self
    }
    const fn ctx(mut self, context: Context) -> Self {
        self.context = context;
        self.terminal_consumes = matches!(context, Context::DisplayOnly | Context::Terminal);
        self
    }
    /// The plain name of this entry's submenu (text without mnemonics).
    fn submenu_path(&self) -> String {
        format!("{}/{}", self.menu, strip_mnemonics(self.text))
    }
}

/// Top-level menus in menu-bar order (with mnemonics).
pub const MENUS: &[&str] = &[
    "&File",
    "&Edit",
    "&View",
    "&Session",
    "&Tools",
    "Se&ttings",
    "&Help",
];

/// The icon of each top-level menu where it shows as a submenu (the toolbar's ☰); `a|b` = the
/// first theme icon that exists. The menu bar itself shows none, as in KDE applications.
const MENU_ICONS: [(&str, &str); 7] = [
    ("&File", "document-multiple"),
    ("&Edit", "document-edit"),
    ("&View", "view-visible"),
    ("&Session", "utilities-terminal"),
    ("&Tools", "tools|applications-utilities"),
    ("Se&ttings", "settings-configure|configure"),
    ("&Help", "help-contents"),
];

/// The icon of the top-level menu `title` (as in [`MENUS`]), "" for an unknown one.
pub fn menu_icon(title: &str) -> &'static str {
    MENU_ICONS
        .iter()
        .find(|(t, _)| *t == title)
        .map_or("", |(_, icon)| icon)
}

use Context::{DetachedWindow, DisplayOnly, HostList, Terminal};

/// Every action, in creation order (menu order within each menu).
pub const ACTIONS: &[Action] = &[
    // ---- File
    act(
        "file.new_tab",
        "File",
        "New &tab",
        "tab-new",
        &["Ctrl+Shift+T"],
    )
    .tip("Local shell in a new tab of the active pane, or a pick of hosts first (Settings → Application)"),
    act(
        "file.new_commander_tab",
        "File",
        "New Co&mmander Tab",
        "document-swap",
        &[],
    )
    .tip("Two file columns with one shared transfer queue"),
    act(
        "file.connect_to",
        "File",
        "&Connect to…",
        "go-jump",
        &["Ctrl+Shift+P"],
    )
    .tip("Pick a saved host, a recent target or the local shell"),
    act(
        "file.quick_connect",
        "File",
        "&Quick connect…",
        "network-connect",
        &["Ctrl+Shift+O"],
    )
    .tip("SSH to user@host[:port] without saving an entry"),
    act(
        "file.new_connection",
        "File",
        "&New connection",
        "list-add",
        &[],
    )
    .sub(),
    act(
        "file.new.ssh",
        "File/New connection",
        "&SSH…",
        "utilities-terminal",
        &["Ctrl+Shift+N"],
    ),
    act("file.new.rdp", "File/New connection", "&RDP…", "krdc", &[]),
    act("file.new.vnc", "File/New connection", "&VNC…", "krdc", &[]),
    act(
        "file.new.telnet",
        "File/New connection",
        "&Telnet…",
        "network-wired",
        &[],
    ),
    act(
        "file.new.serial",
        "File/New connection",
        "S&erial…",
        "network-modem",
        &[],
    ),
    act(
        "file.new.favorite",
        "File/New connection",
        "&Favorite command…",
        "bookmark-new",
        &[],
    )
    .sep(),
    act(
        "file.new.folder",
        "File/New connection",
        "F&older…",
        "folder-new",
        &[],
    ),
    act("file.import", "File", "&Import", "document-import", &[])
        .sub()
        .sep(),
    act(
        "file.import.mobaxterm",
        "File/Import",
        "&MobaXterm sessions…",
        "document-import",
        &[],
    )
    .tip("MobaXterm's own sessions (Windows) or a .mxtsessions / .ini export"),
    act(
        "file.import.putty",
        "File/Import",
        "&PuTTY sessions…",
        "document-import",
        &[],
    )
    .tip(
        "PuTTY's saved sessions (Windows: the registry; Linux: ~/.putty/sessions) or a .reg export",
    ),
    act(
        "file.import.superputty",
        "File/Import",
        "S&uperPuTTY sessions…",
        "document-import",
        &[],
    )
    .tip("SuperPuTTY's Sessions.xml (Documents\\SuperPuTTY) or another sessions .xml"),
    act(
        "file.import.remmina",
        "File/Import",
        "&Remmina profiles…",
        "document-import",
        &[],
    )
    .tip("SSH, SFTP, RDP and VNC profiles from ~/.local/share/remmina (no passwords)"),
    act(
        "file.import.ssh_config",
        "File/Import",
        "~/.&ssh/config hosts…",
        "document-import",
        &[],
    )
    .tip("Every Host alias of your OpenSSH client config"),
    act(
        "file.import.restore",
        "File/Import",
        "Res&tore settings and connections (zip)…",
        "archive-extract",
        &[],
    )
    .tip("A zip made by Back up settings: replaces config.yaml and session.yaml, then restarts"),
    act("file.export", "File", "&Export", "document-export", &[]).sub(),
    act(
        "file.export.ssh_config",
        "File/Export",
        "SSH hosts as ssh_&config…",
        "document-export",
        &[],
    )
    .tip("A file you can Include from ~/.ssh/config (no passwords)"),
    act(
        "file.export.backup",
        "File/Export",
        "&Back up settings and connections (zip)…",
        "archive-insert",
        &[],
    )
    .tip("config.yaml + session.yaml in one zip, to move Termigator to another machine"),
    act(
        "file.open_config_folder",
        "File",
        "Open config &folder",
        "folder-open",
        &[],
    ),
    act(
        "file.quit",
        "File",
        "&Quit",
        "application-exit",
        &["Ctrl+Shift+Q"],
    )
    .sep()
    .tip("Close every session and tunnel and exit"),
    // ---- Edit (terminal-handled keys, shown for discoverability)
    // The keys are Konsole's: Ctrl+Ins / Shift+Ins as in CUA, Ctrl+Shift+Ins for the selection.
    act(
        "edit.copy",
        "Edit",
        "&Copy",
        "edit-copy",
        &["Ctrl+Shift+C", "Ctrl+Ins"],
    )
    .ctx(DisplayOnly),
    act(
        "edit.paste",
        "Edit",
        "&Paste",
        "edit-paste",
        &["Ctrl+Shift+V", "Shift+Ins"],
    )
    .ctx(DisplayOnly),
    act(
        "edit.paste_selection",
        "Edit",
        "Paste s&election",
        "edit-paste",
        &["Ctrl+Shift+Ins"],
    )
    .ctx(DisplayOnly)
    .tip("Paste the mouse selection (the clipboard on Windows and macOS)"),
    act(
        "edit.find",
        "Edit",
        "&Find…",
        "edit-find",
        &["Ctrl+Shift+F"],
    )
    .sep()
    .ctx(DisplayOnly)
    .tip("Search in terminal output"),
    act("edit.snippets", "Edit", "&Snippets", "insert-text", &[])
        .sub()
        .sep(),
    act(
        "edit.search_hosts",
        "Edit",
        "Search &hosts",
        "search|edit-find",
        &["Ctrl+Shift+H"],
    )
    .tip("Jump to the host list search (Ctrl+L there too, Ctrl+F on the list)"),
    act(
        "edit.copy_conn_command",
        "Edit",
        "Copy connection &command",
        "edit-copy",
        &[],
    )
    .tip("The ssh / xfreerdp line of the host selected in the list"),
    // ---- View
    act(
        "view.toolbar",
        "View",
        "Show &toolbar",
        "configure-toolbars",
        &[],
    )
    .check(),
    // Hidden by default (window.menubar): the toolbar's ☰ holds the menus, as in KDE applications.
    act(
        "view.menubar",
        "View",
        "Show &menubar",
        "show-menu",
        &["Ctrl+Shift+M"],
    )
    .check(),
    act(
        "view.sidebar",
        "View",
        "Show &sidebar",
        "view-sidetree",
        &["Ctrl+Shift+B"],
    )
    .check(),
    act(
        "view.fullscreen",
        "View",
        "&Full screen",
        "view-fullscreen",
        &["Ctrl+Shift+F11", "F11"],
    )
    .check(),
    act(
        "view.zoom_in",
        "View",
        "Zoom &in",
        "zoom-in",
        &["Ctrl++", "Ctrl+WheelUp"],
    )
    .sep()
    .ctx(DisplayOnly),
    act(
        "view.zoom_out",
        "View",
        "Zoom &out",
        "zoom-out",
        &["Ctrl+-", "Ctrl+WheelDown"],
    )
    .ctx(DisplayOnly),
    act(
        "view.zoom_reset",
        "View",
        "&Reset zoom",
        "zoom-original",
        &["Ctrl+0"],
    )
    .ctx(DisplayOnly),
    act(
        "view.split_left",
        "View",
        "Split &left",
        "view-split-left-right",
        &[],
    )
    .sep()
    .tip("Split the active pane into left and right halves, the new pane on the left"),
    act(
        "view.split_right",
        "View",
        "Split &right",
        "view-split-left-right",
        &["Ctrl+(", "Ctrl+Shift+E"],
    )
    .tip("Split the active pane into left and right halves, the new pane on the right"),
    act(
        "view.split_up",
        "View",
        "Split &up",
        "view-split-top-bottom",
        &[],
    )
    .tip("Split the active pane into top and bottom halves, the new pane on top"),
    act(
        "view.split_down",
        "View",
        "Split &down",
        "view-split-top-bottom",
        &["Ctrl+)", "Ctrl+Shift+D"],
    )
    .tip("Split the active pane into top and bottom halves, the new pane below"),
    act("view.focus_pane", "View", "Fo&cus pane", "focus-windows", &[])
        .sep()
        .sub(),
    act(
        "view.focus_pane_left",
        "View/Focus pane",
        "&Left",
        "go-previous",
        &["Alt+Shift+Left"],
    )
    .tip("Move the keyboard to the pane on the left"),
    act(
        "view.focus_pane_right",
        "View/Focus pane",
        "&Right",
        "go-next",
        &["Alt+Shift+Right"],
    )
    .tip("Move the keyboard to the pane on the right"),
    act(
        "view.focus_pane_up",
        "View/Focus pane",
        "&Up",
        "go-up",
        &["Alt+Shift+Up"],
    )
    .tip("Move the keyboard to the pane above"),
    act(
        "view.focus_pane_down",
        "View/Focus pane",
        "&Down",
        "go-down",
        &["Alt+Shift+Down"],
    )
    .tip("Move the keyboard to the pane below"),
    act("view.move_tab", "View", "Mov&e tab", "go-next", &[]).sub(),
    act(
        "view.move_tab_left",
        "View/Move tab",
        "&Left",
        "go-previous",
        &["Ctrl+Shift+Left"],
    )
    .tip("Move the current tab to the pane on the left, or split at the edge of the area"),
    act(
        "view.move_tab_right",
        "View/Move tab",
        "&Right",
        "go-next",
        &["Ctrl+Shift+Right"],
    )
    .tip("Move the current tab to the pane on the right, or split at the edge of the area"),
    act(
        "view.move_tab_up",
        "View/Move tab",
        "&Up",
        "go-up",
        &["Ctrl+Shift+Up"],
    )
    .tip("Move the current tab to the pane above, or split at the edge of the area"),
    act(
        "view.move_tab_down",
        "View/Move tab",
        "&Down",
        "go-down",
        &["Ctrl+Shift+Down"],
    )
    .tip("Move the current tab to the pane below, or split at the edge of the area"),
    act(
        "view.close_pane",
        "View",
        "Close &pane",
        "view-close",
        &["Ctrl+Shift+X"],
    )
    .sep()
    .tip("Close every tab in the active pane and remove the pane"),
    act(
        "view.next_tab",
        "View",
        "&Next tab",
        "go-next",
        &["Ctrl+Tab", "Ctrl+PgDown"],
    )
    .sep(),
    act(
        "view.prev_tab",
        "View",
        "Pre&vious tab",
        "go-previous",
        &["Ctrl+Shift+Tab", "Ctrl+PgUp"],
    ),
    // ---- Window-level tab switching (no menu entry)
    act("tabs.goto_1", "", "Tab 1", "", &["Alt+1"]),
    act("tabs.goto_2", "", "Tab 2", "", &["Alt+2"]),
    act("tabs.goto_3", "", "Tab 3", "", &["Alt+3"]),
    act("tabs.goto_4", "", "Tab 4", "", &["Alt+4"]),
    act("tabs.goto_5", "", "Tab 5", "", &["Alt+5"]),
    act("tabs.goto_6", "", "Tab 6", "", &["Alt+6"]),
    act("tabs.goto_7", "", "Tab 7", "", &["Alt+7"]),
    act("tabs.goto_8", "", "Tab 8", "", &["Alt+8"]),
    act("tabs.goto_last", "", "Last tab", "", &["Alt+9"]),
    // ---- Session (the active tab)
    act(
        "session.rename",
        "Session",
        "&Rename tab…",
        "edit-rename",
        &["Ctrl+Alt+S"],
    ),
    act(
        "session.duplicate",
        "Session",
        "D&uplicate tab",
        "tab-duplicate",
        &[],
    ),
    act(
        "session.reconnect",
        "Session",
        "Rec&onnect",
        "view-refresh",
        &[],
    )
    .tip("Close the session and start it again"),
    act(
        "session.detach",
        "Session",
        "Detac&h tab",
        "window-new",
        &["Ctrl+Shift+L"],
    )
    .tip("Move this tab into a window of its own (tab menu → Attach brings it back)"),
    act(
        "session.files",
        "Session",
        "Open &files (SFTP)",
        "folder-remote",
        &[],
    )
    .tip("This host's files in a tab of their own"),
    act(
        "session.log",
        "Session",
        "&Log output to file",
        "document-save",
        &[],
    )
    .sep()
    .check()
    .tip("Append this tab's output to a log file"),
    act(
        "session.record",
        "Session",
        "Re&cord (asciinema)",
        "media-record",
        &[],
    )
    .check()
    .tip("Record this tab as an asciinema .cast — play it back with “asciinema play”"),
    act(
        "session.multiexec",
        "Session",
        "&MultiExec — type into all remote sessions",
        "system-run",
        &["Ctrl+Alt+M"],
    )
    .sep()
    .check()
    .tip("Every key typed in one remote session goes to all of them"),
    act(
        "session.broadcast",
        "Session",
        "&Broadcast line…",
        "mail-send",
        &[],
    )
    .tip("Send one line + Enter to every live remote session"),
    act(
        "session.close_tab",
        "Session",
        "&Close tab",
        "tab-close",
        &["Ctrl+Shift+W", "Ctrl+F4"],
    )
    .sep(),
    // ---- Tools
    act("tools.tunnels", "Tools", "&Tunnels…", "network-vpn", &[])
        .tip("SSH tunnels running in the background, without a terminal"),
    act(
        "tools.test_connection",
        "Tools",
        "Test &connection…",
        "network-connect",
        &[],
    )
    .tip("Does the selected host answer? No login is attempted"),
    act(
        "tools.network",
        "Tools",
        "&Network tools",
        "network-wired",
        &[],
    )
    .sub(),
    act(
        "tools.net.ping",
        "Tools/Network tools",
        "Ping",
        "network-wired",
        &[],
    )
    .tip("For the host selected in the list"),
    act(
        "tools.net.trace",
        "Tools/Network tools",
        "Trace route",
        "network-workgroup|network-wired",
        &[],
    )
    .tip("For the host selected in the list"),
    act(
        "tools.net.dns",
        "Tools/Network tools",
        "DNS lookup",
        "edit-find",
        &[],
    )
    .tip("For the host selected in the list"),
    act(
        "tools.net.port",
        "Tools/Network tools",
        "Check port",
        "network-connect",
        &[],
    )
    .tip("For the host selected in the list"),
    act(
        "tools.net.scan",
        "Tools/Network tools",
        "Scan common ports",
        "security-high|network-wired",
        &[],
    )
    .tip("For the host selected in the list"),
    act(
        "tools.ssh_keys",
        "Tools",
        "SSH &keys…",
        "document-encrypt|dialog-password",
        &[],
    )
    .sep()
    .tip("Your SSH key pairs: generate, add to the agent, install on a host"),
    act(
        "tools.credentials",
        "Tools",
        "Cr&edentials…",
        "dialog-password",
        &[],
    )
    .tip("Named logins shared by many SSH / RDP entries"),
    act(
        "tools.master_password",
        "Tools",
        "&Master password…",
        "document-encrypt",
        &[],
    )
    .tip("Encrypt saved passwords with a master password"),
    act(
        "tools.lock_passwords",
        "Tools",
        "&Lock saved passwords",
        "object-locked|document-encrypt",
        &[],
    )
    .tip("Ask for the master password again before a saved password is used"),
    // ---- Settings
    act(
        "settings.configure",
        "Settings",
        "&Configure Termigator…",
        "configure",
        &["Ctrl+Shift+,", "Ctrl+,"],
    ),
    act(
        "settings.shortcuts",
        "Settings",
        "Configure &Keyboard Shortcuts…",
        "configure-shortcuts|input-keyboard",
        &["Ctrl+Alt+,"],
    )
    .tip("Change the keys and mouse buttons of the actions"),
    act(
        "settings.setup",
        "Settings",
        "&Set Up Termigator…",
        "tools-wizard",
        &[],
    )
    .sep()
    .tip("Import sessions found on this computer, colors and update checks"),
    // ---- Help
    act(
        "help.host_list_tips",
        "Help",
        "&Host list tips",
        "help-contents",
        &[],
    ),
    act(
        "help.check_updates",
        "Help",
        "Check for &Updates…",
        "system-software-update|update-none",
        &[],
    )
    .sep()
    .tip("Look for a newer Termigator release now"),
    act("help.about", "Help", "&About Termigator", "help-about", &[]).sep(),
    act(
        "help.about_qt",
        "Help",
        "About &Qt",
        "qtcreator|help-about",
        &[],
    ),
    // ---- Host list (QShortcut with widget scope)
    act("hostlist.connect", "", "", "", &["Return", "Enter"]).ctx(HostList),
    act("hostlist.move_up", "", "", "", &["Alt+Up"]).ctx(HostList),
    act("hostlist.move_down", "", "", "", &["Alt+Down"]).ctx(HostList),
    act("hostlist.delete", "", "", "", &["Delete"]).ctx(HostList),
    act("hostlist.rename", "", "", "", &["F2"]).ctx(HostList),
    act("hostlist.focus_search", "", "", "", &["Ctrl+F", "Ctrl+L"]).ctx(HostList),
    act("hostlist.context_menu", "", "", "", &["Shift+F10", "Menu"]).ctx(HostList),
    // In the search field: clear it; in the list: drop a pending cut, else the selection.
    act("hostlist.cancel", "", "", "", &["Esc"]).ctx(HostList),
    act("hostlist.toggle", "", "", "", &["Space"]).ctx(HostList),
    act("hostlist.select_all", "", "", "", &["Ctrl+A"]).ctx(HostList),
    act("hostlist.copy", "", "", "", &["Ctrl+C"]).ctx(HostList),
    act("hostlist.cut", "", "", "", &["Ctrl+X"]).ctx(HostList),
    act("hostlist.paste", "", "", "", &["Ctrl+V"]).ctx(HostList),
    act("hostlist.new_folder", "", "", "", &["Ctrl+N"]).ctx(HostList),
    // The Files lists' one key the host list lacks (the rest match its keys or are bare keys),
    // listed so a window shortcut on it shows as a conflict; bound in RemoteList / LocalPane.qml.
    act("files.refresh", "", "", "", &["F5"]).ctx(HostList),
    // The Commander card's keys the host list and Files lack (F2, F5 and Delete are covered by
    // hostlist.rename, files.refresh and hostlist.delete), listed so a window shortcut on one
    // shows as a conflict; bound in FileList.qml / CommanderSide.qml.
    act("commander.view", "", "", "", &["F3"]).ctx(HostList),
    act("commander.move", "", "", "", &["F6"]).ctx(HostList),
    act("commander.copy_as", "", "", "", &["Shift+F5"]).ctx(HostList),
    act("commander.new_folder", "", "", "", &["F7"]).ctx(HostList),
    act("commander.delete", "", "", "", &["F8"]).ctx(HostList),
    act("commander.refresh", "", "", "", &["Ctrl+R"]).ctx(HostList),
    act("commander.synchronize", "", "", "", &["Ctrl+Shift+S"]).ctx(HostList),
    // ---- Terminal keys the terminal binds itself and that have no menu entry
    act("terminal.zoom_in_equals", "", "", "", &["Ctrl+="]).ctx(Terminal),
    // ---- Detached tab window
    act("detached.close_tab", "", "Close tab", "", &["Ctrl+Shift+W"]).ctx(DetachedWindow),
    act(
        "detached.attach",
        "",
        "Attach to the main window",
        "",
        &["Ctrl+Shift+A"],
    )
    .ctx(DetachedWindow),
    act("detached.new_tab", "", "New tab", "", &["Ctrl+Shift+T"]).ctx(DetachedWindow),
    act("detached.multiexec", "", "MultiExec", "", &["Ctrl+Alt+M"]).ctx(DetachedWindow),
    act("detached.fullscreen", "", "Full screen", "", &["F11"]).ctx(DetachedWindow),
];

/// The host-list rows of Settings → Configure Keyboard Shortcuts (the `hostlist.*` keys, and File → New
/// connection → SSH, which goes into the selected folder while the list has focus).
const HOST_LIST_ROWS: [(&str, &str, &str); 13] = [
    (
        "Host list",
        "Connect / expand or collapse a folder",
        "Enter",
    ),
    ("Host list", "Expand or collapse a folder", "Space"),
    ("Host list", "Collapse / go to the parent folder", "Left"),
    ("Host list", "Expand / go to the first entry", "Right"),
    ("Host list", "Rename", "F2"),
    ("Host list", "Delete", "Delete"),
    ("Host list", "Copy / cut / paste", "Ctrl+C, Ctrl+X, Ctrl+V"),
    ("Host list", "New folder in the selected folder", "Ctrl+N"),
    (
        "Host list",
        "New SSH connection in the selected folder",
        "Ctrl+Shift+N",
    ),
    ("Host list", "Context menu", "Shift+F10, Menu"),
    ("Host list", "Cancel the cut / clear the selection", "Esc"),
    ("Host list", "Focus the search", "Ctrl+L, Ctrl+F"),
    ("Host list", "Move entry up / down", "Alt+Up, Alt+Down"),
];

/// The keys of the Files lists (remote and local), bound in RemoteList.qml / LocalPane.qml.
const FILES_ROWS: [(&str, &str, &str); 6] = [
    (
        "Files",
        "Open / go to the parent folder",
        "Enter, Backspace",
    ),
    ("Files", "Rename", "F2"),
    ("Files", "Delete", "Delete"),
    ("Files", "New folder", "Ctrl+N"),
    ("Files", "Refresh", "F5"),
    ("Files", "Context menu", "Shift+F10, Menu"),
];

/// The keys of the Commander card (left/right columns), bound in CommanderSide.qml through
/// FileList's extraKey hook.
const COMMANDER_ROWS: [(&str, &str, &str); 14] = [
    ("Commander", "Other side", "Tab"),
    ("Commander", "Open this folder in the other side", "Alt+I"),
    ("Commander", "Swap sides", "Ctrl+U"),
    ("Commander", "Open terminal here", "Ctrl+T"),
    ("Commander", "Rename", "F2"),
    ("Commander", "View", "F3"),
    ("Commander", "Edit", "F4"),
    ("Commander", "Copy to the other side", "F5"),
    ("Commander", "Copy under a new name", "Shift+F5"),
    ("Commander", "Move to the other side", "F6"),
    ("Commander", "New folder", "F7"),
    ("Commander", "Delete", "F8, Delete"),
    ("Commander", "Refresh", "Ctrl+R"),
    ("Commander", "Synchronize folders", "Ctrl+Shift+S"),
];

/// The action with this id.
pub fn by_id(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// The context-menu shortcuts of the Files / Commander lists (`qml/files/FileMenu.qml`), as
/// JSON: `[{id, files, commander}]`. Keys come from the canonical tables above (`ACTIONS`,
/// `FILES_ROWS`, `COMMANDER_ROWS`); `null` where that side has no shortcut. Delete is spelled
/// `Del`, as the context menus show it.
pub fn files_menu_shortcuts() -> String {
    fn row_key(menu: &str, text: &str) -> Option<&'static str> {
        FILES_ROWS
            .iter()
            .chain(COMMANDER_ROWS.iter())
            .find(|(m, t, _)| *m == menu && *t == text)
            .map(|(_, _, keys)| *keys)
    }
    fn act_key(id: &str) -> Option<&'static str> {
        by_id(id).and_then(|a| a.keys.first().copied())
    }
    fn display(keys: &str) -> String {
        keys.replace("Delete", "Del")
    }
    let parent = row_key("Files", "Open / go to the parent folder").unwrap_or("");
    let open = parent.split(", ").next().map(display);
    let go_up = parent.split(", ").nth(1).map(display);
    let entry = |id: &str, files: Option<String>, commander: Option<String>| json!({ "id": id, "files": files, "commander": commander });
    let rows = vec![
        entry("files.go_up", go_up, None),
        entry("files.open", open.clone(), open.clone()),
        entry("files.open_with_default", open.clone(), open),
        entry("files.view", None, act_key("commander.view").map(display)),
        entry(
            "files.edit",
            None,
            row_key("Commander", "Edit").map(display),
        ),
        entry("files.download", None, None),
        entry("files.download_many", None, None),
        entry(
            "commander.copy_other",
            None,
            row_key("Commander", "Copy to the other side").map(display),
        ),
        entry(
            "commander.copy_as",
            None,
            act_key("commander.copy_as").map(display),
        ),
        entry(
            "commander.move",
            None,
            act_key("commander.move").map(display),
        ),
        entry("files.upload_row", None, None),
        entry("files.upload_rows", None, None),
        entry(
            "files.rename",
            row_key("Files", "Rename").map(display),
            row_key("Commander", "Rename").map(display),
        ),
        entry("files.permissions", None, None),
        entry(
            "files.delete",
            row_key("Files", "Delete").map(display),
            row_key("Commander", "Delete").map(display),
        ),
        entry("files.copy_path", None, None),
        entry("files.show_in_manager", None, None),
        entry("files.upload_files", None, None),
        entry("files.upload_folder", None, None),
        entry(
            "files.open_terminal",
            None,
            row_key("Commander", "Open terminal here").map(display),
        ),
        entry(
            "files.mkdir",
            row_key("Files", "New folder").map(display),
            act_key("commander.new_folder").map(display),
        ),
        entry(
            "files.refresh",
            act_key("files.refresh").map(display),
            act_key("commander.refresh").map(display),
        ),
    ];
    serde_json::Value::Array(rows).to_string()
}

/// The entries of the menu at `path` (plain names, e.g. `"File/Import"`), in menu order.
pub fn menu_actions(path: &str) -> impl Iterator<Item = &'static Action> {
    let path = path.to_owned();
    ACTIONS.iter().filter(move |a| a.menu == path)
}

/// The menu text without mnemonics (`"&File"` → `"File"`), as used in menu paths.
pub fn strip_mnemonics(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                out.push('&');
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// One row of Settings → Configure Keyboard Shortcuts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutRow {
    /// Section: the menu path (`"File › Import"`), `"Tabs"`, `"Detached window"`, `"Host list"`…
    pub menu: String,
    pub text: String,
    /// The action, `""` for the fixed host-list, Files and Commander keys (bound in their QML).
    pub id: &'static str,
    pub keys: Vec<String>,
}

/// Every action the user can bind, by menu, then the tab, detached-window, host-list, Files and
/// Commander keys: what Settings → Configure Keyboard Shortcuts lists, with the keys of `b`.
pub fn shortcut_rows(b: &Bindings) -> Vec<ShortcutRow> {
    fn row(menu: &str, a: &'static Action, b: &Bindings) -> ShortcutRow {
        ShortcutRow {
            menu: menu.to_owned(),
            text: strip_mnemonics(a.text).trim_end_matches('…').to_owned(),
            id: a.id,
            keys: keys_of(a, b),
        }
    }
    fn walk(path: &str, display: &str, b: &Bindings, rows: &mut Vec<ShortcutRow>) {
        // Submenus after the menu's own entries: the dialog groups consecutive rows by menu,
        // so a submenu in the middle would split its parent into two sections.
        let actions: Vec<_> = menu_actions(path).collect();
        for a in actions.iter().filter(|a| !a.submenu) {
            rows.push(row(display, a, b));
        }
        for a in actions.iter().filter(|a| a.submenu) {
            let shown = format!("{display} › {}", strip_mnemonics(a.text));
            walk(&a.submenu_path(), &shown, b, rows);
        }
    }
    let mut rows = Vec::new();
    for top in MENUS {
        let plain = strip_mnemonics(top);
        walk(&plain, &plain, b, &mut rows);
    }
    for (menu, context) in [
        ("Tabs", Context::Window),
        ("Detached window", Context::DetachedWindow),
    ] {
        for a in ACTIONS {
            if a.menu.is_empty() && a.context == context {
                rows.push(row(menu, a, b));
            }
        }
    }
    for (m, a, k) in HOST_LIST_ROWS
        .into_iter()
        .chain(FILES_ROWS)
        .chain(COMMANDER_ROWS)
    {
        rows.push(ShortcutRow {
            menu: m.into(),
            text: a.into(),
            id: "",
            keys: k.split(", ").map(str::to_owned).collect(),
        });
    }
    rows
}

/// The user's choices over the table's keys (`shortcuts:` in config.yaml): action id → its keys
/// and mouse gestures, `[]` = unbound. Ids outside [`editable`] actions are ignored.
pub type Bindings = BTreeMap<String, Vec<String>>;

/// Mouse gestures, bound like keys (`Ctrl+WheelUp`, `MiddleButton`) and caught by the windows'
/// input filter (input_native.cpp). Back / Forward are the side buttons, Mouse 4 / Mouse 5.
pub const MOUSE_GESTURES: [&str; 5] = [
    "WheelUp",
    "WheelDown",
    "MiddleButton",
    "BackButton",
    "ForwardButton",
];

/// Can the user change this action's keys? The menus, tab keys, terminal commands and the
/// detached-window keys; the host-list and Files keys stay as they are.
pub fn editable(a: &Action) -> bool {
    !a.submenu
        && matches!(
            a.context,
            Context::Window | Context::DisplayOnly | Context::DetachedWindow
        )
}

/// The keys of `a`: the user's when set, else the table's. New pane focus defaults
/// yield to existing user shortcuts in the main window.
pub fn keys_of(a: &Action, b: &Bindings) -> Vec<String> {
    if let Some(keys) = b.get(a.id) {
        return keys.clone();
    }
    a.keys
        .iter()
        .filter(|&&key| {
            if b.is_empty() || !a.id.starts_with("view.focus_pane_") {
                return true;
            }
            let chord = parse_chord(key);
            !b.iter().any(|(id, keys)| {
                by_id(id).is_some_and(|other| {
                    matches!(other.context, Context::Window | Context::DisplayOnly)
                        && keys.iter().any(|k| parse_chord(k) == chord)
                })
            })
        })
        .map(|&k| k.to_owned())
        .collect()
}

/// `Ctrl+WheelUp` and the like (see [`MOUSE_GESTURES`]) rather than a key.
pub fn is_mouse(seq: &str) -> bool {
    mouse_gesture(seq).is_some()
}

/// A gesture in the form the input filter reports it: `Ctrl+Shift+Alt+Meta+` order, canonical name.
pub fn mouse_gesture(seq: &str) -> Option<String> {
    let (mods, key) = parse_chord(seq);
    MOUSE_GESTURES
        .iter()
        .find(|g| g.eq_ignore_ascii_case(&key))
        .map(|g| format!("{}{g}", mods_text(mods)))
}

/// `Alt+B` or `Shift+Alt+B` (canonical: this order, upper case) for Alt with a letter or digit;
/// `None` for any other chord.
pub fn alt_letter(seq: &str) -> Option<String> {
    let (mods, key) = parse_chord(seq);
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if mods & !SHIFT == ALT && c.is_alphanumeric() => {
            Some(format!("{}{key}", mods_text(mods)))
        }
        _ => None,
    }
}

/// Why `seq` cannot be bound, `None` when it can.
pub fn problem(seq: &str) -> Option<&'static str> {
    let (mods, key) = parse_chord(seq);
    let dangling = key.len() > 1 && key.ends_with('+'); // "Ctrl+" on its own
    if key.is_empty() || dangling || matches!(key.as_str(), "CTRL" | "SHIFT" | "ALT" | "META") {
        return Some("Not a complete shortcut: hold Ctrl, Alt or Meta and press a key");
    }
    if terminal_claims(seq) {
        return Some(
            "Terminals need this key (Ctrl+letter, Tab, Enter, Backspace, Esc): try it with Shift, Alt or an F-key",
        );
    }
    // Window shortcuts come before the focused terminal or list: a bare key (or Shift+key) would
    // stop typing there. F-keys, mouse gestures and the table's own keys (Shift+Ins) may.
    let plain = mods & (CTRL | ALT | META) == 0;
    if plain && !is_mouse(seq) && !function_key(&key) && !is_default_key(mods, &key) {
        return Some("Add Ctrl, Alt or Meta: on its own this key types into terminals and lists");
    }
    None
}

/// `F1`…`F35` (upper-cased, as [`parse_chord`] returns it).
fn function_key(key: &str) -> bool {
    key.strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=35).contains(&n))
}

/// A default key of an editable action.
fn is_default_key(mods: u8, key: &str) -> bool {
    ACTIONS
        .iter()
        .filter(|a| editable(a))
        .flat_map(|a| a.keys)
        .any(|k| parse_chord(k) == (mods, key.to_owned()))
}

/// What binding `seq` takes away from the rest of the window, `""` when nothing.
pub fn side_effect(seq: &str) -> &'static str {
    match mouse_gesture(seq).as_deref() {
        Some("WheelUp" | "WheelDown") => "Scrolling stops working everywhere in the window",
        Some("MiddleButton") => "Replaces middle-click paste and closing a tab with a middle click",
        _ => "",
    }
}

/// The `shortcuts:` section of `cfg`: entries for unknown or fixed actions and keys that
/// [`problem`] refuses are dropped (the file may be edited by hand).
pub fn bindings(cfg: &Value) -> Bindings {
    let mut out = Bindings::new();
    let Some(Value::Map(pairs)) = cfg.get("shortcuts") else {
        return out;
    };
    for (k, v) in pairs {
        let id = value_str(k);
        if !by_id(&id).is_some_and(editable) {
            continue;
        }
        let keys: Vec<String> = match v {
            Value::Seq(items) => items.iter().map(value_str).collect(),
            Value::Null => Vec::new(),
            other => vec![value_str(other)],
        };
        out.insert(
            id,
            keys.into_iter()
                .map(|k| k.trim().to_owned())
                .filter(|k| problem(k).is_none())
                .collect(),
        );
    }
    out
}

/// Stores `b` as `shortcuts:`, keeping only actions whose keys differ from the table's (none
/// left: no section). `false` when nothing changed.
pub fn set_bindings(cfg: &mut Value, b: &Bindings) -> bool {
    let changed: Vec<(Value, Value)> = ACTIONS
        .iter()
        .filter(|a| editable(a))
        .filter_map(|a| {
            let keys: Vec<String> = b
                .get(a.id)?
                .iter()
                .filter(|k| problem(k).is_none())
                .cloned()
                .collect();
            (keys != a.keys).then(|| {
                (
                    Value::Str(a.id.to_owned()),
                    Value::Seq(keys.into_iter().map(Value::Str).collect()),
                )
            })
        })
        .collect();
    let old = cfg.get("shortcuts").cloned();
    if changed.is_empty() {
        remove_key(cfg, "shortcuts");
    } else {
        set_key(cfg, "shortcuts", Value::Map(changed));
    }
    old.as_ref() != cfg.get("shortcuts")
}

/// [`conflicts`] with the keys of `b`.
pub fn binding_conflicts(b: &Bindings) -> Vec<Conflict> {
    conflicts_of(ACTIONS.iter().map(|a| (a, keys_of(a, b))))
}

const CTRL: u8 = 1;
const SHIFT: u8 = 2;
const ALT: u8 = 4;
const META: u8 = 8;

/// Split a single-chord sequence into modifier bits and the upper-cased key name.
fn parse_chord(seq: &str) -> (u8, String) {
    let mut mods = 0;
    let mut rest = seq;
    loop {
        let bit = [
            ("Ctrl+", CTRL),
            ("Shift+", SHIFT),
            ("Alt+", ALT),
            ("Meta+", META),
        ]
        .into_iter()
        .find(|(p, _)| rest.len() > p.len() && rest.starts_with(p));
        match bit {
            Some((p, b)) => {
                mods |= b;
                rest = &rest[p.len()..];
            }
            None => return (mods, rest.to_uppercase()),
        }
    }
}

/// Would the terminal consume this key sequence before application shortcuts see it?
///
/// True for Ctrl+letter, Ctrl+Space and Ctrl+`@ [ \ ] ^ _` (Shift allowed only with the symbols,
/// which need it on most layouts), and for the bare C0 keys Tab, Return, Enter, Backspace, Esc.
/// Everything else (Ctrl+Shift+letter, Ctrl+Tab, Alt+digit, F-keys, …) belongs to the application.
pub fn terminal_claims(seq: &str) -> bool {
    let (mods, key) = parse_chord(seq);
    let mut chars = key.chars();
    let single = match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    };
    if mods == 0 {
        return matches!(
            key.as_str(),
            "TAB" | "RETURN" | "ENTER" | "BACKSPACE" | "ESC"
        );
    }
    if mods & (ALT | META) != 0 || mods & CTRL == 0 {
        return false;
    }
    match single {
        Some(c) if c.is_ascii_alphabetic() => mods == CTRL,
        Some(' ') => mods == CTRL,
        _ if key == "SPACE" => mods == CTRL,
        Some('@' | '[' | '\\' | ']' | '^' | '_') => true,
        _ => false,
    }
}

/// Two contexts can be active for the same key press.
fn overlap(a: Context, b: Context) -> bool {
    use Context::{
        DetachedWindow as D, DisplayOnly as O, HostList as H, Terminal as T, Window as W,
    };
    matches!(
        (a, b),
        (W, W)
            | (W, H)
            | (H, W)
            | (H, H)
            | (W, T)
            | (T, W)
            | (T, T)
            | (T, O)
            | (O, T)
            | (O, O)
            | (D, D)
    )
}

/// A key bound twice in contexts that can be active together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// Normalised (`Ctrl+SHIFT+T`-like modifiers + upper-cased key), for messages.
    pub key: String,
    pub first: &'static str,
    pub second: &'static str,
    /// The key as each action writes it.
    pub first_key: String,
    pub second_key: String,
}

/// Duplicate keys within overlapping contexts (a key repeated inside one action counts too).
pub fn conflicts() -> Vec<Conflict> {
    conflicts_in(ACTIONS)
}

/// [`conflicts`] for any table.
pub fn conflicts_in(table: &[Action]) -> Vec<Conflict> {
    conflicts_of(
        table
            .iter()
            .map(|a| (a, a.keys.iter().map(|k| (*k).to_owned()).collect())),
    )
}

fn conflicts_of<'a>(items: impl Iterator<Item = (&'a Action, Vec<String>)>) -> Vec<Conflict> {
    let bound: Vec<(&Action, String, (u8, String))> = items
        .flat_map(|(a, keys)| {
            keys.into_iter()
                .map(move |k| (a, k.clone(), parse_chord(&k)))
        })
        .collect();
    let mut out = Vec::new();
    for (i, (a, ra, ka)) in bound.iter().enumerate() {
        let mouse = is_mouse(ra);
        for (b, rb, kb) in &bound[i + 1..] {
            // A detached window's input filter fires both its own and the terminal commands.
            let both = overlap(a.context, b.context)
                || (mouse
                    && matches!(
                        (a.context, b.context),
                        (Context::DetachedWindow, Context::DisplayOnly)
                            | (Context::DisplayOnly, Context::DetachedWindow)
                    ));
            if ka == kb && both {
                out.push(Conflict {
                    key: format!("{}{}", mods_text(ka.0), ka.1),
                    first: a.id,
                    second: b.id,
                    first_key: ra.clone(),
                    second_key: rb.clone(),
                });
            }
        }
    }
    out
}

fn mods_text(mods: u8) -> String {
    [
        (CTRL, "Ctrl+"),
        (SHIFT, "Shift+"),
        (ALT, "Alt+"),
        (META, "Meta+"),
    ]
    .into_iter()
    .filter(|(b, _)| mods & b != 0)
    .map(|(_, t)| t)
    .collect()
}
