//! The resident respawn: in place of the game's loading respawn, when the destination block is
//! loaded and resident, reset the world and revive the player in place under a cover, restart the
//! map's event scripts and restore the bloodstain as a stock load would. Anything unexpected hands
//! the death back to the game's own respawn.
//!
//! Flow (game main thread, inside the death-update hook): stock death step intercepted ->
//! eligibility and spawn pose checked -> cover in, fade plate black -> world reset, placement,
//! recovery -> completion over the next frames (events, stand-up, camera, geometry) -> reveal.
//! Our own threads only read the lock-free state and run the stall watchdog.
//!
//! Submodules share one namespace through this module (`use super::*`).

mod addresses;
mod camera;
mod decline;
mod early_cover;
mod eligibility;
mod failure;
mod gate;
mod hooks;
mod invasion;
mod lifecycle;
mod live;
mod options;
mod plate;
mod pose;
mod reveal;
mod revive;
mod speed;
mod state;
mod training;
mod watchdog;
mod world;
mod you_died;

#[cfg(test)]
mod tests;

use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize};
use std::time::Duration;

use er_patch::{detour, game_version, log, mem};

use crate::cover;

use self::addresses::*;
use self::camera::*;
use self::decline::*;
use self::early_cover::*;
use self::eligibility::*;
use self::failure::*;
use self::gate::*;
use self::hooks::*;
use self::invasion::{leave_npc_members, stock_party_death_required};
use self::live::{apply_between_deaths, between_deaths};
use self::options::*;
use self::plate::*;
use self::pose::*;
use self::reveal::*;
use self::revive::*;
use self::speed::*;
use self::state::*;
use self::watchdog::*;
use self::world::*;
use self::you_died::*;

pub use self::decline::{Decline, Ineligible};
pub use self::eligibility::startup_player;
pub use self::failure::{FailStage, Failure, no_warp_label};
pub use self::gate::gate_label;
pub use self::lifecycle::enable_on_thread;
pub use self::live::{reconfigure, set_active};
pub use self::options::{
    CAMERA_MAX_WAIT_MS, DEFAULT_BLACK_FADE_SECONDS, Effect, Options, Resolved, configure,
};
pub use self::state::{Snapshot, set_cover_observer, snapshot};
pub use self::you_died::maintain;
