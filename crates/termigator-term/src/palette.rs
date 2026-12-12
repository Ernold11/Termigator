//! The colours a Konsole scheme sets on the engine: default foreground/background and the 16
//! ANSI slots.

use crate::engine::{Engine, Rgb};

/// A scheme's colours. The 256-colour cube keeps Ghostty's defaults because Konsole schemes only
/// define the first 16 slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub foreground: Rgb,
    pub background: Rgb,
    pub ansi: [Rgb; 16],
}

impl Palette {
    /// Ghostty's default 16 ANSI colours, the base for a scheme that leaves some slots out.
    #[must_use]
    pub fn default_ansi() -> [Rgb; 16] {
        let mut ansi = [Rgb::default(); 16];
        ansi.copy_from_slice(&Engine::default_palette()[..16]);
        ansi
    }

    /// Applies the palette to `engine`; false when the backend rejects it.
    pub fn apply(&self, engine: &mut Engine) -> bool {
        let mut palette = Engine::default_palette();
        palette[..16].copy_from_slice(&self.ansi);
        if engine.set_palette(palette).is_err() {
            return false;
        }
        engine
            .set_colors(Some(self.foreground), Some(self.background))
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Engine {
        Engine::new(20, 4, None, (8, 16)).expect("engine")
    }

    #[test]
    fn apply_sets_the_defaults_and_the_ansi_slots() {
        let mut ansi = Palette::default_ansi();
        ansi[1] = Rgb {
            r: 237,
            g: 21,
            b: 21,
        };
        ansi[9] = Rgb {
            r: 192,
            g: 57,
            b: 43,
        };
        let palette = Palette {
            foreground: Rgb {
                r: 252,
                g: 252,
                b: 252,
            },
            background: Rgb {
                r: 35,
                g: 38,
                b: 39,
            },
            ansi,
        };
        let mut engine = engine();
        assert!(palette.apply(&mut engine));
        let colors = engine.snapshot().expect("snapshot").colors;
        assert_eq!(colors.foreground, palette.foreground);
        assert_eq!(colors.background, palette.background);
        assert_eq!(colors.palette[1], palette.ansi[1]);
        assert_eq!(colors.palette[9], palette.ansi[9]);
        // A slot the scheme did not define keeps Ghostty's default.
        assert_eq!(colors.palette[0], Engine::default_palette()[0]);
    }
}
