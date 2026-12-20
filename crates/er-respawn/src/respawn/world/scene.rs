//! Scene state a map load rebuilds: the forced weather, the areas' event sky (gparam) overrides
//! and each character's "special standby ended" flag. An evergaol fight forces its weather and a
//! black sky; a kept world would keep both, and characters the reset keeps unrebuilt would keep
//! their standby flag. Main thread, after the world reset and before the block scripts restart.

use super::*;

/// The last reset: standby flags cleared, sky overrides cleared, weather action (see
/// [`WeatherAction::code`]), the forced id, and sky overrides skipped (a request already pending).
pub(in crate::respawn) static SCENE_RESET: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];

/// What the weather reset did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::respawn) enum WeatherAction {
    /// Already what a load would leave.
    Unchanged,
    /// The force was ended.
    Cleared,
    /// This id was forced.
    Forced(u16),
    /// Not reset: the game's request mailbox was locked or busy, or the weather or the lot event
    /// could not be read.
    Skipped,
    /// Not reset: there is no weather object.
    Missing,
}

impl WeatherAction {
    /// The log code (0 unchanged, 1 cleared, 2 forced, 3 skipped, 4 no weather object) and id.
    pub(in crate::respawn) fn code(self) -> (u32, u32) {
        match self {
            Self::Unchanged => (0, 0),
            Self::Cleared => (1, 0),
            Self::Forced(id) => (2, u32::from(id)),
            Self::Skipped => (3, 0),
            Self::Missing => (4, 0),
        }
    }

    fn posted(id: u16) -> Self {
        if id == WEATHER_CLEAR {
            Self::Cleared
        } else {
            Self::Forced(id)
        }
    }
}

/// One EMEVD instruction with the start of its arguments.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::respawn) struct Instruction {
    pub(in crate::respawn) bank: u32,
    pub(in crate::respawn) id: u32,
    pub(in crate::respawn) args: [u8; 12],
}

const IF_WEATHER_LOT: (u32, u32) = (3, 37);
const CHANGE_WEATHER: (u32, u32) = (2003, 68);
const LABEL: (u32, u32) = (1014, 1);
const END: (u32, u32) = (1000, 4);
/// Change Weather's "back to normal" type.
const WEATHER_TYPE_CLEAR: u8 = 255;

/// The weather id of an EMEVD weather type, as the Change Weather command maps it (the game's
/// mapper, unknown types included: they give 0, so the event's own force was 0 too).
pub(in crate::respawn) fn weather_type_id(kind: u8) -> u16 {
    match kind {
        1 => 20,
        2 => 40,
        3 => 30,
        4 => 50,
        5 => 1,
        6 => 10,
        7 => 11,
        8 => 21,
        9 => 31,
        10 => 41,
        11 => 51,
        12 => 60,
        15 => 52,
        16..=23 => 81 + u16::from(kind - 16),
        _ => 0,
    }
}

/// The weather type the lot event holds forced, from the instructions before its next one (oldest
/// first): it waits on "weather lot inactive" (main group, state off) after a Change Weather of
/// the same block.
pub(in crate::respawn) fn lot_force(before: &[Instruction]) -> Option<u8> {
    let (waiting, earlier) = before.split_last()?;
    let [group, ..] = waiting.args;
    let state = waiting.args.get(8).copied()?;
    if (waiting.bank, waiting.id) != IF_WEATHER_LOT || group != 0 || state != 0 {
        return None;
    }
    for instruction in earlier.iter().rev() {
        match (instruction.bank, instruction.id) {
            CHANGE_WEATHER => {
                let [kind, ..] = instruction.args;
                return (kind != WEATHER_TYPE_CLEAR).then_some(kind);
            }
            LABEL | END => return None,
            _ => {}
        }
    }
    None
}

/// The weather request that leaves what a load would: the lot event's weather forced, else no
/// force. `None` when the weather already is that.
pub(in crate::respawn) fn weather_request(
    forced: bool,
    current: u16,
    lot: Option<u16>,
) -> Option<u16> {
    match lot {
        Some(id) if forced && current == id => None,
        Some(id) => Some(id),
        None => forced.then_some(WEATHER_CLEAR),
    }
}

/// The event flags with the standby-ended bit off, or `None` when it is already off.
pub(in crate::respawn) fn standby_cleared(flags: u32) -> Option<u32> {
    (flags & STANDBY_ENDED != 0).then_some(flags & !STANDBY_ENDED)
}

/// Whether a character's standby flag is reset: only in a block whose scripts restart, as a load
/// rebuilds that block's characters and starts its scripts; a character elsewhere keeps its
/// scripts and its flag. An unreadable block keeps the flag.
pub(in crate::respawn) fn standby_resets(restarting: &[u32], block: Option<u32>) -> bool {
    block.is_some_and(|block| restarting.contains(&block))
}

/// Resets all three; returns nothing, the counts go to [`SCENE_RESET`]. Before the block scripts
/// restart: the list of blocks to restart is still saved.
pub(in crate::respawn) fn reset_scene(base: usize) {
    let restarting: Vec<u32> = EVENT_BLOCKS
        .iter()
        .take(EVENT_BLOCK_COUNT.load(Relaxed))
        .map(|block| block.load(Relaxed))
        .collect();
    let standby = clear_standby_flags(base, &restarting);
    let (sky, sky_skipped) = clear_sky_overrides(base);
    let (action, id) = reset_weather(base).code();
    for (cell, value) in SCENE_RESET
        .iter()
        .zip([standby, sky, action, id, sky_skipped])
    {
        cell.store(value, Relaxed);
    }
}

/// The characters of a ChrSet entry table (16-byte entries, the character first), empty slots
/// skipped.
pub(in crate::respawn) fn set_characters(table: &[u8]) -> impl Iterator<Item = usize> + '_ {
    table
        .as_chunks::<CHR_SET_ENTRY_SIZE>()
        .0
        .iter()
        .filter_map(|entry| entry.first_chunk::<8>().map(|p| usize::from_le_bytes(*p)))
        .filter(|&chr| chr != 0)
}

fn clear_standby_flags(base: usize, restarting: &[u32]) -> u32 {
    let Some(world) = world(base) else {
        return 0;
    };
    let mut cleared = 0;
    for set in 0..CHR_SET_COUNT {
        let Some(chr_set) = pointer_at(world + CHR_SETS + set * 8) else {
            continue;
        };
        let capacity = mem::read::<u32>(chr_set + CHR_SET_CAPACITY)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n <= CHR_SET_CAPACITY_MAX)
            .unwrap_or(0);
        let Some(entries) = pointer_at(chr_set + CHR_SET_ENTRIES) else {
            continue;
        };
        // One read per set, not per slot: most slots are empty, and this runs in one frame.
        let mut table = vec![0; capacity * CHR_SET_ENTRY_SIZE];
        if !mem::read_bytes(entries, &mut table) {
            continue;
        }
        for chr in set_characters(&table) {
            if !standby_resets(restarting, mem::read::<u32>(chr + CHR_OWNER_BLOCK)) {
                continue;
            }
            let Some(module) = pointer_at(chr + CHR_MODULES)
                .and_then(|modules| object_at(modules + CHR_EVENT_MODULE, base, EVENT_VTABLE))
            else {
                continue;
            };
            if let Some(flags) =
                mem::read::<u32>(module + CHR_EVENT_FLAGS).and_then(standby_cleared)
                && write(module + CHR_EVENT_FLAGS, &flags.to_le_bytes())
            {
                cleared += 1;
            }
        }
    }
    cleared
}

/// Areas whose override was cleared, and those skipped (a request already pending or a failed
/// write).
fn clear_sky_overrides(base: usize) -> (u32, u32) {
    let Some(manager) = slot_pointer(base + SCENE_DRAW_SLOT)
        .filter(|&p| mem::read::<usize>(p) == Some(base + SCENE_DRAW_VTABLE))
    else {
        return (0, 0);
    };
    let Some(head) = pointer_at(manager + SCENE_DRAW_LIST) else {
        return (0, 0);
    };
    let (mut cleared, mut skipped) = (0, 0);
    let mut node = pointer_at(head).unwrap_or(head);
    for _ in 0..SCENE_AREAS_MAX {
        if node == head {
            break;
        }
        if let Some(area) = object_at(node + SCENE_DRAW_NODE_ENTRY, base, SCENE_AREA_VTABLE)
            && mem::read::<i32>(area + GPARAM_ACTIVE).is_some_and(|id| id != GPARAM_NONE)
        {
            if mem::read::<u8>(area + GPARAM_PENDING) == Some(0)
                && write(area + GPARAM_REQUESTED, &GPARAM_NONE.to_le_bytes())
                && write(area + GPARAM_PENDING, &[1])
            {
                cleared += 1;
            } else {
                skipped += 1;
            }
        }
        let Some(next) = pointer_at(node) else {
            break;
        };
        node = next;
    }
    (cleared, skipped)
}

/// Posts the weather request a load would leave.
fn reset_weather(base: usize) -> WeatherAction {
    let Some(weather) = slot_pointer(base + WEATHER_SLOT) else {
        return WeatherAction::Missing;
    };
    if mem::read::<u16>(weather + WEATHER_REQUEST_LOCK) != Some(u16::MAX)
        || mem::read::<u8>(weather + WEATHER_REQUEST_PENDING) != Some(0)
    {
        return WeatherAction::Skipped;
    }
    let (Some(forced), Some(current)) = (
        mem::read::<u8>(weather + WEATHER_FORCED).map(|f| f != 0),
        mem::read::<u16>(weather + WEATHER_CURRENT_ID),
    ) else {
        return WeatherAction::Skipped;
    };
    // An unreadable lot event leaves the weather alone: ending a force it may hold would differ
    // from a load more than keeping the gaol's.
    let Ok(lot) = lot_event_force(base) else {
        return WeatherAction::Skipped;
    };
    let lot = lot.map(weather_type_id);
    let Some(id) = weather_request(forced, current, lot) else {
        return WeatherAction::Unchanged;
    };
    let posted = write(weather + WEATHER_REQUEST_ID, &id.to_le_bytes())
        && write(
            weather + WEATHER_REQUEST_LIFESPAN,
            &(-1.0_f32).to_le_bytes(),
        )
        && write(weather + WEATHER_REQUEST_IMMEDIATE, &[1])
        && write(weather + WEATHER_REQUEST_PENDING, &[1]);
    if posted {
        WeatherAction::posted(id)
    } else {
        WeatherAction::Skipped
    }
}

/// The event list or the lot event's program could not be read.
struct Unreadable;

/// The weather type the running lot event holds forced: `Ok(None)` when it holds none (or is not
/// running).
fn lot_event_force(base: usize) -> Result<Option<u8>, Unreadable> {
    let emk = emk_system(base).ok_or(Unreadable)?;
    let mut node = mem::read::<usize>(emk + EMK_LIVE).ok_or(Unreadable)?;
    for _ in 0..EMK_LIST_LIMIT {
        if node == 0 {
            return Ok(None);
        }
        if mem::read::<u32>(node + EMK_EVENT_ID) == Some(WEATHER_LOT_EVENT)
            && mem::read::<u32>(node + EMK_EVENT_BLOCK) == Some(u32::MAX)
        {
            return waiting_force(node);
        }
        node = mem::read::<usize>(node + EMK_EVENT_NEXT).ok_or(Unreadable)?;
    }
    Err(Unreadable)
}

/// Instructions read before the next one: the wait, the pause before it and the force.
const LOOK_BACK: usize = 3;

fn waiting_force(instance: usize) -> Result<Option<u8>, Unreadable> {
    let read = |addr: usize| mem::read::<usize>(addr).ok_or(Unreadable);
    let data = read(read(instance + EMK_EVENT_FILE)? + EMK_FILE_DATA)?;
    let header = read(instance + EMK_EVENT_HEADER)?;
    let count = read(header + EVENT_INSTRUCTION_COUNT)?;
    let first = data
        .checked_add(read(data + EMEVD_INSTRUCTIONS)?)
        .and_then(|table| table.checked_add(read(header + EVENT_FIRST_INSTRUCTION).ok()?))
        .ok_or(Unreadable)?;
    let arguments = data
        .checked_add(read(data + EMEVD_ARGUMENTS)?)
        .ok_or(Unreadable)?;
    let offset = read(instance + EMK_EVENT_NEXT_INSTRUCTION)?
        .checked_sub(first)
        .filter(|offset| offset % INSTRUCTION_SIZE == 0 && offset / INSTRUCTION_SIZE <= count)
        .ok_or(Unreadable)?;
    let index = offset / INSTRUCTION_SIZE;
    // Too early in the event to be parked after a force.
    let Some(start) = index.checked_sub(LOOK_BACK) else {
        return Ok(None);
    };
    let mut before = [Instruction::default(); LOOK_BACK];
    for (slot, at) in before.iter_mut().zip(start..index) {
        *slot = read_instruction(first + at * INSTRUCTION_SIZE, arguments).ok_or(Unreadable)?;
    }
    Ok(lot_force(&before))
}

fn read_instruction(at: usize, arguments: usize) -> Option<Instruction> {
    let bank = mem::read::<u32>(at)?;
    let id = mem::read::<u32>(at + 4)?;
    let length = mem::read::<usize>(at + INSTRUCTION_ARG_LENGTH)?;
    let offset = mem::read::<usize>(at + INSTRUCTION_ARG_OFFSET)?;
    let mut args = [0; 12];
    // Only the argument bytes themselves: a block at the end of a page may have nothing after it.
    let wanted = length.min(args.len());
    if wanted != 0 && !mem::read_bytes(arguments.checked_add(offset)?, &mut args[..wanted]) {
        return None;
    }
    Some(Instruction { bank, id, args })
}
