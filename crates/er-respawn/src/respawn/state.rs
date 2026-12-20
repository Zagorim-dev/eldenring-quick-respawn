//! The respawn transaction's state: lock-free atomics written on the game thread and read by our
//! threads (and the reverse for the options), plus the clock and thread checks.

use std::sync::OnceLock;
use std::time::Instant;

use windows::Win32::System::Threading::GetCurrentThreadId;

use super::*;

/// The game's main thread (its window's thread), recorded when armed.
pub(super) static MAIN_TID: AtomicU32 = AtomicU32::new(0);
pub(super) static AUTO_ENABLED: AtomicBool = AtomicBool::new(false);
/// Clock origin of [`now_ms`] (set when armed).
pub(super) static START: OnceLock<Instant> = OnceLock::new();

/// The camera snap requested with the stand-up was accepted: no second snap after the stand-up,
/// which would jump the camera in view. Game thread only.
pub(super) static EARLY_SNAP: AtomicBool = AtomicBool::new(false);

/// Grace for a rendered opaque-cover acknowledgment before snapping the plate black.
pub(super) const COVER_SNAP_GRACE_MS: u64 = 150;
/// Keep the native plate almost transparent until the cover is nearly opaque.
pub(super) const PLATE_UNDER_COVER_SECONDS: f32 = 20.0;
/// Cover fade-in progress at which the plate snaps black (before the cover's own opaque report).
pub(super) const PLATE_SNAP_PROGRESS: f32 = 0.85;

/// The current respawn is hidden by the cover (set when its cover starts).
pub(super) static COVER_ACTIVE: AtomicBool = AtomicBool::new(false);

/// The respawn's own timeouts: the whole cover, the revive, and one fade step.
pub(super) const COVER_WATCHDOG_MS: u64 = 5_000;
pub(super) const REVIVE_WATCHDOG_MS: u64 = 4_500;
pub(super) const FADE_STEP_WATCHDOG_MS: u64 = 1_000;
/// The longest configurable fade-in, plus the plate's snap grace, leaves at least 50 ms of slow
/// frames before the fade-step watchdog cancels the respawn.
const _: () = {
    let longest = if MAX_BLACK_FADE_SECONDS > MAX_FOG_IN_SECONDS {
        MAX_BLACK_FADE_SECONDS
    } else {
        MAX_FOG_IN_SECONDS
    };
    assert!((longest * 1000.0) as u64 + COVER_SNAP_GRACE_MS + 50 <= FADE_STEP_WATCHDOG_MS);
};

/// Trampolines to the original death update and save / load request service.
pub(super) static ORIGINAL_DEATH_UPDATE: AtomicUsize = AtomicUsize::new(0);
pub(super) static ORIGINAL_SAVE_SERVICE: AtomicUsize = AtomicUsize::new(0);
/// Trampoline to the original respawn check; 0 while the boss rebuild is unavailable.
pub(super) static ORIGINAL_RESPAWN_CHECK: AtomicUsize = AtomicUsize::new(0);
/// The respawn's state, stored in [`STATUS`] (codes are stable: failure logs show them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Status {
    Off = 0,
    /// Idle, waiting for a death.
    Armed = 1,
    /// World reset, placement, recovery.
    Reviving = 2,
    /// The revive ran (placed when `PLACEMENT` is 3); the completion follows.
    Revived = 3,
    /// Our fade to black is running.
    Fading = 5,
    /// The death was handed back to the game; re-arms once no load is pending.
    Fallback = 6,
}

impl Status {
    /// Only our codes are ever stored; anything else reads as off.
    pub(super) fn from_code(code: u32) -> Self {
        match code {
            1 => Self::Armed,
            2 => Self::Reviving,
            3 => Self::Revived,
            5 => Self::Fading,
            6 => Self::Fallback,
            _ => Self::Off,
        }
    }
}

pub(super) static STATUS: AtomicU32 = AtomicU32::new(Status::Off as u32);

pub(super) fn load_status() -> Status {
    Status::from_code(STATUS.load(Relaxed))
}

pub(super) fn set_status(status: Status) {
    STATUS.store(status as u32, Relaxed);
}

/// True when the status was still `from` and moved to `to`.
pub(super) fn swap_status(from: Status, to: Status) -> bool {
    STATUS
        .compare_exchange(from as u32, to as u32, Relaxed, Relaxed)
        .is_ok()
}
pub(super) static DESTINATION: AtomicU32 = AtomicU32::new(0);
/// The block the game's death step staged (= [`DESTINATION`] except on the gate route, where the
/// revive stays in the player's block): what a fallback re-stages and what the completion clears.
pub(super) static STAGED: AtomicU32 = AtomicU32::new(0);
pub(super) static HP_AFTER: AtomicU32 = AtomicU32::new(0);
pub(super) static ENTITY: AtomicU32 = AtomicU32::new(0);
/// 0 not attempted, 1 context unavailable, 2 pose mismatch, 3 placed.
pub(super) static PLACEMENT: AtomicU32 = AtomicU32::new(0);
/// Fade phases: the plate is not ours, our fade to black runs, black (the revive and its
/// completion), our fade back in. The main thread owns the plate.
pub(super) const FADE_IDLE: u32 = 0;
pub(super) const FADE_OUT: u32 = 1;
pub(super) const FADE_BLACK: u32 = 2;
pub(super) const FADE_IN: u32 = 3;
static FADE_PHASE: AtomicU32 = AtomicU32::new(FADE_IDLE);
pub(super) static FADE_PLATE: AtomicUsize = AtomicUsize::new(0);
pub(super) static FADE_SINCE_MS: AtomicU64 = AtomicU64::new(0);
pub(super) static REVEAL: AtomicBool = AtomicBool::new(false);
pub(super) static FADE_STEP: AtomicUsize = AtomicUsize::new(0);
pub(super) static CHOICE_HELPER: AtomicUsize = AtomicUsize::new(0);
pub(super) static CHOICE_TIMER_BEFORE: AtomicU32 = AtomicU32::new(0);
/// Completion phases; completion runs only on the same main thread as placement.
pub(super) const WAIT_WORLD: u32 = 1;
pub(super) const WAIT_ANIMATION: u32 = 2;
pub(super) const WAIT_CAMERA: u32 = 3;
pub(super) const REVIVE_DONE: u32 = 4;
pub(super) const REVIVE_FAILED: u32 = 5;
pub(super) static COMPLETION: AtomicU32 = AtomicU32::new(0);
pub(super) static COMPLETION_WORLD: AtomicUsize = AtomicUsize::new(0);
/// The completion saw [`COMPLETION_WORLD`] replaced: a failed revive must not hand its warp to
/// whatever world is live now (`may_hand_over`).
pub(super) static COMPLETION_WORLD_LOST: AtomicBool = AtomicBool::new(false);
pub(super) static COMPLETION_PLAYER: AtomicUsize = AtomicUsize::new(0);
pub(super) static COMPLETION_DATA: AtomicUsize = AtomicUsize::new(0);
pub(super) static COMPLETED: AtomicU64 = AtomicU64::new(0);
pub(super) static LAST_DESTINATION: AtomicU32 = AtomicU32::new(0);
pub(super) static LAST_ENTITY: AtomicU32 = AtomicU32::new(0);
/// This death's spawn check saw the player's origin differ from the respawn area's frame (logged
/// only); cleared between deaths.
pub(super) static ORIGIN_MISMATCH: AtomicBool = AtomicBool::new(false);
/// `LAST_*`: the value at the last completed resident respawn.
pub(super) static LAST_ORIGIN_MISMATCH: AtomicBool = AtomicBool::new(false);
/// [`gate::GATE_DECISION`].
pub(super) static LAST_GATE: AtomicU32 = AtomicU32::new(0);
/// NPC helpers and invaders this death's revive made leave the party (set before the reset).
pub(super) static NPC_HELPERS_LEFT: AtomicU32 = AtomicU32::new(0);
pub(super) static NPC_INVADERS_LEFT: AtomicU32 = AtomicU32::new(0);
/// Departed NPC characters this death put back at their home position.
pub(super) static NPC_SENT_HOME: AtomicU32 = AtomicU32::new(0);
pub(super) static LAST_SENT_HOME: AtomicU32 = AtomicU32::new(0);
pub(super) static LAST_HELPERS_LEFT: AtomicU32 = AtomicU32::new(0);
pub(super) static LAST_INVADERS_LEFT: AtomicU32 = AtomicU32::new(0);
pub(super) static LAST_FLAG_RESET: AtomicU32 = AtomicU32::new(0);
pub(super) static LAST_BOSSES_NOTED: AtomicU32 = AtomicU32::new(0);
pub(super) static LAST_BOSSES_REBUILT: AtomicU32 = AtomicU32::new(0);
/// Session counters, see the [`Snapshot`] fields. `EARLY_SKIPS`: deaths whose death-timed cover
/// was not started because their respawn point is not in the block of the death.
pub(super) static EARLY_SKIPS: AtomicU32 = AtomicU32::new(0);
pub(super) static DEATH_WAITS_CUT: AtomicU32 = AtomicU32::new(0);
pub(super) static VOICE_CUTS: AtomicU32 = AtomicU32::new(0);
pub(super) static DEATHS_ADDED: AtomicU32 = AtomicU32::new(0);
/// Storage-chest refills run by the revive, and the last one's duration in µs.
pub(super) static REPLENISH_RUNS: AtomicU32 = AtomicU32::new(0);
pub(super) static LAST_REPLENISH_US: AtomicU32 = AtomicU32::new(0);
/// See [`Snapshot::last_geometry_release`] and [`Snapshot::last_geometry_release_ms`].
pub(super) static LAST_GEOMETRY_RELEASE: AtomicU32 = AtomicU32::new(0);
pub(super) static LAST_GEOMETRY_RELEASE_MS: AtomicU32 = AtomicU32::new(0);
/// Last resident bloodstain restore: 0 not run, 1 none recorded, 2 already present, 3 spawned,
/// 4 the game's refresh left no instance, 5 controller unavailable.
pub(super) static BLOODSTAIN: AtomicU32 = AtomicU32::new(0);
/// Present count when the boss-bar sources were last cleared during this revive.
pub(super) static BOSS_CLEAR_PRESENT: AtomicU32 = AtomicU32::new(0);
/// Blocks whose events were unloaded and await `reload_block_events` (game thread only).
pub(super) static EVENT_BLOCKS: [AtomicU32; EVENT_BLOCKS_MAX] =
    [const { AtomicU32::new(0) }; EVENT_BLOCKS_MAX];
pub(super) static EVENT_BLOCK_COUNT: AtomicUsize = AtomicUsize::new(0);
/// `WORLD_SLOT` value the saved blocks were unloaded from; see `same_live_world`.
pub(super) static EVENT_WORLD: AtomicUsize = AtomicUsize::new(0);
/// Per saved block: it still had event instances right after the unload (`should_reload`).
pub(super) static EVENT_BLOCK_RESIDUAL: [AtomicBool; EVENT_BLOCKS_MAX] =
    [const { AtomicBool::new(false) }; EVENT_BLOCKS_MAX];
/// Deaths left to the game's loading respawn, the last reason, and a latch so one death counts
/// once. Written by the game thread, read by ours.
pub(super) static DECLINED: AtomicU64 = AtomicU64::new(0);
pub(super) static LAST_DECLINE: AtomicU32 = AtomicU32::new(0);
pub(super) static DECLINE_LATCH: AtomicBool = AtomicBool::new(false);
pub(super) static FAULTED: AtomicBool = AtomicBool::new(false);
/// See [`Snapshot::revive_failed_no_warp`].
pub(super) static REVIVE_FAILED_NO_WARP: AtomicU32 = AtomicU32::new(0);
/// See [`Snapshot::no_warp_reason`].
pub(super) static NO_WARP_REASON: AtomicU32 = AtomicU32::new(0);

/// Every game-data write of the respawn: refused unless the range is committed read-write data.
/// GameMan and the music controller have no vtable check of their own and rely on this.
pub(super) fn write(addr: usize, data: &[u8]) -> bool {
    mem::write_data(addr, data)
}

/// A guarded hook panicked: off for the session, since a bug in our own code could repeat every
/// frame. Every other failure keeps the respawn armed.
pub(super) fn fault() {
    FAULTED.store(true, Relaxed);
    AUTO_ENABLED.store(false, Relaxed);
}

/// Lock-free view of the respawn, for logging.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// A death is being handled (fade, reset or revive in progress).
    pub busy: bool,
    /// The automatic respawn is armed.
    pub enabled: bool,
    /// A guarded hook panicked and the respawn switched itself off.
    pub faulted: bool,
    /// Resident respawns completed this session.
    pub completed: u64,
    /// Deaths left to the game's loading respawn this session.
    pub declined: u64,
    /// [`Decline`] code of the last fallback (0 none).
    pub last_decline: u32,
    /// Exact check and location of the last fallback.
    pub decline_detail: Ineligible,
    /// Block id of the last resident respawn.
    pub last_destination: u32,
    /// Spawn-point id of the last resident respawn.
    pub last_entity: u32,
    /// The last resident respawn ran with the player's origin different from the respawn area's
    /// frame (the game keeps a stale origin after walking into another block; not a decline).
    pub last_origin_mismatch: bool,
    /// What `respawn_at_gate` did for the last resident respawn ([`crate::gate_label`]): 0 the
    /// option was off, 1 respawned at the gate, more: the reason it was not.
    pub last_gate: u32,
    /// Summoned NPC helpers the last resident respawn sent away.
    pub last_helpers_left: u32,
    /// NPC invaders the last resident respawn sent away.
    pub last_invaders_left: u32,
    /// Departed NPC characters the last resident respawn put back at their home position.
    pub last_sent_home: u32,
    /// Temporary event flags at the last resident respawn: 0 not run, 1 cleared, 2 skipped by
    /// the game's own guard, 3 the flag manager was unavailable.
    pub last_flag_reset: u32,
    /// Living characters on the boss bars when the last resident respawn reset the world.
    pub last_bosses_noted: u32,
    /// Those of them the reset rebuilt only because the respawn asked it to (their NpcParam
    /// disables respawn).
    pub last_bosses_rebuilt: u32,
    /// Map blocks whose talk scripts (NPCs, buddy stones, ...) the last resident respawn restarted.
    pub last_talk_blocks: u32,
    /// Talk scripts in those blocks that took their first update.
    pub last_talk_scripts: u32,
    /// Map blocks the last resident respawn found unloaded when it restarted the map scripts
    /// (the respawn point is elsewhere); their scripts start when the game loads them again.
    pub last_event_blocks_unloaded: u32,
    /// The first of those blocks, and how it was found: 1 the block has no record, 2 its record
    /// is not loaded.
    pub last_event_block_unloaded: u32,
    /// See [`Snapshot::last_event_block_unloaded`].
    pub last_event_block_unloaded_why: u32,
    /// The first map block the last script restart left stopped (its record is unusable); 0 =
    /// none.
    pub last_event_block_stopped: u32,
    /// The last map script stop and restart: blocks with scripts, blocks stopped, the first
    /// block not stopped and why (0 none, 1 no record, 2 record not loaded, 3 record unusable),
    /// blocks started again, blocks found running already and the first of them.
    pub last_event_restart: [u32; 7],
    /// Map collision parts of the blocks that restart seen, and those switched back to their
    /// map-data state.
    pub last_collision_reset: [u32; 2],
    /// The last scene reset: characters whose standby-ended flag was cleared, areas whose event
    /// sky override was cleared, the weather request (0 unchanged, 1 force ended, 2 forced, 3
    /// skipped: the game's request was locked, busy or unreadable, 4 no weather object), the
    /// forced weather id, and areas whose sky override was skipped (a request already pending).
    pub last_scene_reset: [u32; 5],
    /// Deaths whose death-timed cover was not started because they will fall back (their
    /// respawn point is not in the block of the death).
    pub early_cover_skips: u32,
    /// Deaths whose 1.5 s death-restart countdown was ended once the fast cover was opaque.
    pub death_waits_cut: u32,
    /// Talk lines (a boss's line at the death) silenced by `cut_boss_voice_lines`.
    pub voice_cuts: u32,
    /// Respawned deaths the game's death handler left uncounted (a summoned NPC present), added
    /// to the death count by the revive.
    pub deaths_added: u32,
    /// Storage-chest refills run by the revive.
    pub replenish_runs: u32,
    /// Duration of the last of them, in µs.
    pub last_replenish_us: u32,
    /// Why the last held reveal was released: 0 none yet, 1 fast uncover, 2 cover watchdog, 3 the
    /// fades seen drained, 4 the destination block settled with no fade seen, 5 no fade within
    /// the 900 ms fallback.
    pub last_geometry_release: u32,
    /// When, in ms after the plate turned black.
    pub last_geometry_release_ms: u32,
    /// Bloodstain restore result of the last revive: 0 not run, 1 none recorded, 2 already
    /// present, 3 restored, 4 not restored, 5 controller unavailable.
    pub bloodstain: u32,
    /// Times the "YOU DIED" time was written to the game's param (0: not applied yet).
    pub you_died_writes: u32,
    /// Times the param's own value was put back (respawn paused, or the setting is the game's
    /// time).
    pub you_died_restores: u32,
    /// Writes that replaced a value we had not put back ourselves (a game param reload, or
    /// another mod).
    pub you_died_reloads: u32,
    /// Respawns the stall watchdog had to end (the game stopped running the death update).
    pub stall_rescues: u32,
    /// Failed revives after which no loading respawn could be requested (GameMan missing or a
    /// load already pending): the player may be stuck until the area is reloaded.
    pub revive_failed_no_warp: u32,
    /// Why the last revive could not hand over to the loading respawn ([`crate::no_warp_label`]:
    /// 1 GameMan missing, 2 a load already pending, 4 staged block not written, 8 spawn point not
    /// written).
    pub no_warp_reason: u32,
    /// Started respawns that failed (each handed to the game's loading respawn).
    pub failures: u64,
    /// The last of them, with the transaction's state when it failed.
    pub last_failure: Failure,
}

/// Whether a respawn is in flight.
pub(super) fn busy(status: Status, fade_phase: u32, completion: u32) -> bool {
    matches!(status, Status::Reviving | Status::Fading)
        || fade_phase != FADE_IDLE
        || matches!(completion, WAIT_WORLD | WAIT_ANIMATION | WAIT_CAMERA)
}

pub(super) fn respawn_busy() -> bool {
    busy(load_status(), fade_phase(), COMPLETION.load(Relaxed))
}

/// Reads the counters without touching game memory. Any thread.
pub fn snapshot() -> Snapshot {
    Snapshot {
        busy: respawn_busy(),
        enabled: AUTO_ENABLED.load(Relaxed),
        faulted: FAULTED.load(Relaxed),
        completed: COMPLETED.load(Relaxed),
        declined: DECLINED.load(Relaxed),
        last_decline: LAST_DECLINE.load(Relaxed),
        decline_detail: last_decline_detail(),
        last_destination: LAST_DESTINATION.load(Relaxed),
        last_entity: LAST_ENTITY.load(Relaxed),
        last_origin_mismatch: LAST_ORIGIN_MISMATCH.load(Relaxed),
        last_gate: LAST_GATE.load(Relaxed),
        last_helpers_left: LAST_HELPERS_LEFT.load(Relaxed),
        last_invaders_left: LAST_INVADERS_LEFT.load(Relaxed),
        last_sent_home: LAST_SENT_HOME.load(Relaxed),
        last_flag_reset: LAST_FLAG_RESET.load(Relaxed),
        last_bosses_noted: LAST_BOSSES_NOTED.load(Relaxed),
        last_bosses_rebuilt: LAST_BOSSES_REBUILT.load(Relaxed),
        last_talk_blocks: TALK_BLOCKS_RESTARTED.load(Relaxed),
        last_talk_scripts: TALK_SCRIPTS_RESTARTED.load(Relaxed),
        last_event_blocks_unloaded: EVENT_BLOCKS_UNLOADED.load(Relaxed),
        last_event_block_unloaded: EVENT_BLOCK_UNLOADED.load(Relaxed),
        last_event_block_unloaded_why: EVENT_BLOCK_UNLOADED_WHY.load(Relaxed),
        last_event_block_stopped: EVENT_BLOCK_STOPPED.load(Relaxed),
        last_event_restart: std::array::from_fn(|i| {
            EVENT_RESTART.get(i).map_or(0, |cell| cell.load(Relaxed))
        }),
        last_collision_reset: std::array::from_fn(|i| {
            COLLISION_RESET.get(i).map_or(0, |cell| cell.load(Relaxed))
        }),
        last_scene_reset: std::array::from_fn(|i| {
            SCENE_RESET.get(i).map_or(0, |cell| cell.load(Relaxed))
        }),
        early_cover_skips: EARLY_SKIPS.load(Relaxed),
        death_waits_cut: DEATH_WAITS_CUT.load(Relaxed),
        voice_cuts: VOICE_CUTS.load(Relaxed),
        deaths_added: DEATHS_ADDED.load(Relaxed),
        replenish_runs: REPLENISH_RUNS.load(Relaxed),
        last_replenish_us: LAST_REPLENISH_US.load(Relaxed),
        last_geometry_release: LAST_GEOMETRY_RELEASE.load(Relaxed),
        last_geometry_release_ms: LAST_GEOMETRY_RELEASE_MS.load(Relaxed),
        bloodstain: BLOODSTAIN.load(Relaxed),
        you_died_writes: YOU_DIED_WRITES.load(Relaxed),
        you_died_restores: YOU_DIED_RESTORES.load(Relaxed),
        you_died_reloads: YOU_DIED_RELOADS.load(Relaxed),
        stall_rescues: STALL_RESCUES.load(Relaxed),
        revive_failed_no_warp: REVIVE_FAILED_NO_WARP.load(Relaxed),
        no_warp_reason: NO_WARP_REASON.load(Relaxed),
        failures: failures(),
        last_failure: last_failure(),
    }
}

/// Called with `true` when a respawn takes the black plate and `false` when it lets it go.
static COVER_OBSERVER: OnceLock<fn(bool)> = OnceLock::new();

/// Registers a function told whether a quick respawn owns the game's black fade plate (first call
/// wins), for code that treats a black plate as a loading screen. Called on the game thread: it
/// must be lock-free and must not allocate. Register it before [`enable_on_thread`].
pub fn set_cover_observer(observer: fn(bool)) {
    let _ = COVER_OBSERVER.set(observer);
}

pub(super) fn fade_phase() -> u32 {
    FADE_PHASE.load(Relaxed)
}

/// Tells the observer when the plate's owner changes.
pub(super) fn set_fade_phase(phase: u32) {
    if phase == FADE_OUT {
        reset_geometry_tracking();
    }
    FADE_SINCE_MS.store(now_ms(), Relaxed);
    let previous = FADE_PHASE.swap(phase, Relaxed);
    if (previous != FADE_IDLE) != (phase != FADE_IDLE)
        && let Some(observer) = COVER_OBSERVER.get()
    {
        observer(phase != FADE_IDLE);
    }
}

pub(super) fn fade_elapsed_ms() -> u64 {
    now_ms().saturating_sub(FADE_SINCE_MS.load(Relaxed))
}

/// Milliseconds since the respawn was first armed (0 before).
pub(super) fn now_ms() -> u64 {
    START
        .get()
        .map_or(0, |start| start.elapsed().as_millis() as u64)
}

pub(super) fn main_thread() -> bool {
    // SAFETY: reads the calling thread's id; no other effect.
    unsafe { GetCurrentThreadId() == MAIN_TID.load(Relaxed) }
}
