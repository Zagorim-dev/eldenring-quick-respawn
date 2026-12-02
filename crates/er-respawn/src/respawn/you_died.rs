//! The "YOU DIED" time: the game's `MenuCommonParam` `soloPlayDeath_ToFadeOutTime`, set while
//! armed. The param is re-resolved and verified on every access, so a reloaded or freed param is
//! never written through a remembered address.

use std::sync::{Mutex, MutexGuard};

use super::*;

/// Counters behind the `you_died_*` fields of [`Snapshot`].
pub(super) static YOU_DIED_WRITES: AtomicU32 = AtomicU32::new(0);
pub(super) static YOU_DIED_RESTORES: AtomicU32 = AtomicU32::new(0);
pub(super) static YOU_DIED_RELOADS: AtomicU32 = AtomicU32::new(0);

/// Whether a write replaces a value someone else put there: we have a write outstanding (`ours`)
/// and the field no longer holds it.
pub(super) fn write_after_reload(current: Option<u32>, ours: u32) -> bool {
    ours != YOU_DIED_UNSET && current != Some(ours)
}
/// The field's value before our first write ([`YOU_DIED_UNSET`]: never written), and the value
/// we last wrote: the restore puts the first back only while the field still holds the second.
static YOU_DIED_BEFORE: AtomicU32 = AtomicU32::new(YOU_DIED_UNSET);
static YOU_DIED_OURS: AtomicU32 = AtomicU32::new(YOU_DIED_UNSET);
/// `SoloParamRepository` slot and vtable; its holders start at +0x80, stride 0x48 (count u32,
/// `ParamResCap*` at +8); `MenuCommonParam` is holder 143. `ParamResCap` (vtable) +0x80 ->
/// `FD4ParamResCap` +0x80 -> the param file: +0xa row count, +0x10 struct name offset, rows at
/// +0x40 (id u32, data offset u64 at +8). Row 0 field 0 = `soloPlayDeath_ToFadeOutTime` (f32,
/// stock 3.8).
const SOLO_PARAM_SLOT: usize = 0x3d88f78;
const SOLO_PARAM_VTABLE: usize = 0x2bba778;
pub(super) const PARAM_HOLDERS: usize = 0x80;
pub(super) const PARAM_HOLDER_STRIDE: usize = 0x48;
pub(super) const MENU_COMMON_PARAM_INDEX: usize = 143;
const PARAM_RES_CAP_VTABLE: usize = 0x2bb4ca8;
const PARAM_RES_CAP_DATA: usize = 0x80;
const PARAM_RES_DATA: usize = 0x80;
const PARAM_FILE_ROW_COUNT: usize = 0xa;
const PARAM_FILE_NAME_OFFSET: usize = 0x10;
const PARAM_FILE_ROWS: usize = 0x40;
pub(super) const MENU_COMMON_PARAM_NAME: &[u8; 21] = b"MENU_COMMON_PARAM_ST\0";
const SOLO_DEATH_TO_FADE_OUT: usize = 0;
/// Largest plausible row data offset in the param file.
const MAX_ROW_OFFSET: usize = 0x1000;

/// The verified `soloPlayDeath_ToFadeOutTime` field, or `None` if any check fails.
fn you_died_field(base: usize) -> Option<usize> {
    let repo = mem::read::<usize>(base + SOLO_PARAM_SLOT)
        .filter(|&p| p != 0 && mem::read::<usize>(p) == Some(base + SOLO_PARAM_VTABLE))?;
    let holder = repo + PARAM_HOLDERS + MENU_COMMON_PARAM_INDEX * PARAM_HOLDER_STRIDE;
    if mem::read::<u32>(holder) != Some(1) {
        return None;
    }
    let res_cap = mem::read::<usize>(holder + 8)
        .filter(|&p| p != 0 && mem::read::<usize>(p) == Some(base + PARAM_RES_CAP_VTABLE))?;
    let file = mem::read::<usize>(res_cap + PARAM_RES_CAP_DATA)
        .filter(|&p| p != 0)
        .and_then(|res| mem::read::<usize>(res + PARAM_RES_DATA))
        .filter(|&p| p != 0)?;
    let name_offset = usize::try_from(mem::read::<u64>(file + PARAM_FILE_NAME_OFFSET)?).ok()?;
    let name = mem::read::<[u8; 21]>(file.checked_add(name_offset)?)?;
    let row_count = mem::read::<u16>(file + PARAM_FILE_ROW_COUNT)?;
    let row_id = mem::read::<u32>(file + PARAM_FILE_ROWS)?;
    let data_offset = usize::try_from(mem::read::<u64>(file + PARAM_FILE_ROWS + 8)?).ok()?;
    (name == *MENU_COMMON_PARAM_NAME
        && row_count == 1
        && row_id == 0
        && data_offset < MAX_ROW_OFFSET)
        .then_some(file + data_offset + SOLO_DEATH_TO_FADE_OUT)
}

/// Serializes the param writes between the game thread and ours.
static YOU_DIED_LOCK: Mutex<()> = Mutex::new(());
/// Last [`maintain`] on the game thread (`now_ms`), which re-validates at most once a second.
static YOU_DIED_GAME_CHECK_MS: AtomicU64 = AtomicU64::new(0);
const YOU_DIED_GAME_CHECK_EVERY_MS: u64 = 1_000;

/// Takes [`YOU_DIED_LOCK`]: waits on our threads, gives up at once on the game thread.
fn you_died_lock() -> Option<MutexGuard<'static, ()>> {
    if main_thread() {
        YOU_DIED_LOCK.try_lock().ok()
    } else {
        YOU_DIED_LOCK.lock().ok()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum YouDiedStep {
    /// No verified field: write nothing.
    Skip,
    /// The field already holds our value.
    InPlace,
    Write,
}

pub(super) fn you_died_step(found: Option<usize>, current: Option<u32>, bits: u32) -> YouDiedStep {
    match (found, current) {
        (Some(_), Some(value)) if value == bits => YouDiedStep::InPlace,
        (Some(_), Some(_)) => YouDiedStep::Write,
        _ => YouDiedStep::Skip,
    }
}

/// `last` = 0: never checked.
pub(super) fn game_check_due(now: u64, last: u64) -> bool {
    last == 0 || now.saturating_sub(last) >= YOU_DIED_GAME_CHECK_EVERY_MS
}

/// Sets our "YOU DIED" time (game-wide param, read at each death). Any thread.
pub(super) fn apply_you_died(base: usize) {
    let bits = YOU_DIED_BITS.load(Relaxed);
    if bits == YOU_DIED_UNSET {
        return;
    }
    let Some(_guard) = you_died_lock() else {
        return;
    };
    let found = you_died_field(base);
    let current = found.and_then(mem::read::<u32>);
    match you_died_step(found, current, bits) {
        YouDiedStep::Skip | YouDiedStep::InPlace => {}
        YouDiedStep::Write => {
            if let Some(field) = found
                && write(field, &bits.to_le_bytes())
            {
                // The value before our first write (the game's own, or another mod's), kept
                // for `restore_you_died`.
                let ours = YOU_DIED_OURS.load(Relaxed);
                if let Some(before) = current
                    && before != ours
                {
                    YOU_DIED_BEFORE.store(before, Relaxed);
                }
                if write_after_reload(current, ours) {
                    YOU_DIED_RELOADS.fetch_add(1, Relaxed);
                }
                YOU_DIED_OURS.store(bits, Relaxed);
                YOU_DIED_WRITES.fetch_add(1, Relaxed);
            }
        }
    }
}

/// Only while the field still holds exactly what we wrote: a value another writer or a param
/// reload put there is left alone.
pub(super) fn restore_due(current: Option<u32>, ours: u32, before: u32) -> bool {
    ours != YOU_DIED_UNSET && before != YOU_DIED_UNSET && current == Some(ours) && ours != before
}

/// Puts back the value from before our first write. Any thread.
fn restore_you_died(base: usize) {
    let Some(_guard) = you_died_lock() else {
        return;
    };
    let ours = YOU_DIED_OURS.load(Relaxed);
    let before = YOU_DIED_BEFORE.load(Relaxed);
    let found = you_died_field(base);
    let current = found.and_then(mem::read::<u32>);
    if let Some(field) = found
        && restore_due(current, ours, before)
        && write(field, &before.to_le_bytes())
    {
        YOU_DIED_OURS.store(YOU_DIED_UNSET, Relaxed);
        YOU_DIED_RESTORES.fetch_add(1, Relaxed);
    }
}

/// Keeps our "YOU DIED" time in the game's param while the respawn is armed, and puts the param's
/// own value back otherwise. Call it often, from any thread: the game creates the param only once
/// a save has loaded, and a param reload resets it.
///
/// With `boss_only`, our time is in the param only while a boss health bar is up; only the game
/// thread decides then (it reads the bar).
pub fn maintain() {
    let boss_only = BOSS_ONLY.load(Relaxed);
    let main = main_thread();
    let mut ours_unset =
        !AUTO_ENABLED.load(Relaxed) || YOU_DIED_BITS.load(Relaxed) == YOU_DIED_UNSET;
    if ours_unset && YOU_DIED_OURS.load(Relaxed) == YOU_DIED_UNSET {
        return;
    }
    if boss_only && !ours_unset && !main {
        return;
    }
    if main {
        let now = now_ms();
        if !game_check_due(now, YOU_DIED_GAME_CHECK_MS.load(Relaxed)) {
            return;
        }
        YOU_DIED_GAME_CHECK_MS.store(now.max(1), Relaxed);
    }
    if boss_only && !ours_unset && !boss_bar_active(mem::exe_base()) {
        ours_unset = true;
    }
    if ours_unset {
        restore_you_died(mem::exe_base());
    } else {
        apply_you_died(mem::exe_base());
    }
}
