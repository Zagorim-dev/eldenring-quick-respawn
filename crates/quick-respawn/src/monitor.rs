//! The respawn monitor (our own thread): turns the respawn's counters into log lines and keeps
//! the crash marker `quick_respawn.busy` present only while a respawn is in flight.

use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use er_respawn::{Decline, FailStage, Ineligible, Snapshot};
use windows::Win32::Storage::FileSystem::DeleteFileW;
use windows::core::PCWSTR;

use crate::config::LogLevel;
use crate::logger;

const POLL: Duration = Duration::from_millis(100);
/// Eligibility check code whose second byte lists the missing revive flags.
const CHECK_REVIVE_FLAGS: u32 = 10;

/// For the codes of [`Snapshot::bloodstain`].
fn bloodstain_label(code: u32) -> &'static str {
    match code {
        1 => "no bloodstain to restore",
        2 => "bloodstain already present",
        3 => "bloodstain restored",
        4 => "bloodstain NOT restored",
        5 => "bloodstain controller unavailable",
        _ => "bloodstain not checked",
    }
}

/// What the game holds for a map block, for the codes of [`Snapshot::last_event_restart`].
fn record_label(code: u32) -> &'static str {
    match code {
        1 => "no record",
        2 => "record not loaded",
        _ => "record unusable",
    }
}

/// The failed check and where the death and respawn were.
fn decline_detail(detail: &Ineligible) -> String {
    let mut text = String::new();
    if detail.check != 0 {
        text += &format!(
            " [check {}: {}",
            detail.check & 0xff,
            Ineligible::label(detail.check)
        );
        if detail.check & 0xff == CHECK_REVIVE_FLAGS {
            text += &format!(", missing flags {:#x}", detail.check >> 8);
        }
        text += "]";
    }
    if detail.source != 0 || detail.destination != 0 {
        text += &format!(
            " death block {:#010x}, respawn block {:#010x}, spawn point {}",
            detail.source, detail.destination, detail.entity
        );
    }
    text
}

/// Log lines for the change between two snapshots.
pub(crate) fn events(previous: &Snapshot, current: &Snapshot) -> Vec<(LogLevel, String)> {
    let mut out = Vec::new();
    if current.you_died_writes > previous.you_died_writes {
        // A reload is a write that replaced a value we had not put back ourselves. Any other
        // later write is an ordinary re-apply (a pause, a changed setting, each boss fight
        // with `boss_only`).
        out.push(if previous.you_died_writes == 0 {
            (LogLevel::Normal, "you_died_seconds applied".to_string())
        } else if current.you_died_reloads > previous.you_died_reloads {
            (
                LogLevel::Normal,
                "you_died_seconds applied again (the game reloaded its params)".to_string(),
            )
        } else {
            (
                LogLevel::Verbose,
                "you_died_seconds applied again (after the game's own value was put back)"
                    .to_string(),
            )
        });
    }
    if current.completed > previous.completed {
        out.push((
            LogLevel::Verbose,
            format!(
                "quick respawn #{}: block {:#010x}, entity {}, {}",
                current.completed,
                current.last_destination,
                current.last_entity,
                bloodstain_label(current.bloodstain),
            ),
        ));
        if current.last_gate != 0 {
            out.push((
                LogLevel::Verbose,
                format!(
                    "quick respawn #{}: respawn_at_gate: {}",
                    current.completed,
                    er_respawn::gate_label(current.last_gate),
                ),
            ));
        }
        if current.last_helpers_left + current.last_invaders_left != 0 {
            out.push((
                LogLevel::Verbose,
                format!(
                    "quick respawn #{}: NPCs sent away: {} helper(s), {} invader(s), {} put back \
                     at their home position",
                    current.completed,
                    current.last_helpers_left,
                    current.last_invaders_left,
                    current.last_sent_home,
                ),
            ));
        }
        if current.last_flag_reset != 1 {
            out.push((
                LogLevel::Verbose,
                format!(
                    "quick respawn #{}: temporary event flags {}",
                    current.completed,
                    match current.last_flag_reset {
                        2 => "kept (the game's own guard skips their reset now)",
                        3 => "kept (flag manager unavailable)",
                        _ => "not reset",
                    },
                ),
            ));
        }
        if current.last_bosses_noted != 0 {
            out.push((
                LogLevel::Verbose,
                format!(
                    "quick respawn #{}: bosses on the health bars: {}, rebuilt fresh in place of \
                     being kept: {}",
                    current.completed, current.last_bosses_noted, current.last_bosses_rebuilt,
                ),
            ));
        }
        out.push((
            LogLevel::Verbose,
            format!(
                "quick respawn #{}: talk scripts restarted: {} block(s), {} script(s)",
                current.completed, current.last_talk_blocks, current.last_talk_scripts,
            ),
        ));
        let [
            seen,
            stopped,
            unmatched,
            why,
            started,
            running,
            first_running,
        ] = current.last_event_restart;
        let mut scripts = format!(
            "quick respawn #{}: map scripts restarted: {started} of {stopped} stopped block(s)",
            current.completed,
        );
        if running != 0 {
            scripts += &format!(
                ", {running} started by the game meanwhile (first: block {first_running:#010x})"
            );
        }
        if why != 0 {
            scripts += &format!(
                "; {} of {seen} block(s) with scripts not stopped (first: block \
                 {unmatched:#010x}, {})",
                seen.saturating_sub(stopped),
                record_label(why),
            );
        }
        out.push((LogLevel::Verbose, scripts));
        let [parts_seen, parts_switched] = current.last_collision_reset;
        out.push((
            LogLevel::Verbose,
            format!(
                "quick respawn #{}: map collision: {parts_switched} of {parts_seen} part(s) in \
                 those blocks switched back to their map state",
                current.completed,
            ),
        ));
        let [standby, sky, weather, weather_id, sky_skipped] = current.last_scene_reset;
        let weather = match weather {
            1 => "forced weather ended".to_owned(),
            2 => format!("weather {weather_id} forced"),
            3 => "weather not reset (the game's request was busy or unreadable)".to_owned(),
            4 => "weather not reset (no weather object)".to_owned(),
            _ => "weather unchanged".to_owned(),
        };
        let skipped = if sky_skipped != 0 {
            format!(" ({sky_skipped} skipped: a request was pending)")
        } else {
            String::new()
        };
        out.push((
            LogLevel::Verbose,
            format!(
                "quick respawn #{}: scene: {standby} standby flag(s) cleared, {sky} sky \
                 override(s) cleared{skipped}, {weather}",
                current.completed,
            ),
        ));
        if current.last_event_blocks_unloaded != 0 {
            out.push((
                LogLevel::Verbose,
                format!(
                    "quick respawn #{}: {} map block(s) left the world during the respawn (first: \
                     block {:#010x}, {}); their scripts start when the game loads them again",
                    current.completed,
                    current.last_event_blocks_unloaded,
                    current.last_event_block_unloaded,
                    record_label(current.last_event_block_unloaded_why),
                ),
            ));
        }
        if current.last_origin_mismatch {
            out.push((
                LogLevel::Verbose,
                format!(
                    "quick respawn #{}: the player's origin differed from the respawn area's \
                     frame (not a problem; logged for diagnosis)",
                    current.completed,
                ),
            ));
        }
        // Bloodstain codes 4 and 5 fail the respawn before it completes, so they never show here.
    }
    if current.early_cover_skips > previous.early_cover_skips {
        out.push((
            LogLevel::Verbose,
            "death-timed cover not started: the respawn point is not in the map block of the \
             death, so the game's loading respawn follows"
                .into(),
        ));
    }
    if current.declined > previous.declined {
        out.push((
            LogLevel::Verbose,
            format!(
                "normal respawn (fallback #{}): {}{}",
                current.declined,
                Decline::label(current.last_decline),
                decline_detail(&current.decline_detail),
            ),
        ));
    }
    if current.failures > previous.failures {
        out.push((LogLevel::Error, failure_line(previous, current)));
    }
    if current.revive_failed_no_warp > previous.revive_failed_no_warp {
        out.push((
            LogLevel::Error,
            format!(
                "a quick respawn failed and the normal respawn could not be started ({}); if \
                 your character is stuck, quit to the title screen and continue",
                er_respawn::no_warp_label(current.no_warp_reason),
            ),
        ));
    }
    if current.faulted && !previous.faulted {
        out.push((
            LogLevel::Error,
            "internal error in the respawn hook; quick respawn switched off for this session"
                .into(),
        ));
    }
    out
}

/// The last failure, how many earlier ones in the same poll it replaced, and what follows.
fn failure_line(previous: &Snapshot, current: &Snapshot) -> String {
    let failure = &current.last_failure;
    let mut line = format!(
        "quick respawn failed (failure #{}): {}",
        current.failures,
        failure.describe()
    );
    if failure.stage == FailStage::EventsNotRestarted as u32
        && current.last_event_block_stopped != 0
    {
        line += &format!(
            "; first block left stopped: {:#010x}",
            current.last_event_block_stopped
        );
    }
    let skipped = current.failures - previous.failures - 1;
    if skipped != 0 {
        line += &format!("; {skipped} earlier failure(s) in the same 100 ms are not detailed");
    }
    line += if failure.stage == FailStage::Panic as u32 {
        ". The game's own respawn takes over"
    } else if failure.stage == FailStage::Stall as u32 {
        ". The screen was uncovered by the safety timer; quick respawn stays on. If enemies or \
         bosses act strangely, rest at a site of grace or reload the area"
    } else {
        ". The game's own respawn takes over; quick respawn stays on"
    };
    line
}

/// The crash marker's path, null-terminated.
static MARKER_WIDE: OnceLock<Vec<u16>> = OnceLock::new();

/// Closing the game during a respawn is not a crash. Called from `DllMain` at process detach:
/// no allocation, no lock, one system call. A crash has no detach, so its marker stays.
pub(crate) fn remove_marker_at_exit() {
    if let Some(path) = MARKER_WIDE.get() {
        // SAFETY: a null-terminated wide path that lives for the process lifetime.
        let _ = unsafe { DeleteFileW(PCWSTR(path.as_ptr())) };
    }
}

/// The marker exists only while a respawn is in flight, so a leftover file means the game ended
/// mid-respawn.
fn mark_busy(path: &Path, busy: bool) {
    let result = if busy {
        File::create(path).map(drop)
    } else {
        std::fs::remove_file(path)
    };
    if let Err(error) = result {
        logger::line(LogLevel::Error, &format!("crash marker: {error}"));
    }
}

/// Must describe the ways back that `live::lifts_crash_block` accepts.
pub(crate) const CRASH_BLOCK_LINE: &str = "quick respawn disabled at launch: the game crashed \
     during a quick respawn last time. Deaths use the normal respawn. To turn quick respawn back \
     on now, edit quick_respawn.ini while the game runs: set disable_after_crash = false, or set \
     quick_respawn = disabled and save, wait two seconds, then set it back to boss_only or enabled \
     and save";

/// Consumes the crash marker; true when quick respawn must stay off until the settings allow it.
pub(crate) fn crashed_last_time(busy_path: &Path, disable_after_crash: bool) -> bool {
    if !busy_path.exists() {
        return false;
    }
    let _ = std::fs::remove_file(busy_path);
    if disable_after_crash {
        logger::line(LogLevel::Error, CRASH_BLOCK_LINE);
        return true;
    }
    logger::line(
        LogLevel::Error,
        "the game crashed during a quick respawn last time",
    );
    false
}

/// Runs forever on the `quick-respawn-monitor` thread.
pub(crate) fn run(busy_path: &Path) -> ! {
    let _ = MARKER_WIDE.set(
        busy_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect(),
    );
    let mut previous = er_respawn::snapshot();
    let mut busy = false;
    loop {
        std::thread::sleep(POLL);
        // The game loads its params after the window opens: keep the YOU DIED time applied.
        er_respawn::maintain();
        let current = er_respawn::snapshot();
        if current.busy != busy {
            busy = current.busy;
            mark_busy(busy_path, busy);
        }
        // Before the failure line it explains.
        if let Some(panic) = logger::take_panic() {
            logger::line(LogLevel::Error, &panic);
        }
        for (level, line) in events(&previous, &current) {
            logger::line(level, &line);
        }
        previous = current;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_level_events_skip_ordinary_deaths() {
        let before = Snapshot::default();
        let revived = Snapshot {
            completed: 1,
            bloodstain: 3,
            ..before
        };
        let lines = events(&before, &revived);
        assert!(lines.iter().all(|(level, _)| *level == LogLevel::Verbose));
        let fallback = Snapshot {
            declined: 1,
            last_decline: 1,
            ..before
        };
        let lines = events(&before, &fallback);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0, LogLevel::Verbose);
        assert!(lines[0].1.contains("not resident"));
        assert!(!lines[0].1.contains('['), "no check, no detail");
    }

    #[test]
    fn fallback_lines_name_the_exact_check_and_blocks() {
        let before = Snapshot::default();
        let fallback = Snapshot {
            declined: 1,
            last_decline: 1,
            decline_detail: Ineligible {
                check: 10 | 0x8 << 8,
                source: 0x3c2a_2500,
                destination: 0x3c2a_2500,
                entity: 1_042_370_980,
            },
            ..before
        };
        let line = &events(&before, &fallback)[0].1;
        assert!(
            line.contains("check 10: revive flags not pending, missing flags 0x8"),
            "{line}"
        );
        assert!(
            line.contains("death block 0x3c2a2500, respawn block 0x3c2a2500"),
            "{line}"
        );
        let other_check = decline_detail(&Ineligible {
            check: 7,
            ..Ineligible::default()
        });
        assert_eq!(other_check, " [check 7: player HP is not zero]");
    }

    #[test]
    fn every_bloodstain_code_has_a_label() {
        // 0 is "not run": it shares the fallback label on purpose.
        for code in 1..=5 {
            assert_ne!(bloodstain_label(code), "bloodstain not checked", "{code}");
        }
        assert_eq!(bloodstain_label(99), "bloodstain not checked");
    }

    #[test]
    fn a_missing_bloodstain_is_reported_as_a_failure() {
        let before = Snapshot::default();
        let failed = Snapshot {
            failures: 1,
            last_failure: er_respawn::Failure {
                stage: FailStage::BloodstainNotRestored as u32,
                detail: 4,
                ..er_respawn::Failure::default()
            },
            ..before
        };
        let lines = events(&before, &failed);
        assert!(
            lines.iter().any(|(level, line)| *level == LogLevel::Error
                && line.contains("bloodstain (lost runes) could not be restored")
                && line.contains("The game's own respawn takes over")),
            "{lines:?}"
        );
    }

    #[test]
    fn you_died_application_is_logged_once_per_write() {
        let before = Snapshot::default();
        let applied = Snapshot {
            you_died_writes: 1,
            ..before
        };
        assert_eq!(
            events(&before, &applied),
            vec![(LogLevel::Normal, "you_died_seconds applied".into())]
        );
        assert!(events(&applied, &applied).is_empty());
        let reload = (
            LogLevel::Normal,
            "you_died_seconds applied again (the game reloaded its params)".to_string(),
        );
        let reapply = (
            LogLevel::Verbose,
            "you_died_seconds applied again (after the game's own value was put back)".to_string(),
        );
        let reloaded = Snapshot {
            you_died_writes: 2,
            you_died_reloads: 1,
            ..applied
        };
        assert_eq!(events(&applied, &reloaded), vec![reload.clone()]);
        // Put back by our own restore, then written again: an ordinary re-apply, also after an
        // earlier reload (writes then stay ahead of restores for good).
        let restored = Snapshot {
            you_died_restores: 1,
            ..reloaded
        };
        let reapplied = Snapshot {
            you_died_writes: 3,
            ..restored
        };
        assert_eq!(events(&restored, &reapplied), vec![reapply.clone()]);
        let next_fight = Snapshot {
            you_died_writes: 4,
            you_died_restores: 2,
            ..reapplied
        };
        assert_eq!(events(&reapplied, &next_fight), vec![reapply]);
        // A reload and a re-apply between two polls: the reload is what the player needs to see.
        let both = Snapshot {
            you_died_writes: 6,
            you_died_restores: 3,
            you_died_reloads: 2,
            ..next_fight
        };
        assert_eq!(events(&next_fight, &both), vec![reload]);
    }

    #[test]
    fn faults_are_errors_logged_once() {
        let before = Snapshot::default();
        let faulted = Snapshot {
            faulted: true,
            ..before
        };
        assert_eq!(events(&before, &faulted)[0].0, LogLevel::Error);
        assert!(events(&faulted, &faulted).is_empty());
    }

    #[test]
    fn failures_are_errors_with_their_detail_and_keep_the_respawn_on() {
        let before = Snapshot::default();
        let rescued = Snapshot {
            stall_rescues: 1,
            failures: 1,
            last_failure: er_respawn::Failure {
                stage: FailStage::Stall as u32,
                detail: 10_250,
                ..er_respawn::Failure::default()
            },
            ..before
        };
        let lines = events(&before, &rescued);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0, LogLevel::Error);
        assert!(lines[0].1.contains("failure #1"), "{}", lines[0].1);
        assert!(lines[0].1.contains("10250 ms without a death-update tick"));
        assert!(lines[0].1.contains("safety timer; quick respawn stays on"));
        assert!(events(&rescued, &rescued).is_empty(), "once");
        let lost = Snapshot {
            failures: 3,
            last_failure: er_respawn::Failure {
                stage: FailStage::PlayerLost as u32,
                detail: 1,
                ..er_respawn::Failure::default()
            },
            ..rescued
        };
        let line = &events(&rescued, &lost)[0].1;
        assert!(line.contains("world replaced"), "{line}");
        assert!(line.contains("1 earlier failure(s)"), "{line}");
        assert!(line.contains("quick respawn stays on"), "{line}");
        let stuck = Snapshot {
            revive_failed_no_warp: 1,
            no_warp_reason: 2,
            ..before
        };
        let lines = events(&before, &stuck);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0, LogLevel::Error);
        assert!(lines[0].1.contains("a load was already pending"));
    }

    #[test]
    fn a_stale_player_origin_is_logged_with_the_completed_respawn_only() {
        let before = Snapshot::default();
        let plain = Snapshot {
            completed: 1,
            ..before
        };
        assert!(
            events(&before, &plain)
                .iter()
                .all(|(_, line)| !line.contains("origin differed"))
        );
        let stale = Snapshot {
            last_origin_mismatch: true,
            ..plain
        };
        let lines = events(&before, &stale);
        assert!(
            lines.iter().any(
                |(level, line)| *level == LogLevel::Verbose && line.contains("origin differed")
            )
        );
        assert!(events(&stale, &stale).is_empty(), "once per respawn");
    }

    #[test]
    fn the_map_script_line_names_only_what_happened() {
        let before = Snapshot::default();
        let script_line = |snapshot: &Snapshot| {
            events(&before, snapshot)
                .into_iter()
                .map(|(_, line)| line)
                .find(|line| line.contains("map scripts restarted"))
                .unwrap()
        };
        let plain = Snapshot {
            completed: 1,
            last_event_restart: [3, 3, 0, 0, 3, 0, 0],
            ..before
        };
        assert!(
            script_line(&plain).ends_with("map scripts restarted: 3 of 3 stopped block(s)"),
            "{}",
            script_line(&plain)
        );
        let mixed = Snapshot {
            last_event_restart: [5, 4, 0x2001_0000, 2, 3, 1, 0x3c2a_2400],
            ..plain
        };
        let line = script_line(&mixed);
        assert!(line.contains("3 of 4 stopped block(s)"), "{line}");
        assert!(
            line.contains("1 started by the game meanwhile (first: block 0x3c2a2400)"),
            "{line}"
        );
        assert!(
            line.ends_with(
                "1 of 5 block(s) with scripts not stopped (first: block 0x20010000, record not \
                 loaded)"
            ),
            "{line}"
        );
    }

    #[test]
    fn blocks_that_left_the_world_and_blocks_left_stopped_are_named_apart() {
        let before = Snapshot::default();
        let left = Snapshot {
            completed: 1,
            last_event_blocks_unloaded: 2,
            last_event_block_unloaded: 0x2001_0000,
            last_event_block_unloaded_why: 1,
            ..before
        };
        let lines = events(&before, &left);
        assert!(
            lines.iter().any(|(level, line)| *level == LogLevel::Verbose
                && line.contains("2 map block(s) left the world")
                && line.contains("first: block 0x20010000, no record")),
            "{lines:?}"
        );
        let completed = Snapshot {
            completed: 1,
            ..before
        };
        assert!(
            events(&before, &completed)
                .iter()
                .all(|(_, line)| !line.contains("left the world"))
        );
        // A failed restart names the block left stopped, not one that left the world.
        let failed = Snapshot {
            failures: 1,
            last_failure: er_respawn::Failure {
                stage: FailStage::EventsNotRestarted as u32,
                detail: 1,
                ..er_respawn::Failure::default()
            },
            last_event_block_unloaded: 0x2001_0000,
            last_event_block_unloaded_why: 2,
            last_event_block_stopped: 0x3c2a_2500,
            ..before
        };
        let line = failure_line(&before, &failed);
        assert!(
            line.contains("; first block left stopped: 0x3c2a2500"),
            "{line}"
        );
        assert!(!line.contains("0x20010000"), "{line}");
        let unreadable = Snapshot {
            last_event_block_stopped: 0,
            ..failed
        };
        assert!(!failure_line(&before, &unreadable).contains("left stopped:"));
    }

    #[test]
    fn a_skipped_death_timed_cover_is_logged_once() {
        let before = Snapshot::default();
        let skipped = Snapshot {
            early_cover_skips: 1,
            ..before
        };
        let lines = events(&before, &skipped);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0, LogLevel::Verbose);
        assert!(lines[0].1.contains("not started"));
        assert!(events(&skipped, &skipped).is_empty());
    }

    #[test]
    fn the_crash_marker_is_consumed_and_disables_only_when_asked() {
        let dir = std::env::temp_dir().join(format!("qr-marker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("quick_respawn.busy");
        assert!(!crashed_last_time(&marker, true), "no marker");
        mark_busy(&marker, true);
        assert!(marker.exists());
        assert!(crashed_last_time(&marker, true));
        assert!(!marker.exists(), "consumed");
        mark_busy(&marker, true);
        assert!(!crashed_last_time(&marker, false), "check switched off");
        assert!(!marker.exists());
        mark_busy(&marker, true);
        mark_busy(&marker, false);
        assert!(!marker.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
