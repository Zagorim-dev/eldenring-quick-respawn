//! The death count. Only the game's death handler raises it, and it skips the raise for some
//! deaths (a session with more than one member, as with a summoned NPC). The revive adds the one
//! the handler skipped. Main thread.

use super::*;

/// The count read while the handler's bit was clear, so before the death being respawned
/// (u64::MAX: unknown). The handler raises the count as it sets its bit.
static DEATHS_BEFORE: AtomicU64 = AtomicU64::new(u64::MAX);

/// The Lua event proxy's flags.
fn handler_flags(base: usize) -> Option<u32> {
    lua_proxy(base).and_then(|proxy| mem::read::<u32>(proxy + LUA_FLAGS))
}

fn deaths(base: usize) -> Option<u32> {
    slot_pointer(base + GAME_DATA_SLOT)
        .and_then(|game_data| mem::read::<u32>(game_data + GAME_DATA_DEATHS))
}

/// Called every death update.
pub(in crate::respawn) fn note_deaths(base: usize) {
    if handler_flags(base).is_some_and(|flags| flags & DEATH_HANDLED_BIT == 0)
        && let Some(count) = deaths(base)
    {
        DEATHS_BEFORE.store(u64::from(count), Relaxed);
    }
}

/// The handler has run (its bit set) and the count is still the one read before it.
pub(in crate::respawn) fn death_uncounted(
    before: u64,
    now: Option<u32>,
    flags: Option<u32>,
) -> bool {
    flags.is_some_and(|flags| flags & DEATH_HANDLED_BIT != 0)
        && now.is_some_and(|now| u64::from(now) == before)
}

/// At the revive: counts the death with the game's own adder if the handler did not. True when
/// it added one.
pub(in crate::respawn) fn count_uncounted_death(base: usize) -> bool {
    let before = DEATHS_BEFORE.swap(u64::MAX, Relaxed);
    if !death_uncounted(before, deaths(base), handler_flags(base)) {
        return false;
    }
    type AddDeaths = unsafe extern "system" fn(u32);
    // SAFETY: the entry bytes were checked before arming; main game thread. The adder only reads
    // the GameDataMan slot (null-checked) and adds to its death count, as the handler calls it.
    unsafe { std::mem::transmute::<usize, AddDeaths>(base + ADD_DEATHS)(1) };
    true
}
