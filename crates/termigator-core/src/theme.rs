//! The themes of the "Termigator" look (`window.theme`): the colours of the window, the terminal
//! scheme that goes with them and the colour scheme text (KDE's `.colors` format) the GUI loads.
//!
//! A theme with a dark and a light half follows `window.ui_theme`; one without a light half is
//! always dark. The terminal is dark in every theme. The accent is the user's, else the theme's
//! own, else the desktop's, moved just far enough to be read on this theme ([`accent_for`]).

use crate::config::doc::Value;
use crate::config::model::{section, strip_space, truthy, value_str};

pub type Rgb = [u8; 3];

/// `window.theme`: the id of the chosen theme.
pub const THEME_KEY: &str = "theme";

/// One half of a theme.
#[derive(Debug)]
pub struct Colors {
    /// The window, the bars and the lists.
    pub window: Rgb,
    /// Fields and what lies in the middle of the window.
    pub field: Rgb,
    /// Buttons.
    pub raised: Rgb,
    /// Between the window and a button: tooltips, alternate rows.
    pub soft: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub negative: Rgb,
    pub neutral: Rgb,
    pub link: Rgb,
    pub positive: Rgb,
    /// The palette's own accent; `None` takes the desktop's.
    pub accent: Option<Rgb>,
}

#[derive(Debug)]
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: Colors,
    pub light: Option<Colors>,
    /// The built-in terminal colour scheme, used while the user chose none.
    pub terminal: &'static str,
    /// Controls in the shape of Windows 11's.
    pub windows: bool,
}

const fn rgb(hex: u32) -> Rgb {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
}

/// `[window, field, raised, soft, text, muted, negative, neutral, link, positive]`.
const fn colors(c: [u32; 10], accent: Option<Rgb>) -> Colors {
    Colors {
        window: rgb(c[0]),
        field: rgb(c[1]),
        raised: rgb(c[2]),
        soft: rgb(c[3]),
        text: rgb(c[4]),
        muted: rgb(c[5]),
        negative: rgb(c[6]),
        neutral: rgb(c[7]),
        link: rgb(c[8]),
        positive: rgb(c[9]),
        accent,
    }
}

const LIGHT: [u32; 10] = [
    0xe9e9eb, 0xffffff, 0xd0d0d4, 0xdedee1, 0x111112, 0x4a4a50, 0xb3261e, 0x7a4a00, 0x0b5cad,
    0x1b6b2a,
];

/// In the order Preferences lists them; the first is the default. The colours of the named palettes
/// are theirs (LICENSES/README.md), the light halves with darker text than the originals.
pub static THEMES: [Theme; 12] = [
    Theme {
        id: "termigator",
        name: "Termigator",
        dark: colors(
            [
                0x1a1e1d, 0x0d100f, 0x2b3230, 0x232927, 0xf1f5f2, 0xa7b1ac, 0xff7a74, 0xffb454,
                0x7db8ff, 0x5ce08a,
            ],
            Some(rgb(0x0a7f35)),
        ),
        light: Some(colors(
            [
                0xe9edea, 0xffffff, 0xfbfcfb, 0xdde3df, 0x141a17, 0x4a544f, 0xb3261e, 0x7a4a00,
                0x0b5cad, 0x1b6b2a,
            ],
            Some(rgb(0x0a7f35)),
        )),
        terminal: "Termigator",
        windows: false,
    },
    // Termigator without the green in its grays.
    Theme {
        id: "neutral",
        name: "Neutral",
        dark: colors(
            [
                0x1c1c1c, 0x0f0f0f, 0x2e2e2e, 0x252525, 0xf3f3f3, 0xadadad, 0xff7a74, 0xffb454,
                0x7db8ff, 0x5ce08a,
            ],
            Some(rgb(0x0a7f35)),
        ),
        light: Some(colors(
            [
                0xececec, 0xffffff, 0xfcfcfc, 0xe0e0e0, 0x181818, 0x505050, 0xb3261e, 0x7a4a00,
                0x0b5cad, 0x1b6b2a,
            ],
            Some(rgb(0x0a7f35)),
        )),
        terminal: "TermigatorBlack",
        windows: false,
    },
    Theme {
        id: "breeze",
        name: "Breeze",
        dark: colors(
            [
                0x202326, 0x141618, 0x292c30, 0x292c30, 0xfcfcfc, 0xa1a9b1, 0xe0606d, 0xf67400,
                0x1d99f3, 0x27ae60,
            ],
            None,
        ),
        light: Some(colors(
            [
                0xeff0f1, 0xffffff, 0xfcfcfc, 0xe3e5e7, 0x232629, 0x636e79, 0xc03c49, 0xaf5200,
                0x2472a5, 0x1c7c44,
            ],
            None,
        )),
        terminal: "Breeze",
        windows: false,
    },
    Theme {
        id: "black",
        name: "Black",
        dark: colors(
            [
                0x0e0e0f, 0x000000, 0x2a2a2d, 0x19191b, 0xf4f4f5, 0xa9a9af, 0xff7a74, 0xffb454,
                0x8cbfff, 0x5ce08a,
            ],
            None,
        ),
        light: Some(colors(LIGHT, None)),
        terminal: "TermigatorBlack",
        windows: false,
    },
    Theme {
        id: "navy",
        name: "Navy",
        dark: colors(
            [
                0x141824, 0x090c13, 0x2c3448, 0x1c2231, 0xf2f5fa, 0xa6b0c2, 0xff7a74, 0xffb454,
                0x7db8ff, 0x5ce08a,
            ],
            None,
        ),
        light: Some(colors(LIGHT, None)),
        terminal: "TermigatorNavy",
        windows: false,
    },
    Theme {
        id: "windows-11",
        name: "Windows 11",
        dark: colors(
            [
                0x202020, 0x2c2c2c, 0x373737, 0x282828, 0xffffff, 0xcccccc, 0xff99a4, 0xfce100,
                0x4cc2ff, 0x6ccb5f,
            ],
            None,
        ),
        light: Some(colors(
            [
                0xeaeaea, 0xffffff, 0xfdfdfd, 0xdedede, 0x1a1a1a, 0x505050, 0xb8291a, 0x8a5200,
                0x0061b4, 0x0f6b0f,
            ],
            None,
        )),
        terminal: "Campbell",
        windows: true,
    },
    Theme {
        id: "catppuccin",
        name: "Catppuccin (Mocha / Latte)",
        dark: colors(
            [
                0x181825, 0x1e1e2e, 0x45475a, 0x313244, 0xcdd6f4, 0xa6adc8, 0xf38ba8, 0xf9e2af,
                0x89b4fa, 0xa6e3a1,
            ],
            Some(rgb(0xcba6f7)),
        ),
        light: Some(colors(
            [
                0xdce0e8, 0xeff1f5, 0xbcc0cc, 0xccd0da, 0x2f3143, 0x494b5e, 0xaf0f2f, 0x7e4f10,
                0x164fc0, 0x29661c,
            ],
            Some(rgb(0x8839ef)),
        )),
        terminal: "CatppuccinMocha",
        windows: false,
    },
    Theme {
        id: "rose-pine",
        name: "Rosé Pine (Main / Dawn)",
        dark: colors(
            [
                0x1f1d2e, 0x191724, 0x403d52, 0x26233a, 0xe0def4, 0x908caa, 0xeb6f92, 0xf6c177,
                0x9ccfd8, 0x95b1ac,
            ],
            Some(rgb(0xebbcba)),
        ),
        light: Some(colors(
            [
                0xf2e9e1, 0xfffaf3, 0xdfdad9, 0xf4ede8, 0x44405e, 0x5c5970, 0x9b5469, 0x8c5e21,
                0x286983, 0x526d68,
            ],
            Some(rgb(0x286983)),
        )),
        terminal: "RosePine",
        windows: false,
    },
    Theme {
        id: "tokyo-night",
        name: "Tokyo Night",
        dark: colors(
            [
                0x16161e, 0x1a1b26, 0x3b4261, 0x292e42, 0xc0caf5, 0xa9b1d6, 0xf7768e, 0xe0af68,
                0x7aa2f7, 0x9ece6a,
            ],
            Some(rgb(0x7aa2f7)),
        ),
        light: None,
        terminal: "TokyoNight",
        windows: false,
    },
    Theme {
        id: "kanagawa",
        name: "Kanagawa",
        dark: colors(
            [
                0x16161d, 0x1f1f28, 0x363646, 0x2a2a37, 0xdcd7ba, 0xc8c093, 0xe56e7b, 0xff9e3b,
                0x7fb4ca, 0x98bb6c,
            ],
            Some(rgb(0x7e9cd8)),
        ),
        light: None,
        terminal: "Kanagawa",
        windows: false,
    },
    Theme {
        id: "gruvbox",
        name: "Gruvbox",
        dark: colors(
            [
                0x1d2021, 0x282828, 0x504945, 0x3c3836, 0xebdbb2, 0xaea18e, 0xfb7b6c, 0xfabd2f,
                0x88a99c, 0xb8bb26,
            ],
            Some(rgb(0xfe8019)),
        ),
        light: None,
        terminal: "GruvboxDark",
        windows: false,
    },
    Theme {
        id: "vesper",
        name: "Vesper",
        dark: colors(
            [
                0x161616, 0x101010, 0x282828, 0x1c1c1c, 0xffffff, 0xa0a0a0, 0xff8080, 0xffc799,
                0x99ffe4, 0x99ffe4,
            ],
            Some(rgb(0xffc799)),
        ),
        light: None,
        terminal: "Vesper",
        windows: false,
    },
];

/// The theme named `id`, else the default one.
pub fn find(id: &str) -> &'static Theme {
    let id = strip_space(id);
    THEMES
        .iter()
        .find(|t| t.id.eq_ignore_ascii_case(id))
        .unwrap_or(&THEMES[0])
}

/// `window.theme` of `cfg`.
pub fn configured(cfg: &Value) -> &'static Theme {
    let id = section(cfg, "window")
        .get(THEME_KEY)
        .filter(|v| truthy(v))
        .map(value_str)
        .unwrap_or_default();
    find(&id)
}

/// `"#rrggbb"` as a colour.
pub fn parse_rgb(text: &str) -> Option<Rgb> {
    let hex = text.strip_prefix('#').filter(|h| h.len() == 6)?;
    u32::from_str_radix(hex, 16).ok().map(rgb)
}

impl Theme {
    /// The half shown when a dark window is wanted or not, and whether it is the dark one.
    pub fn half(&self, dark: bool) -> (bool, &Colors) {
        match &self.light {
            Some(light) if !dark => (false, light),
            _ => (true, &self.dark),
        }
    }

    /// A selection is the accent mixed with the field, as Plasma draws it.
    pub fn plasma(&self) -> bool {
        self.id == "breeze"
    }

    /// The title and tool bar stand out from the window.
    pub fn lifted_bar(&self) -> bool {
        self.plasma() || matches!(self.id, "termigator" | "neutral")
    }
}

/// Relative luminance (WCAG 2).
fn luminance(c: Rgb) -> f64 {
    let part = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * part(c[0]) + 0.7152 * part(c[1]) + 0.0722 * part(c[2])
}

/// The contrast ratio of two colours, 1 to 21 (WCAG 2).
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    a.max(b) / a.min(b)
}

const WHITE: Rgb = [255, 255, 255];
const INK: Rgb = rgb(0x0b1016);

/// What is written on `fill`: white or near-black, whichever reads better.
pub fn ink_on(fill: Rgb) -> Rgb {
    if contrast(fill, INK) > contrast(fill, WHITE) {
        INK
    } else {
        WHITE
    }
}

fn mix(from: Rgb, to: Rgb, part: f64) -> Rgb {
    std::array::from_fn(|i| {
        (f64::from(from[i]) + (f64::from(to[i]) - f64::from(from[i])) * part).round() as u8
    })
}

/// `accent` as this half shows it: darker until white text on it reads (4.5:1), with `vivid` with
/// more colour, so that it does not turn grey, then lighter if a dark window would hide it (3:1). In a dark window a
/// pale one (yellow, peach) stays and takes dark text: darker, it would be brown.
fn accent_for(accent: Rgb, dark: bool, window: Rgb, vivid: bool) -> Rgb {
    let steps = (0..=100).map(|n| f64::from(n) / 100.0);
    let white = contrast(accent, WHITE);
    if dark && white < 1.8 {
        return accent;
    }
    let mut fill = accent;
    if white < 4.5 {
        // Away from grey: each channel 30 % farther below the brightest one.
        let top = f64::from(accent.into_iter().max().unwrap_or(0));
        let more = if vivid { 1.3 } else { 1.0 };
        let base = accent.map(|v| (top - (top - f64::from(v)) * more).max(0.0).round() as u8);
        fill = steps
            .clone()
            .map(|part| mix(base, [0, 0, 0], part))
            .find(|c| contrast(*c, WHITE) >= 4.5)
            .unwrap_or([0, 0, 0]);
    }
    if !dark {
        return fill;
    }
    steps
        .map(|part| mix(fill, WHITE, part))
        .find(|c| contrast(*c, window) >= 3.0)
        .unwrap_or(WHITE)
}

/// A label's `color` as a filled tab of `theme` shows it, and what is written on it: made
/// readable as an accent is, but without its extra colour: close to the label's bar.
pub fn label_paint(theme: &Theme, dark: bool, color: Rgb) -> (Rgb, Rgb) {
    let (dark, c) = theme.half(dark);
    let fill = accent_for(color, dark, c.window, false);
    (fill, ink_on(fill))
}

/// The accent of `theme` in a `dark` window: `chosen` is the user's, `desktop` the system's, and
/// with `follow` the desktop's is the one chosen.
pub fn accent(
    theme: &Theme,
    dark: bool,
    chosen: Option<Rgb>,
    desktop: Option<Rgb>,
    follow: bool,
) -> Rgb {
    let (dark, c) = theme.half(dark);
    let from_desktop = desktop.is_some() && (follow || chosen.or(c.accent).is_none());
    let wanted = chosen
        .or(c.accent)
        .or(desktop)
        .unwrap_or(rgb(if theme.windows { 0x0078d4 } else { 0x3daee9 }));
    // As Plasma draws a selection: the accent at 70 % over the field. Breeze does that to any
    // accent, our other themes to the desktop's, which keeps its own strength there.
    let desktops = from_desktop && !theme.windows && !theme.plasma();
    if dark && (theme.plasma() || desktops) {
        return accent_for(mix(c.field, wanted, 0.7), dark, c.window, !desktops);
    }
    accent_for(wanted, dark, c.window, true)
}

/// The `.colors` text of `theme` for a `dark` window ([`accent`] for the other two).
pub fn scheme_text(
    theme: &Theme,
    dark: bool,
    chosen: Option<Rgb>,
    desktop: Option<Rgb>,
    follow: bool,
) -> String {
    let accent = accent(theme, dark, chosen, desktop, follow);
    let (_, c) = theme.half(dark);
    let ink = ink_on(accent);
    let text = |c: Rgb| format!("{},{},{}", c[0], c[1], c[2]);
    // The desktop's "inactive window" effect would grey the colours of every window behind another.
    let mut out = format!(
        "[ColorEffects:Inactive]\nEnable=false\n\n[General]\nColorScheme=Termigator-{0}\nName={0}\n\n[KDE]\ncontrast=4\n",
        theme.id
    );
    let mut group = |name: &str, normal: Rgb, alternate: Rgb, fore: [Rgb; 7]| {
        out.push_str(&format!("\n[Colors:{name}]\n"));
        let lines = [
            ("BackgroundAlternate", alternate),
            ("BackgroundNormal", normal),
            ("DecorationFocus", accent),
            ("DecorationHover", accent),
            ("ForegroundActive", fore[0]),
            ("ForegroundInactive", fore[1]),
            ("ForegroundLink", fore[2]),
            ("ForegroundNegative", fore[3]),
            ("ForegroundNeutral", fore[4]),
            ("ForegroundNormal", fore[5]),
            ("ForegroundPositive", fore[6]),
            ("ForegroundVisited", fore[2]),
        ];
        for (key, value) in lines {
            out.push_str(&format!("{key}={}\n", text(value)));
        }
    };
    let fore = [
        accent, c.muted, c.link, c.negative, c.neutral, c.text, c.positive,
    ];
    group("Window", c.window, c.soft, fore);
    // The title bar; Look.qml's `bar` is the same colour.
    let lift = if dark { 0.042 } else { 0.083 };
    let bar = if theme.lifted_bar() {
        mix(c.window, c.text, lift)
    } else {
        c.window
    };
    group("Header", bar, c.window, fore);
    group("Complementary", c.window, c.window, fore);
    group("View", c.field, c.window, fore);
    group("Button", c.raised, c.soft, fore);
    group("Tooltip", c.soft, c.raised, fore);
    group("Selection", accent, accent, [ink; 7]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn halves() -> impl Iterator<Item = (&'static Theme, bool, &'static Colors)> {
        THEMES.iter().flat_map(|t| {
            let dark = (t, true, &t.dark);
            std::iter::once(dark).chain(t.light.as_ref().map(|l| (t, false, l)))
        })
    }

    #[test]
    fn text_reads_on_every_surface_of_every_theme() {
        for (t, dark, c) in halves() {
            for back in [c.window, c.field, c.soft, c.raised] {
                let got = contrast(c.text, back);
                assert!(
                    got >= 4.5,
                    "{} dark={dark} text on {back:?}: {got:.2}",
                    t.id
                );
            }
            for fore in [c.muted, c.negative, c.neutral, c.link, c.positive] {
                for back in [c.window, c.field] {
                    let got = contrast(fore, back);
                    assert!(
                        got >= 4.5,
                        "{} dark={dark} {fore:?} on {back:?}: {got:.2}",
                        t.id
                    );
                }
            }
        }
    }

    /// Any accent the user or the desktop has: a chosen row stands out from the list (3:1) and
    /// its text reads (4.5:1).
    #[test]
    fn every_accent_reads_in_every_theme() {
        let level = [0u8, 51, 102, 153, 204, 255];
        for (t, dark, c) in halves() {
            for r in level {
                for g in level {
                    for b in level {
                        let plain = accent_for([r, g, b], dark, c.window, false);
                        assert!(
                            contrast(plain, ink_on(plain)) >= 4.5
                                && contrast(plain, c.window) >= 3.0,
                            "{} dark={dark} {:?} -> {plain:?}",
                            t.id,
                            [r, g, b]
                        );
                        let a = accent_for([r, g, b], dark, c.window, true);
                        let (ink, edge) = (contrast(a, ink_on(a)), contrast(a, c.window));
                        assert!(
                            ink >= 4.5 && edge >= 3.0,
                            "{} dark={dark} {:?} -> {a:?}: ink {ink:.2} edge {edge:.2}",
                            t.id,
                            [r, g, b]
                        );
                        // Black text only on a pale colour, never on a violet or a blue.
                        let pale = contrast([r, g, b], WHITE) < 1.8;
                        assert_eq!(ink_on(a) == WHITE, !(dark && pale), "{:?}", [r, g, b]);
                    }
                }
            }
        }
    }

    #[test]
    fn the_accent_is_the_users_then_the_themes_then_the_desktops() {
        let selection = |theme: &str, dark, chosen: Option<Rgb>, desktop: Option<Rgb>| {
            let follow = chosen.is_some() && chosen == desktop;
            let text = scheme_text(find(theme), dark, chosen, desktop, follow);
            let (_, part) = text.split_once("[Colors:Selection]\n").expect("selection");
            let line = part.lines().nth(1).expect("background").to_owned();
            line.replace("BackgroundNormal=", "")
        };
        let (mine, desktop) = (Some(rgb(0xff8800)), Some(rgb(0x00aaff)));
        assert_eq!(selection("gruvbox", true, mine, desktop), "201,79,0");
        assert_eq!(selection("gruvbox", true, None, desktop), "208,74,0");
        // No accent of its own: the desktop's, mixed as Plasma mixes it.
        assert_eq!(selection("black", true, None, desktop), "0,119,179");
        assert_eq!(selection("black", true, None, None), "7,125,186");
        // Plasma's own selection for this accent, #8658a1, but for the 3:1 against the window.
        let purple = Some(rgb(0xb875dc));
        assert_eq!(selection("breeze", true, None, purple), "136,91,162");
        // The desktop's, chosen in a dark theme of ours: as strong as Plasma draws it.
        assert_eq!(selection("termigator", true, purple, purple), "133,87,159");
        assert_eq!(selection("termigator", true, purple, None), "163,81,207"); // custom: unmixed
        // A theme without a light half stays dark.
        assert_eq!(selection("gruvbox", false, None, None), "208,74,0");
    }

    /// Breeze's title bar is Plasma's #292c30, give or take one; Termigator lifts its own the same
    /// way, the other themes have one colour.
    #[test]
    fn breeze_and_termigator_set_their_title_bar_apart() {
        let header = |theme: &str, dark| {
            let text = scheme_text(find(theme), dark, None, None, false);
            let (_, part) = text.split_once("[Colors:Header]\n").expect("header");
            let line = part.lines().nth(1).expect("background").to_owned();
            line.replace("BackgroundNormal=", "")
        };
        assert_eq!(header("breeze", true), "41,44,47");
        assert_eq!(header("breeze", false), "222,223,224");
        assert_eq!(header("black", true), "14,14,15");
        assert_eq!(header("termigator", true), "35,39,38");
    }

    #[test]
    fn a_label_colour_reads_on_every_tab() {
        for theme in &THEMES {
            for dark in [true, false] {
                for color in [0xda4453, 0xf67400, 0x27ae60, 0xffff00, 0x000000, 0xffffff] {
                    let (fill, ink) = label_paint(theme, dark, rgb(color));
                    assert!(contrast(fill, ink) >= 4.5, "{} {color:06x}", theme.id);
                }
            }
        }
    }

    #[test]
    fn the_default_accent_is_kept_and_takes_white_ink() {
        let t = find("termigator");
        let dark = accent(t, true, None, None, false);
        let light = accent(t, false, None, None, false);
        assert_eq!((dark, light), (rgb(0x0a7f35), rgb(0x0a7f35))); // the logo's dark green
        assert_eq!((ink_on(dark), ink_on(light)), (WHITE, WHITE));
    }

    #[test]
    fn an_unknown_theme_is_the_default_one() {
        assert_eq!(find("no such").id, "termigator");
        assert_eq!(find(" Tokyo-Night ").id, "tokyo-night");
        assert_eq!(parse_rgb("#3daee9"), Some([61, 174, 233]));
        assert_eq!(parse_rgb("3daee9"), None);
        assert_eq!(parse_rgb("#zzzzzz"), None);
    }
}
