//! Termigator core: everything that does not need Qt.
//!
//! Module layout follows ARCHITECTURE.md §2; each module names the task that implements it.

#![forbid(unsafe_code)]

pub mod actions;
pub mod bulk;
pub mod close_action;
pub mod config;
pub mod connectivity;
pub mod credentials;
pub mod export;
pub mod hosts;
pub mod hosttree;
pub mod import;
pub mod konsole;
pub mod multiexec;
pub mod panes;
pub mod paths;
pub mod platform;
pub mod proc;
pub mod proto;
pub mod quick_connect;
pub mod quick_history;
pub mod remote;
pub mod session_state;
pub mod shell;
pub mod single_instance;
pub mod terminal_background;
pub mod text;
pub mod theme;
pub mod tools;
pub mod update_check;
pub mod update_install;
pub mod vault;
pub mod vault_config;
pub mod window;
