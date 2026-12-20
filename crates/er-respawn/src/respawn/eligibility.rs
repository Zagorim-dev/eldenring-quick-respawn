//! Whether a death can use the resident respawn: the destination is loaded and resident, and
//! every native state the revive relies on is as expected. Main thread.

use super::*;

/// `CSWorldGeomMan`: block tree head at +0x20 (an MSVC map: root at head+8; node left +0,
/// right +0x10, nil byte +0x19, key +0x20, value +0x28); the geometry's setup state at +0x490
/// (0 or 3 = set up) and its activation-fade vector at +0x168.
const GEOM_TREE: usize = 0x20;
const TREE_ROOT: usize = 8;
const NODE_RIGHT: usize = 0x10;
const NODE_NIL: usize = 0x19;
const NODE_KEY: usize = 0x20;
const NODE_VALUE: usize = 0x28;
const GEOMETRY_STATE: usize = 0x490;
const GEOMETRY_FADES: usize = 0x168;
/// `CSWorldBlockGeom` group masks: three 32-byte masks at +0x10 / +0x50 / +0x90, each followed by
/// the copy last applied to the geometry (+0x30 / +0x70 / +0xb0). When a mask differs from its
/// copy the game re-queues every geometry of the block, which then fades in.
const GEOMETRY_GROUPS: usize = 0x10;
const GROUP_MASK_BYTES: usize = 0x20;
const GROUP_MASKS: usize = 3;
/// Done flags, set after each pass of the block's pending-geometry list: +0x186 no pending
/// geometry still unready or short of its final state, +0x188 none waiting on a resource.
const GEOMETRY_ALL_READY: usize = 0x186;
const GEOMETRY_NO_RESOURCE_WAIT: usize = 0x188;
/// Bound on the tree search (a corrupt tree must not loop forever).
const TREE_DEPTH_MAX: usize = 48;
/// Largest plausible activation-fade vector (entries of 8 bytes).
const FADES_MAX: usize = 65_536;
/// The map owner's area table: count (u32) and pointers.
const OWNER_AREA_COUNT: usize = 0xb3140;
const OWNER_AREAS: usize = 0xb3030;
const OWNER_AREAS_MAX: u32 = 64;
/// Singletons the world reset dereferences.
const RESET_SINGLETONS: [usize; 6] = [
    0x3d6d2e8,
    0x3d70e28,
    0x3d6f8c8,
    0x3d82150,
    WORLD_GEOM_SLOT,
    EVENT_MAN_SLOT,
];

/// The player's live data module (HP at +0x138).
pub(super) fn data_module(player: usize) -> Option<usize> {
    let modules = mem::read::<usize>(player + CHR_MODULES).filter(|value| *value != 0)?;
    mem::read::<usize>(modules).filter(|value| *value != 0)
}

/// A live player with initialized health, animation and camera, for startup polling: a readiness
/// heuristic, not a guarantee that all streaming has finished. Any thread; the caller checks the
/// executable version first.
pub fn startup_player() -> Option<(usize, usize)> {
    let base = mem::exe_base();
    if base == 0 {
        return None;
    }
    let world = world(base)?;
    let player = pointer_at(world + MAIN_PLAYER)?;
    let data = data_module(player)?;
    let hp = mem::read::<i32>(data + DATA_HP)?;
    let max_hp = mem::read::<i32>(data + DATA_MAX_HP)?;
    if hp <= 0 || max_hp <= 0 || hp > max_hp {
        return None;
    }
    chr_cam(base, world)?;
    current_animation(base, player)?;
    // Reject a player or world replaced during the reads.
    (mem::read::<usize>(base + WORLD_SLOT) == Some(world)
        && mem::read::<usize>(world + MAIN_PLAYER) == Some(player))
    .then_some((world, player))
}

/// Everything about one death that passed eligibility.
pub(super) struct ProbeContext {
    pub(super) world: usize,
    pub(super) player: usize,
    pub(super) data: usize,
    pub(super) game_man: usize,
    /// The block the revive happens in: the game's staged block, or the player's own block on the
    /// gate route.
    pub(super) destination: u32,
    /// The block the game's death step staged (its loading respawn's destination, the grace's).
    pub(super) staged: u32,
    /// `respawn_at_gate` route ([`gate_route`]): the revive places the player at the fog gate in
    /// their own block and the grace's block and spawn point are not checked.
    pub(super) gate: bool,
    /// Why the gate route was not taken ([`gate_route`]'s skip code; 0 = option off or taken).
    pub(super) gate_skip: u32,
    pub(super) entity: u32,
    pub(super) source: u32,
    /// Respawn-point id for the GameMan+0xb5e route (0 when not on it).
    pub(super) special_id: u32,
    pub(super) special: bool,
}

/// Searches the geometry tree for `block` and returns its value (no allocation: game thread).
pub(super) fn find_in_tree(
    head: usize,
    block: u32,
    read_ptr: impl Fn(usize) -> Option<usize>,
    read_u32: impl Fn(usize) -> Option<u32>,
    read_u8: impl Fn(usize) -> Option<u8>,
) -> Option<usize> {
    let mut node = read_ptr(head + TREE_ROOT)?;
    for _ in 0..TREE_DEPTH_MAX {
        if node == 0 || node == head || read_u8(node + NODE_NIL) != Some(0) {
            return None;
        }
        let key = read_u32(node + NODE_KEY)?;
        if key == block {
            return read_ptr(node + NODE_VALUE).filter(|&p| p != 0);
        }
        node = read_ptr(if block < key { node } else { node + NODE_RIGHT })?;
    }
    None
}

/// The block's geometry, if it is in the world-geometry tree and set up.
pub(super) fn resident_geometry(base: usize, block: u32) -> Option<usize> {
    let geom = mem::read::<usize>(base + WORLD_GEOM_SLOT).filter(|&p| p != 0)?;
    let head = mem::read::<usize>(geom + GEOM_TREE).filter(|&p| p != 0)?;
    let geometry = find_in_tree(head, block, mem::read, mem::read, mem::read)?;
    matches!(mem::read::<u32>(geometry + GEOMETRY_STATE), Some(0 | 3)).then_some(geometry)
}

/// Validates the game's MSVC vector header and reports whether it has active fades.
pub(super) fn activation_vector_pending([start, end, capacity]: [usize; 3]) -> Option<bool> {
    if start == 0 && end == 0 && capacity == 0 {
        return Some(false);
    }
    if start == 0
        || start % 8 != 0
        || end < start
        || capacity < end
        || (end - start) % 8 != 0
        || (capacity - start) % 8 != 0
        || capacity - start > 8 * FADES_MAX
    {
        return None;
    }
    Some(end != start)
}

/// Whether the destination block's geometry still has activation fades. A header changed by the
/// geometry worker during observation is unknown, not evidence that the list has drained.
pub(super) fn activation_fades_pending(base: usize, block: u32) -> Option<bool> {
    activation_fade_count(base, block).map(|count| count > 0)
}

/// Number of active fades in the destination block's list (validated, stable header), or None.
pub(super) fn activation_fade_count(base: usize, block: u32) -> Option<usize> {
    let geometry = resident_geometry(base, block)?;
    let first = mem::read::<[usize; 3]>(geometry + GEOMETRY_FADES)?;
    activation_vector_pending(first)?;
    (mem::read::<[usize; 3]>(geometry + GEOMETRY_FADES)? == first)
        .then_some((first[1] - first[0]) / 8)
}

/// Whether every group mask of a block equals the copy last applied (`masks` = the 0xc0 bytes
/// from +0x10: mask, copy, mask, copy, mask, copy).
pub(super) fn group_masks_applied(masks: &[u8; 2 * GROUP_MASKS * GROUP_MASK_BYTES]) -> bool {
    let (pairs, _) = masks.as_chunks::<{ 2 * GROUP_MASK_BYTES }>();
    pairs.iter().all(|pair| {
        let (mask, applied) = pair.split_at(GROUP_MASK_BYTES);
        mask == applied
    })
}

/// Whether the block's geometry has nothing left to activate: no pending geometry unready or
/// waiting on a resource, and no group-mask change still to apply. Activation fades can then start
/// only when the player's collision part changes. None when unreadable. One read is not proof:
/// taken while the game rewrites a mask it can pair the old mask with the old copy, so callers
/// require it to hold over several ticks.
pub(super) fn geometry_settled(base: usize, block: u32) -> Option<bool> {
    let geometry = resident_geometry(base, block)?;
    let mut masks = [0_u8; 2 * GROUP_MASKS * GROUP_MASK_BYTES];
    if !mem::read_bytes(geometry + GEOMETRY_GROUPS, &mut masks) {
        return None;
    }
    let ready = mem::read::<u8>(geometry + GEOMETRY_ALL_READY)?;
    let no_wait = mem::read::<u8>(geometry + GEOMETRY_NO_RESOURCE_WAIT)?;
    Some(ready == 1 && no_wait == 1 && group_masks_applied(&masks))
}

/// The game's own map-move readiness check for one block. It handles both legacy dungeons and
/// the overworld grid, whose block tables differ.
pub(super) fn ready_block(base: usize, owner: usize, block: u32) -> Option<()> {
    let areas = mem::read::<u32>(owner + OWNER_AREA_COUNT)
        .filter(|count| (1..=OWNER_AREAS_MAX).contains(count))?;
    // Every area pointer the native loop dereferences must be valid.
    let valid = (0..areas as usize).all(|index| {
        mem::read::<usize>(owner + OWNER_AREAS + index * 8)
            .filter(|&area| area != 0)
            .and_then(|area| mem::read::<usize>(area + 8))
            .is_some_and(|info| info != 0)
    });
    if !valid {
        return None;
    }
    type Ready = unsafe extern "system" fn(usize, *const u32) -> u8;
    // SAFETY: entry bytes are checked before arming; main thread; the owner and its area table
    // were validated above. The check only reads and calls the areas' block getters.
    let ready = unsafe { std::mem::transmute::<usize, Ready>(base + READY_CHECK)(owner, &block) };
    (ready != 0).then_some(())
}

/// The respawn-point id of the GameMan+0xb5e route: the one-shot id, else the saved one.
fn respawn_point_id(game_man: usize) -> u32 {
    match mem::read::<u32>(game_man + SPECIAL_ONE_SHOT_ID) {
        Some(0) | None => mem::read::<u32>(game_man + GAME_MAN_RESPAWN_POINT).unwrap_or(0),
        Some(id) => id,
    }
}

/// Whether a prediction made before the death step says the death will fall back: no staged
/// spawn point (`spawn_point` 0, the GameMan+0xb5e route), and a respawn-point id that is not in
/// the block of the death (`resolved` Some(false)). Anything unknown predicts nothing.
pub(super) fn predicts_fallback(spawn_point: Option<u32>, id: u32, resolved: Option<bool>) -> bool {
    matches!(spawn_point, Some(0)) && id != 0 && resolved == Some(false)
}

/// Before the death step (the death-timed cover, main thread): whether this death will fall back
/// because its respawn point is not in the block the player dies in, e.g. an overworld death
/// whose last grace is in a legacy dungeon. GameMan+0xb60 (the saved respawn point) is already
/// set while the player is alive. Resolves only with the block ready and its geometry resident;
/// otherwise this predicts nothing and the death step decides.
pub(super) fn respawn_point_elsewhere(base: usize, player: usize) -> bool {
    let Some(world) = world(base) else {
        return false;
    };
    let Some(game_man) = game_man(base) else {
        return false;
    };
    let Some(source) = mem::read::<u32>(player + CHR_BLOCK) else {
        return false;
    };
    // A gate respawn stays in this block, wherever the respawn point is.
    if gate_route(base, game_man, source, || boss_seen(base)).is_ok() {
        return false;
    }
    let spawn_point = mem::read::<u32>(game_man + GAME_MAN_SPAWN_POINT);
    let id = respawn_point_id(game_man);
    if !predicts_fallback(spawn_point, id, Some(false)) {
        return false;
    }
    let resolved = map_owner(base, world)
        .and_then(|owner| ready_block(base, owner, source))
        .and_then(|()| resident_geometry(base, source))
        .map(|_| special_pose(base, world, id, source).is_some());
    predicts_fallback(spawn_point, id, resolved)
}

/// The check that fails when a death lacks the spawn id its route needs. The gate route needs
/// none; the spawn-point route needs a staged spawn-point id (`entity`, 0 or `u32::MAX` = none);
/// the respawn-point route (`special`) a respawn-point id.
pub(super) fn route_check(
    gate: bool,
    special: bool,
    entity: u32,
    special_id: u32,
) -> Option<Check> {
    if gate {
        None
    } else if !special && matches!(entity, 0 | u32::MAX) {
        // Without a spawn-point id or the +0xb5e route, the stock respawn resolves a saved pose
        // or an id that the death step does not hold. Leave these deaths to the game.
        Some(Check::NoSpawnPointId)
    } else if special && special_id == 0 {
        Some(Check::NoRespawnPointId)
    } else {
        None
    }
}

/// The context of this death at the death step, or the first check that fails.
pub(super) fn eligibility(base: usize) -> Result<ProbeContext, Ineligible> {
    let unavailable = Ineligible {
        check: Check::PlayerUnavailable.code(),
        ..Ineligible::default()
    };
    let world = world(base).ok_or(unavailable)?;
    let player = pointer_at(world + MAIN_PLAYER).ok_or(unavailable)?;
    let data = data_module(player).ok_or(unavailable)?;
    let game_man = game_man(base).ok_or(unavailable)?;
    let source = mem::read::<u32>(player + CHR_BLOCK).ok_or(unavailable)?;
    let staged = mem::read::<u32>(game_man + GAME_MAN_STAGED_BLOCK).unwrap_or(u32::MAX);
    let entity = mem::read::<u32>(game_man + GAME_MAN_SPAWN_POINT).unwrap_or(u32::MAX);
    // `respawn_at_gate`: the revive stays in the player's block, wherever the grace is.
    let gate_skip = gate_route(base, game_man, source, fight_noted).err();
    let gate = gate_skip.is_none();
    let destination = if gate { source } else { staged };
    let located_code = |check: u32| Ineligible {
        check,
        source,
        destination,
        entity,
    };
    let located = |check: Check| located_code(check.code());
    // Also on the gate route: the staged block is what the death step stages, so a death is in
    // progress, and it is where a fallback to the loading respawn goes.
    if staged == u32::MAX {
        return Err(located(Check::NoDestination));
    }
    // `boss_only`: also checked here for the respawn after a Stake / grace choice.
    if boss_only_declines(base) {
        return Err(located(Check::NotBossFight));
    }
    // A visitor death must run the game's full return-world transition. Checked before the
    // spawn-point checks, ahead of every resident route.
    stock_party_death_required(base, game_man).map_err(located)?;
    // GameMan+0xb5e: the stock respawn resolves the respawn-point id with [`RESOLVE_SPECIAL`],
    // then the step id with [`RESOLVE_REGION`].
    let special = mem::read::<u8>(game_man + SPECIAL_ROUTE) != Some(0);
    let special_id = if special {
        respawn_point_id(game_man)
    } else {
        0
    };
    if let Some(check) = route_check(gate, special, entity, special_id) {
        return Err(located(check));
    }
    let entity = if entity == u32::MAX { 0 } else { entity };
    // The block id's top byte is its map area (the gate route stays in the player's block).
    if source >> 24 != destination >> 24 {
        return Err(located(Check::OtherArea));
    }
    if mem::read::<i32>(data + DATA_MAX_HP).is_none_or(|max_hp| max_hp <= 0) {
        return Err(located(Check::InvalidMaxHp));
    }
    if mem::read::<i32>(data + DATA_HP) != Some(0) {
        return Err(located(Check::HpNotZero));
    }
    if mem::read::<u32>(world + RESET_STATE) != Some(0) {
        return Err(located(Check::ResetPending));
    }
    if mem::read::<u8>(game_man + GAME_MAN_WARPING) != Some(0) {
        return Err(located(Check::Warping));
    }
    let fields = ReviveFields::resolve(base, player).ok_or(located(Check::ReviveState))?;
    let missing = fields.missing_flags();
    if missing != 0 {
        return Err(located_code(Check::ReviveFlags.code() | missing << 8));
    }
    // The respawn stops and restarts every block's scripts; a partial list would leave some
    // encounters running against recreated characters.
    if let Some(blocks) = emk_system(base).map(event_blocks) {
        if blocks.overflow {
            return Err(located(Check::TooManyEventBlocks));
        }
        if blocks.truncated {
            return Err(located(Check::EventListUnreadable));
        }
    }
    if RESET_SINGLETONS
        .iter()
        .any(|slot| mem::read::<usize>(base + slot).is_none_or(|value| value == 0))
    {
        return Err(located(Check::WorldSingleton));
    }
    Ok(ProbeContext {
        world,
        player,
        data,
        game_man,
        destination,
        staged,
        gate,
        gate_skip: gate_skip.map_or(0, |skip| {
            logged_skip(skip, CHOICE_HELPER.load(Relaxed) != 0, || {
                gate_route(base, game_man, source, || boss_seen(base))
            })
        }),
        entity,
        source,
        special_id,
        special,
    })
}
