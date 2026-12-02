//! The retained player's fall state, returned to a new player's. A fall death can leave the forced
//! maximum fall height set, so a later ordinary fall would be treated as lethal (or leave the
//! player stuck in the air). Main thread only.

use super::*;

/// One of the player's modules, vtable-checked.
fn module(base: usize, player: usize, offset: usize, vtable: usize) -> Option<usize> {
    mem::read::<usize>(player + CHR_MODULES)
        .filter(|&modules| modules != 0)
        .and_then(|modules| mem::read::<usize>(modules + offset))
        .filter(|&p| p != 0 && mem::read::<usize>(p) == Some(base + vtable))
}

/// Returns the fall module to its constructor values and clears the gravity and talk-manager
/// fall-death flags, as a stock respawn's new player has them. True when everything was reset.
pub(in crate::respawn) fn reset_fall_state(base: usize, player: usize) -> bool {
    let mut reset = module(base, player, FALL_MODULE, FALL_MODULE_VTABLE)
        .is_some_and(|fall| write(fall + FALL_STATE, &FALL_STATE_FRESH));
    // The fall death's fade left gravity off (see `CHR_TINT_FLAGS`): clear it.
    if let Some(flags) = mem::read::<u8>(player + CHR_TINT_FLAGS)
        && flags & TINT_ALPHA_NO_GRAVITY != 0
    {
        reset &= write(player + CHR_TINT_FLAGS, &[flags & !TINT_ALPHA_NO_GRAVITY]);
    }
    if let Some(physics) = module(base, player, PHYSICS_MODULE, PHYSICS_VTABLE) {
        reset &= write(physics + PHYSICS_FADE_GRAVITY_OFF, &[0])
            && write(physics + PHYSICS_GRAVITY_OFF_SEEN, &[0]);
    } else {
        reset = false;
    }
    if let Some(talk) = talk_man(base) {
        write(talk + TALK_FALL_DEATH, &[0, 0]);
    }
    reset
}
