//! Pure decisions of the loading levers: what to do with a value on each poll.

/// What to do, once the screen clears, with a value this crate changed during the load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Restore {
    /// Still our value: put the stock value back.
    Write,
    /// Another mod wrote it since: theirs now.
    Release,
    /// Unreadable this poll.
    Retry,
}

/// One poll's action for a value that is changed while the screen is black.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step<T> {
    /// Covered and the value is stock: write ours.
    Apply,
    /// Covered, but another mod changed the value.
    LeaveAlone(T),
    Restore(Restore),
    Idle,
}

/// A quick respawn's cover is the same black plate, but no map load runs under it.
pub(crate) fn loading_covered(black: bool, respawn_owns_plate: bool) -> bool {
    black && !respawn_owns_plate
}

/// What the polling thread does with the frame-rate byte this poll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FpsAction {
    /// Apply while black, restore after.
    Drive,
    /// A global frame-rate unlock turned on while our value is in place: a restore would relock
    /// the game under it, so give the byte up without writing.
    Release,
    /// The unlock owns the byte and nothing of ours is in place.
    Skip,
}

/// `saved` = our value is in place, `unlocked` = a global frame-rate unlock owns the byte.
pub(crate) fn fps_action(saved: bool, unlocked: bool) -> FpsAction {
    match (saved, unlocked) {
        (_, false) => FpsAction::Drive,
        (true, true) => FpsAction::Release,
        (false, true) => FpsAction::Skip,
    }
}

/// Only a value that still holds exactly what we wrote is ours.
pub(crate) fn restore_action<T: PartialEq>(current: Option<T>, ours: T) -> Restore {
    match current {
        None => Restore::Retry,
        Some(value) if value == ours => Restore::Write,
        Some(_) => Restore::Release,
    }
}

/// A value another mod already changed (not stock at load start) is left alone.
pub(crate) fn may_apply<T: PartialEq>(current: Option<T>, stock: T) -> bool {
    current == Some(stock)
}

/// `saved` = we changed the value and have not restored it yet.
pub(crate) fn step<T: PartialEq + Copy>(
    covered: bool,
    saved: bool,
    current: Option<T>,
    stock: T,
    ours: T,
) -> Step<T> {
    match (covered, saved) {
        (true, false) if may_apply(current, stock) => Step::Apply,
        (true, false) => current.map_or(Step::Idle, Step::LeaveAlone),
        (true, true) | (false, false) => Step::Idle,
        (false, true) => Step::Restore(restore_action(current, ours)),
    }
}

/// Alpha from which the plate counts as fully black.
pub(crate) const BLACK_ALPHA: f32 = 0.999;

/// Fully black on screen: current alpha (what is drawn) and target both black. The target alone
/// is 1 from the start of a fade toward black; the current alpha alone is still 1 on the first
/// frame of a fade back in.
pub(crate) fn plate_black(current: Option<f32>, target: Option<f32>) -> bool {
    current.is_some_and(|alpha| alpha >= BLACK_ALPHA)
        && target.is_some_and(|alpha| alpha >= BLACK_ALPHA)
}

/// Short poll interval while a fade toward black has started, a quick respawn owns the plate, or
/// one of our values is in place (so restores and `disable` stay prompt).
pub(crate) fn poll_fast(plate_target: Option<f32>, respawn_owns_plate: bool, ours: bool) -> bool {
    respawn_owns_plate || ours || plate_target.is_some_and(|alpha| alpha > 0.0)
}

/// Polls between weather scans while covered (the scan walks a tree): ~100 ms at 2 ms a poll.
const WEATHER_EVERY: u32 = 50;

/// Uncovered or switched off, every poll scans, so restores are prompt.
pub(crate) fn weather_poll_due(polls: u32, covered: bool, enabled: bool) -> bool {
    polls.is_multiple_of(WEATHER_EVERY) || !covered || !enabled
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCKED: u8 = 5;
    const UNLOCKED: u8 = 6;

    #[test]
    fn a_quick_respawn_cover_is_not_a_loading_screen() {
        assert!(loading_covered(true, false));
        assert!(!loading_covered(true, true));
        assert!(!loading_covered(false, false));
        assert!(!loading_covered(false, true));
    }

    #[test]
    fn a_value_another_mod_already_changed_is_never_applied() {
        assert!(may_apply(Some(LOCKED), LOCKED));
        assert!(!may_apply(Some(UNLOCKED), LOCKED), "already unlocked");
        assert!(!may_apply(Some(9u8), LOCKED));
        assert!(!may_apply(None, LOCKED));
        assert!(may_apply(Some(0x80u32), 0x80));
        assert!(!may_apply(Some(0x200u32), 0x80));
    }

    #[test]
    fn only_our_own_value_is_restored() {
        assert_eq!(restore_action(Some(UNLOCKED), UNLOCKED), Restore::Write);
        // Someone relocked or set another mode during the load: theirs now.
        assert_eq!(restore_action(Some(LOCKED), UNLOCKED), Restore::Release);
        assert_eq!(restore_action(Some(7u8), UNLOCKED), Restore::Release);
        assert_eq!(restore_action(None, UNLOCKED), Restore::Retry);
    }

    #[test]
    fn each_poll_applies_once_and_restores_once() {
        let s = |covered, saved, current| step(covered, saved, current, LOCKED, UNLOCKED);
        assert_eq!(s(true, false, Some(LOCKED)), Step::Apply);
        assert_eq!(s(true, false, Some(UNLOCKED)), Step::LeaveAlone(UNLOCKED));
        assert_eq!(
            s(true, false, None),
            Step::Idle,
            "unreadable: try next poll"
        );
        assert_eq!(s(true, true, Some(UNLOCKED)), Step::Idle, "already ours");
        assert_eq!(
            s(false, false, Some(LOCKED)),
            Step::Idle,
            "nothing to restore"
        );
        assert_eq!(
            s(false, true, Some(UNLOCKED)),
            Step::Restore(Restore::Write)
        );
        assert_eq!(
            s(false, true, Some(LOCKED)),
            Step::Restore(Restore::Release)
        );
        assert_eq!(s(false, true, None), Step::Restore(Restore::Retry));
    }

    #[test]
    fn a_frame_rate_unlock_that_turns_on_mid_load_keeps_the_byte() {
        assert_eq!(fps_action(false, false), FpsAction::Drive);
        assert_eq!(fps_action(true, false), FpsAction::Drive);
        assert_eq!(
            fps_action(true, true),
            FpsAction::Release,
            "unlock turned on while our value is in place: no relock"
        );
        assert_eq!(fps_action(false, true), FpsAction::Skip);
    }

    #[test]
    fn a_fade_toward_black_is_not_black_until_it_is_drawn_black() {
        assert!(
            !plate_black(Some(0.2), Some(1.0)),
            "fading out: the scene still shows"
        );
        assert!(plate_black(Some(1.0), Some(1.0)), "black");
        assert!(
            !plate_black(Some(1.0), Some(0.0)),
            "fading back in from black"
        );
        assert!(!plate_black(None, Some(1.0)), "current alpha unreadable");
        assert!(!plate_black(Some(1.0), None), "target unreadable");
        assert!(!plate_black(Some(0.0), Some(0.0)), "clear");
    }

    #[test]
    fn ordinary_play_polls_slowly_and_anything_pending_polls_fast() {
        assert!(!poll_fast(Some(0.0), false, false), "clear plate");
        assert!(!poll_fast(None, false, false), "unreadable plate");
        assert!(poll_fast(Some(0.3), false, false), "fade toward black");
        assert!(poll_fast(Some(1.0), false, false), "black");
        assert!(
            poll_fast(Some(0.0), true, false),
            "quick respawn owns the plate"
        );
        assert!(poll_fast(None, false, true), "a value to restore");
    }

    #[test]
    fn weather_is_scanned_every_50th_poll_while_covered() {
        assert!(weather_poll_due(0, true, true));
        assert!(!weather_poll_due(1, true, true));
        assert!(!weather_poll_due(49, true, true));
        assert!(weather_poll_due(50, true, true));
        assert!(
            weather_poll_due(1, false, true),
            "uncovered: restore promptly"
        );
        assert!(
            weather_poll_due(1, true, false),
            "switched off: restore promptly"
        );
    }
}
