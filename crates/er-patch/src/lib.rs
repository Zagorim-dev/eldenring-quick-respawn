//! In-process memory access and code patching for Elden Ring mods.
//!
//! Runs inside the game process. [`mem`] reports unreadable or unwritable addresses instead of
//! faulting, [`detour`] patches code with single aligned stores, and [`exec`] pages are never
//! writable and executable at once.

// The lint does not see SAFETY notes on statements inside `assert!` arguments.
#![cfg_attr(test, allow(clippy::undocumented_unsafe_blocks))]

pub mod detour;
pub mod exec;
pub mod game_version;
pub mod log;
pub mod mem;
