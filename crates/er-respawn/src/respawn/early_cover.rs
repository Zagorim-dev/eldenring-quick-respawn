//! The death-timed cover: the death animation plays at the death speed, and the cover starts the
//! "YOU DIED" time after the game's own letters appear, before the death step. Main thread, every
//! frame while armed.

use super::*;

/// Idle; tracking a death (HP 0, death animation playing at the death speed); covering (waiting
/// for the death step); skipped (no death-timed cover for this death, until the player is alive
/// again: only the death speed is set, no cover can be drawn, or the death is left to the game or
/// to a Stake / grace choice).
const EARLY_IDLE: u32 = 0;
const EARLY_TRACKING: u32 = 1;
const EARLY_COVERING: u32 = 2;
const EARLY_SKIPPED: u32 = 3;
static EARLY_COVER: AtomicU32 = AtomicU32::new(EARLY_IDLE);
/// The tracked death: end of the death animation at the death speed, and when the letters came
/// (`now_ms`, 0 = not yet).
static EARLY_END_MS: AtomicU64 = AtomicU64::new(0);
static EARLY_LETTERS_MS: AtomicU64 = AtomicU64::new(0);
/// Death animations are TimeAct 17xxx (the dead idle that follows is 18xxx).
const DEATH_ANIM_GROUP: i32 = 17;
/// The game's dead pose: its death-restart countdown runs 1.5 s from the letters' event (the body
/// fade inside the death animation) before the death step.
const DEAD_POSE_MS: u64 = 1_500;

/// Whether a cover that starts `after` ms after the letters' event comes up inside the game's dead
/// pose, whose rest is then ended once the screen is opaque.
pub(super) fn cover_cuts_dead_pose(after: u64) -> bool {
    after < DEAD_POSE_MS
}

/// Whether the game's death step is held for the death-timed cover: while a tracked death has not
/// started its cover yet, bounded by the orphan limit so a death that never covers lets it go.
pub(super) fn early_cover_holds_step(tracking: bool, now: u64, end: u64, after: u64) -> bool {
    tracking && !early_cover_orphaned(now, end, after)
}

/// When the player was first seen dead with a "YOU DIED" time set (`now_ms`, 0 = alive).
static EARLY_DEAD_SINCE: AtomicU64 = AtomicU64::new(0);

/// Whether the death step is held for a death that is not tracked (`idle`: no death animation was
/// found for it): the letters still get the "YOU DIED" time (`after` ms), counted from the death
/// (`since`, 0 = none) since their own moment is unknown.
pub(super) fn untracked_death_holds_step(idle: bool, since: u64, now: u64, after: u64) -> bool {
    idle && since != 0 && now < since.saturating_add(after)
}

/// [`early_cover_holds_step`] or [`untracked_death_holds_step`] for the current death.
pub(super) fn hold_step_for_early_cover() -> bool {
    let state = EARLY_COVER.load(Relaxed);
    let now = now_ms();
    let after = COVER_AFTER_LETTERS.load(Relaxed);
    early_cover_holds_step(
        state == EARLY_TRACKING,
        now,
        EARLY_END_MS.load(Relaxed),
        after,
    ) || untracked_death_holds_step(
        state == EARLY_IDLE && EARLY_ENABLED.load(Relaxed),
        EARLY_DEAD_SINCE.load(Relaxed),
        now,
        after,
    )
}

/// The longest the death step is held for a death animation that is still playing: the longest
/// death animation (6.67 s at 1x) plus margin.
pub(super) const DEATH_ANIMATION_HOLD_MAX_MS: u64 = 8_000;
/// When the current hold for a playing death animation began (`now_ms`, 0 = not holding).
static DEATH_ANIMATION_HELD_SINCE: AtomicU64 = AtomicU64::new(0);

/// Whether the death step waits for the death animation (`dying`), given when this hold began
/// (`since`, 0 = not yet); returns the decision and the new start. The end of the death animation
/// sets HP to 0 again, so a revive before it would be undone a few frames later. Bounded by
/// [`DEATH_ANIMATION_HOLD_MAX_MS`] so a stuck animation lets the step go.
pub(super) fn death_animation_hold(dying: bool, since: u64, now: u64) -> (bool, u64) {
    match (dying, since) {
        (false, _) => (false, 0),
        (true, 0) => (true, now),
        (true, since) => (
            now.saturating_sub(since) < DEATH_ANIMATION_HOLD_MAX_MS,
            since,
        ),
    }
}

/// [`death_animation_hold`] for the main player now. Main thread (the death update).
pub(super) fn hold_step_for_death_animation(base: usize) -> bool {
    let dying = main_player(base)
        .and_then(|player| current_animation(base, player))
        .is_some_and(|(id, _, _)| is_death_animation(id));
    let (hold, since) =
        death_animation_hold(dying, DEATH_ANIMATION_HELD_SINCE.load(Relaxed), now_ms());
    DEATH_ANIMATION_HELD_SINCE.store(since, Relaxed);
    hold
}

/// Between deaths: a hold that ended by another path (a choice, a decline, a failure) must not
/// count against the next death's.
pub(super) fn forget_death_animation_hold() {
    DEATH_ANIMATION_HELD_SINCE.store(0, Relaxed);
}

/// Without a death step this long after the animation's end plus the "YOU DIED" time, the cover
/// lets go (the death did not lead to a respawn this mod handles); a step held for a talk line may
/// come that much later.
const EARLY_ORPHAN_MS: u64 = 6_000 + TALK_WAIT_MAX_MS;

/// When a death animation at `time` of `length` seconds ends when played at `speed` (ms from now).
/// None for an unusable animation.
pub(super) fn death_end_ms(time: f32, length: f32, speed: f32) -> Option<u64> {
    if !(time.is_finite() && length.is_finite() && speed.is_finite()) || length <= 0.0 || time < 0.0
    {
        return None;
    }
    Some(((length - time).max(0.0) / speed.max(1.0) * 1000.0) as u64)
}

/// Whether the death-timed cover starts now: `after` ms after the letters (`letters` 0 = not
/// seen), or as long after the animation's end when they never came.
pub(super) fn early_cover_due(now: u64, letters: u64, end: u64, after: u64) -> bool {
    let from = if letters != 0 { letters } else { end };
    now >= from.saturating_add(after)
}

/// Whether a death-timed cover was orphaned: no death step long after it was due (`after` ms after
/// the letters, which come before the animation's `end`).
pub(super) fn early_cover_orphaned(now: u64, end: u64, after: u64) -> bool {
    now >= end.saturating_add(after).saturating_add(EARLY_ORPHAN_MS)
}

/// The game's wait before the death step was ended for the current death-timed cover.
static DEATH_WAIT_CUT: AtomicBool = AtomicBool::new(false);

/// Whether a Lua event condition is the death's restart countdown with time left: the
/// `CSLuaEventConditionTextEffect` of event 4006, its FD4Time intact, 0 < left <= 1.5 s.
pub(super) fn is_death_countdown(
    vtable: Option<usize>,
    timer_vtable: Option<usize>,
    event: Option<u32>,
    left: Option<f32>,
    base: usize,
) -> bool {
    vtable == Some(base + TEXT_EFFECT_VTABLE)
        && timer_vtable == Some(base + FD4_TIME_VTABLE)
        && event == Some(DEATH_RESTART_EVENT)
        && left.is_some_and(|left| left > 0.0 && left <= TEXT_EFFECT_MAX_S)
}

/// Ends the game's 1.5 s wait between the body fade and the death step: sets the death's restart
/// countdown to 0, so its next update starts the death step. True when the countdown was found.
/// Main thread only (the conditions are updated and freed there).
fn cut_death_wait(base: usize) -> bool {
    let Some(owner) = pointer_at(base + LUA_EVENT_SLOT)
        .and_then(|lua| object_at(lua, base, LUA_CONDITIONS_VTABLE))
    else {
        return false;
    };
    let Some(count) = mem::read::<usize>(owner + LUA_CONDITIONS_COUNT)
        .filter(|&count| count <= LUA_CONDITIONS_MAX)
    else {
        return false;
    };
    let Some(head) = mem::read::<usize>(owner + LUA_CONDITIONS_LIST).filter(|&p| p != 0) else {
        return false;
    };
    let mut node = mem::read::<usize>(head);
    for _ in 0..count {
        let Some(current) = node.filter(|&p| p != 0 && p != head) else {
            return false;
        };
        if let Some(condition) =
            mem::read::<usize>(current + LUA_CONDITION_NODE).filter(|&p| p != 0)
            && is_death_countdown(
                mem::read::<usize>(condition),
                mem::read::<usize>(condition + TEXT_EFFECT_TIMER),
                mem::read::<u32>(condition + CONDITION_EVENT),
                mem::read::<f32>(condition + TEXT_EFFECT_LEFT),
                base,
            )
        {
            return write(condition + TEXT_EFFECT_LEFT, &0.0_f32.to_le_bytes());
        }
        node = mem::read::<usize>(current);
    }
    false
}

/// Lets a death-timed cover go (the game's respawn or a choice takes over, or nothing came).
pub(super) fn end_early_cover() {
    DEATH_OVERRIDE.restore();
    if EARLY_COVER.swap(EARLY_IDLE, Relaxed) == EARLY_COVERING && !COVER_ACTIVE.load(Relaxed) {
        cover::clear();
    }
}

/// No death is tracked or covered early (settings may change, `live.rs`).
pub(super) fn early_cover_idle() -> bool {
    EARLY_COVER.load(Relaxed) == EARLY_IDLE && !DEATH_OVERRIDE.active()
}

/// Hands a covering death-timed cover over to the respawn: true when one was up.
pub(super) fn take_early_cover() -> bool {
    EARLY_COVER.swap(EARLY_IDLE, Relaxed) == EARLY_COVERING
}

fn is_death_animation(id: i32) -> bool {
    id / 1000 == DEATH_ANIM_GROUP
}

/// Whether deaths are tracked: for the death-timed cover, or only to play the death animation at
/// a death speed above the game's.
pub(super) fn tracks_deaths(timed: bool, speed: f32) -> bool {
    timed || speed > 1.0
}

/// Tracks a death of the armed player, plays its death animation at the death speed and, with a
/// "YOU DIED" time set, starts the cover that long after the game's letters.
pub(super) fn track_early_cover(base: usize, status: Status) {
    let timed = EARLY_ENABLED.load(Relaxed);
    let wanted = AUTO_ENABLED.load(Relaxed)
        && status == Status::Armed
        && tracks_deaths(timed, death_speed());
    let look = if wanted { look() } else { None };
    let override_active = DEATH_OVERRIDE.active();
    let player = if look.is_some() || override_active {
        main_player(base)
    } else {
        None
    };
    // The death speed lasts as long as the death animation (not into the dead idle).
    if override_active
        && player
            .and_then(|player| current_animation(base, player))
            .is_none_or(|(id, _, _)| !is_death_animation(id))
    {
        DEATH_OVERRIDE.restore();
    }
    let state = EARLY_COVER.load(Relaxed);
    let Some(look) = look else {
        EARLY_DEAD_SINCE.store(0, Relaxed);
        if state != EARLY_IDLE && status != Status::Fading {
            end_early_cover();
        }
        return;
    };
    let Some(player) = player else {
        return;
    };
    let dead = data_module(player).is_some_and(|data| mem::read::<i32>(data + DATA_HP) == Some(0));
    if !dead {
        // Alive (or revived by other means): nothing to cover.
        EARLY_DEAD_SINCE.store(0, Relaxed);
        if state != EARLY_IDLE {
            end_early_cover();
        }
        return;
    }
    let now = now_ms();
    if timed && EARLY_DEAD_SINCE.load(Relaxed) == 0 {
        EARLY_DEAD_SINCE.store(now.max(1), Relaxed);
    }
    match state {
        EARLY_IDLE => {
            let Some((_, time, length)) =
                current_animation(base, player).filter(|&(id, _, _)| is_death_animation(id))
            else {
                return;
            };
            // `boss_only`: a death outside a boss fight plays at the game's own speed, uncovered.
            if boss_only_declines(base) {
                EARLY_COVER.store(EARLY_SKIPPED, Relaxed);
                return;
            }
            let speed = death_speed();
            let Some(end) = death_end_ms(time, length, speed) else {
                return;
            };
            if cover::showing() {
                return;
            }
            DEATH_OVERRIDE.apply(base, player, speed);
            if !timed {
                // The death speed alone: the rest of the death is the game's.
                EARLY_COVER.store(EARLY_SKIPPED, Relaxed);
                return;
            }
            EARLY_END_MS.store(now.saturating_add(end), Relaxed);
            EARLY_LETTERS_MS.store(0, Relaxed);
            EARLY_COVER.store(EARLY_TRACKING, Relaxed);
        }
        EARLY_TRACKING => {
            if EARLY_LETTERS_MS.load(Relaxed) == 0
                && mem::read::<f32>(player + BODY_ALPHA).is_some_and(|alpha| alpha < 1.0)
            {
                EARLY_LETTERS_MS.store(now, Relaxed);
            }
            let letters = EARLY_LETTERS_MS.load(Relaxed);
            let end = EARLY_END_MS.load(Relaxed);
            if !early_cover_due(now, letters, end, COVER_AFTER_LETTERS.load(Relaxed)) {
                return;
            }
            // A boss's line at the death plays to its end before the cover (unless skipped),
            // bounded like the death step's own wait for it.
            if !SKIP_VOICE_LINES.load(Relaxed) && wait_for_talk(base) {
                return;
            }
            // No cover can be drawn: the letters had their time, the death step goes on (it falls
            // back to the plain black fade).
            if !cover::ready() || cover::showing() {
                EARLY_COVER.store(EARLY_SKIPPED, Relaxed);
                return;
            }
            // The death step will leave this death to the game (its respawn point is elsewhere):
            // a cover started now would be dropped mid-way.
            if respawn_point_elsewhere(base, player) {
                EARLY_SKIPS.fetch_add(1, Relaxed);
                EARLY_COVER.store(EARLY_SKIPPED, Relaxed);
                return;
            }
            // A Stake / grace choice will open: the death step would drop the cover to show the
            // dialog, and the respawn after the choice plays its own. Not on the gate route, which
            // opens no choice.
            if choice_opens(choice_coming(base), || {
                gate_takes_death(base, || boss_seen(base))
            }) {
                EARLY_COVER.store(EARLY_SKIPPED, Relaxed);
                return;
            }
            cover::envelop(look, cover_in_seconds(), cover_out_seconds());
            // The letters had their time: the cover takes them away with the scene.
            cover::hide_banner();
            DEATH_WAIT_CUT.store(false, Relaxed);
            EARLY_COVER.store(EARLY_COVERING, Relaxed);
        }
        EARLY_COVERING => {
            // With both fast options the cover can start clearing right after its first opaque
            // Present, before the FrontEnd queues the death text's clip: keep hiding it then too.
            if cover::covered()
                || (cover::fast_cover() && cover::fast_uncover() && cover::showing())
            {
                close_banner(base);
            }
            // Once the screen is opaque the dead idle is hidden, so what is left of the game's
            // wait before the death step ends now.
            if cover_cuts_dead_pose(COVER_AFTER_LETTERS.load(Relaxed))
                && cover::covered()
                && !DEATH_WAIT_CUT.load(Relaxed)
                && cut_death_wait(base)
            {
                DEATH_WAIT_CUT.store(true, Relaxed);
                DEATH_WAITS_CUT.fetch_add(1, Relaxed);
            }
            if early_cover_orphaned(
                now,
                EARLY_END_MS.load(Relaxed),
                COVER_AFTER_LETTERS.load(Relaxed),
            ) {
                end_early_cover();
            }
        }
        _ => {}
    }
}
