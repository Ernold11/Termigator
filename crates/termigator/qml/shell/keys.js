.pragma library

// Shortcut names in UI text as macOS writes them: Qt's Ctrl is the Command key there (⌘), Alt is
// Option (⌥), Meta the Control key (⌃); "Ctrl+Shift+T" becomes "⌘⇧T". Unchanged elsewhere.
function text(s) {
    if (!s)
        return s;
    // Mouse gestures (core actions::MOUSE_GESTURES).
    s = s.replace(/\bWheelUp\b/g, "Wheel Up")
        .replace(/\bWheelDown\b/g, "Wheel Down")
        .replace(/\bMiddleButton\b/g, "Middle Button")
        .replace(/\bBackButton\b/g, "Mouse 4 (Back)")
        .replace(/\bForwardButton\b/g, "Mouse 5 (Forward)");
    if (Qt.platform.os !== "osx")
        return s;
    return s.replace(/\bCtrl\+(?=[a-z])/g, "⌘-") // Ctrl+right-click → ⌘-right-click
        .replace(/\bCtrl\+/g, "⌘")
        .replace(/\bAlt\+/g, "⌥")
        .replace(/\bShift\+/g, "⇧")
        .replace(/\bMeta\+/g, "⌃");
}
