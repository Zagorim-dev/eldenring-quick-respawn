//! The stock spawn pose, resolved with the game's own functions and checked before placement.
//! Main thread (the resolvers read live map state).

use super::*;

/// The map owner: `MapSlot`+0x10, which the world must reference at +0x10d90.
const MAP_OWNER: usize = 0x10;
const WORLD_MAP_OWNER: usize = 0x10d90;
/// Area info: the area's coordinate frame (f32 x 3).
const AREA_FRAME: usize = 0x70;
/// The `PlayerIns` virtual that places the player.
const PLACE_VIRTUAL: usize = 0x5a0;
/// Map-data part type of a spawn point, and where a found part records its type.
const MSB_SPAWN_POINT: u32 = 4;
const MSB_PART_KIND: usize = 0x18;
const MSB_KIND_TYPE: usize = 0xc;
/// Size of the game's map-data part temporary.
const MSB_PART_SIZE: usize = 80;
/// Coordinate tolerance (m) when two frames or a resolved pose must match.
const POSE_EPSILON: f32 = 0.001;

/// The resolvers' context: they read only the owner at +0x18.
#[repr(C)]
struct RegionLookup {
    unused: [usize; 3],
    owner: usize,
}

impl RegionLookup {
    fn new(owner: usize) -> Self {
        Self {
            unused: [0; 3],
            owner,
        }
    }
}

/// The stock pose for a block and spawn-point id, with the resolver the stock respawn uses.
fn region_pose(
    base: usize,
    world: usize,
    game_man: usize,
    entity: u32,
    block: u32,
) -> Option<(Vector, Vector)> {
    let owner = map_owner(base, world)?;
    let fallback = mem::read::<u8>(game_man + GAME_MAN_FALLBACK)?;
    let lookup = RegionLookup::new(owner);
    let mut position = Vector([0.0; 4]);
    let mut rotation = Vector([0.0; 4]);
    type Resolve = unsafe extern "system" fn(
        *const RegionLookup,
        *mut Vector,
        *mut Vector,
        *const u32,
        *const u32,
        u8,
    ) -> u8;
    // SAFETY: the checked resolver reads only +0x18 from its context. Both live managers
    // reference this owner, and the death caller selected this exact block and spawn point.
    let found = unsafe {
        std::mem::transmute::<usize, Resolve>(base + RESOLVE_REGION)(
            &lookup,
            &mut position,
            &mut rotation,
            &entity,
            &block,
            fallback,
        )
    };
    (found != 0).then_some((position, rotation))
}

/// The stock pose for the GameMan+0xb5e route, from its respawn-point id.
pub(super) fn special_pose(
    base: usize,
    world: usize,
    id: u32,
    block: u32,
) -> Option<(Vector, Vector)> {
    if id == 0 {
        return None;
    }
    let owner = map_owner(base, world)?;
    let lookup = RegionLookup::new(owner);
    // SAFETY: the checked area lookup [`RESOLVE_REGION`] uses, on this live owner.
    let area = unsafe { std::mem::transmute::<usize, LookupArea>(base + AREA_INFO)(owner, &block) };
    // Unlike [`RESOLVE_REGION`], this resolver returns block coordinates without the area's frame
    // offset: added below.
    let frame = (area != 0)
        .then(|| mem::read::<[f32; 3]>(area + AREA_FRAME))
        .flatten()
        .filter(|frame| frame.iter().all(|v| v.is_finite()))?;
    let mut position = Vector([0.0; 4]);
    let mut rotation = Vector([0.0; 4]);
    type Resolve = unsafe extern "system" fn(
        *const RegionLookup,
        *mut Vector,
        *mut Vector,
        *const u32,
        *const u32,
    ) -> u8;
    // SAFETY: entry bytes are checked before arming. Like [`RESOLVE_REGION`] it reads only +0x18
    // from its context; the stock respawn passes these same id and block pointers.
    let found = unsafe {
        std::mem::transmute::<usize, Resolve>(base + RESOLVE_SPECIAL)(
            &lookup,
            &mut position,
            &mut rotation,
            &id,
            &block,
        )
    };
    if found == 0 {
        return None;
    }
    for (axis, offset) in position.0.iter_mut().zip(frame) {
        *axis += offset;
    }
    Some((position, rotation))
}

/// The live map owner this world references.
pub(super) fn map_owner(base: usize, world: usize) -> Option<usize> {
    let map = mem::read::<usize>(base + MAP_SLOT).filter(|value| *value != 0)?;
    let owner = mem::read::<usize>(map + MAP_OWNER).filter(|value| *value != 0)?;
    (mem::read::<usize>(world + WORLD_MAP_OWNER) == Some(owner)).then_some(owner)
}

pub(super) fn same_origin(frame: [f32; 3], origin: [f32; 3]) -> bool {
    frame
        .iter()
        .zip(origin)
        .all(|(value, origin)| (value - origin).abs() < POSE_EPSILON)
}

#[repr(C, align(16))]
struct MsbPart([u8; MSB_PART_SIZE]);

/// The area frame of `block` on this live map owner.
pub(super) fn area_frame(base: usize, owner: usize, block: u32) -> Option<[f32; 3]> {
    // SAFETY: the checked area lookup the stock resolver calls, on this live owner.
    let area = unsafe { std::mem::transmute::<usize, LookupArea>(base + AREA_INFO)(owner, &block) };
    (area != 0)
        .then(|| mem::read::<[f32; 3]>(area + AREA_FRAME))
        .flatten()
}

/// The destination's readiness and spawn-point checks; the error is the failed check.
fn exact_spawn_in_frame(
    base: usize,
    context: &ProbeContext,
    origin: [f32; 3],
) -> Result<(), Check> {
    let owner = map_owner(base, context.world).ok_or(Check::MapOwner)?;
    ready_block(base, owner, context.source).ok_or(Check::DeathBlockNotLoaded)?;
    if context.destination != context.source {
        ready_block(base, owner, context.destination).ok_or(Check::RespawnBlockNotLoaded)?;
    }
    resident_geometry(base, context.source).ok_or(Check::DeathGeometry)?;
    resident_geometry(base, context.destination).ok_or(Check::RespawnGeometry)?;
    let frame = area_frame(base, owner, context.destination).ok_or(Check::AreaLookup)?;
    // The player's origin is the frame of the block the player was last spawned or warped in; the
    // game does not update it on walking into another block. Placement never reads it, so a
    // mismatch does not decide eligibility; it is only logged.
    ORIGIN_MISMATCH.store(!same_origin(frame, origin), Relaxed);
    if context.gate || context.entity == 0 || context.special {
        // Gate route: the staged spawn point is the grace's, in another block; not used.
        // No spawn id: the resolver takes the block's fallback spawn, as the game does.
        return Ok(());
    }
    // SAFETY: same arguments as the second native resolver lookup.
    let msb = unsafe {
        std::mem::transmute::<usize, LookupArea>(base + AREA_MSB)(owner, &context.destination)
    };
    if msb == 0 {
        return Err(Check::MapData);
    }
    let mut part = MsbPart([0; MSB_PART_SIZE]);
    type Find = unsafe extern "system" fn(*mut MsbPart, usize, u32, *const u32) -> *mut MsbPart;
    type Drop = unsafe extern "system" fn(*mut MsbPart);
    // SAFETY: the game performs this spawn-point lookup with the same 80-byte temporary and
    // releases it with the drop function.
    let found = unsafe {
        let returned = std::mem::transmute::<usize, Find>(base + FIND_MSB_PART)(
            &mut part,
            msb,
            MSB_SPAWN_POINT,
            &context.entity,
        );
        let found = std::ptr::eq(returned, &part)
            && mem::read::<usize>(returned as usize + MSB_PART_KIND)
                .filter(|&p| p != 0)
                .is_some_and(|kind| {
                    mem::read::<u32>(kind + MSB_KIND_TYPE) == Some(MSB_SPAWN_POINT)
                });
        std::mem::transmute::<usize, Drop>(base + DROP_MSB_PART)(&mut part);
        found
    };
    found.then_some(()).ok_or(Check::SpawnPointNotFound)
}

/// Placement result for the status: 1 unavailable, 2 pose mismatch.
pub(super) fn placement_code(check: Check) -> u32 {
    if check.code() >= Check::InvalidPose.code() {
        2
    } else {
        1
    }
}

/// A resolved pose that can be placed: finite, a point (w = 1) and a pure yaw (w = 0).
pub(super) fn generic_pose_ok(position: &[f32; 4], rotation: &[f32; 4]) -> bool {
    position.iter().chain(rotation).all(|v| v.is_finite())
        && (position[3] - 1.0).abs() < POSE_EPSILON
        && rotation[3].abs() < POSE_EPSILON
}

/// Whether the player's placement virtual is the checked function.
pub(super) fn places_with_stock(base: usize, player: usize) -> bool {
    mem::read::<usize>(player).and_then(|vtable| mem::read::<usize>(vtable + PLACE_VIRTUAL))
        == Some(base + PLACE_PLAYER)
}

/// The stock spawn pose, checked; the error is the failed check.
pub(super) fn checked_pose(base: usize, context: &ProbeContext) -> Result<(Vector, Vector), Check> {
    let origin = mem::read::<[f32; 3]>(context.player + CHR_ORIGIN)
        .filter(|origin| origin.iter().all(|value| value.is_finite()))
        .ok_or(Check::PlayerOrigin)?;
    exact_spawn_in_frame(base, context, origin)?;
    // `respawn_at_gate`: a boss death respawns in front of the fog gate in the player's own block.
    // A gate that cannot be placed leaves the death to the game's loading respawn.
    GATE_DECISION.store(context.gate_skip, Relaxed);
    if context.gate {
        let (position, rotation) = gate_pose(base, context).ok_or(Check::GateNotPlaced)?;
        if !places_with_stock(base, context.player) {
            return Err(Check::PlacementFunction);
        }
        return Ok((position, rotation));
    }
    let resolved = if context.special {
        // The stock respawn's first lookup. Its fallback uses a load-step id that cannot be read
        // here, so a failed lookup leaves the death to the game.
        special_pose(base, context.world, context.special_id, context.destination)
    } else {
        region_pose(
            base,
            context.world,
            context.game_man,
            context.entity,
            context.destination,
        )
    };
    let Some((position, rotation)) = resolved else {
        return Err(Check::StockPose);
    };
    if !places_with_stock(base, context.player) {
        return Err(Check::PlacementFunction);
    }
    if !generic_pose_ok(&position.0, &rotation.0) {
        return Err(Check::InvalidPose);
    }
    Ok((position, rotation))
}
