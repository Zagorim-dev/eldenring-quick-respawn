//! The resident revive: world reset, placement and recovery at the death step, then its
//! completion over the next frames (events, stand-up, camera, destination geometry). Main thread.

use super::*;

/// The destination's activation-fade list was seen non-empty in this respawn: an empty list
/// afterwards means its geometry finished fading in (before that, empty can also mean "not
/// registered yet").
pub(super) static GEOMETRY_FADES_SEEN: AtomicBool = AtomicBool::new(false);
/// With no fade seen, an empty list counts as "no fades to wait for" this long after the
/// placement: the fallback when the block never reads as settled. The first registration comes a
/// variable number of frames after the world reset.
pub(super) const GEOMETRY_NONE_MS: u64 = 900;
/// The earlier release: with the destination block settled ([`geometry_settled`]) and the player's
/// collision part unchanged, no activation fade can start, because the block's group masks follow
/// that part. Each must hold this long, so one stale read cannot release.
pub(super) const HIT_STABLE_MS: u64 = 200;
pub(super) const SETTLED_MS: u64 = 50;
/// No collision part handle read yet.
pub(super) const NO_HIT: u32 = u32::MAX;
/// The player's collision-part handle, when it last changed, and since when the destination block
/// has read as settled (`u64::MAX`: not settled). Completion ticks only (main thread).
static HIT_HANDLE: AtomicU32 = AtomicU32::new(NO_HIT);
static HIT_SINCE_MS: AtomicU64 = AtomicU64::new(0);
static SETTLED_SINCE_MS: AtomicU64 = AtomicU64::new(u64::MAX);

/// Why the held reveal was released ([`Snapshot::last_geometry_release`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GeometryRelease {
    FastUncover = 1,
    Watchdog = 2,
    /// The fades seen in this respawn drained.
    Drained = 3,
    /// No fade seen and the block settled with the player's part stable.
    Settled = 4,
    /// No fade seen within [`GEOMETRY_NONE_MS`].
    NoneTimeout = 5,
}

/// Forgets the previous respawn's tracking (a new death's fade-out).
pub(super) fn reset_geometry_tracking() {
    GEOMETRY_FADES_SEEN.store(false, Relaxed);
    HIT_HANDLE.store(NO_HIT, Relaxed);
    HIT_SINCE_MS.store(0, Relaxed);
    SETTLED_SINCE_MS.store(u64::MAX, Relaxed);
}

/// Whether a handle names a collision part.
pub(super) fn hit_is_part(handle: u32) -> bool {
    handle != NO_HIT && (handle >> 28) & 7 == 0
}

/// The tracked (handle, since): the clock restarts whenever the handle changes or is unreadable.
pub(super) fn track_hit(
    previous: u32,
    since_ms: u64,
    now_ms: u64,
    current: Option<u32>,
) -> (u32, u64) {
    match current {
        Some(handle) if handle == previous => (previous, since_ms),
        Some(handle) => (handle, now_ms),
        None => (NO_HIT, now_ms),
    }
}

/// Since when the block has read as settled, or None (`u64::MAX` in the atomic).
pub(super) fn track_settled(
    since_ms: Option<u64>,
    now_ms: u64,
    settled: Option<bool>,
) -> Option<u64> {
    (settled == Some(true)).then(|| since_ms.unwrap_or(now_ms))
}

/// Whether the block and the player's part have both held long enough.
pub(super) fn settled_long_enough(
    hit: u32,
    hit_since_ms: u64,
    settled_since_ms: Option<u64>,
    now_ms: u64,
) -> bool {
    hit_is_part(hit)
        && now_ms.saturating_sub(hit_since_ms) >= HIT_STABLE_MS
        && settled_since_ms.is_some_and(|since| now_ms.saturating_sub(since) >= SETTLED_MS)
}

/// Death flags: the event module's ([`CHR_EVENT_MODULE`]) animation request (+0x18), the
/// dead-reset object (+8 state, 4 = pending), the recovery request (GameDataMan+0x8c); the Lua
/// proxy's flags are [`LUA_FLAGS`].
const EVENT_ANIMATION: usize = 0x18;
const EVENT_MAN_DEAD_RESET: usize = 0x10;
const DEAD_RESET_STATE: usize = 8;
const DEAD_RESET_PENDING: u32 = 4;
const GAME_DATA_RECOVERY: usize = 0x8c;
/// An animation request slot with nothing queued.
const NO_ANIMATION: i32 = -1;

/// Whether the held reveal may go on, and why: fast uncover (the destination may still dither in
/// after the reveal), the cover watchdog, or an empty fade list once the fades seen drained, the
/// block settled (`settled`, [`settled_long_enough`]) or none came in [`GEOMETRY_NONE_MS`].
/// `pending` = the list now.
pub(super) fn geometry_release(
    fast_uncover: bool,
    pending: Option<bool>,
    seen: bool,
    settled: bool,
    elapsed_ms: u64,
) -> Option<GeometryRelease> {
    if fast_uncover {
        Some(GeometryRelease::FastUncover)
    } else if elapsed_ms >= COVER_WATCHDOG_MS {
        Some(GeometryRelease::Watchdog)
    } else if pending != Some(false) {
        None
    } else if seen {
        Some(GeometryRelease::Drained)
    } else if settled {
        Some(GeometryRelease::Settled)
    } else {
        (elapsed_ms >= GEOMETRY_NONE_MS).then_some(GeometryRelease::NoneTimeout)
    }
}

/// Which death flags are not in the state a revive needs: 1 dead reset, 2 recovery request,
/// 4 death warp, 8 Lua pause bits.
pub(super) fn missing_flags_of(
    dead_reset: Option<u32>,
    recovery: Option<u8>,
    death_warp: Option<u8>,
    lua_flags: Option<u32>,
) -> u32 {
    let mut missing = 0;
    if dead_reset != Some(DEAD_RESET_PENDING) {
        missing |= 1;
    }
    if recovery != Some(1) {
        missing |= 2;
    }
    if death_warp != Some(1) {
        missing |= 4;
    }
    if lua_flags.is_none_or(|flags| flags & PAUSE_BITS != PAUSE_BITS) {
        missing |= 8;
    }
    missing
}

/// Whether GameMan's staged spawn point is this respawn's (`eligibility` maps an unset id, -1,
/// to 0: either means "no spawn point").
pub(super) fn entity_staged(staged: Option<u32>, entity: u32) -> bool {
    match staged {
        Some(staged) if staged == entity => true,
        Some(u32::MAX) => entity == 0,
        _ => false,
    }
}

/// The live fields of the game's death state that the revive clears.
pub(super) struct ReviveFields {
    animation: usize,
    dead_reset: usize,
    recovery: usize,
    death_warp: usize,
    lua_flags: usize,
    special_route: usize,
}

impl ReviveFields {
    pub(super) fn resolve(base: usize, player: usize) -> Option<Self> {
        let modules = pointer_at(player + CHR_MODULES)?;
        let event = object_at(modules + CHR_EVENT_MODULE, base, EVENT_VTABLE)?;
        let dead = object_at(
            event_man(base)? + EVENT_MAN_DEAD_RESET,
            base,
            DEAD_RESET_VTABLE,
        )?;
        let proxy = lua_proxy(base)?;
        let game_man = game_man(base)?;
        Some(Self {
            animation: event + EVENT_ANIMATION,
            dead_reset: dead + DEAD_RESET_STATE,
            recovery: pointer_at(base + GAME_DATA_SLOT)? + GAME_DATA_RECOVERY,
            death_warp: game_man + GAME_MAN_DEATH_WARP,
            lua_flags: proxy + LUA_FLAGS,
            special_route: game_man + SPECIAL_ROUTE,
        })
    }

    pub(super) fn missing_flags(&self) -> u32 {
        missing_flags_of(
            mem::read(self.dead_reset),
            mem::read(self.recovery),
            mem::read(self.death_warp),
            mem::read(self.lua_flags),
        )
    }

    /// The Lua flags, when every death flag is pending.
    fn pending_flags(&self) -> Option<u32> {
        let flags = mem::read::<u32>(self.lua_flags)?;
        (self.missing_flags() == 0).then_some(flags)
    }

    /// Clears the death flags as the stock respawn does after its load.
    fn clear(&self) -> bool {
        self.pending_flags().is_some_and(|flags| {
            write(self.dead_reset, &0_u32.to_le_bytes())
                && write(self.recovery, &[0])
                && write(self.death_warp, &[0])
                // The game clears the route flag with the death warp after its load.
                && write(self.special_route, &[0])
                && write(self.lua_flags, &(flags & !PAUSE_BITS).to_le_bytes())
        })
    }
}

/// A helper failed after placement, or the player was lost: restart the scripts and uncover; the
/// completion then asks the game to reload. The quick respawn stays armed. Main thread.
fn fail_completion(stage: FailStage, detail: u32) {
    record_failure(stage, detail);
    reload_block_events_on_failure(mem::exe_base());
    restore_stand_up_speed();
    COMPLETION.store(REVIVE_FAILED, Relaxed);
    REVEAL.store(true, Relaxed);
}

/// The player's camera wait (stand-up then stillness); true once it is over.
fn camera_ready(base: usize, world: usize, player: usize) -> bool {
    CAMERA_SETTLE.with(|tracker| {
        let mut settle = tracker.get();
        let now = now_ms();
        if settle.track_get_up(now, current_animation(base, player)) {
            // Standing: normal animation speed again, then require stillness. Snap behind the
            // player only if the snap at the stand-up's start failed.
            restore_stand_up_speed();
            if !EARLY_SNAP.swap(false, Relaxed)
                && request_camera_reset(base, world)
                && COVER_ACTIVE.load(Relaxed)
            {
                cover::mark_snap();
            }
        }
        let ready = settle.ready(
            now,
            follow_pose(base, world, player),
            CAMERA_MAX_WAIT.load(Relaxed),
        );
        tracker.set(settle);
        ready
    })
}

/// Tracks the player's collision part and the destination block's settled state; true once both
/// held long enough ([`settled_long_enough`]). `player` was checked live this tick.
fn track_geometry_settle(base: usize, player: usize) -> bool {
    let now = now_ms();
    let (hit, hit_since) = track_hit(
        HIT_HANDLE.load(Relaxed),
        HIT_SINCE_MS.load(Relaxed),
        now,
        mem::read::<u32>(player + CHR_HIT_HANDLE),
    );
    HIT_HANDLE.store(hit, Relaxed);
    HIT_SINCE_MS.store(hit_since, Relaxed);
    let previous = Some(SETTLED_SINCE_MS.load(Relaxed)).filter(|&since| since != u64::MAX);
    let settled_since = track_settled(
        previous,
        now,
        geometry_settled(base, DESTINATION.load(Relaxed)),
    );
    SETTLED_SINCE_MS.store(settled_since.unwrap_or(u64::MAX), Relaxed);
    settled_long_enough(hit, hit_since, settled_since, now)
}

/// Releases the held reveal once the destination's geometry has no fade-in left to show.
fn release_reveal_after_geometry(base: usize, player: usize) {
    // Sampled every completion tick, so fades registered while covered are seen.
    let count = activation_fade_count(base, DESTINATION.load(Relaxed));
    let pending = count.map(|count| count > 0);
    if pending == Some(true) {
        GEOMETRY_FADES_SEEN.store(true, Relaxed);
    }
    let settled = track_geometry_settle(base, player);
    // The held reveal waits for the geometry, not for the player standing, and for the black
    // plate to be gone: fast cover removes the clearing's covered start that hides its lag.
    let elapsed = fade_elapsed_ms();
    let watchdog = elapsed >= COVER_WATCHDOG_MS;
    let plate_down = owned_plate(base).is_none_or(|plate| plate.alpha() == Some(0.0)) || watchdog;
    if !cover::reveal_held() || !plate_down {
        return;
    }
    if let Some(reason) = geometry_release(
        cover::fast_uncover(),
        pending,
        GEOMETRY_FADES_SEEN.load(Relaxed),
        settled,
        elapsed,
    ) {
        // This release can open the held cover at once (fast uncover): hide the "YOU DIED"
        // banner first, before the Present thread can reveal the scene.
        close_banner(base);
        cover::release_reveal();
        LAST_GEOMETRY_RELEASE.store(reason as u32, Relaxed);
        LAST_GEOMETRY_RELEASE_MS.store(u32::try_from(elapsed).unwrap_or(u32::MAX), Relaxed);
    }
}

/// Whether a wait phase of the completion fails this frame, and why: a lost player (`lost` bits)
/// fails every phase; the revive watchdog fails the world and stand-up waits, while the camera
/// wait finishes at the cover watchdog instead (the player is standing; only the reveal is late).
pub(super) fn completion_failure(phase: u32, lost: u32, elapsed_ms: u64) -> Option<FailStage> {
    if lost != 0 {
        Some(FailStage::PlayerLost)
    } else if phase != WAIT_CAMERA && elapsed_ms >= REVIVE_WATCHDOG_MS {
        Some(FailStage::ReviveTimeout)
    } else {
        None
    }
}

/// Once per frame while the plate is black.
fn complete_native_revive(base: usize) {
    let phase = COMPLETION.load(Relaxed);
    if !matches!(phase, WAIT_WORLD | WAIT_ANIMATION | WAIT_CAMERA) || fade_phase() != FADE_BLACK {
        return;
    }
    let world = COMPLETION_WORLD.load(Relaxed);
    let player = COMPLETION_PLAYER.load(Relaxed);
    let data = COMPLETION_DATA.load(Relaxed);
    // Each part read on its own (checked reads), so a failure names exactly what was lost.
    let world_same = mem::read::<usize>(base + WORLD_SLOT) == Some(world);
    let player_same = mem::read::<usize>(world + MAIN_PLAYER) == Some(player);
    let data_same = data_module(player) == Some(data);
    let alive = mem::read::<i32>(data + DATA_HP).is_some_and(|hp| hp > 0);
    let lost = lost_bits(world_same, player_same, data_same, alive);
    let watchdog = fade_elapsed_ms() >= COVER_WATCHDOG_MS;
    // A lost player (a quit to the title, a load, or dead again): nothing of the revive may be
    // completed, saved or written into GameMan as done.
    match completion_failure(phase, lost, fade_elapsed_ms()) {
        Some(FailStage::PlayerLost) => {
            if lost & LOST_WORLD != 0 {
                // Kept: the slot may later hold a new world at the same address.
                COMPLETION_WORLD_LOST.store(true, Relaxed);
            }
            fail_completion(FailStage::PlayerLost, lost);
            return;
        }
        Some(stage) => {
            // Detail: the world reset's state (0 = finished; else the reset is stuck).
            fail_completion(
                stage,
                mem::read::<u32>(world + RESET_STATE).unwrap_or(u32::MAX),
            );
            return;
        }
        None => {}
    }
    if phase == WAIT_CAMERA {
        // The runes on the ground are back before the held reveal can release.
        if stain_restore_due(BLOODSTAIN.load(Relaxed)) {
            BLOODSTAIN.store(restore_bloodstain(base), Relaxed);
        }
        let ready = watchdog || camera_ready(base, world, player);
        // The destination's geometry can still dither in after the player is standing: keep the
        // cover until the game's fade list drains. An unreadable list waits for the cover
        // watchdog; fast uncover does not wait.
        let covering = COVER_ACTIVE.load(Relaxed);
        let geometry_ready = !covering
            || watchdog
            || cover::fast_uncover()
            || activation_fades_pending(base, DESTINATION.load(Relaxed)) == Some(false);
        if covering {
            release_reveal_after_geometry(base, player);
        }
        if ready && geometry_ready {
            if stain_restore_due(BLOODSTAIN.load(Relaxed)) {
                // Normally done at the camera wait's start; a last try before the reveal.
                BLOODSTAIN.store(restore_bloodstain(base), Relaxed);
            }
            let stain = recheck_bloodstain(base, BLOODSTAIN.load(Relaxed));
            BLOODSTAIN.store(stain, Relaxed);
            if stain_missing(stain) {
                // Runes left out of reach would be lost to the next death: the game's loading
                // respawn spawns the recorded stain with the area instead.
                fail_completion(FailStage::BloodstainNotRestored, stain);
                return;
            }
            // Again after the stand-up, in case the death animation's events ran meanwhile.
            reset_fall_state(base, player);
            // Scripts are back with the boss dormant: battle music still on is leftover, unless
            // the scene already shows (fast uncover, a released hold): then it may be a fight the
            // player just entered.
            if !scene_revealed(base) {
                stop_boss_music(base);
            }
            // Never reveal at the stand-up speed (camera cap).
            restore_stand_up_speed();
            // No boss-bar clear here: the clear after the scripts restarted removed the old
            // encounter's bar, so a bar now belongs to a fight the restarted scripts started (the
            // scene can already show, and the player may have walked back in).
            COMPLETION.store(REVIVE_DONE, Relaxed);
            REVEAL.store(true, Relaxed);
        }
        return;
    }
    if mem::read::<u32>(world + RESET_STATE) != Some(0) {
        return;
    }
    let Some(fields) = ReviveFields::resolve(base, player) else {
        fail_completion(FailStage::ReviveFields, 0);
        return;
    };
    if phase == WAIT_WORLD {
        // Before the scripts start: a restarted standby event must find its enemies' flag off.
        reset_scene(base);
        // The reset has recreated the block characters: start the maps' scripts again, as a stock
        // block load does. Their event 0 re-initialises every encounter from the saved flags. A
        // block left without its scripts (boss never waking, fog gate missing) must not be saved
        // as a finished respawn.
        if let Err(error) = reload_block_events(base) {
            fail_completion(FailStage::EventsNotRestarted, error.detail());
            return;
        }
        // A boss's line still playing: its speaker is gone after the reset.
        release_orphaned_talk(base);
        // Every talk script starts again from its first state, as a load rebuilds them all. A
        // block whose build the game refused would be left without NPC talk: hand the death to
        // the loading respawn.
        let talk = restart_talk_scripts(base);
        if talk.refused != 0 {
            fail_completion(FailStage::TalkNotRestarted, talk.refused);
            return;
        }
        // The reveal can start before camera readiness: clear any boss bar repopulated during the
        // reset while the cover is still opaque.
        clear_boss_bars(base);
        if !scene_revealed(base) {
            stop_boss_music(base);
        }
        BOSS_CLEAR_PRESENT.store(cover::present_count(), Relaxed);
        // This revive's stain is restored from the camera wait on (`stain_restore_due`).
        BLOODSTAIN.store(0, Relaxed);
        if fields.pending_flags().is_none() {
            fail_completion(FailStage::DeathFlagsMissing, fields.missing_flags());
            return;
        }
        if !write(fields.animation, &ALIVE_MOTION.to_le_bytes()) {
            fail_completion(FailStage::StandUpWrite, 0);
            return;
        }
        speed_up_stand_up(base, player);
        // Snap the camera behind the player as the stand-up starts, as a fresh stock camera does:
        // the cover clears over the stand-up, so a snap after it would show.
        let snapped = request_camera_reset(base, world);
        EARLY_SNAP.store(snapped, Relaxed);
        if snapped && COVER_ACTIVE.load(Relaxed) {
            cover::mark_snap();
        }
        COMPLETION.store(WAIT_ANIMATION, Relaxed);
    } else if mem::read::<i32>(fields.animation) == Some(NO_ANIMATION)
        && mem::read::<f32>(player + BODY_ALPHA) == Some(1.0)
    {
        if fields.clear() {
            CAMERA_SETTLE.with(|tracker| tracker.set(CameraSettle::new(now_ms())));
            COMPLETION.store(WAIT_CAMERA, Relaxed);
        } else {
            fail_completion(FailStage::DeathFlagsNotCleared, fields.missing_flags());
        }
    }
}

/// Whether the revive refills carried items from the storage chest: as the stock activation, only
/// while GameMan's death warp is set, and only with a PlayerGameData (the game function reads it
/// without a null check).
pub(super) fn should_replenish(death_warp: Option<u8>, player_game_data: Option<usize>) -> bool {
    death_warp == Some(1) && player_game_data.is_some_and(|data| data != 0)
}

/// Refills carried items from the storage chest, which the stock activation runs after a death;
/// the revive replaces that activation. Main thread, before the completion clears the death warp.
fn replenish_from_storage(base: usize, game_man: usize) {
    let player_game_data =
        pointer_at(base + GAME_DATA_SLOT).and_then(|data| pointer_at(data + GAME_DATA_PLAYER));
    if !should_replenish(mem::read(game_man + GAME_MAN_DEATH_WARP), player_game_data) {
        return;
    }
    type Replenish = unsafe extern "system" fn();
    let started = std::time::Instant::now();
    // SAFETY: the entry bytes were checked before arming; this is the main game thread, and the
    // function only reads GameDataMan's PlayerGameData, checked non-null just above.
    unsafe { std::mem::transmute::<usize, Replenish>(base + STORAGE_REPLENISH)() };
    let micros = u32::try_from(started.elapsed().as_micros()).unwrap_or(u32::MAX);
    LAST_REPLENISH_US.store(micros, Relaxed);
    REPLENISH_RUNS.fetch_add(1, Relaxed);
}

/// Sets GameMan's warp request with the game's own setter.
pub(super) fn set_warp_request(base: usize, requested: u8) {
    type SetRequest = unsafe extern "system" fn(u8);
    // SAFETY: the entry was checked before arming and all calls are from the game's main thread
    // with the GameMan singleton present.
    unsafe { std::mem::transmute::<usize, SetRequest>(base + SET_WARP_REQUEST)(requested) };
}

/// A failed revive hands over to the game's loading respawn: re-stage the death's block (the
/// grace's, also after a gate route) and spawn point if something changed them, then request the
/// load. Skipped when a load is already pending, or when the world was replaced since the revive:
/// GameMan outlives worlds, so this death's block and spawn point would redirect the new one.
fn hand_over_to_stock(base: usize) {
    if !may_hand_over(
        COMPLETION_WORLD.load(Relaxed),
        world(base),
        COMPLETION_WORLD_LOST.load(Relaxed),
    ) {
        return;
    }
    let game_man = game_man(base);
    let destination = STAGED.load(Relaxed);
    let entity = ENTITY.load(Relaxed);
    let reason = match game_man {
        None => NO_WARP_GAME_MAN,
        Some(game_man) if mem::read::<u8>(game_man + GAME_MAN_LOAD_PENDING) != Some(0) => {
            NO_WARP_LOAD_PENDING
        }
        Some(game_man)
            if mem::read::<u32>(game_man + GAME_MAN_STAGED_BLOCK) != Some(destination)
                && !write(game_man + GAME_MAN_STAGED_BLOCK, &destination.to_le_bytes()) =>
        {
            NO_WARP_STAGED_BLOCK
        }
        Some(game_man)
            if !entity_staged(mem::read(game_man + GAME_MAN_SPAWN_POINT), entity)
                && !write(game_man + GAME_MAN_SPAWN_POINT, &entity.to_le_bytes()) =>
        {
            NO_WARP_SPAWN_POINT
        }
        Some(_) => 0,
    };
    if reason == 0 {
        set_warp_request(base, 1);
    } else {
        NO_WARP_REASON.store(reason, Relaxed);
        REVIVE_FAILED_NO_WARP.fetch_add(1, Relaxed);
    }
}

/// Whether a completed revive zeroes GameMan's one-shot spawn point: only while no load is pending
/// (a warp request that staged its own spawn point keeps it) and the point is set and readable.
pub(super) fn should_clear_spawn_point(load_pending: Option<u8>, spawn_point: Option<u32>) -> bool {
    load_pending == Some(0) && spawn_point.is_some_and(|point| point != 0)
}

/// Whether a failed revive may still write its warp into GameMan: only while the world it ran in
/// (`saved`) is the live one and the completion never saw it replaced (`world_lost`; a new world
/// allocated at the same address would compare equal).
pub(super) fn may_hand_over(saved: usize, current: Option<usize>, world_lost: bool) -> bool {
    !world_lost && same_live_world(saved, current)
}

/// Why [`hand_over_to_stock`] could not request the loading respawn ([`NO_WARP_REASON`]).
pub(super) const NO_WARP_GAME_MAN: u32 = 1;
pub(super) const NO_WARP_LOAD_PENDING: u32 = 2;
pub(super) const NO_WARP_STAGED_BLOCK: u32 = 4;
pub(super) const NO_WARP_SPAWN_POINT: u32 = 8;

/// The status a failed revive waits in once it handed the death to the game's loading respawn, or
/// None to end the transaction now (the quick respawn was switched off meanwhile). Armed again
/// during that load, the next frames would re-run the boss check, the talk wait and the
/// eligibility on the same death.
pub(super) fn failed_revive_status(auto_enabled: bool) -> Option<Status> {
    auto_enabled.then_some(Status::Fallback)
}

/// The player was placed and revived and the completion has not finished: the death's warp
/// request is already cleared, so ending the transaction here needs [`hand_over_to_stock`].
pub(super) fn revive_awaits_completion() -> bool {
    load_status() == Status::Revived
        && PLACEMENT.load(Relaxed) == 3
        && matches!(
            COMPLETION.load(Relaxed),
            WAIT_WORLD | WAIT_ANIMATION | WAIT_CAMERA
        )
}

/// Every frame while armed: the completion, the reveal, and the end of the transaction.
pub(super) fn tick_completion(base: usize, status: Status) {
    if status == Status::Revived {
        complete_native_revive(base);
    }
    reveal_when_ready(base);
    if fade_phase() != FADE_IDLE {
        return;
    }
    match (status, COMPLETION.load(Relaxed)) {
        (Status::Revived, REVIVE_DONE) => {
            // A stock respawn leaves the staged block at -1 and the last block at the
            // destination. A staged block left behind would let a later warp request reload it.
            if let Some(game_man) = game_man(base)
                && mem::read::<u8>(game_man + GAME_MAN_LOAD_PENDING) == Some(0)
                && mem::read::<u32>(game_man + GAME_MAN_STAGED_BLOCK) == Some(STAGED.load(Relaxed))
            {
                write(
                    game_man + GAME_MAN_LAST_BLOCK,
                    &DESTINATION.load(Relaxed).to_le_bytes(),
                );
                write(game_man + GAME_MAN_STAGED_BLOCK, &u32::MAX.to_le_bytes());
            }
            // The death step's one-shot spawn point: the next load spawns there before the saved
            // standing pose, so a later Quit to Title + Continue would land at the grace. The
            // stock activation zeroes it after every load.
            if let Some(game_man) = game_man(base)
                && should_clear_spawn_point(
                    mem::read::<u8>(game_man + GAME_MAN_LOAD_PENDING),
                    mem::read::<u32>(game_man + GAME_MAN_SPAWN_POINT),
                )
            {
                write(game_man + GAME_MAN_SPAWN_POINT, &0_u32.to_le_bytes());
            }
            if RETRY_DIALOG_SOUND_PENDING.swap(false, Relaxed) {
                // The Stake / grace dialog's sound state, which the loading teardown would reset.
                clear_retry_dialog_sound(base);
            }
            // The one save of this death. The stock death step requests it as its transition
            // starts, which this respawn replaced.
            request_save(base);
            LAST_DESTINATION.store(DESTINATION.load(Relaxed), Relaxed);
            LAST_ENTITY.store(ENTITY.load(Relaxed), Relaxed);
            LAST_ORIGIN_MISMATCH.store(ORIGIN_MISMATCH.load(Relaxed), Relaxed);
            LAST_GATE.store(GATE_DECISION.load(Relaxed), Relaxed);
            LAST_HELPERS_LEFT.store(NPC_HELPERS_LEFT.load(Relaxed), Relaxed);
            LAST_INVADERS_LEFT.store(NPC_INVADERS_LEFT.load(Relaxed), Relaxed);
            LAST_SENT_HOME.store(NPC_SENT_HOME.load(Relaxed), Relaxed);
            LAST_FLAG_RESET.store(FLAG_RESET.load(Relaxed), Relaxed);
            LAST_BOSSES_NOTED.store(bosses_noted(), Relaxed);
            LAST_BOSSES_REBUILT.store(bosses_rebuilt(), Relaxed);
            COMPLETED.fetch_add(1, Relaxed);
        }
        (Status::Revived, REVIVE_FAILED) => {
            // Also reached from the stall rescue, which cannot touch the player from its thread.
            restore_stand_up_speed();
            decline(Decline::ReviveFailed);
            // The player may be alive with death flags still set: always hand over to the
            // game's loading respawn once our fade has released.
            hand_over_to_stock(base);
            if let Some(waiting) = failed_revive_status(AUTO_ENABLED.load(Relaxed)) {
                // The requested load is the game's now: no new death is armed against it until
                // it is done (the `Fallback` arm below ends the transaction then).
                set_status(waiting);
                return;
            }
        }
        (Status::Fallback, _) => {
            restore_stand_up_speed();
            if game_man(base).and_then(|game_man| mem::read::<u8>(game_man + GAME_MAN_LOAD_PENDING))
                != Some(0)
            {
                return;
            }
            // After a stall rescue (our thread cannot call the game) or a panic: scripts this
            // respawn stopped start again if the world is still the same. The death is already
            // the game's; a block left stopped is only logged.
            if let Err(error) = reload_block_events(base) {
                record_failure(FailStage::EventsNotRestarted, error.detail());
            }
        }
        _ => return,
    }
    reset_transaction();
    set_status(if AUTO_ENABLED.load(Relaxed) {
        Status::Armed
    } else {
        Status::Off
    });
}

/// The world reset, placement and recovery, run by the death update in status `expected_status`.
pub(super) fn revive_in_place(base: usize, expected_status: Status) {
    if !main_thread() {
        record_failure(FailStage::ReviveState, 1);
        return;
    }
    let context = match eligibility(base) {
        Ok(context) => context,
        Err(detail) => {
            record_failure_at(FailStage::ReviveIneligible, 0, detail);
            return;
        }
    };
    if !swap_status(expected_status, Status::Reviving) {
        record_failure(FailStage::ReviveState, 2);
        return;
    }
    let ProbeContext {
        world,
        player,
        data,
        destination,
        staged,
        entity,
        ..
    } = context;
    DESTINATION.store(destination, Relaxed);
    STAGED.store(staged, Relaxed);
    ENTITY.store(entity, Relaxed);
    let (position, rotation) = match checked_pose(base, &context) {
        Ok(pose) => pose,
        Err(check) => {
            PLACEMENT.store(placement_code(check), Relaxed);
            record_failure_at(
                FailStage::ReviveSpawnCheck,
                0,
                located(&context, check.code()),
            );
            set_status(Status::Revived);
            return;
        }
    };
    // The world reset keeps PartyMemberInfo: NPC helpers and invaders must have left before it.
    if !leave_npc_members(base, context.game_man) {
        record_failure_at(FailStage::NpcLeave, 0, located(&context, 0));
        set_status(Status::Revived);
        return;
    }
    // Stop every map's scripts (boss fights included) before the reset recreates the block
    // characters, as the stock teardown does; they restart after the reset.
    unload_block_events(base, world);
    // Per-visit flags (a used NPC summon sign, ...) are cleared before the events restart, as
    // the stock map setup does.
    reset_temporary_flags(base, context.game_man);
    stop_boss_music(base);
    // `cut_boss_voice_lines`: a boss's line the respawn did not wait for would play on over it;
    // ended while its speaker still exists (the reset rebuilds the characters).
    if CUT_VOICE_LINES.load(Relaxed) && cut_playing_talk(base) {
        VOICE_CUTS.fetch_add(1, Relaxed);
    }
    // Read while the bars still name the fight's bosses: the reset's block setup asks about them.
    note_bosses(base, world);
    type Reset = unsafe extern "system" fn();
    // SAFETY: entry bytes were checked before arming, and this is the main game thread inside the
    // death update with live singleton and player references.
    unsafe { std::mem::transmute::<usize, Reset>(base + WORLD_RESET)() };
    if mem::read(world + MAIN_PLAYER) != Some(player) || data_module(player) != Some(data) {
        reload_block_events_on_failure(base);
        record_failure_at(
            FailStage::PlayerReplaced,
            lost_bits(
                mem::read::<usize>(base + WORLD_SLOT) == Some(world),
                mem::read(world + MAIN_PLAYER) == Some(player),
                data_module(player) == Some(data),
                true,
            ),
            located(&context, 0),
        );
        // Not placed (PLACEMENT stays 0): the death update cancels the fade this frame.
        set_status(Status::Revived);
        return;
    }
    if !places_with_stock(base, player) {
        reload_block_events_on_failure(base);
        PLACEMENT.store(1, Relaxed);
        record_failure_at(
            FailStage::PlacementFunction,
            0,
            located(&context, Check::PlacementFunction.code()),
        );
        set_status(Status::Revived);
        return;
    }
    // SAFETY: the player is still registered and its virtual matches the checked entry. The
    // pose is the stock one for this block (on the gate route, in the player's block's frame).
    unsafe {
        std::mem::transmute::<usize, Place>(base + PLACE_PLAYER)(player, &position, &rotation, 1);
    }
    PLACEMENT.store(3, Relaxed);
    if context.special {
        // The stock respawn consumes the one-shot respawn-point id.
        write(context.game_man + SPECIAL_ONE_SHOT_ID, &0_u32.to_le_bytes());
    }
    // Without this the retained camera flies from the death spot to the spawn.
    request_camera_reset(base, world);
    // Before the first landing at the spawn: a stale forced fall height would make it lethal.
    reset_fall_state(base, player);
    type Recover = unsafe extern "system" fn(usize);
    // SAFETY: the checked entry takes the registered local `PlayerIns`.
    unsafe { std::mem::transmute::<usize, Recover>(base + FULL_RECOVERY)(player) };
    replenish_from_storage(base, context.game_man);
    let hp = mem::read(data + DATA_HP).unwrap_or(u32::MAX);
    HP_AFTER.store(hp, Relaxed);
    if hp.cast_signed() > 0 {
        // Every respawned death counts, also one the game's death handler did not count.
        if count_uncounted_death(base) {
            DEATHS_ADDED.fetch_add(1, Relaxed);
        }
        COMPLETION_WORLD.store(world, Relaxed);
        COMPLETION_WORLD_LOST.store(false, Relaxed);
        COMPLETION_PLAYER.store(player, Relaxed);
        COMPLETION_DATA.store(data, Relaxed);
        COMPLETION.store(WAIT_WORLD, Relaxed);
    } else {
        // No resident completion follows; never leave the maps without their scripts.
        reload_block_events_on_failure(base);
        record_failure_at(FailStage::NoHpAfterRecovery, hp, located(&context, 0));
    }
    set_status(Status::Revived);
}

pub(super) fn reset_transaction() {
    PLACEMENT.store(0, Relaxed);
    RETRY_DIALOG_SOUND_PENDING.store(false, Relaxed);
    DESTINATION.store(0, Relaxed);
    STAGED.store(0, Relaxed);
    ENTITY.store(0, Relaxed);
    HP_AFTER.store(0, Relaxed);
    REVEAL.store(false, Relaxed);
    CHOICE_HELPER.store(0, Relaxed);
    COMPLETION.store(0, Relaxed);
    NPC_HELPERS_LEFT.store(0, Relaxed);
    NPC_INVADERS_LEFT.store(0, Relaxed);
    NPC_SENT_HOME.store(0, Relaxed);
    forget_bosses();
}
