//! The cover that hides a quick respawn: our own Direct3D 12 passes, drawn on the game's back
//! buffer just before each Present while it is shown, in one of five looks ([`Look`]):
//! - Grace: under "YOU DIED" the world fades to dark while a spark of grace ignites at the
//!   character and grows into a flame; once the world is ready it flares and opens onto it;
//! - Grace veil: the same story over the frozen, darkened death scene;
//! - gold and grey fog: a fog gate's smoke closes in on the character and parts again;
//! - black: a plain fade to and from black.
//!
//! Every look runs the same lifecycle (envelop, hold, held reveal, clearing) and takes the fast
//! options: fast cover caps the fade-in and removes our own waits, fast uncover shortens the
//! clearing (`timeline::timing`).
//!
//! Device objects are created on our worker thread, never on a game thread. The Present hook
//! submits one small command list on the game's queue before the original Present and never waits
//! on the GPU (a ring slot still in flight skips the frame). The respawn snaps the game's black
//! plate only once [`covered`] reports an opaque frame, and uses a plain black fade when
//! [`ready`] is false.

mod control;
mod hooks;
mod look;
mod render;
mod state;
mod timeline;

use std::time::Duration;

pub(crate) use control::*;
pub(crate) use hooks::install;
pub(crate) use look::Look;

/// Opaque hold a caller asks for when the game's plate drops at the same moment: the plate change
/// is presented 1-3 frames after the main thread makes it.
pub(crate) const PLATE_HIDE_DELAY: Duration = Duration::from_millis(100);
/// Minimum opaque hold with the fast-cover option.
pub(crate) const FAST_MIN_HOLD: Duration = Duration::ZERO;
/// A held reveal goes on this long after its hold, so the HUD has updated on the respawned player.
const REVEAL_SETTLE_MS: u32 = 150;
