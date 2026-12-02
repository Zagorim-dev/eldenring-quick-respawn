//! Raising the cover and the black plate at the death step, and lowering them once the revive is
//! ready. Main thread.

use super::*;

/// Whether a fade plate in this state can be taken: idle and transparent, or (for the stock
/// choice) already black with the dialog drawn on it.
pub(super) fn plate_accepts(
    choice: bool,
    target: Option<f32>,
    alpha: Option<f32>,
    idle: bool,
) -> bool {
    if choice {
        target == Some(1.0) && alpha.is_some_and(|alpha| (0.0..=1.0).contains(&alpha))
    } else {
        idle && alpha == Some(0.0) && target == Some(0.0)
    }
}

/// The plate's fade time to black: none when already black; slow under the cover (it stays
/// almost transparent until the cover is nearly opaque, then snaps); else the black fade.
pub(super) fn plate_seconds(alpha: Option<f32>, cover: bool, fade: f32) -> f32 {
    if alpha == Some(1.0) {
        0.0
    } else if cover {
        PLATE_UNDER_COVER_SECONDS
    } else {
        fade
    }
}

/// The boss HUD may be revealed: the reset has finished restarting events, and a frame has been
/// presented since the HUD cleanup.
pub(super) fn boss_hud_reveal_ready(completion: u32, cleared_at: u32, present: u32) -> bool {
    completion != WAIT_WORLD && completion != 0 && present.wrapping_sub(cleared_at) > 0
}

/// Whether the cover lets the final reveal go on: no cover, held opaque long enough, already
/// clearing, already gone (a short clearing can finish during the camera wait, before the revive
/// is done), or the watchdog.
pub(super) fn cover_lets_reveal(
    covering: bool,
    held_long_enough: bool,
    clearing: bool,
    showing: bool,
    watchdog: bool,
) -> bool {
    !covering || held_long_enough || clearing || !showing || watchdog
}

/// Whether the respawned scene has started to show: with a cover, its clearing runs unheld (or the
/// cover is gone); with the fade plate, the plate is no longer fully black. An unreadable plate
/// counts as still black.
pub(super) fn reveal_started(
    covering: bool,
    showing: bool,
    clearing: bool,
    held: bool,
    plate_alpha: Option<f32>,
) -> bool {
    if covering {
        !showing || (clearing && !held)
    } else {
        plate_alpha.is_some_and(|alpha| alpha < 1.0)
    }
}

/// [`reveal_started`] for this respawn now. From then on the player can walk into a fight, whose
/// own music a stop request would end for good (the fight script does not ask again): the
/// respawn's music stops go out only before it.
pub(super) fn scene_revealed(base: usize) -> bool {
    reveal_started(
        COVER_ACTIVE.load(Relaxed),
        cover::showing(),
        cover::clearing(),
        cover::reveal_held(),
        owned_plate(base).and_then(|plate| plate.alpha()),
    )
}

/// Whether the boss music lets the reveal go on: the controller reports none playing, or the
/// watchdog. Taken with a drawn cover (every effect, `black` included) and with the game's fade
/// plate that stands in when no cover can be drawn, under every preset: a fight's track left on
/// would play over the respawned scene. An unreadable controller (`None`) waits for the watchdog.
pub(super) fn music_lets_reveal(stopped: Option<bool>, watchdog: bool) -> bool {
    watchdog || stopped == Some(true)
}

/// Every frame while a respawn runs.
pub(super) fn reveal_when_ready(base: usize) {
    let covering = COVER_ACTIVE.load(Relaxed);
    let phase = fade_phase();
    let watchdog = fade_elapsed_ms() >= COVER_WATCHDOG_MS;
    // Closed once the screen is fully covered and kept closed through the uncover: the banner
    // would otherwise fade out on its own under the clearing.
    if banner_close_due(phase, covering && cover::covered()) {
        close_banner(base);
    }
    // After the revive restored HP and while the scene is still hidden: no HP bar on the reveal.
    if phase == FADE_BLACK
        && load_status() == Status::Revived
        && HP_AFTER.load(Relaxed).cast_signed() > 0
        && (if covering {
            cover::covered() || cover::reveal_held()
        } else {
            owned_plate(base).is_some_and(|plate| plate.target() == Some(1.0))
        })
    {
        hide_hp_bar(base);
    }
    // Waited for (and the stop re-sent) only while the scene is hidden: once it shows, music is
    // the player's own (a fight entered right after the uncover).
    let music_ready = phase != FADE_BLACK || watchdog || scene_revealed(base) || {
        if stop_boss_music(base) {
            BOSS_CLEAR_PRESENT.store(cover::present_count(), Relaxed);
        }
        music_lets_reveal(boss_music_stopped(base), watchdog)
    };
    let hud_ready = !covering
        || watchdog
        || boss_hud_reveal_ready(
            COMPLETION.load(Relaxed),
            BOSS_CLEAR_PRESENT.load(Relaxed),
            cover::present_count(),
        );
    let held_long_enough = cover::covered_for(min_cover_hold(cover::fast_cover()));
    match phase {
        FADE_BLACK
            if (REVEAL.load(Relaxed) || watchdog)
                && hud_ready
                && music_ready
                && cover_lets_reveal(
                    covering,
                    held_long_enough,
                    cover::clearing(),
                    cover::showing(),
                    watchdog,
                ) =>
        {
            let plate = owned_plate(base).filter(|plate| plate.target() == Some(1.0));
            if covering {
                close_banner(base);
                // A plate still up means the cover never reported opaque: hold the cover over
                // the plate's drop.
                cover::release_reveal();
                cover::dissipate(if plate.is_some() {
                    cover::PLATE_HIDE_DELAY
                } else {
                    Duration::ZERO
                });
            }
            if let Some(plate) = plate {
                plate.set(base, 0.0, if covering { 0.0 } else { black_fade_seconds() });
                set_fade_phase(FADE_IN);
            } else {
                set_fade_phase(FADE_IDLE);
            }
        }
        // The clearing starts with the stand-up (which is meant to be seen), without waiting for
        // camera or geometry readiness.
        FADE_BLACK
            if covering
                && cover::covered()
                && !REVEAL.load(Relaxed)
                && hud_ready
                && music_ready
                && held_long_enough
                && cover::snapped() =>
        {
            // The black plate stayed up under the opaque cover so that a frame the Present hook
            // skips shows black, not the reset scene. It drops as the clearing starts, whose
            // first part is still opaque and hides the plate's 1-3 frame lag. The fade phase
            // stays black: the revive completion still runs in it.
            if let Some(plate) = owned_plate(base).filter(|plate| plate.target() == Some(1.0)) {
                plate.set(base, 0.0, 0.0);
            }
            // The clearing plays its covered part and waits there until the destination's
            // geometry has finished fading in (the revive completion releases it).
            close_banner(base);
            cover::hold_reveal();
            cover::dissipate(Duration::ZERO);
        }
        FADE_IN
            if owned_plate(base).is_none_or(|plate| plate.alpha() == Some(0.0))
                || fade_elapsed_ms() >= FADE_STEP_WATCHDOG_MS =>
        {
            set_fade_phase(FADE_IDLE);
        }
        _ => {}
    }
}

/// Takes the fade plate for this respawn and raises the cover (or the black fade). `choice` is
/// the stock Stake / grace choice that already drew on the plate. False when the plate is busy.
pub(super) fn begin_fade(base: usize, step: usize, choice: Option<ChoiceTransition>) -> bool {
    let choice_active = choice.is_some();
    let Some(plate) = FadePlate::resolve(base)
        .filter(|plate| plate_accepts(choice_active, plate.target(), plate.alpha(), plate.idle()))
    else {
        return false;
    };
    if !swap_status(Status::Armed, Status::Fading) {
        return false;
    }
    FADE_PLATE.store(plate.address(), Relaxed);
    FADE_STEP.store(step, Relaxed);
    // As in a stock death, summoned NPCs leave while the map scripts still run: their summon
    // scripts see the departure and reset the summon (the sign returns).
    if let Some(game_man) = game_man(base) {
        leave_npc_members(base, game_man);
    }
    if let Some(choice) = choice {
        RETRY_DIALOG_SOUND_PENDING.store(true, Relaxed);
        CHOICE_HELPER.store(choice.helper, Relaxed);
        CHOICE_TIMER_BEFORE.store(choice.timer, Relaxed);
    }
    // `None` when no cover can be drawn now: the black fade is used.
    let look = look().filter(|_| cover::ready());
    let covering = look.is_some();
    COVER_ACTIVE.store(covering, Relaxed);
    // A death-timed cover is already up: it becomes this respawn's cover.
    let early = take_early_cover();
    match look {
        Some(_) if early && cover::showing() => {}
        Some(look) => cover::envelop(look, cover_in_seconds(), cover_out_seconds()),
        None if early => cover::clear(),
        None => {}
    }
    plate.set(
        base,
        1.0,
        plate_seconds(plate.alpha(), covering, black_fade_seconds()),
    );
    set_fade_phase(FADE_OUT);
    true
}

/// Lets the plate and the cover go: the game's state changed under our fade.
pub(super) fn cancel_fade(base: usize) {
    // A stock choice owns its original blackout on fallback.
    if CHOICE_HELPER.load(Relaxed) == 0
        && let Some(plate) = owned_plate(base).filter(|plate| plate.target() == Some(1.0))
    {
        plate.set(base, 0.0, 0.0);
    }
    if COVER_ACTIVE.swap(false, Relaxed) {
        cover::clear();
    }
    set_fade_phase(FADE_IDLE);
    set_status(Status::Fallback);
    decline(Decline::Interrupted);
}
