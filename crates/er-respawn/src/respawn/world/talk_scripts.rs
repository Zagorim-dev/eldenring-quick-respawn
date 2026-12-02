//! Talk scripts (ESD) start again from their first state, as after a map load.
//!
//! The resident reset would keep them in whatever state the death left them: a buddy stone's
//! script only leaves its "summons allowed" state once the player is out of its range, so a
//! respawn in front of the fog gate would keep spirit summons on outside the arena.
//!
//! Covers the legacy maps' block talks embedded in the talk manager and the open-world tiles'
//! block talks, which the per-area grid talk keeps in a map. Per active block: the game's own
//! block release without the ESD file release, then its build and activation steps. A new script
//! sets its own talk range in its first steps, but the per-frame update steps a script only within
//! that range (default 17 m), so each rebuilt entry gets one update here with the default range
//! raised for that call only. Main thread, between the talk manager's updates.

use super::*;

/// What one restart did: blocks rebuilt, blocks whose build the game refused (left without talk
/// scripts, as a failed stock activation leaves them), entries that got their first update.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::respawn) struct TalkRestart {
    pub(in crate::respawn) rebuilt: u32,
    pub(in crate::respawn) refused: u32,
    pub(in crate::respawn) entries: u32,
}

/// [`TalkRestart`]'s `rebuilt` and `entries` of the last respawn.
pub(in crate::respawn) static TALK_BLOCKS_RESTARTED: AtomicU32 = AtomicU32::new(0);
pub(in crate::respawn) static TALK_SCRIPTS_RESTARTED: AtomicU32 = AtomicU32::new(0);

/// A block talk slot as read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::respawn) struct BlockTalk {
    pub(in crate::respawn) vtable_ok: bool,
    pub(in crate::respawn) state: u32,
    pub(in crate::respawn) built: bool,
    pub(in crate::respawn) has_file: bool,
    pub(in crate::respawn) count: usize,
    pub(in crate::respawn) entries: usize,
}

/// Only an active block whose entries were built from a loaded ESD file (the state the activation
/// leaves), with a sane entry table.
pub(in crate::respawn) fn restartable(block: BlockTalk) -> bool {
    block.vtable_ok
        && block.state == TALK_BLOCK_ACTIVE
        && block.built
        && block.has_file
        && block.count <= TALK_ENTRIES_MAX
        && (block.count == 0 || block.entries != 0)
}

fn read_block(base: usize, block: usize) -> Option<BlockTalk> {
    Some(BlockTalk {
        vtable_ok: mem::read::<usize>(block)? == base + TALK_BLOCK_VTABLE,
        state: mem::read::<u32>(block + TALK_BLOCK_STATE)?,
        built: mem::read::<u8>(block + TALK_BLOCK_BUILT)? != 0,
        has_file: mem::read::<usize>(block + TALK_ENTRIES_CAP)? != 0,
        count: mem::read::<u32>(block + TALK_ENTRY_COUNT)? as usize,
        entries: mem::read::<usize>(block + TALK_ENTRIES)?,
    })
}

type OneArg = unsafe extern "system" fn(usize) -> usize;

fn call(base: usize, rva: usize, arg: usize) -> usize {
    // SAFETY: every routine called through here had its entry bytes checked before arming; main
    // game thread; each gets the argument the game's own block release / activation passes it (a
    // built entry, an allocation, or a vtable-checked active block talk).
    unsafe { std::mem::transmute::<usize, OneArg>(base + rva)(arg) }
}

/// As the block release does. False when the array's heap has no free slot (only the entries
/// were freed).
fn free_entries(base: usize, block: usize, talk: BlockTalk) -> bool {
    for index in 0..talk.count {
        call(
            base,
            TALK_ENTRY_FREE,
            talk.entries + index * TALK_ENTRY_SIZE,
        );
    }
    if talk.entries != 0 {
        let heap = call(base, HEAP_OF, talk.entries);
        let Some(free) = mem::read::<usize>(heap)
            .filter(|&vtable| vtable != 0)
            .and_then(|vtable| mem::read::<usize>(vtable + HEAP_FREE_SLOT))
            .filter(|&free| free != 0)
        else {
            return false;
        };
        type Free = unsafe extern "system" fn(usize, usize);
        // SAFETY: the heap that owns the array (the game's own lookup), freed through its own
        // slot as the block release does; the entries in it were freed above.
        unsafe { std::mem::transmute::<usize, Free>(free)(heap, talk.entries) };
    }
    write(block + TALK_ENTRIES, &0_usize.to_le_bytes())
        && write(block + TALK_ENTRY_COUNT, &0_u32.to_le_bytes())
}

/// Rebuilds one block's scripts. `Some(true)` rebuilt, `Some(false)` the build was refused (the
/// block is marked deactivated, as the activation does then), `None` left untouched.
fn rebuild_block(base: usize, block: usize) -> Option<bool> {
    let talk = read_block(base, block).filter(|&talk| restartable(talk))?;
    if !free_entries(base, block, talk) {
        return None;
    }
    call(base, TALK_RELEASE_STEP, block);
    if call(base, TALK_BUILD, block) as u8 == 0 {
        write(
            block + TALK_BLOCK_STATE,
            &TALK_BLOCK_DEACTIVATED.to_le_bytes(),
        );
        return Some(false);
    }
    write(block + TALK_BLOCK_BUILT, &[1]);
    write(block + TALK_BLOCK_STATE, &TALK_BLOCK_ACTIVE.to_le_bytes());
    call(base, TALK_ACTIVATE_STEP, block);
    Some(true)
}

/// Gives every entry of a rebuilt block its first update with the default range raised (restored
/// before returning). Returns the entries updated.
fn first_steps(base: usize, talk_man: usize, blocks: &[usize]) -> u32 {
    let range = talk_man + TALK_DEFAULT_RANGE;
    let Some(old) = mem::read::<f32>(range) else {
        return 0;
    };
    if !write(range, &TALK_FIRST_STEP_RANGE.to_le_bytes()) {
        return 0;
    }
    type Update = unsafe extern "system" fn(usize, f32);
    let mut updated = 0;
    for &block in blocks {
        let Some(talk) = read_block(base, block).filter(|&talk| restartable(talk)) else {
            continue;
        };
        for index in 0..talk.count {
            // SAFETY: entry bytes checked before arming; main thread outside the talk manager's
            // update; a freshly built entry of an active block, with dt 0 (no time passes).
            unsafe {
                std::mem::transmute::<usize, Update>(base + TALK_ENTRY_UPDATE)(
                    talk.entries + index * TALK_ENTRY_SIZE,
                    0.0,
                );
            }
            updated += 1;
        }
    }
    write(range, &old.to_le_bytes());
    updated
}

/// The values of a `std::map` (MSVC tree) given its head node, written to `out`; returns how
/// many. Bounded in nodes visited and depth, so a torn or cyclic tree ends the walk.
pub(in crate::respawn) fn map_values(head: usize, out: &mut [usize]) -> usize {
    const DEPTH: usize = 64;
    let mut stack = [0_usize; DEPTH];
    let mut depth = 0;
    let mut found = 0;
    if let Some(root) = mem::read::<usize>(head + MAP_NODE_PARENT) {
        stack[0] = root;
        depth = 1;
    }
    let mut visits = 0;
    while depth > 0 && found < out.len() && visits < 4 * GRID_BLOCKS_MAX {
        visits += 1;
        depth -= 1;
        let node = stack[depth];
        if node == 0 || node == head || mem::read::<u8>(node + MAP_NODE_IS_NIL) != Some(0) {
            continue;
        }
        let Some(value) = mem::read::<usize>(node + MAP_NODE_VALUE) else {
            continue;
        };
        out[found] = value;
        found += 1;
        for child in [MAP_NODE_LEFT, MAP_NODE_RIGHT] {
            if depth < DEPTH
                && let Some(next) = mem::read::<usize>(node + child)
            {
                stack[depth] = next;
                depth += 1;
            }
        }
    }
    found
}

/// The open-world tiles' block talks: the map values of every `CSWorldGridAreaTalk` among the
/// talk manager's area talks. Written to `out`; returns how many.
pub(in crate::respawn) fn grid_blocks(base: usize, talk_man: usize, out: &mut [usize]) -> usize {
    let areas = mem::read::<u32>(talk_man + TALK_AREA_COUNT)
        .map_or(0, |count| count as usize)
        .min(TALK_AREAS_MAX);
    let mut found = 0;
    for index in 0..areas {
        let Some(area) = mem::read::<usize>(talk_man + TALK_AREAS + index * 8) else {
            continue;
        };
        if area == 0 || mem::read::<usize>(area) != Some(base + GRID_AREA_TALK_VTABLE) {
            continue;
        }
        let Some(head) = mem::read::<usize>(area + GRID_AREA_BLOCKS).filter(|&head| head != 0)
        else {
            continue;
        };
        found += map_values(head, out.get_mut(found..).unwrap_or_default());
    }
    found
}

/// Main thread, after the world reset and the map scripts' restart, while the player is not
/// talking (the death ended any talk).
pub(in crate::respawn) fn restart_talk_scripts(base: usize) -> TalkRestart {
    let mut result = TalkRestart::default();
    let Some(talk_man) = talk_man(base) else {
        return result;
    };
    let slots = mem::read::<u32>(talk_man + TALK_BLOCK_COUNT)
        .map_or(0, |count| count as usize)
        .min(TALK_BLOCKS_MAX);
    let mut blocks = [0_usize; TALK_BLOCKS_MAX + GRID_BLOCKS_MAX];
    for (index, slot) in blocks.iter_mut().take(slots).enumerate() {
        *slot = talk_man + TALK_BLOCKS + index * TALK_BLOCK_SIZE;
    }
    // Collected before any rebuild.
    let grid = grid_blocks(base, talk_man, blocks.get_mut(slots..).unwrap_or_default());
    let mut rebuilt = [0_usize; TALK_BLOCKS_MAX + GRID_BLOCKS_MAX];
    for &block in blocks.get(..slots + grid).unwrap_or_default() {
        match rebuild_block(base, block) {
            Some(true) => {
                if let Some(slot) = rebuilt.get_mut(result.rebuilt as usize) {
                    *slot = block;
                }
                result.rebuilt += 1;
            }
            Some(false) => result.refused += 1,
            None => {}
        }
    }
    let done = rebuilt.get(..result.rebuilt as usize).unwrap_or_default();
    result.entries = first_steps(base, talk_man, done);
    TALK_BLOCKS_RESTARTED.store(result.rebuilt, Relaxed);
    TALK_SCRIPTS_RESTARTED.store(result.entries, Relaxed);
    result
}
