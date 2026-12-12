//! Application services (`ARCHITECTURE_REFACTOR_PLAN.md` §5): owned application state and
//! workflow as plain Rust structs — no Qt types, unit-tested headless. Extracted from the
//! QObjects one vertical slice per commit; QObjects become thin callers of these services.

pub mod cm_gate;
pub mod gates;
pub mod sessions;
