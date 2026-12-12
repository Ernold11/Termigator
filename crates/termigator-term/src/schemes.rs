//! Parsing of Konsole colour-scheme values (the bridge applies them to the engine).

use crate::engine::Rgb;

/// Parses Konsole's `r,g,b` colour value.
pub fn parse_rgb(value: &str) -> Option<Rgb> {
    let mut parts = value.split(',').map(|part| part.trim().parse::<u8>().ok());
    Some(Rgb {
        r: parts.next()??,
        g: parts.next()??,
        b: parts.next()??,
    })
}
