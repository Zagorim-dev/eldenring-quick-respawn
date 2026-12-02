//! Temporary event flags: the stock map setup clears the flag categories 2, 3 and 5 of every map
//! (the thousands digit of a map flag, such as 10002xxx, 10003xxx and 10005xxx for map 10_00)
//! before the blocks' events start. Those flags hold per-visit state, such as an NPC summon that
//! was used, so the resident revive clears them the same way.

use super::*;

/// What the last [`reset_temporary_flags`] did: 0 not run, 1 cleared, 2 the game's own guard
/// skipped it (as a stock load would), 3 the flag manager or its guard state was unavailable.
pub(in crate::respawn) static FLAG_RESET: AtomicU32 = AtomicU32::new(0);

/// Whether the stock map setup would clear the temporary flags: none of its GameMan blockers set
/// (`None`: a blocker is unreadable).
fn stock_resets_flags(game_man: usize) -> Option<bool> {
    for offset in GAME_MAN_FLAG_RESET_BLOCKERS {
        if mem::read::<u8>(game_man + offset)? != 0 {
            return Some(false);
        }
    }
    Some(true)
}

/// Clears the temporary event flags with the game's own reset, under the same conditions as the
/// stock map setup. Main thread, with the map events unloaded (they restart from the flags).
pub(in crate::respawn) fn reset_temporary_flags(base: usize, game_man: usize) {
    let lua_events = mem::read::<usize>(base + LUA_EVENT_SLOT).filter(|&p| p != 0);
    let flag_man = mem::read::<usize>(base + EVENT_FLAG_MAN_SLOT).filter(|&p| p != 0);
    let outcome = match (lua_events, flag_man, stock_resets_flags(game_man)) {
        (Some(_), Some(flag_man), Some(true)) => {
            type Reset = unsafe extern "system" fn(usize);
            // SAFETY: entry bytes were checked before arming. Main game thread with the event
            // scripts stopped, the same state the stock map setup calls it in; it only clears flag
            // storage owned by the live `CSEventFlagMan`.
            unsafe { std::mem::transmute::<usize, Reset>(base + RESET_TEMPORARY_FLAGS)(flag_man) };
            1
        }
        (Some(_), Some(_), Some(false)) => 2,
        _ => 3,
    };
    FLAG_RESET.store(outcome, Relaxed);
}
