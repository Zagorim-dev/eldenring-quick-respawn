//! Map collision parts of a block go back to their map-data state before its scripts restart, as
//! a block load builds them. A script that switched a part (a boss arena's floor swapped at a
//! phase change) would otherwise leave it that way: the restarted scripts only re-apply what the
//! saved flags call for, on top of what a load would build. Main thread only.

use super::*;

/// Parts of the restarted blocks seen and switched back by the last restart.
pub(in crate::respawn) static COLLISION_RESET: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

pub(in crate::respawn) fn clear_collision_notes() {
    for cell in &COLLISION_RESET {
        cell.store(0, Relaxed);
    }
}

pub(in crate::respawn) fn part_block(part_id: u64) -> u32 {
    u32::try_from(part_id >> 32).unwrap_or(u32::MAX)
}

/// Whether a load builds the part with its collision wanted, from the first byte and the byte at
/// [`HIT_DATA_DISABLE`] of its hit data.
pub(in crate::respawn) fn wanted_at_load(filter: u8, disable: u8) -> bool {
    filter != HIT_FILTER_NO_COLLISION && disable != 1
}

/// The state byte with the wanted bit a load would give it, or `None` when it already has it.
pub(in crate::respawn) fn reset_state(state: u8, wanted: bool) -> Option<u8> {
    let reset = if wanted {
        state | HIT_STATE_WANTED
    } else {
        state & !HIT_STATE_WANTED
    };
    (reset != state).then_some(reset)
}

fn count(addr: usize, max: usize) -> usize {
    mem::read::<i32>(addr)
        .and_then(|value| usize::try_from(value).ok())
        .map_or(0, |value| value.min(max))
}

fn wanted_from_map(part: usize) -> Option<bool> {
    let map = pointer_at(part + HIT_PART_MAP)?;
    let index = usize::try_from(mem::read::<i16>(part + HIT_PART_INDEX)?).ok()?;
    if index >= count(map + MAP_HIT_PART_COUNT, HIT_PARTS_MAX) {
        return None;
    }
    let entry = pointer_at(pointer_at(map + MAP_HIT_PARTS)? + index * 8)?;
    let data = pointer_at(entry + MAP_PART_HIT_DATA)?;
    Some(wanted_at_load(
        mem::read::<u8>(data)?,
        mem::read::<u8>(data + HIT_DATA_DISABLE)?,
    ))
}

/// Switches the parts of `block` back to their map-data state; returns the parts seen and
/// switched. A part whose map data cannot be read is left alone.
pub(in crate::respawn) fn reset_block_collision(base: usize, block: u32) -> (u32, u32) {
    let (mut seen, mut switched) = (0_u32, 0_u32);
    let Some(owner) = slot_pointer(base + HIT_OWNER_SLOT)
        .filter(|&owner| mem::read::<usize>(owner) == Some(base + HIT_OWNER_VTABLE))
    else {
        return (0, 0);
    };
    for area_index in 0..count(owner + HIT_AREA_COUNT, HIT_AREAS_MAX) {
        let Some(area) = object_at(owner + HIT_AREAS + area_index * 8, base, HIT_AREA_VTABLE)
        else {
            continue;
        };
        if mem::read::<u32>(area + HIT_AREA_NUMBER) != Some(block >> 24) {
            continue;
        }
        let Some(groups) = pointer_at(area + HIT_AREA_GROUPS) else {
            continue;
        };
        for group_index in 0..count(area + HIT_AREA_GROUP_COUNT, HIT_GROUPS_MAX) {
            let group = groups + group_index * HIT_GROUP_STRIDE;
            let Some(parts) = pointer_at(group + HIT_GROUP_PARTS) else {
                continue;
            };
            for part_index in 0..count(group + HIT_GROUP_PART_COUNT, HIT_PARTS_MAX) {
                let part = parts + part_index * HIT_PART_STRIDE;
                let ours = mem::read::<usize>(part) == Some(base + HIT_PART_VTABLE)
                    && mem::read::<u64>(part + HIT_PART_ID).map(part_block) == Some(block);
                if !ours {
                    continue;
                }
                seen += 1;
                let (Some(wanted), Some(state)) = (
                    wanted_from_map(part),
                    mem::read::<u8>(part + HIT_PART_STATE),
                ) else {
                    continue;
                };
                if let Some(reset) = reset_state(state, wanted)
                    && write(part + HIT_PART_STATE, &[reset])
                {
                    switched += 1;
                }
            }
        }
    }
    (seen, switched)
}

/// [`reset_block_collision`], added to this restart's counts.
pub(in crate::respawn) fn reset_collision_before_restart(base: usize, block: u32) {
    let (seen, switched) = reset_block_collision(base, block);
    let [seen_total, switched_total] = &COLLISION_RESET;
    seen_total.fetch_add(seen, Relaxed);
    switched_total.fetch_add(switched, Relaxed);
}
