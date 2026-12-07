//! Map event scripts (EMEVD): stopped before the world reset and started again after it, as a
//! stock block unload and load do, so every encounter re-initialises from the saved flags. Main
//! thread only, outside the event system's update.

use super::*;

/// Adds each block id once (skipping common.emevd's -1); returns the new count, or `None` when a
/// new block does not fit.
pub(in crate::respawn) fn push_block(
    blocks: &mut [u32; EVENT_BLOCKS_MAX],
    count: usize,
    block: u32,
) -> Option<usize> {
    let known = blocks
        .get(..count)
        .is_some_and(|seen| seen.contains(&block));
    if block == u32::MAX || known {
        return Some(count);
    }
    *blocks.get_mut(count)? = block;
    Some(count + 1)
}

/// Distinct blocks that own live or pending event instances (common.emevd excluded).
pub(in crate::respawn) struct EventBlocks {
    blocks: [u32; EVENT_BLOCKS_MAX],
    count: usize,
    /// More distinct blocks than [`EVENT_BLOCKS_MAX`]: the list is partial.
    pub(in crate::respawn) overflow: bool,
    /// A list could not be walked to its end (unreadable, or it loops): blocks may be missing.
    pub(in crate::respawn) truncated: bool,
}

impl EventBlocks {
    pub(in crate::respawn) fn ids(&self) -> &[u32] {
        self.blocks.get(..self.count).unwrap_or_default()
    }

    pub(in crate::respawn) fn complete(&self) -> bool {
        !self.overflow && !self.truncated
    }
}

/// Each walk is bounded by [`EMK_LIST_LIMIT`]. `read_ptr` / `read_u32` read the game (or a test
/// fake).
pub(in crate::respawn) fn collect_event_blocks(
    heads: [usize; 2],
    read_ptr: impl Fn(usize) -> Option<usize>,
    read_u32: impl Fn(usize) -> Option<u32>,
) -> EventBlocks {
    let mut found = EventBlocks {
        blocks: [0; EVENT_BLOCKS_MAX],
        count: 0,
        overflow: false,
        truncated: false,
    };
    for head in heads {
        if !walk_list(&mut found, head, &read_ptr, &read_u32) {
            found.truncated = true;
        }
    }
    found
}

/// False when the walk could not reach the list's end.
fn walk_list(
    found: &mut EventBlocks,
    head: usize,
    read_ptr: &impl Fn(usize) -> Option<usize>,
    read_u32: &impl Fn(usize) -> Option<u32>,
) -> bool {
    let Some(mut node) = read_ptr(head) else {
        return false;
    };
    for _ in 0..EMK_LIST_LIMIT {
        if node == 0 {
            return true;
        }
        let (Some(block), Some(next)) = (
            read_u32(node + EMK_EVENT_BLOCK),
            read_ptr(node + EMK_EVENT_NEXT),
        ) else {
            return false;
        };
        match push_block(&mut found.blocks, found.count, block) {
            Some(count) => found.count = count,
            None => found.overflow = true,
        }
        node = next;
    }
    node == 0
}

pub(in crate::respawn) fn event_blocks(emk: usize) -> EventBlocks {
    collect_event_blocks([emk + EMK_LIVE, emk + EMK_PENDING], mem::read, mem::read)
}

/// A block that has event instances now but had none right after our unload was started by
/// something else (a stock load that kept the world object): starting it again would run its init
/// events twice. A `residual` block cannot be told apart that way and is restarted.
pub(in crate::respawn) fn should_reload(block: u32, running: &[u32], residual: bool) -> bool {
    residual || !running.contains(&block)
}

pub(in crate::respawn) fn emk_system(base: usize) -> Option<usize> {
    mem::read::<usize>(base + EMK_SYSTEM_SLOT).filter(|&p| p != 0)
}

/// Stopped blocks that had left the world when the last respawn restarted the scripts, the first
/// of them and its [`BlockRecord::code`] (1 or 2).
pub(in crate::respawn) static EVENT_BLOCKS_UNLOADED: AtomicU32 = AtomicU32::new(0);
pub(in crate::respawn) static EVENT_BLOCK_UNLOADED: AtomicU32 = AtomicU32::new(0);
pub(in crate::respawn) static EVENT_BLOCK_UNLOADED_WHY: AtomicU32 = AtomicU32::new(0);
/// The first block the last restart left stopped (0 = none).
pub(in crate::respawn) static EVENT_BLOCK_STOPPED: AtomicU32 = AtomicU32::new(0);

/// The last stop and restart, for the log: blocks with scripts, blocks stopped, the first block
/// not stopped and why ([`BlockRecord::code`]), blocks started again, blocks found running
/// already and the first of them.
pub(in crate::respawn) static EVENT_RESTART: [AtomicU32; 7] = [const { AtomicU32::new(0) }; 7];

fn note(slot: usize, value: u32) {
    if let Some(cell) = EVENT_RESTART.get(slot) {
        cell.store(value, Relaxed);
    }
}

/// A new stop begins: nothing of the previous respawn's restart is reported for this one.
fn clear_notes() {
    for cell in &EVENT_RESTART {
        cell.store(0, Relaxed);
    }
    for cell in [
        &EVENT_BLOCKS_UNLOADED,
        &EVENT_BLOCK_UNLOADED,
        &EVENT_BLOCK_UNLOADED_WHY,
        &EVENT_BLOCK_STOPPED,
    ] {
        cell.store(0, Relaxed);
    }
    super::collision::clear_collision_notes();
}

fn as_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// What the map owner holds for a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::respawn) enum BlockRecord {
    /// The loaded record the native per-block event functions take.
    Loaded(usize),
    /// No record (`record` false), or the block's own record that is not loaded: the block has
    /// no scripts to run, and the game's block load starts them when it comes back.
    Unloaded { record: bool },
    /// A record that does not read as this block's.
    Unusable,
}

impl BlockRecord {
    /// 0 loaded, 1 no record, 2 a record that is not loaded, 3 unusable.
    pub(in crate::respawn) fn code(self) -> u32 {
        match self {
            Self::Loaded(_) => 0,
            Self::Unloaded { record: false } => 1,
            Self::Unloaded { record: true } => 2,
            Self::Unusable => 3,
        }
    }
}

/// `info` is the lookup's result (0 = none); the other values are read from it.
pub(in crate::respawn) fn classify_record(
    info: usize,
    vtable_ok: bool,
    id: Option<u32>,
    loaded: Option<u8>,
    block: u32,
) -> BlockRecord {
    if info == 0 {
        return BlockRecord::Unloaded { record: false };
    }
    match (vtable_ok && id == Some(block), loaded) {
        (true, Some(0)) => BlockRecord::Unloaded { record: true },
        (true, Some(_)) => BlockRecord::Loaded(info),
        _ => BlockRecord::Unusable,
    }
}

fn block_record(base: usize, owner: usize, block: u32) -> BlockRecord {
    // SAFETY: the checked entry; the live owner was validated by `map_owner` on this thread.
    let info = unsafe { std::mem::transmute::<usize, LookupArea>(base + AREA_INFO)(owner, &block) };
    if info == 0 {
        return BlockRecord::Unloaded { record: false };
    }
    classify_record(
        info,
        mem::read::<usize>(info) == Some(base + BLOCK_INFO_VTABLE),
        mem::read::<u32>(info + BLOCK_INFO_ID),
        mem::read::<u8>(info + BLOCK_INFO_LOADED),
        block,
    )
}

type BlockEvents = unsafe extern "system" fn(usize, usize);

/// An open-world tile larger than one map block (the low digit of its id is its size level).
/// The game stops and starts its scripts with the tile pair, not the block pair.
pub(in crate::respawn) fn spans_blocks(block: u32) -> bool {
    (block >> 24).wrapping_sub(OVERWORLD_AREA_FIRST) < OVERWORLD_AREAS && block & 0xf != 0
}

fn stop_entry(block: u32) -> usize {
    if spans_blocks(block) {
        EMK_UNLOAD_TILE
    } else {
        EMK_UNLOAD_BLOCK
    }
}

fn start_entry(block: u32) -> usize {
    if spans_blocks(block) {
        EMK_LOAD_TILE
    } else {
        EMK_LOAD_BLOCK
    }
}

/// Stops every map's event scripts as the stock world teardown does (the boss fight scripts stop
/// with them) and remembers the blocks for [`reload_block_events`].
pub(in crate::respawn) fn unload_block_events(base: usize, world: usize) {
    clear_notes();
    let (Some(emk), Some(owner)) = (emk_system(base), map_owner(base, world)) else {
        return;
    };
    // Eligibility refused a partial instance list on this frame, so every block is listed.
    let found = event_blocks(emk);
    let mut unloaded = 0;
    let mut unmatched = (0, 0);
    for &block in found.ids() {
        // Without a record the block is not stopped: nothing needs restarting.
        let record = block_record(base, owner, block);
        let BlockRecord::Loaded(info) = record else {
            if unmatched.1 == 0 {
                unmatched = (block, record.code());
            }
            continue;
        };
        let Some(slot) = EVENT_BLOCKS.get(unloaded) else {
            break;
        };
        // SAFETY: entry bytes checked before arming; the stock unload passes this same singleton
        // and loaded block record on the main thread.
        unsafe { std::mem::transmute::<usize, BlockEvents>(base + stop_entry(block))(emk, info) };
        slot.store(block, Relaxed);
        unloaded += 1;
    }
    // What the unload left behind, for `should_reload`.
    let after = event_blocks(emk);
    for (slot, residual) in EVENT_BLOCKS
        .iter()
        .zip(&EVENT_BLOCK_RESIDUAL)
        .take(unloaded)
    {
        residual.store(after.ids().contains(&slot.load(Relaxed)), Relaxed);
    }
    note(0, as_u32(found.ids().len()));
    note(1, as_u32(unloaded));
    note(2, unmatched.0);
    note(3, unmatched.1);
    EVENT_WORLD.store(world, Relaxed);
    EVENT_BLOCK_COUNT.store(unloaded, Relaxed);
}

/// Whether `saved` (a `WORLD_SLOT` value, 0 = none) is still the live world. A different world
/// (quit to title, a stock reload) loads its blocks' events and places its player itself.
pub(in crate::respawn) fn same_live_world(saved: usize, current: Option<usize>) -> bool {
    saved != 0 && current == Some(saved)
}

/// Bit of [`EventReloadError::detail`] set when nothing could be read (the low byte holds the
/// number of blocks left stopped, at most [`EVENT_BLOCKS_MAX`]).
pub(in crate::respawn) const EVENTS_UNREADABLE: u32 = 0x100;
const _: () = assert!(EVENT_BLOCKS_MAX < EVENTS_UNREADABLE as usize);

/// Why map scripts the revive stopped could not all be started again. The caller must hand the
/// death to the game's loading respawn, whose load starts every block's scripts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::respawn) enum EventReloadError {
    /// The event system, the map owner or the running-instance lists could not be read: none of
    /// the `stopped` blocks was restarted.
    Unreadable { stopped: usize },
    /// `stopped` blocks had no usable loaded-block record.
    Unresolved { stopped: usize },
}

impl EventReloadError {
    /// The detail of [`FailStage::EventsNotRestarted`].
    pub(in crate::respawn) fn detail(self) -> u32 {
        let (stopped, flag) = match self {
            Self::Unreadable { stopped } => (stopped, EVENTS_UNREADABLE),
            Self::Unresolved { stopped } => (stopped, 0),
        };
        u32::try_from(stopped).map_or(u32::MAX, |stopped| stopped | flag)
    }
}

/// What became of the stopped blocks. `started` got their scripts back; `running` were started
/// by the game meanwhile; `unloaded` left the world during the reset (the player respawned
/// elsewhere) and need no restart; `stopped` have an unusable record and stay without scripts.
/// Each `first_*` is the first such block (0 = none); `first_unloaded_why` is its
/// [`BlockRecord::code`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::respawn) struct Restarted {
    pub(in crate::respawn) started: u32,
    pub(in crate::respawn) running: u32,
    pub(in crate::respawn) first_running: u32,
    pub(in crate::respawn) unloaded: u32,
    pub(in crate::respawn) first_unloaded: u32,
    pub(in crate::respawn) first_unloaded_why: u32,
    pub(in crate::respawn) stopped: usize,
    pub(in crate::respawn) first_stopped: u32,
}

/// `saved` holds `(block, residual)`; `restart` starts a block's scripts when its record is
/// loaded and returns what it found.
pub(in crate::respawn) fn restart_blocks(
    saved: impl IntoIterator<Item = (u32, bool)>,
    running: &[u32],
    mut restart: impl FnMut(u32) -> BlockRecord,
) -> Restarted {
    let mut result = Restarted::default();
    for (block, residual) in saved {
        if !should_reload(block, running, residual) {
            if result.running == 0 {
                result.first_running = block;
            }
            result.running += 1;
            continue;
        }
        let record = restart(block);
        match record {
            BlockRecord::Loaded(_) => result.started += 1,
            BlockRecord::Unloaded { .. } => {
                if result.unloaded == 0 {
                    result.first_unloaded = block;
                    result.first_unloaded_why = record.code();
                }
                result.unloaded += 1;
            }
            BlockRecord::Unusable => {
                if result.stopped == 0 {
                    result.first_stopped = block;
                }
                result.stopped += 1;
            }
        }
    }
    result
}

/// Starts the remembered blocks' event scripts again as a stock block load does (events 50 and 0
/// initialise every event from the saved flags). Called once the world reset has recreated the
/// block characters, and on every failure path.
///
/// The saved list is taken whatever the outcome; a block left stopped is not retried. On an
/// error some block is still without its scripts, so the respawn must not complete.
pub(in crate::respawn) fn reload_block_events(base: usize) -> Result<(), EventReloadError> {
    let count = EVENT_BLOCK_COUNT.swap(0, Relaxed);
    let saved_world = EVENT_WORLD.swap(0, Relaxed);
    let current = world(base);
    if count == 0 || !same_live_world(saved_world, current) {
        return Ok(());
    }
    let unreadable = EventReloadError::Unreadable { stopped: count };
    let emk = emk_system(base).ok_or(unreadable)?;
    let owner = current
        .and_then(|world| map_owner(base, world))
        .ok_or(unreadable)?;
    // A partial list could miss a block the game already restarted, which would then start twice.
    let running = event_blocks(emk);
    if !running.complete() {
        return Err(unreadable);
    }
    let saved = EVENT_BLOCKS
        .iter()
        .zip(&EVENT_BLOCK_RESIDUAL)
        .take(count)
        .map(|(block, residual)| (block.load(Relaxed), residual.load(Relaxed)));
    let result = restart_blocks(saved, running.ids(), |block| {
        let record = block_record(base, owner, block);
        if let BlockRecord::Loaded(info) = record {
            // Before its scripts start: their first events switch parts from the load state.
            super::collision::reset_collision_before_restart(base, block);
            // SAFETY: entry bytes checked before arming; same arguments as the stock block load.
            unsafe {
                std::mem::transmute::<usize, BlockEvents>(base + start_entry(block))(emk, info)
            };
        }
        record
    });
    note(4, result.started);
    note(5, result.running);
    note(6, result.first_running);
    EVENT_BLOCKS_UNLOADED.store(result.unloaded, Relaxed);
    EVENT_BLOCK_UNLOADED.store(result.first_unloaded, Relaxed);
    EVENT_BLOCK_UNLOADED_WHY.store(result.first_unloaded_why, Relaxed);
    EVENT_BLOCK_STOPPED.store(result.first_stopped, Relaxed);
    match result.stopped {
        0 => Ok(()),
        stopped => Err(EventReloadError::Unresolved { stopped }),
    }
}

/// [`reload_block_events`] on a path that already hands the death to the game: a block left
/// stopped gets its scripts back from that load.
pub(in crate::respawn) fn reload_block_events_on_failure(base: usize) {
    let _ = reload_block_events(base);
}
