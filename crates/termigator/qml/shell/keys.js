.pragma library

// Shortcut names in UI text as macOS writes them: Qt's Ctrl is the Command key there (⌘), Alt is
// Option (⌥), Meta the Control key (⌃); "Ctrl+Shift+T" becomes "⌘⇧T". Unchanged elsewhere.
function text(s) {
    if (Qt.platform.os !== "osx" || !s)
        return s;
    return s.replace(/\bCtrl\+(?=[a-z])/g, "⌘-") // Ctrl+right-click → ⌘-right-click
        .replace(/\bCtrl\+/g, "⌘")
        .replace(/\bAlt\+/g, "⌥")
        .replace(/\bShift\+/g, "⇧")
        .replace(/\bMeta\+/g, "⌃");
}
