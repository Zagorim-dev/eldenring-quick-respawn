//! Bosses come back fresh, as a map load builds them. The world reset keeps every character in
//! place and its next block setup rebuilds only those its respawn check allows; a boss whose
//! NpcParam disables respawn would keep its HP, effects and phase. The characters on the boss bars
//! still alive are noted just before the reset, and the hooked check allows them. The check runs
//! on whichever thread sets the blocks up: the hook reads atomics and the character's NpcParam id.

use std::sync::atomic::Ordering::{Acquire, Release};

use super::*;

/// The characters noted for this reset (0 = none) and their NpcParam ids.
static NOTED: [AtomicUsize; BOSS_SLOT_COUNT] = [const { AtomicUsize::new(0) }; BOSS_SLOT_COUNT];
static NOTED_PARAMS: [AtomicU32; BOSS_SLOT_COUNT] = [const { AtomicU32::new(0) }; BOSS_SLOT_COUNT];
/// One bit per noted slot whose check the hook turned to yes.
static REBUILT: AtomicU32 = AtomicU32::new(0);

pub(in crate::respawn) fn noted_slot(noted: &[usize], chr: usize) -> Option<usize> {
    if chr == 0 {
        return None;
    }
    noted.iter().position(|&noted| noted == chr)
}

/// Notes the boss-bar characters for the reset about to run. Main thread, before the reset.
pub(in crate::respawn) fn note_bosses(base: usize, world: usize) {
    forget_bosses();
    if ORIGINAL_RESPAWN_CHECK.load(Relaxed) == 0 {
        return;
    }
    type Lookup = unsafe extern "system" fn(usize, *const u64) -> usize;
    for (index, handle) in boss_bar_handles(base).into_iter().enumerate() {
        if handle == u64::MAX {
            continue;
        }
        // SAFETY: the checked entry; main game thread with the live WorldChrMan. It only searches
        // the character sets.
        let chr =
            unsafe { std::mem::transmute::<usize, Lookup>(base + CHR_BY_HANDLE)(world, &handle) };
        // A boss already defeated stays as the game keeps it.
        let alive = chr != 0
            && data_module(chr)
                .and_then(|data| mem::read::<i32>(data + DATA_HP))
                .is_some_and(|hp| hp > 0);
        let Some(param) = alive
            .then(|| mem::read::<u32>(chr + CHR_NPC_PARAM))
            .flatten()
        else {
            continue;
        };
        if let (Some(slot), Some(id)) = (NOTED.get(index), NOTED_PARAMS.get(index)) {
            id.store(param, Relaxed);
            // Publishes the id with it.
            slot.store(chr, Release);
        }
    }
}

/// Ends this reset's override; the check is the game's own again.
pub(in crate::respawn) fn forget_bosses() {
    for slot in &NOTED {
        slot.store(0, Relaxed);
    }
    REBUILT.store(0, Relaxed);
}

pub(in crate::respawn) fn bosses_noted() -> u32 {
    let noted = NOTED.iter().filter(|slot| slot.load(Relaxed) != 0).count();
    u32::try_from(noted).unwrap_or(u32::MAX)
}

/// Noted bosses the hook let the reset rebuild.
pub(in crate::respawn) fn bosses_rebuilt() -> u32 {
    REBUILT.load(Relaxed).count_ones()
}

/// Whether `chr` is a noted boss still holding its noted NpcParam.
fn rebuild_noted(chr: usize) -> bool {
    let noted: [usize; BOSS_SLOT_COUNT] =
        std::array::from_fn(|index| NOTED.get(index).map_or(0, |slot| slot.load(Acquire)));
    let Some(index) = noted_slot(&noted, chr) else {
        return false;
    };
    let same = NOTED_PARAMS
        .get(index)
        .is_some_and(|id| mem::read::<u32>(chr + CHR_NPC_PARAM) == Some(id.load(Relaxed)));
    if same {
        let bit = u32::try_from(index)
            .ok()
            .and_then(|index| 1_u32.checked_shl(index));
        REBUILT.fetch_or(bit.unwrap_or(0), Relaxed);
    }
    same
}

pub(in crate::respawn) unsafe extern "system" fn respawn_check_hook(chr: usize) -> u32 {
    type Check = unsafe extern "system" fn(usize) -> u32;
    // SAFETY: the installer publishes the trampoline before replacing the entry.
    let original: Check = unsafe { std::mem::transmute(ORIGINAL_RESPAWN_CHECK.load(Acquire)) };
    // SAFETY: forwards the original argument unchanged.
    let respawns = unsafe { original(chr) };
    if respawns != 0 {
        return respawns;
    }
    match std::panic::catch_unwind(|| rebuild_noted(chr)) {
        Ok(true) => 1,
        _ => respawns,
    }
}
