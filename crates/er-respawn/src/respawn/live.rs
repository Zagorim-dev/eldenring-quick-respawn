//! Settings changed while the game runs: new options and pausing the respawn take effect only
//! between deaths, never in the middle of one.
//!
//! Callers queue a change ([`reconfigure`], [`set_active`]); the game's main thread applies it on
//! a frame with no death pending ([`apply_between_deaths`]). While the respawn is not armed
//! nothing reads the options, so a change is applied at once on the caller's thread.

use std::sync::Mutex;

use super::*;

/// Options waiting to be applied. One lock, so a change queued while the game thread takes the
/// previous one is never lost.
static PENDING: Mutex<Option<Options>> = Mutex::new(None);
/// Hint for the game thread: something is queued (read without the lock, written under it).
static PENDING_SET: AtomicBool = AtomicBool::new(false);
static PAUSE_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Not armed, no transaction, no fade: nothing on a game thread reads the options.
fn dormant() -> bool {
    !AUTO_ENABLED.load(Relaxed)
        && load_status() == Status::Off
        && COMPLETION.load(Relaxed) == 0
        && fade_phase() == FADE_IDLE
}

/// Whether queued changes may be applied on this game-thread frame. The caller checked that no
/// death is pending.
pub(super) fn between_deaths(status: Status) -> bool {
    status == Status::Armed
        && fade_phase() == FADE_IDLE
        && COMPLETION.load(Relaxed) == 0
        && early_cover_idle()
        && !cover::showing()
}

/// Never blocks (`try_lock`): runs on the game thread.
fn take_pending() -> Option<Options> {
    if !PENDING_SET.load(Relaxed) {
        return None;
    }
    let mut pending = PENDING.try_lock().ok()?;
    let options = pending.take();
    PENDING_SET.store(false, Relaxed);
    options
}

/// Queues new options for the next frame between deaths (applied at once while the respawn is
/// not armed). Any thread; the last call wins.
pub fn reconfigure(options: Options) {
    if let Ok(mut pending) = PENDING.lock() {
        *pending = Some(options);
        PENDING_SET.store(true, Relaxed);
    }
    if dormant()
        && let Some(options) = take_pending()
    {
        configure(options);
    }
}

/// Pauses (`false`) or resumes (`true`) the automatic respawn without restarting the game. A
/// pause is applied between deaths; while paused every death uses the game's own respawn.
/// Resuming cancels a pause not yet applied, or re-arms on the main thread `thread_id` (as
/// [`enable_on_thread`]); it fails while the pause is still being applied (call again) and after
/// a fault switched the respawn off. Any thread.
pub fn set_active(active: bool, thread_id: u32) -> Result<(), String> {
    if !active {
        PAUSE_REQUESTED.store(true, Relaxed);
        return Ok(());
    }
    PAUSE_REQUESTED.store(false, Relaxed);
    if FAULTED.load(Relaxed) {
        return Err("quick respawn switched itself off after an internal error".into());
    }
    enable_on_thread(thread_id)
}

/// Game main thread, on a frame between deaths ([`between_deaths`]). Atomic stores and a
/// non-blocking lock only.
pub(super) fn apply_between_deaths() {
    if let Some(options) = take_pending() {
        configure(options);
    }
    if PAUSE_REQUESTED.swap(false, Relaxed) {
        // The death update moves an armed, idle status to `Off` on its next frame.
        AUTO_ENABLED.store(false, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_queued_options_win_and_are_taken_once() {
        let first = Options {
            death_speed: 3.0,
            ..Options::default()
        };
        let second = Options {
            death_speed: 4.0,
            ..Options::default()
        };
        // Queued directly: `reconfigure` would apply them to the shared atomics, which other
        // tests compare with the defaults.
        if let Ok(mut pending) = PENDING.lock() {
            *pending = Some(first);
            PENDING_SET.store(true, Relaxed);
        }
        if let Ok(mut pending) = PENDING.lock() {
            *pending = Some(second);
            PENDING_SET.store(true, Relaxed);
        }
        assert_eq!(take_pending(), Some(second));
        assert_eq!(take_pending(), None);
    }

    #[test]
    fn a_pause_is_applied_once_between_deaths_and_resume_cancels_one_not_applied() {
        // The only test that touches these two flags: they are put back at the end.
        let (paused, armed) = (PAUSE_REQUESTED.load(Relaxed), AUTO_ENABLED.load(Relaxed));
        AUTO_ENABLED.store(true, Relaxed);
        PAUSE_REQUESTED.store(true, Relaxed);
        apply_between_deaths();
        assert!(!AUTO_ENABLED.load(Relaxed), "paused");
        assert!(!PAUSE_REQUESTED.load(Relaxed), "taken once");
        // A resume before the game thread applied the pause cancels it: nothing switches off.
        AUTO_ENABLED.store(true, Relaxed);
        PAUSE_REQUESTED.store(true, Relaxed);
        PAUSE_REQUESTED.store(false, Relaxed); // what `set_active(true, _)` does first
        apply_between_deaths();
        assert!(
            AUTO_ENABLED.load(Relaxed),
            "the cancelled pause did nothing"
        );
        PAUSE_REQUESTED.store(paused, Relaxed);
        AUTO_ENABLED.store(armed, Relaxed);
    }

    #[test]
    fn changes_wait_while_anything_of_a_respawn_runs() {
        // `between_deaths` reads live state; its status gate is the pure part.
        assert!(!between_deaths(Status::Off), "not armed");
        assert!(!between_deaths(Status::Fading), "fading");
        assert!(!between_deaths(Status::Revived), "completing");
    }
}
