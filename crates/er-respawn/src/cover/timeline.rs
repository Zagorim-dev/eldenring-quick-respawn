//! The cover's timeline and shader inputs, as pure functions of the clock (unit-tested).
//!
//! Times are microseconds on the cover clock (`state::now_us`).

use std::time::Duration;

use super::look::Look;

/// Cover states: the respawn moves IDLE -> ENVELOP -> (Present) COVERED -> DISSIPATE -> (Present)
/// IDLE.
pub(super) const IDLE: u32 = 0;
pub(super) const ENVELOP: u32 = 1;
pub(super) const COVERED: u32 = 2;
pub(super) const DISSIPATE: u32 = 3;

/// The uncover plays this many times slower than the configured cover-out time; 1 with the
/// fast-uncover option. The overlay never delays the player's control (it does not block input).
const EXIT_SLOW: u64 = 4;
/// The character's sparks end this long after the hold point, whatever the options (`grace.hlsl`
/// `G4_SPARK_END_S`): a clearing lasts at least this long after its hold point.
pub(super) const SPARKS_END_US: u64 = 2_980_000;
/// Fast-cover option: longest fade-in.
pub(super) const FAST_IN_US: u64 = 150_000;
/// Fast-uncover option: longest clearing of the looks whose clearing is the cover-out itself
/// (fogs, black).
pub(super) const FAST_OUT_US: u64 = 150_000;

/// The "YOU DIED" letters fade in over this long on a death-timed cover, and the uncover waits
/// until they have shown this long at full (so they stay readable; fast cover skips the wait).
pub(super) const BANNER_IN_US: u64 = 300_000;
const BANNER_HOLD_US: u64 = 1_000_000;
/// Banner time of a cover that hides the game's letters like the rest of the scene.
pub(super) const BANNER_HIDDEN: u64 = u64::MAX;

/// A spark anchor older than this is not used.
const SPARK_ANCHOR_FRESH_US: u64 = 200_000;

/// What one Present draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Plan {
    /// 0 envelop, 1 hold, 2 dissipate (shader c0.z).
    pub(super) phase: f32,
    /// Progress through the phase, 0..1.
    pub(super) progress: f32,
}

/// Progress of `now` through `[start, start + len)`, 0..1 (1 for an empty interval).
pub(super) fn progress(now: u64, start: u64, len: u64) -> f32 {
    if len == 0 || now >= start.saturating_add(len) {
        1.0
    } else if now <= start {
        0.0
    } else {
        (now - start) as f32 / len as f32
    }
}

/// The frame to draw in `state`, or `None` when nothing is drawn.
pub(super) fn plan(state: u32, now: u64, start: u64, len: u64) -> Option<Plan> {
    let hold = Plan {
        phase: 1.0,
        progress: 1.0,
    };
    match state {
        ENVELOP => Some(Plan {
            phase: 0.0,
            progress: progress(now, start, len),
        }),
        COVERED => Some(hold),
        DISSIPATE if now < start => Some(hold),
        DISSIPATE => {
            let p = progress(now, start, len);
            (p < 1.0).then_some(Plan {
                phase: 2.0,
                progress: p,
            })
        }
        _ => None,
    }
}

/// Grace (`grace.hlsl` `g4_clock`): the first strand lands at this many covered seconds; a reveal
/// released before it plays it over at most `GRACE_CATCH_UP_S`; then the flare, then the wave.
const GRACE_FIRST_LAND_S: f32 = 0.4;
const GRACE_CATCH_UP_S: f32 = 0.35;
const GRACE_FLARE_S: f32 = 0.12;
/// Grace: the final ray sent at the release takes this long to reach the flame (`grace.hlsl`
/// G4_STRAND_TRAVEL_S, shader c6.z); its impact launches the wave. None with fast cover.
pub(super) const GRACE_FINAL_RAY_S: f32 = 0.4;

/// Whether the Grace wave runs this frame: the final ray has struck, its flare is over and the
/// clearing is not done. `held` = covered seconds (c4.w), `len` = the clearing's length (s),
/// `final_ray` = the final ray's travel (c6.z).
pub(super) fn grace_wave_runs(plan: &Plan, held: f32, len: f32, final_ray: f32) -> bool {
    if plan.phase < 1.5 || plan.progress >= 1.0 {
        return false;
    }
    let tr = plan.progress * len;
    let at_release = (held - tr.max(0.0)).max(0.0);
    let catch_up = (GRACE_FIRST_LAND_S - at_release).clamp(0.0, GRACE_CATCH_UP_S);
    tr >= catch_up + final_ray.max(0.0) + GRACE_FLARE_S
}

/// Seconds since the screen became covered (shader c4.w), while held and while clearing (0 while
/// coming in). The Grace story plays on it, so the opening never waits for the story.
pub(super) fn covered_seconds(plan: &Plan, now: u64, covered_at: u64) -> f32 {
    if plan.phase > 0.5 {
        now.saturating_sub(covered_at) as f32 * 1e-6
    } else {
        0.0
    }
}

/// The covered-time origin once a clearing starts at `start`: the first opaque frame when there
/// was one (`covered_at` != 0), else the clearing's start. With an origin of 0, a cover cleared
/// before it was opaque would play the Grace story to its end at once.
pub(super) fn clearing_covered_at(covered_at: u64, start: u64) -> u64 {
    if covered_at == 0 { start } else { covered_at }
}

/// Whether a cover first opaque at `started` has been opaque for `duration` at `now`.
pub(super) fn covered_duration_met(now: u64, started: u64, duration: Duration) -> bool {
    now.saturating_sub(started) >= duration.as_micros() as u64
}

/// Fade-in length for a configured `in_len`: fast cover caps it.
pub(super) fn envelop_len(in_len: u64, fast_cover: bool) -> u64 {
    if fast_cover {
        in_len.min(FAST_IN_US)
    } else {
        in_len
    }
}

/// A clearing's layout: its whole length (µs, shader c3.z) and the uncover's slowdown (c6.y).
/// The hold point of a held clearing is its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Timing {
    pub(super) len: u64,
    pub(super) slow: u64,
}

/// The clearing of `look` for a cover-out of `out` µs (0 = no clearing):
/// - fogs and black: the cover-out itself (at most [`FAST_OUT_US`] with fast uncover);
/// - Grace: see [`grace_timing`].
pub(super) fn timing(look: Look, out: u64, fast_uncover: bool) -> Timing {
    match look {
        Look::Grace | Look::GraceVeil => grace_timing(out, fast_uncover),
        Look::GreyFog | Look::GoldFog | Look::Black => Timing {
            len: if fast_uncover {
                out.min(FAST_OUT_US)
            } else {
                out
            },
            slow: 1,
        },
    }
}

/// The Grace light's clearing: 0.8 of the slowed cover-out, at least [`SPARKS_END_US`]. The Grace
/// story is not part of it (it plays on the covered time before, `covered_seconds`). Fast uncover
/// plays the uncover at 1x.
fn grace_timing(out: u64, fast_uncover: bool) -> Timing {
    let slow = if fast_uncover { 1 } else { EXIT_SLOW };
    let len = if out == 0 {
        0
    } else {
        (out.saturating_mul(slow).saturating_mul(4) / 5).max(SPARKS_END_US)
    };
    Timing { len, slow }
}

/// Clearing start after a release at `now`: moved to the release when the clearing waited at its
/// hold point (its start), so it continues from there without a jump (unchanged before it).
pub(super) fn reveal_released_start(now: u64, start: u64) -> u64 {
    start.max(now)
}

/// When a held reveal released at `now` may go on: after the settle, and not before the timed
/// letters were readable (`banner_ready`, 0 = no constraint). None when it may go on now.
pub(super) fn reveal_due_at(now: u64, settle_us: u64, banner_ready: u64) -> Option<u64> {
    (settle_us > 0 || banner_ready > now).then(|| now.saturating_add(settle_us).max(banner_ready))
}

/// What is left of a `settle` (µs) counted from `held_at` (0 = not held: all of it), so the
/// settle runs alongside the geometry wait instead of after it.
pub(super) fn settle_left(settle: u64, held_at: u64, now: u64) -> u64 {
    if held_at == 0 {
        settle
    } else {
        settle.saturating_sub(now.saturating_sub(held_at))
    }
}

/// Pacing gate of a held reveal: a Present gap under this counts as smooth; the reveal goes on
/// after this many smooth Presents in a row, or this long (cover clock) after it was due anyway,
/// so the uncover does not start inside a burst of game-thread stalls.
pub(super) const CALM_GAP_US: u64 = 25_000;
const CALM_NEEDED: u32 = 6;
const PACING_LIMIT_US: u64 = 300_000;

/// Whether a reveal due at `due` may go on at `now` with `calm` smooth Presents in a row.
pub(super) fn paced(calm: u32, now: u64, due: u64) -> bool {
    calm >= CALM_NEEDED || now.saturating_sub(due) >= PACING_LIMIT_US
}

/// The timed letters' opacity now: -1 when this cover does not time them (the fade-in passes the
/// game's own letters through), else 0 -> 1 from `at`.
pub(super) fn banner_alpha(at: u64, now: u64) -> f32 {
    match at {
        0 => -1.0,
        BANNER_HIDDEN => 0.0,
        _ => (now.saturating_sub(at) as f32 / BANNER_IN_US as f32).clamp(0.0, 1.0),
    }
}

/// Earliest cover-clock time the held reveal may go on so the letters were readable (0 = no
/// constraint): their fade-in plus their hold at full; none with fast cover.
pub(super) fn banner_ready_at(at: u64, fast_cover: bool) -> u64 {
    if at == 0 || at == BANNER_HIDDEN || fast_cover {
        0
    } else {
        at.saturating_add(BANNER_IN_US + BANNER_HOLD_US)
    }
}

/// The spark anchor in uv and its scale, from the body centre in normalized device coordinates
/// (x right, y up); None for non-finite or far off-screen values.
pub(super) fn anchor_uv(ndc: [f32; 2], scale: f32) -> Option<[f32; 3]> {
    let [x, y] = ndc;
    let valid = x.is_finite()
        && y.is_finite()
        && scale.is_finite()
        && x.abs() <= 1.5
        && y.abs() <= 1.5
        && scale > 0.0;
    valid.then_some([0.5 + 0.5 * x, 0.5 - 0.5 * y, scale])
}

/// Whether an anchor set at `at` (0 = never) is still the character's at `now`.
pub(super) fn anchor_fresh(at: u64, now: u64) -> bool {
    at != 0 && now.saturating_sub(at) <= SPARK_ANCHOR_FRESH_US
}

/// Seconds as cover-clock microseconds, clamped to 0..=10 s (non-finite: 0).
pub(super) fn seconds_to_us(seconds: f32) -> u64 {
    if seconds.is_finite() {
        (seconds.clamp(0.0, 10.0) * 1e6) as u64
    } else {
        0
    }
}

/// The pixel shaders' root constants (`shaders/common.hlsl` cbuffer `Cover`, c0..c6). Must stay
/// `#[repr(C)]` and 28 floats: the root signature declares exactly that many. Each look reads its
/// own slots; the others stay 0.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Constants {
    /// c0: time since the cover started (s), phase progress, phase, back-buffer aspect (w / h).
    pub(super) time: f32,
    pub(super) progress: f32,
    pub(super) phase: f32,
    pub(super) aspect: f32,
    /// c1.xy: the character's usual screen position (uv); c1.z unused; c1.w: fogs, this cover's
    /// noise seed.
    pub(super) focus: [f32; 2],
    pub(super) _c1z: f32,
    pub(super) seed: f32,
    /// c2.x: HDR10, sRGB white in nits (0 otherwise); c2.y unused; c2.z: the back buffer's
    /// encoding (`render::Encoding`); c2.w: 1 when t0 holds this frame.
    pub(super) paper_white: f32,
    pub(super) _c2y: f32,
    pub(super) encoding: f32,
    pub(super) frame_copied: f32,
    /// c3.x: Grace, 1 for the veil (the frozen death scene behind the story instead of the dark);
    /// c3.z: Grace, the current phase's length (s); fogs, the palette (0 grey, 1 gold). c3.yw
    /// unused.
    pub(super) veil: f32,
    pub(super) _c3y: f32,
    pub(super) look_param: f32,
    pub(super) _c3w: f32,
    /// c4.xyz unused; c4.w: the Grace lights, seconds since the screen became covered (held and
    /// clearing).
    pub(super) _c4: [f32; 3],
    pub(super) held: f32,
    /// c5: Grace, the character's body centre on screen (uv), its scale, 1 when valid.
    pub(super) anchor: [f32; 4],
    /// c6: Grace, c6.x unused, the uncover's slowdown, the final ray's travel (s; 0 = none), the
    /// timed letters' opacity (-1 = not timed).
    pub(super) _c6x: f32,
    pub(super) slow: f32,
    pub(super) final_ray: f32,
    pub(super) banner: f32,
}

/// Number of 32-bit root constants, as the root signature declares them.
pub(super) const CONSTANT_COUNT: u32 = (size_of::<Constants>() / 4) as u32;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_interval_counts_from_the_rendered_cover() {
        let hold = Duration::from_millis(100);
        assert!(!covered_duration_met(99_999, 0, hold));
        assert!(covered_duration_met(100_000, 0, hold));
        assert!(!covered_duration_met(99, 100, hold));
    }

    #[test]
    fn the_plan_follows_the_states() {
        assert_eq!(plan(IDLE, 0, 0, 0), None);
        let mid = plan(ENVELOP, 150, 100, 100).unwrap();
        assert_eq!(mid.phase, 0.0);
        assert!((mid.progress - 0.5).abs() < 1e-6);
        assert_eq!(plan(ENVELOP, 400, 100, 100).unwrap().progress, 1.0);
        let hold = plan(COVERED, 10, 0, 0).unwrap();
        assert_eq!((hold.phase, hold.progress), (1.0, 1.0));
        // A clearing that has not started yet is still the hold.
        assert_eq!(plan(DISSIPATE, 50, 100, 100).unwrap().phase, 1.0);
        let start = plan(DISSIPATE, 100, 100, 100).unwrap();
        assert_eq!((start.phase, start.progress), (2.0, 0.0));
        assert_eq!(plan(DISSIPATE, 200, 100, 100), None, "gone");
    }

    #[test]
    fn the_covered_clock_runs_from_opaque_through_the_clearing() {
        let held = plan(COVERED, 0, 0, 0).unwrap();
        assert!((covered_seconds(&held, 1_250_000, 1_000_000) - 0.25).abs() < 1e-6);
        let waiting = plan(DISSIPATE, 900, 1_000, 500).unwrap();
        assert!((covered_seconds(&waiting, 900, 400) - 0.0005).abs() < 1e-7);
        // Still counting while clearing, so the swell carries on without a jump.
        let clearing = plan(DISSIPATE, 1_200, 1_000, 500).unwrap();
        assert!((covered_seconds(&clearing, 5_000, 1_000) - 0.004).abs() < 1e-7);
        let fading_in = plan(ENVELOP, 50, 0, 100).unwrap();
        assert_eq!(covered_seconds(&fading_in, 5_000, 0), 0.0);
        // A stale (later) covered mark never goes negative.
        assert_eq!(covered_seconds(&held, 100, 1_000), 0.0);
    }

    #[test]
    fn a_cover_cleared_before_it_was_opaque_counts_from_its_clearing() {
        // Never opaque (watchdog): covered time starts at the clearing, not at 0.
        let origin = clearing_covered_at(0, 60_000_000);
        assert_eq!(origin, 60_000_000);
        let clearing = plan(DISSIPATE, 60_100_000, 60_000_000, 1_000_000).unwrap();
        assert!((covered_seconds(&clearing, 60_100_000, origin) - 0.1).abs() < 1e-6);
        // Opaque before: the first opaque frame stays the origin.
        assert_eq!(clearing_covered_at(1_000, 60_000_000), 1_000);
    }

    #[test]
    fn fast_cover_caps_the_fade_in() {
        assert_eq!(envelop_len(550_000, false), 550_000);
        assert_eq!(envelop_len(550_000, true), FAST_IN_US);
        assert_eq!(envelop_len(100_000, true), 100_000);
    }

    #[test]
    fn fog_and_black_clear_over_the_cover_out_and_fast_uncover_shortens_it() {
        for look in [Look::GreyFog, Look::GoldFog, Look::Black] {
            let normal = timing(look, 900_000, false);
            assert_eq!(
                normal,
                Timing {
                    len: 900_000,
                    slow: 1
                },
                "{look:?}"
            );
            assert_eq!(timing(look, 900_000, true).len, FAST_OUT_US, "{look:?}");
            assert_eq!(timing(look, 100_000, true).len, 100_000, "already short");
            for fast in [false, true] {
                assert_eq!(timing(look, 0, fast).len, 0, "no cover-out, no clearing");
            }
        }
    }

    #[test]
    fn the_settle_runs_alongside_the_geometry_wait() {
        assert_eq!(
            settle_left(150_000, 0, 5_000_000),
            150_000,
            "not held: all of it"
        );
        assert_eq!(settle_left(150_000, 1_000_000, 1_050_000), 100_000);
        assert_eq!(
            settle_left(150_000, 1_000_000, 2_000_000),
            0,
            "the geometry took longer"
        );
        assert_eq!(
            settle_left(150_000, 2_000_000, 1_000_000),
            150_000,
            "clock skew"
        );
    }

    #[test]
    fn a_due_reveal_waits_for_smooth_presents_but_not_forever() {
        assert!(!paced(0, 1_000_000, 1_000_000), "stalling");
        assert!(!paced(CALM_NEEDED - 1, 1_100_000, 1_000_000));
        assert!(paced(CALM_NEEDED, 1_000_000, 1_000_000), "smooth again");
        assert!(paced(0, 1_300_000, 1_000_000), "limit");
    }

    #[test]
    fn the_grace_wave_runs_after_the_flare_and_matches_the_shader() {
        let shader = include_str!("shaders/grace.hlsl");
        for (name, value) in [
            ("G4_FIRST_LAND_S", GRACE_FIRST_LAND_S),
            ("G4_CATCH_UP_S", GRACE_CATCH_UP_S),
            ("G4_FLARE_S", GRACE_FLARE_S),
            ("G4_STRAND_TRAVEL_S", GRACE_FINAL_RAY_S),
        ] {
            assert!(
                shader.contains(&format!("{name} = {value:?};")),
                "{name} differs from the shader"
            );
        }
        let at = |phase, progress, held, final_ray| {
            grace_wave_runs(&Plan { phase, progress }, held, 2.98, final_ray)
        };
        let ray = GRACE_FINAL_RAY_S;
        assert!(!at(1.0, 1.0, 2.2, ray), "held");
        // Released at 2.15 s covered: the final ray lands 0.4 s later, its flare ends 0.12 s on.
        assert!(!at(2.0, 0.3 / 2.98, 2.45, ray), "ray travelling");
        assert!(!at(2.0, 0.5 / 2.98, 2.65, ray), "flaring");
        assert!(at(2.0, 0.53 / 2.98, 2.68, ray), "wave");
        assert!(!at(2.0, 1.0, 5.2, ray), "done");
        // Fast cover (no final ray), released at 0.2 s covered: 0.2 s of catch-up first.
        assert!(!at(2.0, 0.3 / 2.98, 0.5, 0.0), "catching up, then flaring");
        assert!(at(2.0, 0.33 / 2.98, 0.53, 0.0), "wave after the catch-up");
    }

    #[test]
    fn timing_follows_the_options_and_outlasts_the_sparks() {
        // Every clearing outlasts the sparks (`grace.hlsl` G4_SPARK_END_S).
        assert!(include_str!("shaders/grace.hlsl").contains(&format!(
            "G4_SPARK_END_S = {:?};",
            (SPARKS_END_US as f64 / 1e6) as f32
        )));
        let timing = |out, fast_uncover| timing(Look::Grace, out, fast_uncover);
        // Default: the clearing starts at its hold point (the story played while covered);
        // max(0.8 of the 4x cover-out = 2.88 s, sparks).
        let default = timing(900_000, false);
        assert_eq!(
            default,
            Timing {
                len: 2_980_000,
                slow: 4
            }
        );
        // Fast uncover: 1x; the sparks set the length.
        assert_eq!(timing(900_000, true).slow, 1);
        assert_eq!(timing(900_000, true).len, 2_980_000);
        // A long cover-out is not cut short; no cover-out = no clearing.
        assert_eq!(timing(2_000_000, false).len, 6_400_000);
        assert_eq!(timing(0, true).len, 0);
        let huge = timing(u64::MAX, false);
        assert!(huge.len >= SPARKS_END_US, "no overflow: {huge:?}");
    }

    #[test]
    fn held_reveal_continues_from_its_hold_point_without_a_jump() {
        let (start, len) = (1_000_000, 900_000);
        // Released 2 s after the clearing reached its hold point (its start): it starts now.
        let now = start + 2_000_000;
        let moved = reveal_released_start(now, start);
        assert_eq!(progress(now, moved, len), 0.0);
        // Released before the clearing starts (a deferred dissipate): nothing to shift.
        assert_eq!(reveal_released_start(start - 50_000, start), start);
    }

    #[test]
    fn a_release_waits_for_the_settle_and_the_letters() {
        assert_eq!(reveal_due_at(1_000, 0, 0), None, "nothing to wait for");
        assert_eq!(reveal_due_at(1_000, 0, 900), None, "letters already read");
        assert_eq!(reveal_due_at(1_000, 150_000, 0), Some(151_000));
        assert_eq!(reveal_due_at(1_000, 0, 5_000), Some(5_000));
        assert_eq!(reveal_due_at(1_000, 150_000, 500_000), Some(500_000));
        assert_eq!(reveal_due_at(u64::MAX, 1, 0), Some(u64::MAX), "saturates");
    }

    #[test]
    fn timed_you_died_fades_in_and_holds_the_uncover_unless_fast() {
        // Not timed: the shader's own fade-in pass-through (-1), no wait.
        assert_eq!(banner_alpha(0, 5_000_000), -1.0);
        assert_eq!(banner_ready_at(0, false), 0);
        let at = 2_000_000;
        assert_eq!(banner_alpha(at, 1_000_000), 0.0);
        assert!((banner_alpha(at, at + BANNER_IN_US / 2) - 0.5).abs() < 1e-6);
        assert_eq!(banner_alpha(at, at + 5_000_000), 1.0);
        assert_eq!(
            banner_ready_at(at, false),
            at + BANNER_IN_US + BANNER_HOLD_US
        );
        assert_eq!(banner_ready_at(at, true), 0);
        // Hidden: no letters on the cover, no wait.
        assert_eq!(banner_alpha(BANNER_HIDDEN, 5_000_000), 0.0);
        assert_eq!(banner_ready_at(BANNER_HIDDEN, false), 0);
        assert_eq!(banner_ready_at(u64::MAX - 1, false), u64::MAX, "saturates");
    }

    #[test]
    fn the_spark_anchor_maps_to_uv_and_expires() {
        assert_eq!(anchor_uv([0.0, 0.0], 1.0), Some([0.5, 0.5, 1.0]));
        assert_eq!(anchor_uv([1.0, 1.0], 2.0), Some([1.0, 0.0, 2.0]));
        assert_eq!(anchor_uv([f32::NAN, 0.0], 1.0), None);
        assert_eq!(anchor_uv([1.6, 0.0], 1.0), None, "far off-screen");
        assert_eq!(anchor_uv([0.0, 0.0], 0.0), None);
        assert!(!anchor_fresh(0, 10), "never set");
        assert!(anchor_fresh(1_000, 1_000 + SPARK_ANCHOR_FRESH_US));
        assert!(!anchor_fresh(1_000, 1_001 + SPARK_ANCHOR_FRESH_US));
    }

    #[test]
    fn seconds_are_bounded() {
        assert_eq!(seconds_to_us(0.3), 300_000);
        assert_eq!(seconds_to_us(-1.0), 0);
        assert_eq!(seconds_to_us(f32::NAN), 0);
        assert_eq!(seconds_to_us(99.0), 10_000_000);
    }

    #[test]
    fn constants_match_the_shader_layout() {
        assert_eq!(CONSTANT_COUNT, 28);
        let source = include_str!("shaders/common.hlsl");
        assert!(source.contains(&format!("num32BitConstants={CONSTANT_COUNT}")));
        // Every field at its cbuffer slot (4 floats per register, `shaders/common.hlsl`).
        use std::mem::offset_of;
        let slots = [
            (offset_of!(Constants, time), 0, "c0.x"),
            (offset_of!(Constants, progress), 1, "c0.y"),
            (offset_of!(Constants, phase), 2, "c0.z"),
            (offset_of!(Constants, aspect), 3, "c0.w"),
            (offset_of!(Constants, focus), 4, "c1.xy"),
            (offset_of!(Constants, _c1z), 6, "c1.z"),
            (offset_of!(Constants, seed), 7, "c1.w"),
            (offset_of!(Constants, paper_white), 8, "c2.x"),
            (offset_of!(Constants, _c2y), 9, "c2.y"),
            (offset_of!(Constants, encoding), 10, "c2.z"),
            (offset_of!(Constants, frame_copied), 11, "c2.w"),
            (offset_of!(Constants, veil), 12, "c3.x"),
            (offset_of!(Constants, _c3y), 13, "c3.y"),
            (offset_of!(Constants, look_param), 14, "c3.z"),
            (offset_of!(Constants, _c3w), 15, "c3.w"),
            (offset_of!(Constants, _c4), 16, "c4.xyz"),
            (offset_of!(Constants, held), 19, "c4.w"),
            (offset_of!(Constants, anchor), 20, "c5"),
            (offset_of!(Constants, _c6x), 24, "c6.x"),
            (offset_of!(Constants, slow), 25, "c6.y"),
            (offset_of!(Constants, final_ray), 26, "c6.z"),
            (offset_of!(Constants, banner), 27, "c6.w"),
        ];
        for (offset, slot, register) in slots {
            assert_eq!(offset, slot * 4, "{register}");
        }
        assert_eq!(size_of::<Constants>(), 28 * 4);
    }
}
