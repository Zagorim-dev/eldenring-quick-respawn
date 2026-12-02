//! The cover's interface for the respawn (any thread unless noted): start, hold, clear.

use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use super::look::Look;
use super::state::*;
use super::timeline::{
    self, COVERED, DISSIPATE, ENVELOP, IDLE, banner_ready_at, clearing_covered_at, envelop_len,
    paced, reveal_due_at, reveal_released_start, seconds_to_us, settle_left,
};
use super::{render, timeline::covered_duration_met};

/// [`ready`] needs a Present within this long (the game is rendering).
const PRESENT_FRESH_US: u64 = 1_000_000;

/// A cover can be drawn now: renderer built for the current back buffer, the game's queue known
/// and the game presenting.
pub(crate) fn ready() -> bool {
    let built = BUILT.load(SeqCst);
    !BROKEN.load(SeqCst)
        && built != 0
        && built == WANT.load(SeqCst)
        && QUEUE.load(SeqCst) != 0
        && wall_us().saturating_sub(LAST_PRESENT.load(SeqCst)) < PRESENT_FRESH_US
}

/// Starts a cover of `look` over `in_seconds`; [`dissipate`] will clear it over `out_seconds`
/// (both before the look's own adjustments).
pub(crate) fn envelop(look: Look, in_seconds: f32, out_seconds: f32) {
    let now = now_us();
    LOOK.store(look.code(), SeqCst);
    SEED.store((now % 997) as u32, SeqCst);
    SESSION_START.store(now, SeqCst);
    REVEAL.store(REVEAL_FREE, SeqCst);
    REVEAL_REACHED.store(0, SeqCst);
    REVEAL_DUE.store(0, SeqCst);
    REVEAL_HELD_AT.store(0, SeqCst);
    BANNER_AT.store(0, SeqCst);
    SNAPPED_AT.store(0, SeqCst);
    // Not opaque yet: a clearing that starts before the first opaque frame sets it.
    COVERED_AT.store(0, SeqCst);
    OUT_LEN.store(seconds_to_us(out_seconds), SeqCst);
    let len = envelop_len(seconds_to_us(in_seconds), fast_cover());
    ENVELOP_START.store(now, SeqCst);
    ENVELOP_LEN.store(len, SeqCst);
    PHASE_START.store(now, SeqCst);
    PHASE_LEN.store(len, SeqCst);
    STATE.store(ENVELOP, SeqCst);
}

/// The respawn asked the game to snap its camera behind the player (first call per cover).
pub(crate) fn mark_snap() {
    let _ = SNAPPED_AT.compare_exchange(0, now_us().max(1), SeqCst, SeqCst);
}

pub(crate) fn snapped() -> bool {
    SNAPPED_AT.load(SeqCst) != 0
}

/// True once an opaque frame has been submitted and the cover has not started clearing.
pub(crate) fn covered() -> bool {
    STATE.load(SeqCst) == COVERED
}

pub(crate) fn present_count() -> u32 {
    PRESENTS.load(SeqCst)
}

pub(crate) fn covered_for(duration: Duration) -> bool {
    covered() && covered_duration_met(now_us(), COVERED_AT.load(SeqCst), duration)
}

/// Clears the cover after an opaque hold of `delay` (zero: now). Only the first call of a cover
/// starts the clearing.
pub(crate) fn dissipate(delay: Duration) {
    if matches!(STATE.load(SeqCst), ENVELOP | COVERED) {
        let delay = u64::try_from(delay.as_micros()).unwrap_or(u64::MAX);
        start_dissipate(now_us().saturating_add(delay));
    }
}

/// Holds the next (or current) clearing at its start until [`release_reveal`], so the scene shows
/// only after the destination's geometry has faded in. The animation keeps moving while held; the
/// Present hook releases it after `hooks::REVEAL_HOLD_LIMIT_US`. Call before [`dissipate`].
pub(crate) fn hold_reveal() {
    if matches!(STATE.load(SeqCst), ENVELOP | COVERED) {
        REVEAL_REACHED.store(0, SeqCst);
        REVEAL_DUE.store(0, SeqCst);
        REVEAL_HELD_AT.store(now_us().max(1), SeqCst);
        REVEAL.store(REVEAL_HELD, SeqCst);
    }
}

pub(crate) fn reveal_held() -> bool {
    REVEAL.load(SeqCst) != REVEAL_FREE
}

/// Lets a held clearing go on (one releaser wins). The reveal waits for a settle after the hold
/// (the HUD has updated on the respawned player), for timed "YOU DIED" letters to be readable and
/// for smooth Presents (`timeline::paced`); the Present hook finishes a deferred release.
pub(crate) fn release_reveal() {
    release_reveal_at(now_us());
}

/// [`release_reveal`] at a given cover-clock time (also called by the Present hook).
pub(super) fn release_reveal_at(now: u64) {
    if REVEAL.load(SeqCst) != REVEAL_HELD {
        return;
    }
    let banner = banner_ready_at(BANNER_AT.load(SeqCst), FAST_COVER.load(SeqCst));
    // Due now when neither the settle nor the letters defer it (0 means "not requested").
    let settle = settle_left(reveal_settle_us(), REVEAL_HELD_AT.load(SeqCst), now);
    let want = reveal_due_at(now, settle, banner).unwrap_or(now).max(1);
    let due = match REVEAL_DUE.compare_exchange(0, want, SeqCst, SeqCst) {
        Ok(_) => want,
        Err(due) => due,
    };
    if now < due || !paced(CALM_PRESENTS.load(SeqCst), now, due) {
        return;
    }
    if REVEAL
        .compare_exchange(REVEAL_HELD, REVEAL_RELEASING, SeqCst, SeqCst)
        .is_err()
    {
        return;
    }
    if STATE.load(SeqCst) == DISSIPATE {
        // Start first: a Present that still sees the hold draws at the hold point either way.
        let start = PHASE_START.load(SeqCst);
        PHASE_START.store(reveal_released_start(now, start), SeqCst);
    }
    REVEAL.store(REVEAL_FREE, SeqCst);
}

/// Settle before a released reveal goes on, whatever the look; none with fast cover.
fn reveal_settle_us() -> u64 {
    if FAST_COVER.load(SeqCst) {
        0
    } else {
        u64::from(super::REVEAL_SETTLE_MS) * 1000
    }
}

/// True while any cover is on screen (or about to be).
pub(crate) fn showing() -> bool {
    STATE.load(SeqCst) != IDLE
}

/// Progress of the cover coming in (0..1), or `None` when it is not coming in.
pub(crate) fn fade_in_progress() -> Option<f32> {
    (STATE.load(SeqCst) == ENVELOP).then(|| {
        timeline::progress(
            now_us(),
            ENVELOP_START.load(SeqCst),
            ENVELOP_LEN.load(SeqCst),
        )
    })
}

/// True from [`dissipate`] until the cover is gone.
pub(crate) fn clearing() -> bool {
    STATE.load(SeqCst) == DISSIPATE
}

/// Starts clearing at `start` with a layout fixed for this clearing.
pub(super) fn start_dissipate(start: u64) {
    // One read-modify-write: a Present marking the cover opaque at this moment keeps its time.
    let at = COVERED_AT.load(SeqCst);
    let _ = COVERED_AT.compare_exchange(at, clearing_covered_at(at, start), SeqCst, SeqCst);
    PHASE_START.store(start, SeqCst);
    let layout = current_timing(OUT_LEN.load(SeqCst));
    CLEAR_SLOW.store(layout.slow, SeqCst);
    // Never empty: a clearing of no length is over at its own start, where a held reveal waits.
    PHASE_LEN.store(layout.len.max(1), SeqCst);
    STATE.store(DISSIPATE, SeqCst);
}

fn current_timing(out: u64) -> timeline::Timing {
    timeline::timing(look(), out, FAST_UNCOVER.load(SeqCst))
}

/// Removes the cover at once (a respawn fell back to the stock path).
pub(crate) fn clear() {
    STATE.store(IDLE, SeqCst);
    REVEAL.store(REVEAL_FREE, SeqCst);
}

/// From the next cover: no waits of our own before the uncover.
pub(crate) fn set_fast_cover(on: bool) {
    FAST_COVER.store(on, SeqCst);
}

/// From the next clearing: the uncover at 1x.
pub(crate) fn set_fast_uncover(on: bool) {
    FAST_UNCOVER.store(on, SeqCst);
}

pub(crate) fn fast_uncover() -> bool {
    FAST_UNCOVER.load(SeqCst)
}

pub(crate) fn fast_cover() -> bool {
    FAST_COVER.load(SeqCst)
}

/// Places the character's sparks this frame: `ndc` = the body centre (x right, y up), `scale` =
/// reference distance / distance. Invalid values are ignored.
pub(crate) fn set_spark_anchor(ndc: [f32; 2], scale: f32) {
    if let Some([u, v, scale]) = timeline::anchor_uv(ndc, scale) {
        SPARK_U.store(u.to_bits(), SeqCst);
        SPARK_V.store(v.to_bits(), SeqCst);
        SPARK_SCALE.store(scale.to_bits(), SeqCst);
        SPARK_AT.store(now_us().max(1), SeqCst);
    }
}

/// (u, v, scale, valid).
pub(super) fn spark_anchor(now: u64) -> [f32; 4] {
    if !timeline::anchor_fresh(SPARK_AT.load(SeqCst), now) {
        return [0.0, 0.0, 1.0, 0.0];
    }
    [
        f32::from_bits(SPARK_U.load(SeqCst)),
        f32::from_bits(SPARK_V.load(SeqCst)),
        f32::from_bits(SPARK_SCALE.load(SeqCst)),
        1.0,
    ]
}

/// This cover takes the game's "YOU DIED" letters away with the scene (no pass-through, no copy,
/// no wait for them before the uncover).
pub(crate) fn hide_banner() {
    BANNER_AT.store(timeline::BANNER_HIDDEN, SeqCst);
}

/// Width over height of the back buffer the renderer is built for (16:9 until built).
pub(crate) fn aspect() -> f32 {
    let (_, width, height) = render::unpack(BUILT.load(SeqCst));
    if width == 0 || height == 0 {
        16.0 / 9.0
    } else {
        width as f32 / height as f32
    }
}
