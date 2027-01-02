//! Distro badges and logos, row icon names and context-menu icons.

use super::*;

/// Distro styles: (id, badge colour, glyph, name).
const DISTRO_STYLE: [(&str, &str, &str, &str); 27] = [
    ("ubuntu", "#E95420", "U", "Ubuntu"),
    ("debian", "#A81D33", "D", "Debian"),
    ("fedora", "#3C6EB4", "f", "Fedora"),
    ("arch", "#1793D1", "A", "Arch Linux"),
    ("centos", "#9CCD2A", "C", "CentOS"),
    ("rocky", "#10B981", "R", "Rocky Linux"),
    ("almalinux", "#1A6CB5", "A", "AlmaLinux"),
    ("rhel", "#EE0000", "R", "Red Hat"),
    ("opensuse", "#73BA25", "S", "openSUSE"),
    ("alpine", "#0D597F", "A", "Alpine"),
    ("mint", "#86BE43", "M", "Linux Mint"),
    ("raspbian", "#C51A4A", "R", "Raspberry Pi OS"),
    ("manjaro", "#35BF5C", "M", "Manjaro"),
    ("kali", "#2776B6", "K", "Kali Linux"),
    ("gentoo", "#54487A", "G", "Gentoo"),
    ("void", "#478061", "V", "Void Linux"),
    ("pop", "#48B9C7", "P", "Pop!_OS"),
    ("amazon", "#FF9900", "A", "Amazon Linux"),
    ("oracle", "#C74634", "O", "Oracle Linux"),
    ("neon", "#3DC08D", "N", "KDE neon"),
    ("zorin", "#15A6F0", "Z", "Zorin OS"),
    ("proxmox", "#E57000", "P", "Proxmox VE"),
    ("endeavouros", "#7F7FFF", "E", "EndeavourOS"),
    ("cachyos", "#00AA88", "C", "CachyOS"),
    ("garuda", "#8839EF", "G", "Garuda Linux"),
    ("nixos", "#5277C3", "N", "NixOS"),
    ("freebsd", "#AB2B28", "F", "FreeBSD"),
];

/// `(colour, glyph)` of a distro badge; unknown ids get grey and their initial.
pub fn distro_badge(id: &str) -> (String, String) {
    match DISTRO_STYLE.iter().find(|s| s.0 == id) {
        Some(s) => (s.1.to_owned(), s.2.to_owned()),
        None => (
            "#6E7681".to_owned(),
            id.chars()
                .next()
                .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect()),
        ),
    }
}

/// Display label of a distro id.
pub fn distro_label(id: &str) -> String {
    match DISTRO_STYLE.iter().find(|s| s.0 == id) {
        Some(s) => s.3.to_owned(),
        None if id.is_empty() => "Linux".to_owned(),
        None => id.to_owned(),
    }
}

/// The distro logos (white on the badge), embedded so an installed binary needs no source tree.
/// A known distro without one here (no logo under a free licence) gets [`GENERIC_LOGO`].
pub(super) const DISTRO_LOGOS: &[(&str, &str)] = &[
    (
        "almalinux",
        include_str!("../../../../assets/distros/almalinux.svg"),
    ),
    (
        "alpine",
        include_str!("../../../../assets/distros/alpine.svg"),
    ),
    ("arch", include_str!("../../../../assets/distros/arch.svg")),
    (
        "cachyos",
        include_str!("../../../../assets/distros/cachyos.svg"),
    ),
    (
        "centos",
        include_str!("../../../../assets/distros/centos.svg"),
    ),
    (
        "debian",
        include_str!("../../../../assets/distros/debian.svg"),
    ),
    (
        "endeavouros",
        include_str!("../../../../assets/distros/endeavouros.svg"),
    ),
    (
        "fedora",
        include_str!("../../../../assets/distros/fedora.svg"),
    ),
    (
        "freebsd",
        include_str!("../../../../assets/distros/freebsd.svg"),
    ),
    (
        "gentoo",
        include_str!("../../../../assets/distros/gentoo.svg"),
    ),
    ("kali", include_str!("../../../../assets/distros/kali.svg")),
    (
        "manjaro",
        include_str!("../../../../assets/distros/manjaro.svg"),
    ),
    ("mint", include_str!("../../../../assets/distros/mint.svg")),
    ("neon", include_str!("../../../../assets/distros/neon.svg")),
    (
        "nixos",
        include_str!("../../../../assets/distros/nixos.svg"),
    ),
    (
        "opensuse",
        include_str!("../../../../assets/distros/opensuse.svg"),
    ),
    ("pop", include_str!("../../../../assets/distros/pop.svg")),
    (
        "proxmox",
        include_str!("../../../../assets/distros/proxmox.svg"),
    ),
    (
        "raspbian",
        include_str!("../../../../assets/distros/raspbian.svg"),
    ),
    ("rhel", include_str!("../../../../assets/distros/rhel.svg")),
    (
        "rocky",
        include_str!("../../../../assets/distros/rocky.svg"),
    ),
    (
        "ubuntu",
        include_str!("../../../../assets/distros/ubuntu.svg"),
    ),
    ("void", include_str!("../../../../assets/distros/void.svg")),
    (
        "zorin",
        include_str!("../../../../assets/distros/zorin.svg"),
    ),
];

/// Tux: the logo of a known distro that has none of its own in [`DISTRO_LOGOS`].
pub(super) const GENERIC_LOGO: (&str, &str) = (
    "linux",
    include_str!("../../../../assets/distros/linux.svg"),
);

/// The bundled logo of a distro (drawn white on its badge) as a local file, or "" for an
/// unknown one. Qt shows it as a `file:` URL, so the adapter turns the path into one; the
/// embedded SVG is written once to `$XDG_CACHE_HOME/termigator/distros/<logo>.svg`.
/// Remembered for the run: the host list asks for every row it builds (each key of a search),
/// and reading the file each time cost ~60 ms a key with 1800 hosts on Windows.
pub(super) fn distro_logo_path(id: &str) -> String {
    use std::collections::HashMap;
    use std::sync::{Mutex, PoisonError};
    static DONE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
    let mut done = DONE.lock().unwrap_or_else(PoisonError::into_inner);
    let done = done.get_or_insert_with(HashMap::new);
    if let Some(path) = done.get(id) {
        return path.clone();
    }
    let path = write_distro_logo(id);
    // A failed write ("") is tried again next time.
    // shortcut: a logo deleted while running (cache cleaner) stays missing until restart; check
    // the file's existence here if that ever shows up.
    if !path.is_empty() {
        done.insert(id.to_owned(), path.clone());
    }
    path
}

fn write_distro_logo(id: &str) -> String {
    let logo = DISTRO_LOGOS
        .iter()
        .find(|(name, _)| *name == id)
        .or_else(|| {
            DISTRO_STYLE
                .iter()
                .any(|s| s.0 == id)
                .then_some(&GENERIC_LOGO)
        });
    let Some((id, svg)) = logo else {
        return String::new();
    };
    let base = crate::platform::cache_home().unwrap_or_else(std::env::temp_dir);
    let dir = base.join("termigator").join("distros");
    let file = dir.join(format!("{id}.svg"));
    // The bundled monochrome paths inherit their fill from the root. Give the cached artwork
    // its actual badge colour so loading it as an image does not depend on the icon theme.
    let svg = svg.replacen("<svg ", "<svg fill=\"#ffffff\" ", 1);
    let current = std::fs::read_to_string(&file).is_ok_and(|t| t == svg);
    if !current && (std::fs::create_dir_all(&dir).is_err() || std::fs::write(&file, svg).is_err()) {
        return String::new();
    }
    file.to_string_lossy().into_owned()
}

pub(super) fn icon_name(icon: &Icon) -> String {
    match icon {
        Icon::Group => "folder",
        Icon::Recent => "document-open-recent",
        Icon::Connection => "network-server",
        Icon::ConnectionError => "dialog-warning",
        Icon::Remote => "preferences-desktop-remote-desktop",
        Icon::Serial => "network-modem",
        Icon::Favorite => "utilities-terminal",
        Icon::Distro(_) => "",
        Icon::Custom(name) => name,
    }
    .to_owned()
}

/// Theme icons of context-menu entries by text prefix. Entries of one menu need pictures that
/// differ, not only names: in Breeze `edit-rename` is `document-edit` and `edit-duplicate` is
/// `edit-copy`.
const MENU_ICONS: &[(&str, &str)] = &[
    ("Connect", "media-playback-start"),
    ("Connect side by side", "view-split-left-right"),
    ("Test connection", "network-connect"),
    ("Copy", "edit-copy"),
    ("Copy SSH command", "utilities-terminal"),
    ("Copy RDP command", "utilities-terminal"),
    ("Copy VNC command", "utilities-terminal"),
    ("Copy Telnet command", "utilities-terminal"),
    ("Copy serial command", "utilities-terminal"),
    ("Copy address", "edit-link"),
    ("Cut", "edit-cut"),
    ("Paste", "edit-paste"),
    ("Open files", "folder-remote"),
    ("Open in Commander", "document-swap"),
    ("Upload", "cloud-upload|go-up"),
    ("Download", "download|go-down"),
    ("Transfer", "folder-sync|document-send"),
    ("Edit", "document-edit"),
    ("Duplicate entry", "window-duplicate|edit-duplicate"),
    ("Duplicate tab", "tab-duplicate"),
    ("Move to", "go-jump"),
    ("Move up", "go-up"),
    ("Move down", "go-down"),
    ("Move", "go-jump"),
    ("Delete", "edit-delete"),
    ("Remove", "edit-delete"),
    ("Rename", "edit-select-text|edit-rename"),
    ("Add SSH", "utilities-terminal"),
    ("SSH connection", "utilities-terminal"),
    ("Add RDP", "krdc|computer"),
    ("RDP connection", "krdc|computer"),
    ("Add VNC", "krfb|video-display"),
    ("VNC connection", "krfb|video-display"),
    ("Add Telnet", "network-wired"),
    ("Telnet connection", "network-wired"),
    ("Add serial", "network-modem"),
    ("Serial connection", "network-modem"),
    ("Add favorite", "bookmark-new"),
    ("Favorite command", "bookmark-new"),
    ("New folder", "folder-new"),
    ("New subfolder", "folder-new"),
    ("Folder", "folder-new"),
    ("Collapse", "collapse-all"),
    ("Expand", "expand-all"),
    ("Organize", "view-list-tree|view-sort"),
    ("Import", "document-import"),
    ("Reconnect", "view-refresh"),
    ("Refresh containers", "view-refresh"),
    ("Log output", "document-save"),
    ("Stop session log", "process-stop"),
    ("Split right", "view-split-left-right"),
    ("Split down", "view-split-top-bottom"),
    ("Close pane", "view-close"),
    ("Close tab", "tab-close"),
    ("Label", "tag"),
    ("Sort", "view-sort"),
    ("Set icon", "preferences-desktop-icons"),
    ("Local shell", "utilities-terminal"),
    ("Exclude from MultiExec", "system-run"),
    ("Start", "media-playback-start"),
    ("Stop", "media-playback-stop"),
    ("Detach", "window-new"),
    ("Attach", "window-restore|go-previous"),
    ("Record", "media-record"),
    ("Stop recording", "media-playback-stop"),
    ("Add", "list-add"),
    ("Network tools", "network-wired"),
    ("Ping", "network-wired"),
    ("Trace route", "network-workgroup|network-wired"),
    ("DNS lookup", "edit-find"),
    ("Check port", "network-connect"),
    ("Scan common ports", "security-high|network-wired"),
];

/// The icon names (`a|b`) for a menu text: the longest matching prefix, mnemonics ignored.
pub fn menu_icon(text: &str) -> Option<&'static str> {
    let plain = text.replace('&', "");
    MENU_ICONS
        .iter()
        .filter(|(prefix, _)| plain.starts_with(prefix))
        .max_by_key(|(prefix, _)| prefix.len())
        .map(|(_, icon)| *icon)
}
