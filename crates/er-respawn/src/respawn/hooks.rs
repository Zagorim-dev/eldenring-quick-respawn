//! The game-thread hooks: the death update and the save service. Each runs our logic inside
//! `catch_unwind`; a panic switches the respawn off and leaves the death to the game.

use std::sync::atomic::Ordering::Acquire;

use super::*;

/// The death step's choice dialog handle (non-zero while the Stake / grace choice is open).
const STEP_CHOICE_DIALOG: usize = 0x250;
/// Death-step transition states: 3 commits the choice, 4 starts the loading presentation.
const STATE_CHOICE_COMMIT: u8 = 3;
const STATE_CHOICE_DONE: u8 = 4;

/// The game's per-frame save / load request service. Skipped while a respawn runs: the pending
/// request stays set until the respawn ends, so no save is written from the half-reset world.
pub(super) unsafe extern "system" fn save_service_hook(manager: usize) {
    type Service = unsafe extern "system" fn(usize);
    if respawn_busy() {
        return;
    }
    // SAFETY: the installer publishes the trampoline before replacing the entry.
    let original: Service = unsafe { std::mem::transmute(ORIGINAL_SAVE_SERVICE.load(Acquire)) };
    // SAFETY: forwards the original argument unchanged.
    unsafe { original(manager) };
}

/// Asks the game to save with its own save request; the service writes the save on its next call.
/// Main thread, once the respawn has completed.
pub(super) fn request_save(base: usize) {
    type Request = unsafe extern "system" fn(u8);
    // SAFETY: the entry was checked before arming; called from the game's main thread with the
    // GameMan singleton present.
    unsafe { std::mem::transmute::<usize, Request>(base + SAVE_REQUEST)(0) };
}

/// A field of the death step, read directly. Only before the original update runs: the game uses
/// the same object right after, so a read here can fault only where the game's own use would.
/// After the original, use `mem::read`.
fn step_field<T: Copy>(step: usize, offset: usize) -> Option<T> {
    if step == 0 {
        return None;
    }
    // SAFETY: see above; `read_unaligned` because the field type does not imply its alignment.
    Some(unsafe { std::ptr::read_unaligned((step + offset) as *const T) })
}

pub(super) unsafe extern "system" fn death_update_hook(step: usize) {
    type Update = unsafe extern "system" fn(usize);
    // SAFETY: the installer publishes the trampoline before replacing the entry.
    let original: Update = unsafe { std::mem::transmute(ORIGINAL_DEATH_UPDATE.load(Acquire)) };
    let status = load_status();
    let on_main_thread = main_thread();
    let active = on_main_thread
        && (matches!(
            status,
            Status::Armed | Status::Revived | Status::Fading | Status::Fallback
        ) || fade_phase() != FADE_IDLE);
    if on_main_thread {
        match std::panic::catch_unwind(|| {
            let base = mem::exe_base();
            let bypass = active && update_bypass(base, step, status);
            super::training::tick(base, status, bypass);
            bypass
        }) {
            Ok(true) => return,
            Ok(false) => {}
            Err(_) => fault_in_hook(1),
        }
    }
    let armed_choice = active && status == Status::Armed && AUTO_ENABLED.load(Relaxed);
    let state_before = armed_choice
        .then(|| step_field::<u8>(step, TRANSITION_STATE))
        .flatten();
    let choice = (state_before == Some(STATE_CHOICE_COMMIT)
        && step_field::<usize>(step, STEP_CHOICE_DIALOG).is_some_and(|handle| handle != 0))
    .then(|| ChoiceTransition::before_stock(mem::exe_base()))
    .flatten();
    // SAFETY: forwards the original state-machine argument unchanged.
    unsafe { original(step) };
    if state_before == Some(STATE_IDLE)
        && SKIP_CHOICE_BLACKOUT.load(Relaxed)
        && std::panic::catch_unwind(|| skip_choice_blackout(mem::exe_base(), step)).is_err()
    {
        fault_in_hook(2);
    }
    if let Some(choice) = choice
        && std::panic::catch_unwind(|| finish_stock_choice(step, choice)).is_err()
    {
        fault_in_hook(3);
    }
}

/// A panic in our part of the death update: switch the respawn off for the session and hand the
/// death back to the game. A fade-in still running is cancelled (`Fallback` does not move it on),
/// so the plate and the cover never stay up. `place` is the guarded part that panicked. Main
/// thread.
fn fault_in_hook(place: u32) {
    record_failure(FailStage::Panic, place);
    fault();
    REVEAL.store(true, Relaxed);
    let base = mem::exe_base();
    let _ = std::panic::catch_unwind(|| reload_block_events_on_failure(base));
    let _ = std::panic::catch_unwind(restore_stand_up_speed);
    if fade_phase() == FADE_OUT {
        let _ = std::panic::catch_unwind(|| cancel_fade(base));
    }
    set_status(Status::Fallback);
}

/// The step's transitions also run during loads; only a real death of the registered main
/// player, with the game's death warp staged, may be changed.
fn dying_in_game(base: usize) -> bool {
    main_player(base)
        .and_then(data_module)
        .is_some_and(|data| mem::read::<i32>(data + DATA_HP) == Some(0))
        && game_man(base)
            .is_some_and(|game_man| mem::read::<u8>(game_man + GAME_MAN_DEATH_WARP) == Some(1))
}

/// A pending load with the player alive is a warp (fast travel, a script's move), not a death.
pub(super) fn load_is_warp(hp: Option<i32>) -> bool {
    hp.is_some_and(|hp| hp > 0)
}

fn player_hp(base: usize) -> Option<i32> {
    main_player(base)
        .and_then(data_module)
        .and_then(|data| mem::read::<i32>(data + DATA_HP))
}

/// Shows the revival choice over the live scene. The game just started its blackout and entered
/// the fade-wait state; clearing the plate and advancing to the dialog-open state skips only that
/// wait.
fn skip_choice_blackout(base: usize, step: usize) {
    if mem::read::<u8>(step + TRANSITION_STATE) != Some(STATE_CHOICE_FADE)
        || !dying_in_game(base)
        || boss_only_declines(base)
    {
        return;
    }
    let Some(plate) = FadePlate::resolve(base).filter(|plate| plate.target() == Some(1.0)) else {
        return;
    };
    plate.set(base, 0.0, 0.0);
    write(step + TRANSITION_STATE, &[STATE_CHOICE_OPEN]);
}

/// After the choice: the game's state 3 closed the dialog and committed its result; state 4 has
/// not yet run the helper that starts the loading presentation. Take the respawn if eligible.
fn finish_stock_choice(step: usize, choice: ChoiceTransition) {
    let base = mem::exe_base();
    if mem::read::<u8>(step + TRANSITION_STATE) != Some(STATE_CHOICE_DONE)
        || mem::read::<u32>(choice.helper + CHOICE_TIMER) != Some(CHOICE_TIMER_STAGED)
    {
        return;
    }
    // `boss_only`: this death was already left to the game (and logged) when it became pending;
    // the decline latch is cleared while the choice is open, so declining again would log it twice.
    if boss_only_declines(base) {
        return;
    }
    try_begin(base, step, Some(choice));
}

/// Takes this death if it is eligible and its spawn pose checks out: starts the fade and returns
/// true. Otherwise records why the death is left to the game.
fn try_begin(base: usize, step: usize, choice: Option<ChoiceTransition>) -> bool {
    let declined = match eligibility(base) {
        Err(detail) => (Decline::NotEligible, detail),
        Ok(context) => match checked_pose(base, &context) {
            Err(check) => (Decline::SpawnCheck, located(&context, check.code())),
            Ok(_) if begin_fade(base, step, choice) => return true,
            Ok(_) => (Decline::FadeBusy, located(&context, 0)),
        },
    };
    decline_at(declined.0, declined.1);
    false
}

/// `CSEventMan`'s retry manager (vtable-checked owner).
fn retry_manager(base: usize) -> Option<usize> {
    event_man(base).and_then(|event_man| pointer_at(event_man + RETRY_MANAGER))
}

/// The retry manager's retry point (0 = no Stake / grace choice will open), None if unreadable.
fn retry_point(base: usize) -> Option<usize> {
    retry_manager(base).and_then(|retry| mem::read::<usize>(retry + RETRY_POINT))
}

/// A Stake / grace choice will open for this death; read before the death-timed cover starts.
/// The game sets the retry point (to what [`RETRY_PICK`] returns) only on the frame the player's
/// dead bit turns on, which can come after the "YOU DIED" letters, so its pick is asked too.
pub(super) fn choice_coming(base: usize) -> bool {
    if retry_point(base).is_some_and(|point| point != 0) {
        return true;
    }
    let Some(retry) = retry_manager(base) else {
        return false;
    };
    type Pick = unsafe extern "system" fn(usize) -> usize;
    // SAFETY: entry bytes are checked before arming. Main thread, with the vtable-checked retry
    // manager the game's own update passes; it only reads the retry points and event flags.
    unsafe { std::mem::transmute::<usize, Pick>(base + RETRY_PICK)(retry) != 0 }
}

/// Ends the stock choice step without its loading presentation: the sound timer back, the step
/// back to idle.
fn finish_choice(base: usize, step: usize, helper: usize) -> bool {
    if mem::read::<u8>(step + TRANSITION_STATE) != Some(STATE_CHOICE_DONE) {
        return false;
    }
    if mem::read::<usize>(base + LOAD_HELPER_SLOT) == Some(helper)
        && mem::read::<u32>(helper + CHOICE_TIMER) == Some(CHOICE_TIMER_STAGED)
        && !write(
            helper + CHOICE_TIMER,
            &CHOICE_TIMER_BEFORE.load(Relaxed).to_le_bytes(),
        )
    {
        return false;
    }
    write(step + TRANSITION_STATE, &[STATE_IDLE])
}

/// Whether the plate snaps black under the cover now: a few frames before the cover reports
/// opaque (the plate change shows 1-3 frames late, and a cover frame skipped at the start of the
/// hold would show the scene), or once the fade-in plus a grace has passed.
pub(super) fn plate_snap_due(
    covered: bool,
    fade_in: Option<f32>,
    elapsed_ms: u64,
    cover_in_seconds: f32,
) -> bool {
    covered
        || fade_in.is_some_and(|p| p >= PLATE_SNAP_PROGRESS)
        || elapsed_ms >= ((cover_in_seconds * 1000.0) as u64).saturating_add(COVER_SNAP_GRACE_MS)
}

/// Our part of the death update. Returns true while suppressing the pending stock transition.
fn update_bypass(base: usize, step: usize, status: Status) -> bool {
    LAST_TICK_MS.store(now_ms(), Relaxed);
    maintain();
    note_deaths(base);
    if cover::showing() {
        update_spark_anchor(base, cover::aspect());
    }
    tick_completion(base, status);
    if status == Status::Armed && AUTO_ENABLED.load(Relaxed) {
        watch_boss_fight(base);
    }
    track_early_cover(base, status);
    if !matches!(status, Status::Armed | Status::Fading) {
        return false;
    }
    if status == Status::Armed && !AUTO_ENABLED.load(Relaxed) {
        swap_status(Status::Armed, Status::Off);
        drop_death_latches();
        return false;
    }
    let game_man = game_man(base);
    let choice_helper = CHOICE_HELPER.load(Relaxed);
    let pending = step_field::<u8>(step, TRANSITION_STATE)
        == Some(if choice_helper == 0 {
            STATE_IDLE
        } else {
            STATE_CHOICE_DONE
        })
        && game_man
            .is_some_and(|game_man| mem::read::<u8>(game_man + GAME_MAN_LOAD_PENDING) == Some(1));
    if status == Status::Fading {
        let plate = owned_plate(base).filter(|plate| plate.target() == Some(1.0));
        let reasons = fade_cancel_reasons(
            pending,
            step == FADE_STEP.load(Relaxed),
            plate.is_some(),
            fade_elapsed_ms(),
        );
        if reasons != 0 {
            record_failure(FailStage::FadeCancelled, reasons);
            cancel_fade(base);
            return false;
        }
        if COVER_ACTIVE.load(Relaxed)
            && let Some(plate) = plate
                .as_ref()
                .filter(|plate| !plate.idle() || plate.alpha() != Some(1.0))
            && plate_snap_due(
                cover::covered(),
                cover::fade_in_progress(),
                fade_elapsed_ms(),
                cover_in_seconds(),
            )
        {
            plate.set(base, 1.0, 0.0);
        }
        if plate.is_some_and(|plate| !plate.idle() || plate.alpha() != Some(1.0)) {
            return true;
        }
    } else if !pending {
        // Alive (no death pending): the next death reads the boss music again.
        forget_boss_fight(base);
        if status == Status::Armed {
            // Between deaths: the next fallback is a new death.
            DECLINE_LATCH.store(false, Relaxed);
            ORIGIN_MISMATCH.store(false, Relaxed);
            if talk_wait_ends(pending, early_cover_idle()) {
                TALK_WAIT_SINCE.store(0, Relaxed);
            }
            forget_death_animation_hold();
            // Settings changed while the game runs take effect here, never mid-death.
            if between_deaths(status) {
                apply_between_deaths();
            }
        }
        return false;
    } else {
        if load_is_warp(player_hp(base)) {
            return false;
        }
        // Boss death or not: read once, as soon as the death is pending.
        note_boss_fight(base);
        // `boss_only`: a death outside a boss fight is the game's own from here on.
        if boss_only_declines(base) {
            decline_at(
                Decline::NotEligible,
                Ineligible {
                    check: Check::NotBossFight.code(),
                    ..Ineligible::default()
                },
            );
            return false;
        }
        // The letters get their "YOU DIED" time first, whatever follows: the cover, the game's
        // Stake / grace choice or a respawn left to the game.
        if hold_step_for_early_cover() {
            return true;
        }
        // An unreadable retry point is the game's to handle.
        let retry = retry_point(base);
        if retry.is_none() || choice_opens(retry != Some(0), || gate_takes_death(base, fight_noted))
        {
            // The game opens the Stake / grace choice; `finish_stock_choice` decides. The dialog
            // must be seen: no death-timed cover over it.
            end_early_cover();
            return false;
        }
        // The death animation's end kills the player again: the revive waits for it (a short
        // "YOU DIED" time can otherwise reach the step first).
        if hold_step_for_death_animation(base) {
            return true;
        }
        // A boss's line at the player's death plays to its end first, as the stock step waits.
        if !SKIP_VOICE_LINES.load(Relaxed) && wait_for_talk(base) {
            return true;
        }
        return try_begin(base, step, None);
    }

    // Plate black: the revive itself.
    revive_in_place(base, status);
    if load_status() == Status::Revived
        && PLACEMENT.load(Relaxed) == 3
        && HP_AFTER.load(Relaxed).cast_signed() > 0
    {
        if choice_helper != 0 && !finish_choice(base, step, choice_helper) {
            record_failure(
                FailStage::ChoiceFinish,
                u32::from(mem::read::<u8>(step + TRANSITION_STATE).unwrap_or(u8::MAX)),
            );
            cancel_fade(base);
            return false;
        }
        set_warp_request(base, 0);
        if status == Status::Fading {
            // Clear before entering the opaque phase, so the HUD has covered frames to remove the
            // bar before the cover is allowed to begin clearing.
            clear_boss_bars(base);
            BOSS_CLEAR_PRESENT.store(cover::present_count(), Relaxed);
            set_fade_phase(FADE_BLACK);
        }
        return true;
    }
    if status == Status::Fading {
        cancel_fade(base);
    }
    false
}
