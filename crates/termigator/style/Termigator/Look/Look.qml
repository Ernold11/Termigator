pragma Singleton

import QtQuick

// The colours and the shape of the "Termigator" look, read by its controls (Termigator.Style) and by
// the parts of the window that change with it. Everything comes from the application palette
// (applyFixedLook in shell_native.cpp), so a theme chosen in Preferences applies at once.
QtObject {
    id: look

    // Set by ShellWindow: this process runs with the Termigator style; without it the window keeps
    // the Breeze look and nothing but `styled` is read.
    property bool styled: false
    // Set by ShellWindow: the theme has the shape of Windows 11's controls.
    property bool windows: false
    // Set by ShellWindow: the theme sets its bars apart from the window.
    property bool liftedBar: false

    // Set by ShellWindow, in every style: the factor of an animation's length, 0 = no animations.
    property real motion: 0
    // The length of an animation designed for `n` ms. Use it with `enabled: Look.motion > 0`, so that
    // without animations a change is there at once, not in the next frame.
    function ms(n) {
        return Math.round(n * motion);
    }

    readonly property SystemPalette active: SystemPalette {}
    readonly property bool dark: active.window.hslLightness < 0.5

    // The window and the bars, a list or a field on it, and a button.
    readonly property color side: active.window
    // The menu and tool bar; the title bar's colour comes from theme.rs (`bar`), keep them the same.
    readonly property color bar: liftedBar ? Qt.tint(side, Qt.alpha(text, dark ? 0.042 : 0.083)) : side
    readonly property color field: active.base
    readonly property color raised: active.button
    readonly property color popup: dark ? Qt.lighter(active.window, windows ? 1.32 : 1.25) : windows ? "#F9F9F9" : "#FFFFFF"

    readonly property color text: active.windowText
    readonly property color muted: Qt.alpha(text, dark ? (windows ? 0.77 : 0.66) : 0.82)
    // The name over a group of rows.
    readonly property color heading: Qt.alpha(text, dark ? 0.66 : 0.92)
    readonly property color line: Qt.alpha(text, dark ? 0.12 : windows ? 0.2 : 0.26)
    readonly property color hover: Qt.alpha(text, dark ? 0.08 : 0.1)
    // Every other row of a table.
    readonly property color stripe: Qt.alpha(text, dark ? 0.055 : 0.06)
    readonly property color press: Qt.alpha(text, 0.14)
    // The frame that alone shows where a field or a box is: 3:1 on the window.
    readonly property color frame: Qt.alpha(text, dark ? 0.45 : 0.66)
    // Buttons and lists: outlined like the fields beside them; Windows 11 has them raised.
    readonly property color box: windows ? raised : field
    readonly property color boxLine: windows ? line : frame

    // The accent and what is written on it: shell_native.cpp picks black or white.
    readonly property color accent: active.highlight
    readonly property color accentText: active.highlightedText

    // The contrast margin keeps the accent readable over stripes and hover.
    function readableAccent(accent, background) {
        const luminance = c => {
            const lin = v => v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
            return 0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b);
        };
        const bg = luminance(background);
        const dark = bg < 0.18;
        let out = dark && accent.hsvValue < 0.2 ? Qt.hsva(accent.hsvHue, accent.hsvSaturation, 0.2, 1) : accent;
        for (let i = 0; i < 24; ++i) {
            const l = luminance(out);
            if ((Math.max(l, bg) + 0.05) / (Math.min(l, bg) + 0.05) >= 5)
                break;
            out = dark ? Qt.lighter(out, 1.12) : Qt.darker(out, 1.12);
        }
        return out;
    }

    // What is chosen is tinted; the full accent is for a button that does something. One chosen
    // thing (a tab, a host) has a frame in the tint's colour too.
    // The background of a notice in `ink` (a warning's or an error's text colour). Kirigami's own
    // neutral / negativeBackgroundColor are full orange and red on Windows, unreadable under text.
    function notice(ink) {
        return Qt.tint(active.window, Qt.alpha(ink, 0.16));
    }

    function tint(tone, strength) {
        return Qt.tint(dark ? side : field, Qt.alpha(tone, strength));
    }
    readonly property color selected: tint(accent, 0.26)
    readonly property color selectedText: text
    // A softer accent tint for secondary highlights.
    readonly property color selectedSoft: tint(accent, 0.2)
    // The track of the sidebar switch.
    readonly property color tabTrack: Qt.darker(side, dark ? 1.15 : 1.08)

    // Thin letters look ragged on a dark field at the usual size.
    readonly property int weight: windows ? Font.Normal : Font.Medium
    // A field's hint: how much of the text's colour.
    readonly property real hintAlpha: !styled ? 0.65 : dark ? 0.76 : 0.82

    readonly property int radius: windows ? 4 : 6
    readonly property int controlHeight: windows ? 32 : 34

    // An icon of ours (style/icons) for the text's colour: no style but ours tints them, and whether
    // an icon theme does depends on the desktop.
    function ownIcon(name) {
        return dark ? name + "-light" : name;
    }
}
