//! The polling thread: decides whether a loading screen is up and drives the levers. Polls every
//! 2 ms while a fade, a quick respawn or one of our values is pending, every 16 ms otherwise.
//! Offsets are for Elden Ring 2.7.2.0.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::Thread;
use std::time::Duration;

use er_patch::{log, mem};
use pelite::pe64::PeView;

use crate::decide::{
    FpsAction, fps_action, loading_covered, plate_black, poll_fast, weather_poll_due,
};
use crate::{FAST_LOADING, PARALLEL_SETUP, claim, fps_unlocked, weather};

/// `CSFade`: pointer to the fade plate that warps and deaths use (plate 2), then the plate's
/// current alpha (what is drawn) and target alpha (both f32, 1 = black).
const FADE_PTR: usize = 0x20;
const FADE_CURRENT: usize = 0x1c;
const FADE_TARGET: usize = 0x3c;
/// Interval while something is pending.
const POLL: Duration = Duration::from_millis(2);
/// Interval in ordinary play. A quick respawn does not wait for it ([`wake`]).
const IDLE_POLL: Duration = Duration::from_millis(16);
/// Singleton lookup: one minute of tries.
const SINGLETON_TRIES: u32 = 600;
const SINGLETON_RETRY: Duration = Duration::from_millis(100);

static FADE_SLOT: OnceLock<usize> = OnceLock::new();
/// Both only change under `START_LOCK`.
static STARTED: AtomicBool = AtomicBool::new(false);
static CLAIMED: AtomicBool = AtomicBool::new(false);
static START_LOCK: Mutex<()> = Mutex::new(());
/// Unset until the thread runs, or when another DLL's copy owns the levers.
static POLL_THREAD: OnceLock<Thread> = OnceLock::new();

/// Ends the polling thread's current wait. Lock-free and allocation-free: may be called from a
/// game thread.
pub(crate) fn wake() {
    if let Some(thread) = POLL_THREAD.get() {
        thread.unpark();
    }
}

/// Address of the static slot of the named FD4 singleton (or derived singleton).
fn singleton_slot(name: &str) -> Option<usize> {
    let base = mem::exe_base();
    if base == 0 {
        return None;
    }
    // SAFETY: the caller's version check has verified the loaded exe image; PeView only reads it.
    let view = unsafe { PeView::module(base as *const u8) };
    let partial = from_singleton::find::fd4_singletons(view);
    if partial.all_null() {
        return None;
    }
    // SAFETY: all_null() is false: the game has initialized its singleton registry.
    let fd4 = unsafe { partial.finish() };
    if let Some(slot) = fd4
        .iter()
        .find(|(n, _)| n.as_str() == name)
        .map(|(_, p)| p.as_ptr() as usize)
    {
        return Some(slot);
    }
    from_singleton::find::derived_singletons(view)
        .iter()
        .find(|(n, _)| n.as_str() == name)
        .map(|(_, p)| p.as_ptr() as usize)
}

/// The fade plate's alphas, each None while unreadable.
struct PlateAlpha {
    current: Option<f32>,
    target: Option<f32>,
}

fn plate_alpha() -> PlateAlpha {
    let plate = FADE_SLOT
        .get()
        .and_then(|&slot| mem::read::<usize>(slot))
        .filter(|&p| p != 0)
        .and_then(|fade| mem::read::<usize>(fade + FADE_PTR))
        .filter(|&p| p != 0);
    PlateAlpha {
        current: plate.and_then(|plate| mem::read::<f32>(plate + FADE_CURRENT)),
        target: plate.and_then(|plate| mem::read::<f32>(plate + FADE_TARGET)),
    }
}

fn respawn_owns_plate() -> bool {
    claim::shared().is_some_and(|s| s.respawn_cover())
}

/// Puts everything back, whatever the switches say.
fn restore_all() {
    PARALLEL_SETUP.drive(false);
    drive_fps(false);
    weather::drive(false);
}

/// A global frame-rate unlock owns the same byte while on: never compete with it, and never
/// restore the 60 fps lock under one that turned on mid-load.
fn drive_fps(covered: bool) {
    match fps_action(FAST_LOADING.saved(), fps_unlocked()) {
        FpsAction::Drive => FAST_LOADING.drive(covered),
        FpsAction::Release => FAST_LOADING.release("a frame-rate unlock owns it now"),
        FpsAction::Skip => {}
    }
}

fn run() {
    for _ in 0..SINGLETON_TRIES {
        if let Some(slot) = singleton_slot("CSFade") {
            let _ = FADE_SLOT.set(slot);
            log::note(&format!(
                "loading: CSFade singleton slot exe+{:#x}",
                slot.saturating_sub(mem::exe_base())
            ));
            break;
        }
        std::thread::sleep(SINGLETON_RETRY);
    }
    if FADE_SLOT.get().is_none() {
        log::note("loading: CSFade singleton unavailable; loading levers inactive");
        return;
    }
    let _ = POLL_THREAD.set(std::thread::current());
    let mut polls = 0u32;
    loop {
        let alpha = plate_alpha();
        let black = plate_black(alpha.current, alpha.target);
        let respawn = respawn_owns_plate();
        let covered = loading_covered(black, respawn);
        PARALLEL_SETUP.drive(covered && PARALLEL_SETUP.enabled());
        // Also under a quick respawn's black plate: its work is frame-paced, and unlike the
        // other two this changes nothing about how a map loads.
        drive_fps(black && FAST_LOADING.enabled());
        polls = polls.wrapping_add(1);
        if weather_poll_due(polls, covered, weather::enabled()) {
            weather::drive(covered && weather::enabled());
        }
        let ours = PARALLEL_SETUP.saved() || FAST_LOADING.saved() || weather::pending();
        // A spurious or early unpark only makes the next poll come sooner.
        std::thread::park_timeout(if poll_fast(alpha.target, respawn, ours) {
            POLL
        } else {
            IDLE_POLL
        });
    }
}

/// Starts the polling thread once per process (the first DLL to call this owns the levers).
pub(crate) fn start() -> Result<(), String> {
    // A second concurrent caller in this DLL must see STARTED, not lose the process-wide claim
    // to the first one and report another module.
    let _guard = START_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if STARTED.load(Ordering::Relaxed) {
        return Ok(());
    }
    // The claim is kept, so this copy can retry a failed spawn.
    if !CLAIMED.load(Ordering::Relaxed) {
        if claim::connect() && !claim::shared().is_some_and(|s| s.try_own()) {
            return Err("loading levers already run by another module in this process".into());
        }
        CLAIMED.store(true, Ordering::Relaxed);
    }
    std::thread::Builder::new()
        .name("er-loading".into())
        .spawn(|| {
            if std::panic::catch_unwind(run).is_err() {
                restore_all();
                log::note("loading: polling thread panicked; levers no longer active");
            }
        })
        .map_err(|e| format!("loading thread: {e}"))?;
    STARTED.store(true, Ordering::Relaxed);
    Ok(())
}
