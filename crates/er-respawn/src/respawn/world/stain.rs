//! The bloodstain (lost runes) that a stock map reload would spawn. Main thread only, after the
//! world reset has finished.

use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(in crate::respawn) enum StainAction {
    NoneRecorded,
    AlreadyPresent,
    Spawn,
}

/// `instance` 0 = none.
pub(in crate::respawn) fn stain_action(recorded: u8, instance: usize) -> StainAction {
    match (recorded, instance) {
        (0, _) => StainAction::NoneRecorded,
        (_, 0) => StainAction::Spawn,
        _ => StainAction::AlreadyPresent,
    }
}

/// Not yet run (0) or the controller was unavailable (5). Any other result is not retried, so
/// the game's refresh runs at most once per revive.
pub(in crate::respawn) fn stain_restore_due(status: u32) -> bool {
    matches!(status, 0 | 5)
}

/// Whether a restore result leaves recorded runes out of the world: the player could not pick them
/// up before the next area load, and a second death would replace them for good.
pub(in crate::respawn) fn stain_missing(status: u32) -> bool {
    matches!(status, 4 | 5)
}

fn world_stain(base: usize) -> Option<usize> {
    event_man(base)
        .and_then(|event_man| object_at(event_man + BLOODSTAIN_CTRL, base, BLOODSTAIN_CTRL_VTABLE))
        .and_then(|ctrl| pointer_at(ctrl + BLOODSTAIN_STAIN))
}

/// A last look before the reveal at a stain the game's refresh did not show at once (result 4):
/// 3 once its instance exists. The refresh itself is not called again.
pub(in crate::respawn) fn recheck_bloodstain(base: usize, status: u32) -> u32 {
    let appeared = status == 4
        && world_stain(base)
            .and_then(|stain| mem::read::<usize>(stain + BLOODSTAIN_INSTANCE))
            .is_some_and(|instance| instance != 0);
    if appeared { 3 } else { status }
}

/// Recreates the world bloodstain; returns the result code of `Snapshot::bloodstain`.
pub(in crate::respawn) fn restore_bloodstain(base: usize) -> u32 {
    let stain = world_stain(base);
    let game_data = pointer_at(base + GAME_DATA_SLOT);
    let (Some(stain), Some(game_data)) = (stain, game_data) else {
        return 5;
    };
    let (Some(recorded), Some(instance)) = (
        mem::read::<u8>(game_data + BLOODSTAIN_RECORDED),
        mem::read::<usize>(stain + BLOODSTAIN_INSTANCE),
    ) else {
        return 5;
    };
    match stain_action(recorded, instance) {
        StainAction::NoneRecorded => 1,
        StainAction::AlreadyPresent => 2,
        StainAction::Spawn => {
            type Refresh = unsafe extern "system" fn(usize, u8);
            // SAFETY: the entry bytes were checked before arming. The stain is owned by the live,
            // vtable-checked controller, and this is the main thread the game uses for the same
            // refresh after map changes.
            unsafe { std::mem::transmute::<usize, Refresh>(base + BLOODSTAIN_REFRESH)(stain, 1) };
            if mem::read::<usize>(stain + BLOODSTAIN_INSTANCE).is_some_and(|p| p != 0) {
                3
            } else {
                4
            }
        }
    }
}
