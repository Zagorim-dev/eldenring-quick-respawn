//! Last-resort stall watchdog, on our own thread: every other timeout runs inside the death-update
//! hook, so if the game stops calling it mid-respawn nothing else would lift the black plate.

use super::*;

/// Last death-update tick (`now_ms`).
pub(super) static LAST_TICK_MS: AtomicU64 = AtomicU64::new(0);
/// Far above every in-hook timeout, so it never cuts a slow but healthy respawn.
const STALL_RESCUE_MS: u64 = 10_000;
const _: () = assert!(STALL_RESCUE_MS > COVER_WATCHDOG_MS + CAMERA_MAX_WAIT_MS);
const WATCHDOG_POLL: Duration = Duration::from_millis(250);
static WATCHDOG_STARTED: AtomicBool = AtomicBool::new(false);
pub(super) static STALL_RESCUES: AtomicU32 = AtomicU32::new(0);

pub(super) fn stall_rescue_due(busy: bool, now: u64, last_tick: u64) -> bool {
    busy && now.saturating_sub(last_tick) >= STALL_RESCUE_MS
}

/// Reveals the screen from our thread: the plate is made transparent with plain float writes, and
/// a race with the game is accepted in this already broken state. The game thread does the rest
/// once the death update runs again (`tick_completion`). The respawn stays armed. A quit to the
/// title mid-respawn ends here too.
fn rescue_stall(base: usize) {
    record_failure(
        FailStage::Stall,
        u32::try_from(now_ms().saturating_sub(LAST_TICK_MS.load(Relaxed))).unwrap_or(u32::MAX),
    );
    REVEAL.store(true, Relaxed);
    if COVER_ACTIVE.swap(false, Relaxed) {
        cover::clear();
    }
    if let Some(plate) = owned_plate(base) {
        plate.make_transparent();
    }
    if revive_awaits_completion() {
        // A world that is gone (a quit to the title) gets no warp request.
        if mem::read::<usize>(base + WORLD_SLOT) != Some(COMPLETION_WORLD.load(Relaxed)) {
            COMPLETION_WORLD_LOST.store(true, Relaxed);
        }
        COMPLETION.store(REVIVE_FAILED, Relaxed);
    } else {
        COMPLETION.store(0, Relaxed);
        set_status(Status::Fallback);
    }
    set_fade_phase(FADE_IDLE);
    STALL_RESCUES.fetch_add(1, Relaxed);
}

/// Starts the thread once. It only loads atomics until a stall is due.
pub(super) fn start_watchdog() {
    if WATCHDOG_STARTED.swap(true, Relaxed) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("er-respawn-watchdog".into())
        .spawn(|| {
            loop {
                std::thread::sleep(WATCHDOG_POLL);
                if stall_rescue_due(respawn_busy(), now_ms(), LAST_TICK_MS.load(Relaxed)) {
                    let base = mem::exe_base();
                    if std::panic::catch_unwind(|| rescue_stall(base)).is_err() {
                        return;
                    }
                }
            }
        });
    if spawned.is_err() {
        WATCHDOG_STARTED.store(false, Relaxed);
        log::note("quick respawn: stall watchdog thread could not start");
    }
}
