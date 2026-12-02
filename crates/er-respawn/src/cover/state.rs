//! Shared state of the cover: lock-free atomics written by our threads and read by the Present
//! hook (or the reverse), plus the cover clock.

use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use super::look::Look;
use super::timeline::IDLE;

/// A covered screen clears by itself after this long even if no one calls `dissipate`.
pub(super) const HOLD_LIMIT_US: u64 = 8_000_000;
/// Default clearing time when the cover clears on its own.
const DEFAULT_OUT_US: u64 = 500_000;
/// Default uncover slowdown until the first clearing fixes its own (`timeline::timing`).
const DEFAULT_SLOW: u64 = 4;

// ---- Hooks ----

pub(super) static INSTALLED: AtomicBool = AtomicBool::new(false);
/// A hook or the worker panicked: the cover stays idle and unready for the rest of the session.
pub(super) static BROKEN: AtomicBool = AtomicBool::new(false);
pub(super) static INSTALL_LOCK: Mutex<()> = Mutex::new(());
/// Previous vtable entries: IDXGISwapChain::Present, IDXGISwapChain1::Present1,
/// ID3D12CommandQueue::ExecuteCommandLists, IDXGISwapChain3::SetColorSpace1.
pub(super) static ORIG_PRESENT: AtomicUsize = AtomicUsize::new(0);
pub(super) static ORIG_PRESENT1: AtomicUsize = AtomicUsize::new(0);
pub(super) static ORIG_EXECUTE: AtomicUsize = AtomicUsize::new(0);
pub(super) static ORIG_SET_COLOR_SPACE: AtomicUsize = AtomicUsize::new(0);

// ---- Colour space ----

/// [`COLOR_SPACE`] before the game set one through the hooks.
pub(super) const NO_COLOR_SPACE: u32 = u32::MAX;
/// The `DXGI_COLOR_SPACE_TYPE` the game last set on a swap chain (SetColorSpace1 hook).
pub(super) static COLOR_SPACE: AtomicU32 = AtomicU32::new(NO_COLOR_SPACE);
/// Whether the display showing the game runs in HDR (BT.2100 PQ), from the idle probes.
pub(super) static DISPLAY_HDR: AtomicBool = AtomicBool::new(false);

// ---- Timeline ----

/// `timeline::IDLE` / `ENVELOP` / `COVERED` / `DISSIPATE`.
pub(super) static STATE: AtomicU32 = AtomicU32::new(IDLE);
/// Start and length of the current envelop or dissipate (µs on [`now_us`]).
pub(super) static PHASE_START: AtomicU64 = AtomicU64::new(0);
pub(super) static PHASE_LEN: AtomicU64 = AtomicU64::new(0);
/// The envelop's own start and length, written before `ENVELOP` is published. A Present racing a
/// `dissipate` would otherwise draw the fade-in at the clearing's start: one uncovered frame.
pub(super) static ENVELOP_START: AtomicU64 = AtomicU64::new(0);
pub(super) static ENVELOP_LEN: AtomicU64 = AtomicU64::new(0);
/// Configured clearing time for the next dissipate.
pub(super) static OUT_LEN: AtomicU64 = AtomicU64::new(DEFAULT_OUT_US);
/// When the first opaque frame was submitted (the cover then holds at most [`HOLD_LIMIT_US`]); a
/// clearing that starts before any opaque frame sets it to its own start.
pub(super) static COVERED_AT: AtomicU64 = AtomicU64::new(0);
/// Start of this cover (the shader's time base).
pub(super) static SESSION_START: AtomicU64 = AtomicU64::new(0);
/// The current clearing's slowdown (fixed when it starts; the options may change while it plays).
pub(super) static CLEAR_SLOW: AtomicU64 = AtomicU64::new(DEFAULT_SLOW);
/// This cover's look (a `Look` code; set by `envelop`).
pub(super) static LOOK: AtomicU32 = AtomicU32::new(Look::Grace.code());
/// Fogs: this cover's noise seed.
pub(super) static SEED: AtomicU32 = AtomicU32::new(0);

/// Reveal hold: none, held at the hold point, a release in progress (one releaser wins).
pub(super) const REVEAL_FREE: u32 = 0;
pub(super) const REVEAL_HELD: u32 = 1;
pub(super) const REVEAL_RELEASING: u32 = 2;
pub(super) static REVEAL: AtomicU32 = AtomicU32::new(REVEAL_FREE);
/// When the held clearing first reached its hold point (0: not yet).
pub(super) static REVEAL_REACHED: AtomicU64 = AtomicU64::new(0);
/// When a deferred release is due (0: no release requested yet).
pub(super) static REVEAL_DUE: AtomicU64 = AtomicU64::new(0);
/// When the reveal was held (0: not held); the reveal settle counts from here.
pub(super) static REVEAL_HELD_AT: AtomicU64 = AtomicU64::new(0);
/// First camera snap request of the cover (0: none yet).
pub(super) static SNAPPED_AT: AtomicU64 = AtomicU64::new(0);
/// Presents in a row with a gap under `timeline::CALM_GAP_US` (pacing gate of a held reveal).
pub(super) static CALM_PRESENTS: AtomicU32 = AtomicU32::new(0);

// ---- Options and per-frame inputs ----

pub(super) static FAST_COVER: AtomicBool = AtomicBool::new(false);
pub(super) static FAST_UNCOVER: AtomicBool = AtomicBool::new(false);
/// The character's sparks: body centre in uv (f32 bits), scale, and when it was set (0 = never).
pub(super) static SPARK_U: AtomicU32 = AtomicU32::new(0);
pub(super) static SPARK_V: AtomicU32 = AtomicU32::new(0);
pub(super) static SPARK_SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0
pub(super) static SPARK_AT: AtomicU64 = AtomicU64::new(0);
/// When this cover may show the "YOU DIED" letters (0 = not timed, `timeline::BANNER_HIDDEN` =
/// hidden).
pub(super) static BANNER_AT: AtomicU64 = AtomicU64::new(0);

// ---- Device ----

/// The game's D3D12 device (one reference kept) and direct queue (borrowed).
pub(super) static DEVICE: AtomicUsize = AtomicUsize::new(0);
pub(super) static QUEUE: AtomicUsize = AtomicUsize::new(0);
/// Back buffer (format, width, height) packed by `render::pack`, seen by the last probe.
pub(super) static WANT: AtomicU64 = AtomicU64::new(0);
/// Key of the published renderer, and of the last one that failed to build.
pub(super) static BUILT: AtomicU64 = AtomicU64::new(0);
pub(super) static FAILED: AtomicU64 = AtomicU64::new(0);
/// The published `render::Renderer` (a leaked `Box`, 0 = none).
pub(super) static RENDERER: AtomicUsize = AtomicUsize::new(0);
/// Present hooks currently using [`RENDERER`].
pub(super) static BUSY: AtomicU32 = AtomicU32::new(0);
/// Idle Presents (probe cadence) and all Presents seen.
pub(super) static FRAMES: AtomicU32 = AtomicU32::new(0);
pub(super) static PRESENTS: AtomicU32 = AtomicU32::new(0);
/// Real time ([`wall_us`]) of the last Present.
pub(super) static LAST_PRESENT: AtomicU64 = AtomicU64::new(0);
/// Thread of the last Present, and whether [`QUEUE`] was seen submitting on it: the swap chain's
/// own queue is the one the game submits the frame on before presenting.
pub(super) static PRESENT_TID: AtomicU32 = AtomicU32::new(0);
pub(super) static QUEUE_ON_PRESENT_THREAD: AtomicBool = AtomicBool::new(false);

static EPOCH: OnceLock<Instant> = OnceLock::new();

/// A gap between two Presents counts at most this long on the cover clock: a game-thread stall
/// pauses the animation instead of making it jump ahead (no effect above 20 fps).
pub(super) const CLOCK_STEP_MAX_US: u64 = 50_000;
/// Stall time taken out of the cover clock so far (µs), the wall time of the last Present (0 =
/// none yet), and the highest cover-clock value handed out (keeps it monotonic across threads).
pub(super) static CLOCK_LAG: AtomicU64 = AtomicU64::new(0);
static CLOCK_PRESENT: AtomicU64 = AtomicU64::new(0);
static CLOCK_MAX: AtomicU64 = AtomicU64::new(0);

/// Real microseconds since the first clock read (Present freshness, stall diagnostics).
pub(super) fn wall_us() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_micros() as u64
}

/// Microseconds on the cover clock: real time minus the part of each Present gap beyond
/// [`CLOCK_STEP_MAX_US`]. Every phase, hold and shader time of the cover runs on it.
pub(super) fn now_us() -> u64 {
    let at = cover_clock(
        wall_us(),
        CLOCK_PRESENT.load(SeqCst),
        CLOCK_LAG.load(SeqCst),
    );
    at.max(CLOCK_MAX.fetch_max(at, SeqCst))
}

/// Advances the cover clock for a Present at real time `wall` (Present thread only).
pub(super) fn clock_present(wall: u64) {
    let previous = CLOCK_PRESENT.load(SeqCst);
    // Lag first, then the Present time: a reader in between sees an earlier time (held by
    // `CLOCK_MAX`), never a later one.
    let excess = stall_excess(previous, wall);
    if excess != 0 {
        CLOCK_LAG.fetch_add(excess, SeqCst);
    }
    CLOCK_PRESENT.store(wall, SeqCst);
}

fn cover_clock(wall: u64, present: u64, lag: u64) -> u64 {
    let wall = if present == 0 {
        wall
    } else {
        wall.min(present.saturating_add(CLOCK_STEP_MAX_US))
    };
    wall.saturating_sub(lag)
}

/// The part of the Present gap `previous` → `wall` that the cover clock skips.
fn stall_excess(previous: u64, wall: u64) -> u64 {
    if previous == 0 {
        0
    } else {
        wall.saturating_sub(previous)
            .saturating_sub(CLOCK_STEP_MAX_US)
    }
}

pub(super) fn look() -> Look {
    Look::from_code(LOOK.load(SeqCst)).unwrap_or(Look::Grace)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Replays Presents at the given real times; returns the cover clock at each one.
    fn replay(presents: &[u64]) -> Vec<u64> {
        let (mut last, mut lag) = (0, 0);
        presents
            .iter()
            .map(|&wall| {
                lag += stall_excess(last, wall);
                last = wall;
                cover_clock(wall, last, lag)
            })
            .collect()
    }

    #[test]
    fn steady_frames_keep_real_time() {
        assert_eq!(
            replay(&[0, 16_667, 33_333, 50_000]),
            [0, 16_667, 33_333, 50_000]
        );
    }

    #[test]
    fn stall_advances_one_capped_step() {
        // 400 ms stall between the 2nd and 3rd Present.
        let clock = replay(&[1_000, 17_000, 417_000, 433_000]);
        assert_eq!(clock[2] - clock[1], CLOCK_STEP_MAX_US);
        assert_eq!(clock[3] - clock[2], 16_000);
    }

    #[test]
    fn readers_during_a_stall_never_pass_the_next_present() {
        // Last Present at 100 ms; a reader at 300 ms (still stalled), then the Present at 500 ms.
        let lag = 0;
        let during = cover_clock(300_000, 100_000, lag);
        assert_eq!(during, 100_000 + CLOCK_STEP_MAX_US);
        let lag = lag + stall_excess(100_000, 500_000);
        let after = cover_clock(500_000, 500_000, lag);
        assert_eq!(after, during);
        assert!(cover_clock(510_000, 500_000, lag) > after);
    }

    #[test]
    fn first_present_has_no_lag() {
        assert_eq!(stall_excess(0, 9_000_000), 0);
        assert_eq!(cover_clock(9_000_000, 0, 0), 9_000_000);
    }
}
