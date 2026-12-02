//! Talk lines at the player's death (a boss's last words) play to their end before the respawn,
//! which rebuilds the world and would cut them.

use super::talk_scripts::grid_blocks;
use super::*;

/// `now_ms` when the death step was first held for a talk line (0 = not holding).
pub(in crate::respawn) static TALK_WAIT_SINCE: AtomicU64 = AtomicU64::new(0);

pub(in crate::respawn) fn talk_man(base: usize) -> Option<usize> {
    mem::read::<usize>(base + TALK_MAN_SLOT)
        .filter(|&p| p != 0 && mem::read::<usize>(p) == Some(base + TALK_MAN_VTABLE))
}

fn talk_playing(base: usize) -> bool {
    talk_man(base)
        .and_then(|talk| mem::read::<u32>(talk + TALK_PLAYING))
        .is_some_and(|handle| handle != u32::MAX)
}

/// The death step waits while a line plays, up to [`TALK_WAIT_MAX_MS`] (`since` 0 = not waiting
/// yet).
pub(in crate::respawn) fn hold_for_talk(playing: bool, since: u64, now: u64) -> bool {
    playing && (since == 0 || now.saturating_sub(since) < TALK_WAIT_MAX_MS)
}

/// Whether a frame with no death pending ends the talk wait. Not while a death-timed cover tracks
/// the dying player: its own wait for the line runs before the death is pending, and the
/// [`TALK_WAIT_MAX_MS`] bound must count from there.
pub(in crate::respawn) fn talk_wait_ends(pending: bool, early_cover_idle: bool) -> bool {
    !pending && early_cover_idle
}

/// Frees the talk manager of a line still playing at the respawn. The world reset recreates the
/// characters; a "playing" handle that names the old speaker would keep the map from opening.
/// The voice itself is cut by the reset's block talk unload. Main thread.
pub(in crate::respawn) fn release_orphaned_talk(base: usize) -> bool {
    let Some(talk) = talk_man(base).filter(|_| talk_playing(base)) else {
        return false;
    };
    write(talk + TALK_PLAYING, &u32::MAX.to_le_bytes())
}

/// The entry's talk environment is intact and its speaker is the talk manager's playing handle
/// (`playing` low dword -1 = none).
pub(in crate::respawn) fn talk_entry_plays(
    env_vtable: Option<usize>,
    speaker: Option<u64>,
    playing: Option<u64>,
    base: usize,
) -> bool {
    env_vtable == Some(base + TALK_ENV_VTABLE)
        && playing.is_some_and(|playing| playing as u32 != u32::MAX)
        && speaker == playing
}

/// `cut_boss_voice_lines`: ends the talk line that plays with the game's own talk end. True when
/// a line was ended. Main thread, before the world reset (the talk end looks up the speaker).
pub(in crate::respawn) fn cut_playing_talk(base: usize) -> bool {
    let Some(ins) = talk_man(base).and_then(|talk| playing_talk_ins(base, talk)) else {
        return false;
    };
    type EndTalk = unsafe extern "system" fn(usize);
    // SAFETY: the entry bytes were checked before arming; main game thread, `ins` is the live talk
    // instance of a vtable-checked talk-script entry whose speaker is the playing handle, the
    // argument the game's own talk code passes.
    unsafe { std::mem::transmute::<usize, EndTalk>(base + END_TALK)(ins) };
    true
}

/// The talk instance of the line that plays, searched in the legacy blocks embedded in the talk
/// manager, then the open-world tiles' blocks (a boss outside a legacy dungeon talks from one of
/// those). Reads only.
pub(in crate::respawn) fn playing_talk_ins(base: usize, talk: usize) -> Option<usize> {
    let playing =
        mem::read::<u64>(talk + TALK_PLAYING).filter(|&playing| playing as u32 != u32::MAX)?;
    let block_ok = |block: usize| mem::read::<usize>(block) == Some(base + TALK_BLOCK_VTABLE);
    for index in 0..TALK_BLOCKS_MAX {
        let block = talk + TALK_BLOCKS + index * TALK_BLOCK_SIZE;
        if !block_ok(block) {
            break;
        }
        if let Some(ins) = playing_in_block(base, block, playing) {
            return Some(ins);
        }
    }
    let mut grid = [0_usize; GRID_BLOCKS_MAX];
    let found = grid_blocks(base, talk, &mut grid);
    grid.get(..found)
        .unwrap_or_default()
        .iter()
        .filter(|&&block| block != 0 && block_ok(block))
        .find_map(|&block| playing_in_block(base, block, playing))
}

fn playing_in_block(base: usize, block: usize, playing: u64) -> Option<usize> {
    let cap_ok = mem::read::<usize>(block + TALK_ENTRIES_CAP)
        .filter(|&cap| cap != 0)
        .and_then(mem::read::<usize>)
        == Some(base + TALK_ESD_CAP_VTABLE);
    let entries = mem::read::<usize>(block + TALK_ENTRIES).filter(|&p| p != 0)?;
    let count = mem::read::<u32>(block + TALK_ENTRY_COUNT)? as usize;
    if !cap_ok || count > TALK_ENTRIES_MAX {
        return None;
    }
    (0..count).find_map(|index| {
        let entry = entries + index * TALK_ENTRY_SIZE;
        let ins = mem::read::<usize>(entry + TALK_ENTRY_INS).filter(|&p| p != 0)?;
        let env_vtable = mem::read::<usize>(entry + TALK_ENTRY_ENV)
            .filter(|&p| p != 0)
            .and_then(mem::read::<usize>);
        talk_entry_plays(
            env_vtable,
            mem::read::<u64>(ins + TALK_INS_SPEAKER),
            Some(playing),
            base,
        )
        .then_some(ins)
    })
}

/// Holds the stock death step while a talk line plays. True while holding.
pub(in crate::respawn) fn wait_for_talk(base: usize) -> bool {
    let now = now_ms();
    let since = TALK_WAIT_SINCE.load(Relaxed);
    if hold_for_talk(talk_playing(base), since, now) {
        if since == 0 {
            TALK_WAIT_SINCE.store(now.max(1), Relaxed);
        }
        return true;
    }
    false
}
