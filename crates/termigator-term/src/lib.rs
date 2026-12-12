//! Terminal engine, free of Qt and of the cxx bridge: the neutral facade over `ghostty-vt`
//! ([`engine`]), the colour-value parsing of Konsole's schemes ([`schemes`]), and the pieces of
//! session logic that only need the engine: history search ([`search`]), URL detection ([`url`]),
//! paste preparation ([`paste`]) and scheme palettes ([`palette`]).
//!
//! The Qt encoding lives in `termigator-term-bridge`, which depends on this crate and
//! re-exports [`engine`] (its `crate::engine::…` paths keep resolving); this crate holds only
//! what the emulator itself needs, so nothing here knows about Qt, JSON or the view.

#![forbid(unsafe_code)]

pub mod engine;
pub mod palette;
pub mod paste;
pub mod schemes;
pub mod search;
pub mod url;
