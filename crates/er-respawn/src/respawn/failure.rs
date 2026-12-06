//! Why a respawn that had already started failed, with the transaction's state at that moment
//! (`Snapshot::failures` / `Snapshot::last_failure`). A failure hands the death to the game's
//! loading respawn; the quick respawn stays armed for the next death (only a panic in our own
//! code switches it off).
//!
//! Written on the game's main thread (or the stall watchdog's), read from another: the fields
//! first, the counter last, so a reader sees a complete record unless a second failure lands
//! while it reads.

use std::sync::atomic::Ordering::{Acquire, Release};

use super::*;

/// Where a started respawn failed. Codes are stable (they appear in logs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum FailStage {
    /// The fade was cancelled before the revive: `detail` holds [`FADE_*`](fade_cancel_reasons)
    /// bits.
    FadeCancelled = 1,
    /// At the revive, the death was no longer eligible: `check` is the failed check.
    ReviveIneligible = 2,
    /// At the revive, the spawn pose check failed: `check` is the failed check.
    ReviveSpawnCheck = 3,
    /// NPC helpers or invaders could not be sent away before the world reset.
    NpcLeave = 4,
    /// The world reset replaced the player or its data module.
    PlayerReplaced = 5,
    /// The player's placement function is not the game's own.
    PlacementFunction = 6,
    /// The full recovery left the player at `detail` HP (as i32).
    NoHpAfterRecovery = 7,
    /// The Stake / grace choice could not be finished.
    ChoiceFinish = 8,
    /// During completion the player was lost: `detail` holds [`LOST_*`](lost_bits) bits.
    PlayerLost = 9,
    /// The revive did not complete within its watchdog.
    ReviveTimeout = 10,
    /// The player's revive fields could not be resolved.
    ReviveFields = 11,
    /// The death flags were not all pending: `detail` lists the missing ones (1 dead reset,
    /// 2 recovery, 4 death warp, 8 Lua pause).
    DeathFlagsMissing = 12,
    /// The stand-up animation could not be written.
    StandUpWrite = 13,
    /// The death flags could not be cleared after the stand-up.
    DeathFlagsNotCleared = 14,
    /// The game stopped running the death update mid-respawn; the stall watchdog ended it.
    Stall = 15,
    /// A panic in our own hook code: `detail` 1 death update, 2 choice blackout, 3 stock choice.
    Panic = 16,
    /// The revive ran off the game's main thread, or another revive was already running.
    ReviveState = 17,
    /// Map scripts the revive stopped could not all be started again: `detail` is
    /// `EventReloadError::detail` (blocks left stopped, plus [`EVENTS_UNREADABLE`] when nothing
    /// could be read).
    EventsNotRestarted = 18,
    /// The recorded bloodstain (lost runes) is not in the world before the reveal: `detail` is the
    /// restore result (4 the game's refresh left none, 5 controller unavailable).
    BloodstainNotRestored = 19,
    /// Talk scripts could not all be restarted: `detail` is the number of map blocks whose
    /// scripts the game's build refused (those blocks are left without talk scripts).
    TalkNotRestarted = 20,
}

impl FailStage {
    /// Log label for a stage code (0 or unknown: "unknown").
    pub fn label(code: u32) -> &'static str {
        match code {
            1 => "fade cancelled before the revive",
            2 => "death no longer eligible at the revive",
            3 => "spawn pose check failed at the revive",
            4 => "NPC helpers or invaders could not be sent away",
            5 => "the world reset replaced the player",
            6 => "unexpected player placement function",
            7 => "player HP not restored by the recovery",
            8 => "Stake / grace choice could not be finished",
            9 => "player lost during the completion (world or player replaced, or dead again)",
            10 => "revive did not complete in time",
            11 => "revive fields unavailable",
            12 => "death flags not pending at the completion",
            13 => "stand-up animation could not be started",
            14 => "death flags could not be cleared",
            15 => "the game stopped running the death sequence (stall watchdog)",
            16 => "internal error (panic) in the respawn hook",
            17 => "revive called off the main thread or while another ran",
            18 => "map scripts could not be restarted",
            19 => "bloodstain (lost runes) could not be restored",
            20 => "talk scripts could not be restarted",
            _ => "unknown",
        }
    }
}

/// [`FailStage::FadeCancelled`] reasons.
pub(super) const FADE_NOT_PENDING: u32 = 1;
pub(super) const FADE_STEP_CHANGED: u32 = 2;
pub(super) const FADE_PLATE_LOST: u32 = 4;
pub(super) const FADE_STEP_TIMEOUT: u32 = 8;

/// Every reason the running fade must be cancelled (0: none).
pub(super) fn fade_cancel_reasons(
    pending: bool,
    same_step: bool,
    plate_up: bool,
    elapsed_ms: u64,
) -> u32 {
    let mut reasons = 0;
    if !pending {
        reasons |= FADE_NOT_PENDING;
    }
    if !same_step {
        reasons |= FADE_STEP_CHANGED;
    }
    if !plate_up {
        reasons |= FADE_PLATE_LOST;
    }
    if elapsed_ms >= FADE_STEP_WATCHDOG_MS {
        reasons |= FADE_STEP_TIMEOUT;
    }
    reasons
}

/// [`FailStage::PlayerLost`] parts.
pub(super) const LOST_WORLD: u32 = 1;
pub(super) const LOST_PLAYER: u32 = 2;
pub(super) const LOST_DATA: u32 = 4;
pub(super) const LOST_HP: u32 = 8;

/// Which part of the revived player is gone (0: all retained). A replaced world is a quit to the
/// title or a load.
pub(super) fn lost_bits(world_same: bool, player_same: bool, data_same: bool, alive: bool) -> u32 {
    let mut bits = 0;
    if !world_same {
        bits |= LOST_WORLD;
    }
    if !player_same {
        bits |= LOST_PLAYER;
    }
    if !data_same {
        bits |= LOST_DATA;
    }
    if !alive {
        bits |= LOST_HP;
    }
    bits
}

/// The last failure of a started respawn, with the transaction's state when it failed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Failure {
    /// [`FailStage`] code.
    pub stage: u32,
    /// Stage-specific detail (see each [`FailStage`]).
    pub detail: u32,
    /// Failed check ([`Ineligible::label`]), when the stage has one.
    pub check: u32,
    /// Respawn status when it failed (0 off, 1 armed, 2 reviving, 3 revived, 5 fading out,
    /// 6 fallback).
    pub status: u32,
    /// Completion phase (1 world, 2 stand-up, 3 camera, 4 done, 5 failed).
    pub completion: u32,
    /// Fade phase (0 idle, 1 fade-out, 2 black, 3 fade-in).
    pub fade_phase: u32,
    /// Milliseconds since the current fade step began.
    pub fade_elapsed_ms: u64,
    /// Milliseconds since the respawn was armed (orders failures against other log lines).
    pub at_ms: u64,
    /// Block of the death (when the failed check located it).
    pub source: u32,
    /// Block of the revive.
    pub destination: u32,
    /// Block the game's death step staged.
    pub staged: u32,
    /// Spawn-point id.
    pub entity: u32,
    /// Placement result (0 not attempted, 1 context unavailable, 2 pose mismatch, 3 placed).
    pub placement: u32,
    /// HP after the recovery (as i32).
    pub hp_after: u32,
    /// The cover hid this respawn (else the black fade).
    pub covering: bool,
    /// A Stake / grace choice preceded it.
    pub choice: bool,
    /// `respawn_at_gate` decision ([`crate::gate_label`]).
    pub gate: u32,
}

/// Names of the set bits of `bits`, from `names` (bit 0 first), joined by ", ".
fn bit_names(bits: u32, names: &[&str]) -> String {
    let named: Vec<&str> = names
        .iter()
        .enumerate()
        .filter(|&(bit, _)| bits & (1 << bit) != 0)
        .map(|(_, name)| *name)
        .collect();
    if named.is_empty() {
        format!("{bits:#x}")
    } else {
        named.join(", ")
    }
}

fn completion_label(phase: u32) -> &'static str {
    match phase {
        0 => "none",
        WAIT_WORLD => "waiting for the world reset",
        WAIT_ANIMATION => "waiting for the stand-up",
        WAIT_CAMERA => "waiting for the camera",
        REVIVE_DONE => "done",
        REVIVE_FAILED => "failed",
        _ => "unknown",
    }
}

fn status_label(status: u32) -> &'static str {
    match status {
        0 => "off",
        1 => "armed",
        2 => "reviving",
        3 => "revived",
        5 => "fading out",
        6 => "fallback",
        _ => "unknown",
    }
}

fn placement_label(placement: u32) -> &'static str {
    match placement {
        0 => "not attempted",
        1 => "context unavailable",
        2 => "pose mismatch",
        3 => "placed",
        _ => "unknown",
    }
}

impl Failure {
    fn detail_text(&self) -> String {
        let d = self.detail;
        let flags = ["dead reset", "recovery", "death warp", "Lua pause"];
        match self.stage {
            1 => format!(
                "reasons: {}",
                bit_names(
                    d,
                    &[
                        "death transition no longer pending (the game moved on)",
                        "death step object changed",
                        "fade plate lost",
                        "fade step timed out",
                    ],
                )
            ),
            5 | 9 => format!(
                "lost: {}",
                bit_names(
                    d,
                    &[
                        "world replaced (quit to title or load)",
                        "player replaced",
                        "player data replaced",
                        "player HP not above 0",
                    ],
                )
            ),
            7 => format!("HP after recovery {}", d.cast_signed()),
            8 => format!("death step transition state {d}"),
            10 => format!("world reset state {d} (0 = finished)"),
            12 | 14 => format!("missing death flags: {}", bit_names(d, &flags)),
            15 => format!("{d} ms without a death-update tick"),
            16 => match d {
                1 => "in the death update".into(),
                2 => "in the choice blackout skip".into(),
                3 => "in the stock choice finish".into(),
                _ => format!("place {d}"),
            },
            17 => match d {
                1 => "not on the game's main thread".into(),
                2 => "the respawn status changed before the revive".into(),
                _ => format!("code {d}"),
            },
            18 if d & EVENTS_UNREADABLE != 0 => format!(
                "event system or map owner unreadable, {} block(s) left without scripts",
                d & !EVENTS_UNREADABLE
            ),
            18 => format!("{d} block(s) without a usable record left without scripts"),
            19 => match d {
                4 => "the game's refresh left no bloodstain".into(),
                5 => "bloodstain controller unavailable".into(),
                _ => format!("restore result {d}"),
            },
            20 => format!("{d} block(s) left without talk scripts"),
            _ if d != 0 => format!("detail {d:#x}"),
            _ => String::new(),
        }
    }

    /// Every recorded field in words, for the log (one line).
    pub fn describe(&self) -> String {
        let mut text = format!("{} (stage {})", FailStage::label(self.stage), self.stage);
        let detail = self.detail_text();
        if !detail.is_empty() {
            text += &format!("; {detail}");
        }
        if self.check != 0 {
            text += &format!(
                "; check {}: {}",
                self.check & 0xff,
                Ineligible::label(self.check)
            );
        }
        text += &format!(
            "; status {} ({}), completion {} ({}), fade phase {}, {} ms into the fade step, \
             {} ms after arming",
            self.status,
            status_label(self.status),
            self.completion,
            completion_label(self.completion),
            self.fade_phase,
            self.fade_elapsed_ms,
            self.at_ms,
        );
        text += &format!(
            "; death block {:#010x}, respawn block {:#010x}, staged block {:#010x}, spawn point {}",
            self.source, self.destination, self.staged, self.entity,
        );
        text += &format!(
            "; placement {} ({}), HP after recovery {}, {}, {}",
            self.placement,
            placement_label(self.placement),
            self.hp_after.cast_signed(),
            if self.covering {
                "under the cover"
            } else {
                "black fade"
            },
            if self.choice {
                "after a Stake / grace choice"
            } else {
                "no choice"
            },
        );
        if self.gate != 0 {
            text += &format!("; respawn_at_gate: {}", gate_label(self.gate));
        }
        text
    }
}

/// Log text of `Snapshot::no_warp_reason`.
pub fn no_warp_label(code: u32) -> &'static str {
    match code {
        NO_WARP_GAME_MAN => "GameMan unavailable",
        NO_WARP_LOAD_PENDING => "a load was already pending",
        NO_WARP_STAGED_BLOCK => "the staged block could not be written",
        NO_WARP_SPAWN_POINT => "the spawn point could not be written",
        _ => "unknown",
    }
}

static FAILURES: AtomicU64 = AtomicU64::new(0);
static F_STAGE: AtomicU32 = AtomicU32::new(0);
static F_DETAIL: AtomicU32 = AtomicU32::new(0);
static F_CHECK: AtomicU32 = AtomicU32::new(0);
static F_STATUS: AtomicU32 = AtomicU32::new(0);
static F_COMPLETION: AtomicU32 = AtomicU32::new(0);
static F_FADE_PHASE: AtomicU32 = AtomicU32::new(0);
static F_FADE_ELAPSED: AtomicU64 = AtomicU64::new(0);
static F_AT: AtomicU64 = AtomicU64::new(0);
static F_SOURCE: AtomicU32 = AtomicU32::new(0);
static F_DESTINATION: AtomicU32 = AtomicU32::new(0);
static F_STAGED: AtomicU32 = AtomicU32::new(0);
static F_ENTITY: AtomicU32 = AtomicU32::new(0);
static F_PLACEMENT: AtomicU32 = AtomicU32::new(0);
static F_HP_AFTER: AtomicU32 = AtomicU32::new(0);
static F_COVERING: AtomicBool = AtomicBool::new(false);
static F_CHOICE: AtomicBool = AtomicBool::new(false);
static F_GATE: AtomicU32 = AtomicU32::new(0);

/// Records a failure at `stage` with the current transaction state and ends the boss rebuild.
/// Atomic stores only: any thread, no logging.
pub(super) fn record_failure(stage: FailStage, detail: u32) {
    record_failure_at(stage, detail, Ineligible::default());
}

/// [`record_failure`] with a failed check and where it happened (`located.source` etc.; a 0
/// location keeps the transaction's own blocks).
pub(super) fn record_failure_at(stage: FailStage, detail: u32, located: Ineligible) {
    let or = |value: u32, fallback: u32| if value != 0 { value } else { fallback };
    F_STAGE.store(stage as u32, Relaxed);
    F_DETAIL.store(detail, Relaxed);
    F_CHECK.store(located.check, Relaxed);
    F_STATUS.store(STATUS.load(Relaxed), Relaxed);
    F_COMPLETION.store(COMPLETION.load(Relaxed), Relaxed);
    F_FADE_PHASE.store(fade_phase(), Relaxed);
    F_FADE_ELAPSED.store(fade_elapsed_ms(), Relaxed);
    F_AT.store(now_ms(), Relaxed);
    F_SOURCE.store(located.source, Relaxed);
    F_DESTINATION.store(or(located.destination, DESTINATION.load(Relaxed)), Relaxed);
    F_STAGED.store(STAGED.load(Relaxed), Relaxed);
    F_ENTITY.store(or(located.entity, ENTITY.load(Relaxed)), Relaxed);
    F_PLACEMENT.store(PLACEMENT.load(Relaxed), Relaxed);
    F_HP_AFTER.store(HP_AFTER.load(Relaxed), Relaxed);
    F_COVERING.store(COVER_ACTIVE.load(Relaxed), Relaxed);
    F_CHOICE.store(CHOICE_HELPER.load(Relaxed) != 0, Relaxed);
    F_GATE.store(GATE_DECISION.load(Relaxed), Relaxed);
    FAILURES.fetch_add(1, Release);
    // The death goes to the game's own respawn, whose map load rebuilds every character.
    forget_bosses();
}

pub(super) fn failures() -> u64 {
    FAILURES.load(Acquire)
}

pub(super) fn last_failure() -> Failure {
    Failure {
        stage: F_STAGE.load(Relaxed),
        detail: F_DETAIL.load(Relaxed),
        check: F_CHECK.load(Relaxed),
        status: F_STATUS.load(Relaxed),
        completion: F_COMPLETION.load(Relaxed),
        fade_phase: F_FADE_PHASE.load(Relaxed),
        fade_elapsed_ms: F_FADE_ELAPSED.load(Relaxed),
        at_ms: F_AT.load(Relaxed),
        source: F_SOURCE.load(Relaxed),
        destination: F_DESTINATION.load(Relaxed),
        staged: F_STAGED.load(Relaxed),
        entity: F_ENTITY.load(Relaxed),
        placement: F_PLACEMENT.load(Relaxed),
        hp_after: F_HP_AFTER.load(Relaxed),
        covering: F_COVERING.load(Relaxed),
        choice: F_CHOICE.load(Relaxed),
        gate: F_GATE.load(Relaxed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stage_has_its_own_label() {
        let labels: Vec<_> = (1..=20).map(FailStage::label).collect();
        for (index, label) in labels.iter().enumerate() {
            assert_ne!(*label, "unknown", "stage {}", index + 1);
            assert!(!labels[index + 1..].contains(label), "stage {}", index + 1);
        }
        assert_eq!(FailStage::label(0), "unknown");
        assert_eq!(FailStage::TalkNotRestarted as u32, 20, "last code");
    }

    #[test]
    fn script_and_bloodstain_failures_say_what_was_left() {
        let describe = |stage: FailStage, detail: u32| {
            Failure {
                stage: stage as u32,
                detail,
                ..Failure::default()
            }
            .describe()
        };
        let unresolved = describe(FailStage::EventsNotRestarted, 2);
        assert!(
            unresolved.contains("2 block(s) without a usable record"),
            "{unresolved}"
        );
        let unreadable = describe(FailStage::EventsNotRestarted, EVENTS_UNREADABLE | 3);
        assert!(
            unreadable.contains("unreadable, 3 block(s)"),
            "{unreadable}"
        );
        let stain = describe(FailStage::BloodstainNotRestored, 4);
        assert!(stain.contains("refresh left no bloodstain"), "{stain}");
        let talk = describe(FailStage::TalkNotRestarted, 2);
        assert!(
            talk.contains("2 block(s) left without talk scripts"),
            "{talk}"
        );
    }

    #[test]
    fn fade_cancel_names_every_reason_at_once() {
        assert_eq!(
            fade_cancel_reasons(false, false, false, FADE_STEP_WATCHDOG_MS),
            FADE_NOT_PENDING | FADE_STEP_CHANGED | FADE_PLATE_LOST | FADE_STEP_TIMEOUT
        );
    }

    #[test]
    fn a_failure_is_described_with_every_field() {
        let failure = Failure {
            stage: FailStage::PlayerLost as u32,
            detail: LOST_WORLD | LOST_PLAYER,
            status: 3,
            completion: WAIT_CAMERA,
            fade_phase: 2,
            fade_elapsed_ms: 1234,
            destination: 0x3c2a_2500,
            staged: 0x3c2a_2500,
            entity: 42,
            placement: 3,
            hp_after: 500,
            covering: true,
            ..Failure::default()
        };
        let text = failure.describe();
        for part in [
            "player lost during the completion",
            "world replaced (quit to title or load), player replaced",
            "completion 3 (waiting for the camera)",
            "1234 ms into the fade step",
            "respawn block 0x3c2a2500",
            "spawn point 42",
            "placement 3 (placed)",
            "HP after recovery 500",
            "under the cover",
        ] {
            assert!(text.contains(part), "{part} missing from: {text}");
        }
        assert!(!text.contains("respawn_at_gate"), "gate off: not mentioned");
        let check = Failure {
            stage: FailStage::ReviveSpawnCheck as u32,
            check: 31,
            ..Failure::default()
        };
        assert!(
            check
                .describe()
                .contains("check 31: stock spawn position not resolved")
        );
        let flags = Failure {
            stage: FailStage::DeathFlagsMissing as u32,
            detail: 0b0110,
            ..Failure::default()
        };
        assert!(flags.describe().contains("recovery, death warp"));
    }

    #[test]
    fn a_quit_to_title_loses_the_world() {
        assert_eq!(lost_bits(true, true, true, true), 0);
        assert_eq!(
            lost_bits(false, false, false, true),
            LOST_WORLD | LOST_PLAYER | LOST_DATA
        );
        assert_eq!(lost_bits(true, true, true, false), LOST_HP);
    }
}
