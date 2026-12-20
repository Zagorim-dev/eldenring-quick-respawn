//! `respawn_at_gate`: after a boss death, respawn in front of the fog gate the player came through
//! instead of at the grace. The position is GameMan's last standing pose, which the game keeps
//! for a reload mid-fight and which stops following the player inside a boss arena; where it still
//! follows him there is no gate and the death respawns as usual. The revive happens in the player's
//! own block ([`gate_route`]); a Stake of Marika in reach does not change it. Main thread.

use super::*;

/// GameMan's last standing pose: position (f32 x 3, the player's local position minus its origin),
/// block id, and the valid flag. The game saves them and restores them with [`RESTORE_POSE`].
const GATE_POSITION: usize = 0xc00;
const GATE_BLOCK: usize = 0xc0c;
const GATE_VALID: usize = 0xc20;

/// Why the gate pose was not used (`Snapshot::last_gate`; 1 = used, 0 = option off).
const GATE_USED: u32 = 1;
const SKIP_NO_POSE: u32 = 2;
const SKIP_OTHER_BLOCK: u32 = 3;
const SKIP_NO_FIGHT: u32 = 4;
const SKIP_UNRESOLVED: u32 = 5;
const SKIP_POSE_FOLLOWS: u32 = 6;
const SKIP_CHOICE: u32 = 7;

/// [`POSE_REGION`] values.
const REGION_UNREAD: u32 = 0;
const REGION_HOLDS: u32 = 1;
const REGION_FOLLOWS: u32 = 2;
/// Whether the game held the pose where the player was when this death began. Read at the first
/// dead frame: a boss that dies after the player releases its arena before the death step.
static POSE_REGION: AtomicU32 = AtomicU32::new(REGION_UNREAD);

/// The last [`gate_pose`] decision (see the codes above); copied to the snapshot at completion.
pub(super) static GATE_DECISION: AtomicU32 = AtomicU32::new(0);
/// A boss bar was up when this death began: the player died in a boss fight
/// ([`note_boss_fight`]).
static FIGHT_ACTIVE: AtomicBool = AtomicBool::new(false);
/// This death's bar has been read (once per death, [`forget_boss_fight`] rearms it).
static FIGHT_NOTED: AtomicBool = AtomicBool::new(false);
/// A boss bar was up at some read during this death ([`boss_seen`]), for `boss_only` and the gate
/// route. Unlike [`FIGHT_ACTIVE`] (forgotten while a Stake / grace choice is open), it is kept until
/// the player is alive again, so the respawn after the choice still counts as a boss death.
static BOSS_DEATH: AtomicBool = AtomicBool::new(false);

/// Log text of a `Snapshot::last_gate` code.
pub fn gate_label(code: u32) -> &'static str {
    match code {
        0 => "respawn_at_gate is off",
        GATE_USED => "respawned in front of the fog gate",
        SKIP_NO_POSE => "no gate position is recorded",
        SKIP_OTHER_BLOCK => "the gate position is in another map block than the player",
        SKIP_NO_FIGHT => "the death was not in a boss fight (no boss bar)",
        SKIP_UNRESOLVED => "the game could not place the gate position",
        SKIP_POSE_FOLLOWS => "this boss has no fog gate; normal respawn point",
        SKIP_CHOICE => "the Stake of Marika / grace choice picked the respawn",
        _ => "unknown",
    }
}

/// Rearms [`note_boss_fight`] for the next death. Called on every frame without a pending death;
/// reads game memory only while [`BOSS_DEATH`] is set, to keep it until the player is alive.
pub(super) fn forget_boss_fight(base: usize) {
    FIGHT_NOTED.store(false, Relaxed);
    FIGHT_ACTIVE.store(false, Relaxed);
    let latched = BOSS_DEATH.load(Relaxed) || POSE_REGION.load(Relaxed) != REGION_UNREAD;
    if latched && !player_dead(base) {
        BOSS_DEATH.store(false, Relaxed);
        POSE_REGION.store(REGION_UNREAD, Relaxed);
    }
}

/// Drops what this death latched, so a death the game handled while the respawn was paused
/// leaves nothing for the next one.
pub(super) fn drop_death_latches() {
    BOSS_DEATH.store(false, Relaxed);
    POSE_REGION.store(REGION_UNREAD, Relaxed);
}

fn player_dead(base: usize) -> bool {
    main_player(base)
        .and_then(data_module)
        .is_some_and(|data| mem::read::<i32>(data + DATA_HP) == Some(0))
}

/// Every frame while armed: reads the boss bar from the player's first dead frame on, so the death
/// counts as a boss death at every death speed and "YOU DIED" time, even if the boss dies before
/// the death step.
pub(super) fn watch_boss_fight(base: usize) {
    let wanted = RESPAWN_AT_GATE.load(Relaxed) || BOSS_ONLY.load(Relaxed);
    if boss_read_due(wanted, BOSS_DEATH.load(Relaxed), || player_dead(base)) {
        boss_seen(base);
    }
    if RESPAWN_AT_GATE.load(Relaxed)
        && POSE_REGION.load(Relaxed) == REGION_UNREAD
        && player_dead(base)
    {
        POSE_REGION.store(read_pose_region(base), Relaxed);
    }
}

/// Asks the game, as its pose recorder does every frame, whether the player's play region records
/// his pose. Unreadable counts as following: the normal respawn is the safe one. Main thread.
fn read_pose_region(base: usize) -> u32 {
    let region = mem::read::<usize>(base + FIELD_AREA_SLOT)
        .filter(|&field| field != 0)
        .and_then(|field| mem::read::<u32>(field + FIELD_AREA_PLAY_REGION))
        .filter(|&id| id != 0 && id != u32::MAX);
    let Some(region) = region else {
        return REGION_FOLLOWS;
    };
    type IsPcPosSave = unsafe extern "system" fn(*const u32) -> u8;
    // SAFETY: entry bytes are checked before arming. The game makes this call on the main thread
    // with the same play region every frame while the player lives; it only reads params and flags,
    // reads just the u32 id, and an id without a param row falls back to the param's row 0.
    let saves =
        unsafe { std::mem::transmute::<usize, IsPcPosSave>(base + IS_PC_POS_SAVE)(&region) };
    if saves == 0 {
        REGION_HOLDS
    } else {
        REGION_FOLLOWS
    }
}

/// Whether the gate pose stayed behind when the player entered the fight ([`POSE_REGION`]), read
/// now if the first dead frame was missed.
fn pose_held(base: usize) -> bool {
    let mut region = POSE_REGION.load(Relaxed);
    if region == REGION_UNREAD {
        region = read_pose_region(base);
        POSE_REGION.store(region, Relaxed);
    }
    region == REGION_HOLDS
}

/// [`watch_boss_fight`]'s decision; `dead` is read only with an option on and no bar seen yet.
pub(super) fn boss_read_due(wanted: bool, seen: bool, dead: impl FnOnce() -> bool) -> bool {
    wanted && !seen && dead()
}

/// Once per death, the first frame it is pending: reads whether a boss health bar is up. (The
/// battle music flags are no boss signal: they come on for ordinary fights too.) Does nothing
/// unless `respawn_at_gate` or `boss_only` is on. With `respawn_at_gate`, a boss death also sends
/// the music stop request now instead of when the plate is black.
pub(super) fn note_boss_fight(base: usize) {
    let gate = RESPAWN_AT_GATE.load(Relaxed);
    if !(gate || BOSS_ONLY.load(Relaxed)) || FIGHT_NOTED.swap(true, Relaxed) {
        return;
    }
    let boss = boss_seen(base);
    FIGHT_ACTIVE.store(boss, Relaxed);
    if boss && gate {
        stop_boss_music(base);
    }
}

/// Whether a boss bar was up at some read during this death. A bar seen now is latched for the
/// rest of the death: a boss that dies after the player (poison, a trade) loses its bar before the
/// death step, which must decide as the death-timed cover did. Call it only while the player is
/// dead. Main thread.
pub(super) fn boss_seen(base: usize) -> bool {
    BOSS_DEATH.load(Relaxed) || {
        let boss = boss_bar_active(base);
        if boss {
            BOSS_DEATH.store(true, Relaxed);
        }
        boss
    }
}

/// Whether `boss_only` leaves this death to the game: the option is on and no boss bar was up
/// during this death ([`boss_seen`]).
pub(super) fn boss_only_declines(base: usize) -> bool {
    boss_only_check(BOSS_ONLY.load(Relaxed), || boss_seen(base))
}

/// [`boss_only_declines`]'s decision; `boss_death` is read only with the option on.
pub(super) fn boss_only_check(boss_only: bool, boss_death: impl FnOnce() -> bool) -> bool {
    boss_only && !boss_death()
}

/// Whether the recorded pose is a usable gate for this death; the error is a skip code.
/// `pose_held` is asked last, only when everything else holds.
pub(super) fn gate_check(
    valid: bool,
    pose_block: u32,
    player_block: u32,
    boss_fight: bool,
    pose_held: impl FnOnce() -> bool,
) -> Result<(), u32> {
    if !valid {
        return Err(SKIP_NO_POSE);
    }
    if pose_block != player_block {
        return Err(SKIP_OTHER_BLOCK);
    }
    if !boss_fight {
        return Err(SKIP_NO_FIGHT);
    }
    if !pose_held() {
        return Err(SKIP_POSE_FOLLOWS);
    }
    Ok(())
}

/// The skip code logged for a death off the gate route. After a Stake / grace choice the death step
/// no longer sees the fight (the dialog's frames forget it), so the reason is judged `again` with
/// the bar seen while dying. The route itself is not changed.
pub(super) fn logged_skip(skip: u32, choice: bool, again: impl FnOnce() -> Result<(), u32>) -> u32 {
    if skip != SKIP_NO_FIGHT || !choice {
        return skip;
    }
    again().err().unwrap_or(SKIP_CHOICE)
}

/// The boss-fight state latched for this death by [`note_boss_fight`] (the death step).
pub(super) fn fight_noted() -> bool {
    FIGHT_ACTIVE.load(Relaxed)
}

/// Whether this death respawns at the gate: the option is on, the death was in a boss fight
/// (`boss_fight`), and GameMan holds a gate pose in the player's own block (`source`) that stayed
/// behind when the fight began ([`pose_held`]). The error is a skip code (0 = option off).
/// `boss_fight` is called only with the option on: the death step passes [`fight_noted`]; the
/// death-timed cover, which decides before [`note_boss_fight`] ran, passes [`boss_seen`]. The pose
/// is placed later by [`gate_pose`]. Main thread.
pub(super) fn gate_route(
    base: usize,
    game_man: usize,
    source: u32,
    boss_fight: impl FnOnce() -> bool,
) -> Result<(), u32> {
    if !RESPAWN_AT_GATE.load(Relaxed) {
        return Err(0);
    }
    let valid = mem::read::<u8>(game_man + GATE_VALID).is_some_and(|flag| flag != 0)
        && mem::read::<[f32; 3]>(game_man + GATE_POSITION)
            .is_some_and(|position| position.iter().all(|v| v.is_finite()));
    let block = mem::read::<u32>(game_man + GATE_BLOCK).unwrap_or(u32::MAX);
    gate_check(valid, block, source, boss_fight(), || pose_held(base))
}

/// Whether the main player's death now is on the gate route ([`gate_route`]). Such a death goes to
/// the gate even when a Stake of Marika is in reach: the Stake / grace choice is not opened.
pub(super) fn gate_takes_death(base: usize, boss_fight: impl FnOnce() -> bool) -> bool {
    let Some(game_man) = game_man(base) else {
        return false;
    };
    let Some(source) = main_player(base).and_then(|player| mem::read::<u32>(player + CHR_BLOCK))
    else {
        return false;
    };
    gate_route(base, game_man, source, boss_fight).is_ok()
}

/// Whether the game is left to open its Stake / grace choice: a retry point is set and the gate
/// does not take the death.
pub(super) fn choice_opens(retry_point: bool, gate: impl FnOnce() -> bool) -> bool {
    retry_point && !gate()
}

/// The gate pose of a death on the gate route ([`gate_route`]), placed by the game's own restore
/// (what a load does with the saved pose), or `None`. Records the outcome in [`GATE_DECISION`].
pub(super) fn gate_pose(base: usize, context: &ProbeContext) -> Option<(Vector, Vector)> {
    let decide = |code: u32| {
        GATE_DECISION.store(code, Relaxed);
        None
    };
    let game_man = context.game_man;
    let mut position = Vector([0.0; 4]);
    let mut rotation = Vector([0.0; 4]);
    type Restore = unsafe extern "system" fn(usize, *mut Vector, *mut Vector) -> u8;
    // SAFETY: entry bytes are checked before arming. The function writes only the two outputs
    // and returns 0 when the block's area is not available.
    let found = unsafe {
        std::mem::transmute::<usize, Restore>(base + RESTORE_POSE)(
            game_man,
            &mut position,
            &mut rotation,
        )
    };
    if found == 0 || !generic_pose_ok(&position.0, &rotation.0) {
        return decide(SKIP_UNRESOLVED);
    }
    decide(GATE_USED);
    Some((position, rotation))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gate_needs_every_condition_and_names_the_first_that_fails() {
        let held = || true;
        assert_eq!(gate_check(true, 7, 7, true, held), Ok(()));
        assert_eq!(gate_check(false, 7, 7, true, held), Err(SKIP_NO_POSE));
        // Only the player's own block counts; where the grace is does not enter the check.
        assert_eq!(gate_check(true, 7, 8, true, held), Err(SKIP_OTHER_BLOCK));
        assert_eq!(gate_check(true, 7, 7, false, held), Err(SKIP_NO_FIGHT));
        assert_eq!(gate_check(false, 7, 8, false, held), Err(SKIP_NO_POSE));
    }

    #[test]
    fn a_boss_death_after_a_stake_choice_logs_its_real_reason() {
        // Choice in a boss fight: judged again with the bar seen while dying.
        assert_eq!(
            logged_skip(SKIP_NO_FIGHT, true, || Err(SKIP_POSE_FOLLOWS)),
            SKIP_POSE_FOLLOWS
        );
        assert_eq!(
            logged_skip(SKIP_NO_FIGHT, true, || Err(SKIP_NO_FIGHT)),
            SKIP_NO_FIGHT
        );
        assert_eq!(logged_skip(SKIP_NO_FIGHT, true, || Ok(())), SKIP_CHOICE);
        // No choice, or another reason: logged as decided, and nothing is judged again.
        let unasked = || -> Result<(), u32> { panic!("judged again") };
        assert_eq!(logged_skip(SKIP_NO_FIGHT, false, unasked), SKIP_NO_FIGHT);
        assert_eq!(logged_skip(SKIP_NO_POSE, true, unasked), SKIP_NO_POSE);
    }

    #[test]
    fn a_pose_that_follows_the_player_is_no_gate() {
        assert_eq!(
            gate_check(true, 7, 7, true, || false),
            Err(SKIP_POSE_FOLLOWS)
        );
        // The game is asked only once everything else holds.
        let unasked = || -> bool { panic!("asked") };
        assert_eq!(gate_check(true, 7, 7, false, unasked), Err(SKIP_NO_FIGHT));
        assert_eq!(gate_check(false, 7, 7, true, unasked), Err(SKIP_NO_POSE));
    }

    #[test]
    fn the_gate_wins_over_a_stake_choice() {
        assert!(choice_opens(true, || false), "Stake in reach, no gate");
        assert!(!choice_opens(true, || true), "the gate takes the death");
        // No Stake: nothing to open, and the gate is not even asked.
        assert!(!choice_opens(false, || panic!("asked without a Stake")));
    }

    #[test]
    fn the_boss_bar_is_read_while_dead_until_one_is_seen() {
        assert!(boss_read_due(true, false, || true));
        assert!(!boss_read_due(true, false, || false), "alive");
        assert!(!boss_read_due(true, true, || panic!("already seen")));
        assert!(!boss_read_due(false, false, || panic!("no option on")));
    }

    #[test]
    fn boss_only_declines_only_deaths_outside_a_boss_fight() {
        assert!(boss_only_check(true, || false));
        assert!(!boss_only_check(true, || true));
        // Option off: every death goes on, and the boss state is not even read.
        assert!(!boss_only_check(false, || panic!(
            "read with the option off"
        )));
    }

    #[test]
    fn every_code_has_its_own_label() {
        let codes = [
            0,
            GATE_USED,
            SKIP_NO_POSE,
            SKIP_OTHER_BLOCK,
            SKIP_NO_FIGHT,
            SKIP_UNRESOLVED,
            SKIP_POSE_FOLLOWS,
            SKIP_CHOICE,
        ];
        for (index, code) in codes.iter().enumerate() {
            assert_ne!(gate_label(*code), "unknown");
            for other in &codes[index + 1..] {
                assert_ne!(gate_label(*code), gate_label(*other));
            }
        }
    }
}
