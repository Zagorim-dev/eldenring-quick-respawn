//! Runtime options, the one table that decides which of them apply to which effect
//! ([`Options::resolved`]), and their lock-free copies read on the game thread.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use crate::cover::{self, Look};

/// Default fade each way of the black fade, seconds.
pub const DEFAULT_BLACK_FADE_SECONDS: f32 = 0.12;
/// The game's own speed (a 2.0 s animation).
pub(super) const DEFAULT_STAND_UP_SPEED: f32 = 1.0;
/// The "YOU DIED" letters and sound are an event inside the death animation: they come earlier
/// too.
pub(super) const DEFAULT_DEATH_SPEED: f32 = 2.0;
/// The cover starts as the "YOU DIED" letters appear.
pub(super) const DEFAULT_YOU_DIED_SECONDS: f32 = 0.0;
/// Default fog times: coming in, and clearing after the revive.
pub(super) const DEFAULT_FOG_IN_SECONDS: f32 = 0.55;
pub(super) const DEFAULT_FOG_OUT_SECONDS: f32 = 0.9;
/// Default bound on the post-revive wait for the stand-up and the camera, ms.
pub const CAMERA_MAX_WAIT_MS: u64 = 3_000;

/// The Grace lights' own times (not configurable): coming in, and the clearing they are built on.
const GRACE_IN_SECONDS: f32 = 0.55;
const GRACE_OUT_SECONDS: f32 = 0.9;
/// The Grace lights coming in with fast cover.
const GRACE_FAST_IN_SECONDS: f32 = 0.15;
/// The cover or the black fade must come in, plus the snap grace and a few slow frames, inside
/// the fade-step watchdog (checked in `state.rs`).
pub(super) const MAX_FOG_IN_SECONDS: f32 = 0.8;
const MAX_FOG_OUT_SECONDS: f32 = 2.0;
pub(super) const MAX_BLACK_FADE_SECONDS: f32 = 0.8;
const MAX_CAMERA_WAIT_MS: u64 = 4_500;
const STAND_UP_SPEEDS: (f32, f32) = (1.0, 20.0);
const DEATH_SPEEDS: (f32, f32) = (1.0, 8.0);
const MAX_YOU_DIED_SECONDS: f32 = 10.0;
/// Minimum covered hold: long enough for the light to dim to black and the darkness to read.
pub(super) const MIN_COVER_HOLD: Duration = Duration::from_millis(400);

/// What hides a quick respawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effect {
    /// A fade to and from black, like sitting at a site of grace.
    Black,
    /// The fog-gate wall in pale grey-white, like the Dark Souls fog walls.
    GreyFog,
    /// A fog gate's gold smoke wall.
    GoldFog,
    /// The Grace light: a spark of grace, golden wisps, a glowing opening and sparks on the
    /// character.
    #[default]
    Grace,
    /// The Grace light over the death scene (frozen, darkened and blurring) instead of the dark.
    GraceVeil,
}

impl Effect {
    /// Every effect, in the order the settings file lists them.
    pub const ALL: [Self; 5] = [
        Self::GreyFog,
        Self::GoldFog,
        Self::Grace,
        Self::GraceVeil,
        Self::Black,
    ];

    /// Parses the settings-file name (case-insensitive).
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|effect| effect.name().eq_ignore_ascii_case(text))
    }

    /// The settings-file name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Black => "black",
            Self::GreyFog => "grey_fog",
            Self::GoldFog => "gold_fog",
            Self::Grace => "grace",
            Self::GraceVeil => "grace_veil",
        }
    }

    /// The cover drawn for this effect; the game's black fade plate stands in only when a cover
    /// cannot be drawn.
    pub(crate) fn look(self) -> Look {
        match self {
            Self::Black => Look::Black,
            Self::GreyFog => Look::GreyFog,
            Self::GoldFog => Look::GoldFog,
            Self::Grace => Look::Grace,
            Self::GraceVeil => Look::GraceVeil,
        }
    }
}

/// Runtime options for the resident respawn. Out-of-range values are clamped
/// ([`Options::sanitized`]); which of them apply depends on the effect ([`Options::resolved`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// What hides the respawn.
    pub effect: Effect,
    /// Black fade: time each way, seconds (0..=0.8). Also the fallback when a cover cannot be
    /// drawn.
    pub black_fade_seconds: f32,
    /// Fog effects: coming in, seconds (0..=0.8).
    pub fog_in_seconds: f32,
    /// Fog effects: clearing after the revive, seconds (0..=2).
    pub fog_out_seconds: f32,
    /// Our own waits while covered cut to their minimum; the Grace lights come in faster.
    pub fast_cover: bool,
    /// The uncover does not wait for the scenery and the Grace lights clear at full speed.
    pub fast_uncover: bool,
    /// Death animation speed (1..=8; 1 = the game's own). The "YOU DIED" letters are an event of
    /// the animation and come sooner with it.
    pub death_speed: f32,
    /// Playback speed of the stand-up (1..=20; 1 = the game's own).
    pub stand_up_speed: f32,
    /// Seconds from the first frame of the "YOU DIED" letters to the cover (0..=10): the cover
    /// then starts during the death. `None` leaves the death to the game: the cover starts when
    /// the game would start its loading screen (about 5 s after the letters).
    pub you_died_seconds: Option<f32>,
    /// Upper bound on the post-revive stand-up and camera wait, ms (0..=4500).
    pub camera_max_wait_ms: u64,
    /// Open the Stake / grace choice over the live scene instead of the game's blackout.
    pub skip_choice_blackout: bool,
    /// Start the respawn without waiting for a boss's voice line at the player's death to end.
    pub skip_boss_voice_lines: bool,
    /// Do not wait for a boss's voice line at the player's death, and silence it when the respawn
    /// starts.
    pub cut_boss_voice_lines: bool,
    /// After a boss death, respawn in front of the fog gate the player came through instead of at
    /// the grace. Other deaths, and those left to the loading respawn, go to the grace.
    pub respawn_at_gate: bool,
    /// Only deaths in a boss fight (a boss health bar up) use the quick respawn; every other death
    /// is left entirely to the game.
    pub boss_only: bool,
    /// Windows virtual key that kills the local player for practice. `None` disables it.
    pub kill_key: Option<u8>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            effect: Effect::default(),
            black_fade_seconds: DEFAULT_BLACK_FADE_SECONDS,
            fog_in_seconds: DEFAULT_FOG_IN_SECONDS,
            fog_out_seconds: DEFAULT_FOG_OUT_SECONDS,
            fast_cover: false,
            fast_uncover: false,
            death_speed: DEFAULT_DEATH_SPEED,
            stand_up_speed: DEFAULT_STAND_UP_SPEED,
            you_died_seconds: Some(DEFAULT_YOU_DIED_SECONDS),
            camera_max_wait_ms: CAMERA_MAX_WAIT_MS,
            skip_choice_blackout: true,
            skip_boss_voice_lines: false,
            cut_boss_voice_lines: false,
            respawn_at_gate: false,
            boss_only: false,
            kill_key: None,
        }
    }
}

/// The options that take effect for the configured effect: inapplicable ones are switched off or
/// replaced by the effect's own values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    /// What hides the respawn.
    pub effect: Effect,
    /// The cover's time coming in, seconds (black: the black fade's time).
    pub cover_in_seconds: f32,
    /// The cover's time clearing, seconds.
    pub cover_out_seconds: f32,
    /// See [`Options::fast_cover`].
    pub fast_cover: bool,
    /// See [`Options::fast_uncover`].
    pub fast_uncover: bool,
    /// The cover starts during the death ([`Options::you_died_seconds`] is set).
    pub death_timed: bool,
    /// Death animation speed.
    pub death_speed: f32,
    /// The stand-up's speed.
    pub stand_up_speed: f32,
    /// The black fade's time each way.
    pub black_fade_seconds: f32,
    /// "YOU DIED" time, seconds.
    pub you_died_seconds: Option<f32>,
    /// Death-timed cover: its start after the letters' first frame, ms.
    pub cover_after_letters_ms: u64,
    /// The game's own "YOU DIED" time while armed: 0 when the cover times the letters itself,
    /// `None` (left alone) otherwise.
    pub game_you_died_seconds: Option<f32>,
    /// Post-revive wait bound, ms.
    pub camera_max_wait_ms: u64,
    /// Choice without blackout.
    pub skip_choice_blackout: bool,
    /// The respawn does not wait for a boss's voice line: `skip_boss_voice_lines` or
    /// `cut_boss_voice_lines` (a line waited for to its end leaves nothing to cut).
    pub skip_voice_lines: bool,
    /// A line still playing at the respawn is silenced.
    pub cut_voice_lines: bool,
    /// Boss deaths respawn at the fog gate.
    pub respawn_at_gate: bool,
    /// Only boss deaths use the quick respawn.
    pub boss_only: bool,
}

/// `value` clamped to `range`, or `default` when it is not finite.
fn clamp_or(value: f32, (low, high): (f32, f32), default: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        default
    }
}

impl Options {
    /// The options with every value in its valid range.
    pub fn sanitized(self) -> Self {
        Self {
            black_fade_seconds: clamp_or(
                self.black_fade_seconds,
                (0.0, MAX_BLACK_FADE_SECONDS),
                DEFAULT_BLACK_FADE_SECONDS,
            ),
            fog_in_seconds: clamp_or(
                self.fog_in_seconds,
                (0.0, MAX_FOG_IN_SECONDS),
                DEFAULT_FOG_IN_SECONDS,
            ),
            fog_out_seconds: clamp_or(
                self.fog_out_seconds,
                (0.0, MAX_FOG_OUT_SECONDS),
                DEFAULT_FOG_OUT_SECONDS,
            ),
            death_speed: clamp_or(self.death_speed, DEATH_SPEEDS, DEFAULT_DEATH_SPEED),
            stand_up_speed: clamp_or(self.stand_up_speed, STAND_UP_SPEEDS, DEFAULT_STAND_UP_SPEED),
            you_died_seconds: self.you_died_seconds.map(clamp_you_died),
            camera_max_wait_ms: self.camera_max_wait_ms.min(MAX_CAMERA_WAIT_MS),
            ..self
        }
    }

    /// Which options apply to the configured effect, after [`Options::sanitized`]. Every effect
    /// runs the same cover lifecycle; only the cover times differ: the fog times for grey and gold
    /// fog, the black fade time for black (both exactly as set, whatever the fast options), the
    /// Grace lights' own otherwise. The stand-up speed and the boss voice lines follow their own
    /// options alone, never the fast options.
    pub fn resolved(self) -> Resolved {
        let o = self.sanitized();
        let look = o.effect.look();
        let (fast_cover, fast_uncover) = (o.fast_cover, o.fast_uncover);
        let (cover_in_seconds, cover_out_seconds) = match look {
            Look::Black => (o.black_fade_seconds, o.black_fade_seconds),
            look if look.is_fog() => (o.fog_in_seconds, o.fog_out_seconds),
            _ if fast_cover => (GRACE_FAST_IN_SECONDS, GRACE_OUT_SECONDS),
            _ => (GRACE_IN_SECONDS, GRACE_OUT_SECONDS),
        };
        Resolved {
            effect: o.effect,
            cover_in_seconds,
            cover_out_seconds,
            fast_cover,
            fast_uncover,
            death_timed: o.you_died_seconds.is_some(),
            death_speed: o.death_speed,
            stand_up_speed: o.stand_up_speed,
            black_fade_seconds: o.black_fade_seconds,
            you_died_seconds: o.you_died_seconds,
            cover_after_letters_ms: o
                .you_died_seconds
                .map_or(0, |seconds| (seconds * 1000.0) as u64),
            game_you_died_seconds: o.you_died_seconds.map(|_| 0.0),
            camera_max_wait_ms: o.camera_max_wait_ms,
            skip_choice_blackout: o.skip_choice_blackout,
            skip_voice_lines: o.skip_boss_voice_lines || o.cut_boss_voice_lines,
            cut_voice_lines: o.cut_boss_voice_lines,
            respawn_at_gate: o.respawn_at_gate,
            boss_only: o.boss_only,
        }
    }
}

/// Valid "YOU DIED" time: finite and within 0..=10 s, else the default.
pub(super) fn clamp_you_died(seconds: f32) -> f32 {
    clamp_or(
        seconds,
        (0.0, MAX_YOU_DIED_SECONDS),
        DEFAULT_YOU_DIED_SECONDS,
    )
}

/// `you_died_seconds = None`: the game's setting is left alone.
pub(super) const YOU_DIED_UNSET: u32 = u32::MAX;

pub(super) static BLACK_FADE_BITS: AtomicU32 = AtomicU32::new(DEFAULT_BLACK_FADE_SECONDS.to_bits());
pub(super) static CAMERA_MAX_WAIT: AtomicU64 = AtomicU64::new(CAMERA_MAX_WAIT_MS);
pub(super) static SKIP_CHOICE_BLACKOUT: AtomicBool = AtomicBool::new(true);
pub(super) static SKIP_VOICE_LINES: AtomicBool = AtomicBool::new(false);
pub(super) static CUT_VOICE_LINES: AtomicBool = AtomicBool::new(false);
pub(super) static RESPAWN_AT_GATE: AtomicBool = AtomicBool::new(false);
pub(super) static BOSS_ONLY: AtomicBool = AtomicBool::new(false);
pub(super) static STAND_UP_SPEED_BITS: AtomicU32 = AtomicU32::new(DEFAULT_STAND_UP_SPEED.to_bits());
pub(super) static DEATH_SPEED_BITS: AtomicU32 = AtomicU32::new(DEFAULT_DEATH_SPEED.to_bits());
pub(super) static YOU_DIED_BITS: AtomicU32 = AtomicU32::new(DEFAULT_YOU_DIED_SECONDS.to_bits());
/// A `Look` code.
pub(super) static LOOK: AtomicU32 = AtomicU32::new(Look::Grace.code());
pub(super) static COVER_IN_BITS: AtomicU32 = AtomicU32::new(GRACE_IN_SECONDS.to_bits());
pub(super) static COVER_OUT_BITS: AtomicU32 = AtomicU32::new(GRACE_OUT_SECONDS.to_bits());
/// The death-timed cover runs.
pub(super) static EARLY_ENABLED: AtomicBool = AtomicBool::new(true);
/// The death-timed cover's start after the letters' first frame, ms.
pub(super) static COVER_AFTER_LETTERS: AtomicU64 =
    AtomicU64::new((DEFAULT_YOU_DIED_SECONDS * 1000.0) as u64);

/// Applies runtime options at once. Call it before arming ([`enable_on_thread`]); once armed, use
/// [`reconfigure`](crate::reconfigure), which applies them between deaths.
///
/// [`enable_on_thread`]: crate::enable_on_thread
pub fn configure(options: Options) {
    let o = options.resolved();
    super::training::set_key(options.kill_key);
    BLACK_FADE_BITS.store(o.black_fade_seconds.to_bits(), Relaxed);
    CAMERA_MAX_WAIT.store(o.camera_max_wait_ms, Relaxed);
    SKIP_CHOICE_BLACKOUT.store(o.skip_choice_blackout, Relaxed);
    SKIP_VOICE_LINES.store(o.skip_voice_lines, Relaxed);
    CUT_VOICE_LINES.store(o.cut_voice_lines, Relaxed);
    RESPAWN_AT_GATE.store(o.respawn_at_gate, Relaxed);
    BOSS_ONLY.store(o.boss_only, Relaxed);
    STAND_UP_SPEED_BITS.store(o.stand_up_speed.to_bits(), Relaxed);
    YOU_DIED_BITS.store(
        o.game_you_died_seconds.map_or(YOU_DIED_UNSET, f32::to_bits),
        Relaxed,
    );
    COVER_AFTER_LETTERS.store(o.cover_after_letters_ms, Relaxed);
    LOOK.store(o.effect.look().code(), Relaxed);
    cover::set_fast_cover(o.fast_cover);
    cover::set_fast_uncover(o.fast_uncover);
    EARLY_ENABLED.store(o.death_timed, Relaxed);
    DEATH_SPEED_BITS.store(o.death_speed.to_bits(), Relaxed);
    COVER_IN_BITS.store(o.cover_in_seconds.to_bits(), Relaxed);
    COVER_OUT_BITS.store(o.cover_out_seconds.to_bits(), Relaxed);
}

/// `None` only for an invalid code.
pub(super) fn look() -> Option<Look> {
    Look::from_code(LOOK.load(Relaxed))
}

pub(super) fn black_fade_seconds() -> f32 {
    f32::from_bits(BLACK_FADE_BITS.load(Relaxed))
}

pub(super) fn cover_in_seconds() -> f32 {
    f32::from_bits(COVER_IN_BITS.load(Relaxed))
}

pub(super) fn cover_out_seconds() -> f32 {
    f32::from_bits(COVER_OUT_BITS.load(Relaxed))
}

/// Minimum opaque interval before the cover may clear.
pub(super) fn min_cover_hold(fast_cover: bool) -> Duration {
    if fast_cover {
        cover::FAST_MIN_HOLD
    } else {
        MIN_COVER_HOLD
    }
}

pub(super) fn death_speed() -> f32 {
    f32::from_bits(DEATH_SPEED_BITS.load(Relaxed))
}

pub(super) fn stand_up_speed() -> f32 {
    f32::from_bits(STAND_UP_SPEED_BITS.load(Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_already_valid_and_match_the_atomics() {
        let defaults = Options::default();
        assert_eq!(defaults.sanitized(), defaults);
        let resolved = defaults.resolved();
        assert_eq!(
            f32::from_bits(BLACK_FADE_BITS.load(Relaxed)),
            resolved.black_fade_seconds
        );
        assert_eq!(
            f32::from_bits(COVER_IN_BITS.load(Relaxed)),
            resolved.cover_in_seconds
        );
        assert_eq!(
            f32::from_bits(COVER_OUT_BITS.load(Relaxed)),
            resolved.cover_out_seconds
        );
        assert_eq!(
            f32::from_bits(DEATH_SPEED_BITS.load(Relaxed)),
            DEFAULT_DEATH_SPEED
        );
        assert_eq!(LOOK.load(Relaxed), Look::Grace.code());
        assert_eq!(EARLY_ENABLED.load(Relaxed), resolved.death_timed);
        assert_ne!(DEFAULT_YOU_DIED_SECONDS.to_bits(), YOU_DIED_UNSET);
    }

    #[test]
    fn effects_parse_by_name_and_map_to_their_cover() {
        assert_eq!(Effect::default(), Effect::Grace);
        for effect in Effect::ALL {
            assert_eq!(Effect::parse(effect.name()), Some(effect));
            assert_eq!(Look::from_code(effect.look().code()), Some(effect.look()));
        }
        assert_eq!(Effect::parse("Grey_Fog"), Some(Effect::GreyFog));
        assert_eq!(Effect::parse("fog"), None, "the bare name is ambiguous");
        assert_eq!(Effect::GoldFog.look(), Look::GoldFog);
        assert_eq!(Effect::GraceVeil.look(), Look::GraceVeil);
        assert_eq!(
            Effect::Black.look(),
            Look::Black,
            "black is a drawn cover too"
        );
    }

    #[test]
    fn every_value_is_clamped_or_replaced_by_its_default() {
        let wild = Options {
            black_fade_seconds: 5.0,
            camera_max_wait_ms: 99_999,
            stand_up_speed: 0.5,
            you_died_seconds: Some(99.0),
            fog_in_seconds: -1.0,
            fog_out_seconds: f32::NAN,
            death_speed: 10.0,
            ..Options::default()
        }
        .sanitized();
        assert_eq!(wild.black_fade_seconds, MAX_BLACK_FADE_SECONDS);
        assert_eq!(wild.camera_max_wait_ms, 4_500);
        assert_eq!(wild.stand_up_speed, 1.0);
        assert_eq!(wild.you_died_seconds, Some(10.0));
        assert_eq!(wild.fog_in_seconds, 0.0);
        assert_eq!(wild.fog_out_seconds, DEFAULT_FOG_OUT_SECONDS);
        assert_eq!(wild.death_speed, DEATH_SPEEDS.1);
        let nan = Options {
            black_fade_seconds: f32::NAN,
            death_speed: f32::INFINITY,
            you_died_seconds: None,
            ..Options::default()
        }
        .sanitized();
        assert_eq!(nan.black_fade_seconds, DEFAULT_BLACK_FADE_SECONDS);
        assert_eq!(nan.death_speed, DEFAULT_DEATH_SPEED);
        assert_eq!(nan.you_died_seconds, None, "unset stays unset");
        assert_eq!(clamp_you_died(-1.0), 0.0);
        assert_eq!(clamp_you_died(3.8), 3.8);
    }

    /// Every option the user can set, at a non-default value, with the given effect.
    fn everything_set(effect: Effect) -> Options {
        Options {
            effect,
            black_fade_seconds: 0.3,
            fog_in_seconds: 0.2,
            fog_out_seconds: 1.5,
            fast_cover: true,
            fast_uncover: true,
            death_speed: 3.0,
            stand_up_speed: 5.0,
            you_died_seconds: Some(1.0),
            camera_max_wait_ms: 1_000,
            skip_choice_blackout: false,
            skip_boss_voice_lines: false,
            cut_boss_voice_lines: true,
            respawn_at_gate: true,
            boss_only: true,
            kill_key: None,
        }
    }

    #[test]
    fn cut_voice_lines_is_off_by_default_and_follows_its_option_alone() {
        assert!(!Options::default().resolved().cut_voice_lines);
        for effect in Effect::ALL {
            let on = everything_set(effect);
            assert!(on.resolved().cut_voice_lines, "{effect:?}");
            assert!(
                on.resolved().skip_voice_lines,
                "a cut line is not waited for"
            );
            let off = Options {
                cut_boss_voice_lines: false,
                ..on
            };
            assert!(
                !off.resolved().skip_voice_lines,
                "{effect:?}: fast cover alone waits for the line"
            );
            assert_eq!(
                Resolved {
                    cut_voice_lines: true,
                    skip_voice_lines: true,
                    ..off.resolved()
                },
                on.resolved(),
                "{effect:?}: the option changes nothing else"
            );
        }
    }

    #[test]
    fn respawn_at_gate_is_off_by_default_and_applies_to_every_effect() {
        assert!(!Options::default().resolved().respawn_at_gate);
        assert!(!RESPAWN_AT_GATE.load(Relaxed));
        for effect in Effect::ALL {
            assert!(
                everything_set(effect).resolved().respawn_at_gate,
                "{effect:?}"
            );
        }
    }

    #[test]
    fn each_effect_takes_its_own_cover_times() {
        for effect in Effect::ALL {
            let r = everything_set(effect).resolved();
            let times = (r.cover_in_seconds, r.cover_out_seconds);
            match effect {
                Effect::GreyFog | Effect::GoldFog => assert_eq!(times, (0.2, 1.5), "{effect:?}"),
                Effect::Grace | Effect::GraceVeil => {
                    assert_eq!(
                        times,
                        (GRACE_FAST_IN_SECONDS, GRACE_OUT_SECONDS),
                        "{effect:?}"
                    );
                }
                Effect::Black => assert_eq!(times, (0.3, 0.3), "the black fade time"),
            }
            // The times set for the fogs and the black fade are used as they are, with or
            // without the fast options; only the Grace lights come in faster.
            let plain = Options {
                fast_cover: false,
                fast_uncover: false,
                ..everything_set(effect)
            }
            .resolved();
            match effect {
                Effect::Grace | Effect::GraceVeil => assert_eq!(
                    (plain.cover_in_seconds, plain.cover_out_seconds),
                    (GRACE_IN_SECONDS, GRACE_OUT_SECONDS)
                ),
                _ => assert_eq!((plain.cover_in_seconds, plain.cover_out_seconds), times),
            }
        }
    }

    #[test]
    fn you_died_seconds_times_the_letters_or_the_games_own_wait() {
        let with = |you_died_seconds| {
            let r = Options {
                you_died_seconds,
                ..Options::default()
            }
            .resolved();
            (
                r.death_timed,
                r.cover_after_letters_ms,
                r.game_you_died_seconds,
            )
        };
        // A time: the letters show that long, and the game's own wait is removed.
        assert_eq!(with(Some(0.0)), (true, 0, Some(0.0)));
        assert_eq!(with(Some(2.5)), (true, 2_500, Some(0.0)));
        // None: the death is the game's own, its time untouched.
        assert_eq!(with(None), (false, 0, None));
        assert_eq!(
            COVER_AFTER_LETTERS.load(Relaxed),
            Options::default().resolved().cover_after_letters_ms
        );
    }

    #[test]
    fn fast_options_apply_to_every_effect() {
        for effect in Effect::ALL {
            let r = everything_set(effect).resolved();
            assert_eq!((r.fast_cover, r.fast_uncover), (true, true), "{effect:?}");
            assert_eq!(r.stand_up_speed, 5.0, "the speed set: {effect:?}");
            let plain = Options {
                fast_cover: false,
                fast_uncover: false,
                ..everything_set(effect)
            }
            .resolved();
            assert_eq!((plain.fast_cover, plain.fast_uncover), (false, false));
            assert_eq!(plain.stand_up_speed, 5.0, "{effect:?}");
            // The fast options change nothing else but the Grace lights' time coming in (the
            // voice lines follow their own options).
            assert_eq!(
                Resolved {
                    fast_cover: true,
                    fast_uncover: true,
                    cover_in_seconds: r.cover_in_seconds,
                    ..plain
                },
                r,
                "{effect:?}"
            );
        }
    }

    #[test]
    fn the_cover_is_timed_from_the_death_with_every_effect_and_the_fast_options() {
        let timed = |effect, fast_cover, fast_uncover, you_died_seconds| {
            Options {
                effect,
                fast_cover,
                fast_uncover,
                you_died_seconds,
                ..Options::default()
            }
            .resolved()
            .death_timed
        };
        for effect in Effect::ALL {
            for (fast_cover, fast_uncover) in
                [(false, false), (true, false), (false, true), (true, true)]
            {
                assert!(timed(effect, fast_cover, fast_uncover, Some(1.0)));
                assert!(!timed(effect, fast_cover, fast_uncover, None));
            }
        }
    }

    #[test]
    fn shared_options_apply_to_every_effect() {
        for effect in Effect::ALL {
            let r = everything_set(effect).resolved();
            assert_eq!(r.you_died_seconds, Some(1.0), "{effect:?}");
            assert_eq!(r.black_fade_seconds, 0.3, "the fallback fade: {effect:?}");
            assert_eq!(r.camera_max_wait_ms, 1_000);
            assert!(!r.skip_choice_blackout);
            assert_eq!(r.death_speed, 3.0);
        }
        let plain = Options {
            effect: Effect::Black,
            stand_up_speed: 7.0,
            ..Options::default()
        };
        assert_eq!(
            plain.resolved().stand_up_speed,
            7.0,
            "black keeps its stand-up speed"
        );
    }

    #[test]
    fn voice_lines_follow_their_own_options_alone_with_every_other_option() {
        for effect in Effect::ALL {
            for timed in [false, true] {
                for fast_cover in [false, true] {
                    for fast_uncover in [false, true] {
                        for (skip, cut) in
                            [(false, false), (true, false), (false, true), (true, true)]
                        {
                            let options = Options {
                                effect,
                                you_died_seconds: timed.then_some(1.0),
                                fast_cover,
                                fast_uncover,
                                skip_boss_voice_lines: skip,
                                cut_boss_voice_lines: cut,
                                death_speed: 3.0,
                                fog_in_seconds: 0.1,
                                fog_out_seconds: 1.0,
                                black_fade_seconds: 0.5,
                                stand_up_speed: 4.0,
                                ..Options::default()
                            };
                            let r = options.resolved();
                            let at = format!(
                                "{effect:?} timed={timed} fast={fast_cover}/{fast_uncover} \
                                 skip={skip} cut={cut}"
                            );
                            // The fast options never decide the wait: only the two options do.
                            assert_eq!(r.skip_voice_lines, skip || cut, "{at}");
                            assert_eq!(r.cut_voice_lines, cut, "{at}");
                            // The two options change nothing else.
                            let neither = Options {
                                skip_boss_voice_lines: false,
                                cut_boss_voice_lines: false,
                                ..options
                            }
                            .resolved();
                            assert_eq!(
                                Resolved {
                                    skip_voice_lines: r.skip_voice_lines,
                                    cut_voice_lines: r.cut_voice_lines,
                                    ..neither
                                },
                                r,
                                "{at}"
                            );
                            assert!(!neither.skip_voice_lines && !neither.cut_voice_lines);
                        }
                    }
                }
            }
        }
        assert!(
            !Options::default().resolved().skip_voice_lines,
            "off by default"
        );
    }

    #[test]
    fn min_cover_hold_follows_fast_cover() {
        assert_eq!(min_cover_hold(false), MIN_COVER_HOLD);
        assert_eq!(min_cover_hold(true), cover::FAST_MIN_HOLD);
    }
}
