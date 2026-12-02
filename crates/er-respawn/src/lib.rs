//! Offline Elden Ring respawn without a loading screen.
//!
//! `respawn` revives the player in place of the game's loading respawn when the destination is
//! already resident, and leaves every other death to the game. `cover` draws what hides the world
//! reset (a fog or a Grace light, see [`Effect`]) in a Direct3D 12 pass before each Present.
//!
//! Threads: [`configure`], [`snapshot`], [`maintain`] and [`startup_player`] from any thread;
//! [`enable_on_thread`] from the host's startup thread once the game window exists. The hooks run
//! on game threads and never log, allocate on a slow path, or block. Targets Elden Ring 2.7.2.0;
//! [`enable_on_thread`] checks the executable version and every native entry before arming.

// The lint does not see SAFETY notes inside `assert!` arguments.
#![cfg_attr(test, allow(clippy::undocumented_unsafe_blocks))]

mod cover;
mod respawn;

pub use respawn::{
    CAMERA_MAX_WAIT_MS, DEFAULT_BLACK_FADE_SECONDS, Decline, Effect, FailStage, Failure,
    Ineligible, Options, Resolved, Snapshot, configure, enable_on_thread, gate_label, maintain,
    no_warp_label, reconfigure, set_active, set_cover_observer, snapshot, startup_player,
};
