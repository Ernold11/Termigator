//! How to install a missing program, said the way this platform says it.
//!
//! Messages are written with the Linux hint, which is what the golden fixtures hold; [`localized`]
//! swaps in the Homebrew one on macOS, so the fixtures stay one set for every platform (the
//! golden loader applies the same swap). sshpass has no entry: macOS always uses askpass.

/// `(Linux hint, macOS hint)`, each as it appears inside a message.
pub const MACOS_HINTS: [(&str, &str); 6] = [
    ("e.g. sudo apt install telnet", "brew install telnet"),
    ("sudo apt install picocom", "brew install picocom"),
    ("e.g. sudo pacman -S mosh", "brew install mosh"),
    ("package openssh-client", "brew install openssh"),
    ("e.g. sudo apt install freerdp3-x11", "brew install freerdp"),
    (
        "e.g. sudo apt install tigervnc-viewer",
        "brew install tiger-vnc",
    ),
];

/// `text` with this platform's install hints.
pub fn localized(text: &str) -> String {
    localized_for(cfg!(target_os = "macos"), text)
}

/// [`localized`] with the platform as an argument, so both are testable anywhere.
pub fn localized_for(macos: bool, text: &str) -> String {
    if !macos {
        return text.to_owned();
    }
    MACOS_HINTS
        .iter()
        .fold(text.to_owned(), |t, (linux, mac)| t.replace(linux, mac))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_gets_homebrew_and_linux_keeps_its_text() {
        let t = "telnet is not installed (e.g. sudo apt install telnet).";
        assert_eq!(localized_for(false, t), t);
        assert_eq!(
            localized_for(true, t),
            "telnet is not installed (brew install telnet)."
        );
        assert_eq!(localized_for(true, "no hint here"), "no hint here");
    }
}
