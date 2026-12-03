//! The startup sequence, on a worker thread started by `DllMain` (never under the loader lock or
//! on a game thread): settings, log, crash marker, then loading levers once the game window
//! exists. The thread then becomes the settings watcher ([`crate::live`]).

use std::path::Path;
use std::time::Duration;

use windows::Win32::Foundation::HMODULE;

use crate::config::{self, Config, LoadingLevers, LogLevel};
use crate::{live, logger, monitor, window};

/// The only executable version whose addresses this mod knows.
const SUPPORTED_VERSION: (u16, u16, u16, u16) = (2, 7, 2, 0);
/// A stable player is a heuristic for the end of the first load.
const PLAYER_SETTLE: Duration = Duration::from_secs(5);
pub(crate) const CONFIG_FILE: &str = "quick_respawn.ini";
const LOG_FILE: &str = "quick_respawn.log";
const PREVIOUS_LOG_FILE: &str = "quick_respawn.prev.log";
const BUSY_FILE: &str = "quick_respawn.busy";

/// Reads the settings, creating the file only when it does not exist: an unreadable file is
/// never overwritten. The stamp is taken before the read, so any later save is seen as a change;
/// it is `None` when the file could not be read, so the watcher reads it as soon as it can.
pub(crate) fn load_config(dir: &Path) -> (Config, Vec<String>, Option<live::Stamp>) {
    let path = dir.join(CONFIG_FILE);
    let stamp = live::stamp(&path);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let (config, notes) = config::parse(&config::decode(&bytes));
            (config, notes, stamp)
        }
        // No file: run exactly the settings the new file shows.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let note = match std::fs::write(&path, config::default_file()) {
                Ok(()) => format!("created {CONFIG_FILE} with default settings"),
                Err(error) => format!("could not create {CONFIG_FILE} ({error}); using defaults"),
            };
            let defaults = config::parse(config::default_file()).0;
            (defaults, vec![note], live::stamp(&path))
        }
        Err(error) => (
            config::parse(config::default_file()).0,
            vec![format!(
                "could not read {CONFIG_FILE} ({error}); using defaults until it can be read"
            )],
            None,
        ),
    }
}

pub(crate) fn supported_version() -> bool {
    er_patch::game_version::exe_version() == Some(SUPPORTED_VERSION)
}

/// Why nothing is enabled on this executable, for the log.
pub(crate) fn unsupported_note() -> String {
    let found = er_patch::game_version::exe_version().map_or_else(
        || "unknown".to_string(),
        |(a, b, c, d)| format!("{a}.{b}.{c}.{d}"),
    );
    let (a, b, c, d) = SUPPORTED_VERSION;
    format!(
        "unsupported game version (eldenring.exe {found}; this build needs {a}.{b}.{c}.{d}, \
         game version 1.17.2)"
    )
}

/// Whether the same player has been seen for [`PLAYER_SETTLE`]; `candidate` keeps the player and
/// when it was first seen.
pub(crate) fn player_stable<T: Copy + Eq>(
    candidate: &mut Option<(T, Duration)>,
    player: Option<T>,
    now: Duration,
) -> bool {
    if let Some((old, since)) = *candidate
        && player == Some(old)
    {
        return now.saturating_sub(since) >= PLAYER_SETTLE;
    }
    *candidate = player.map(|p| (p, now));
    false
}

type LoadingSwitch = fn() -> Result<(), String>;

struct LoadingLever {
    name: &'static str,
    wanted: fn(&LoadingLevers) -> bool,
    preflight: LoadingSwitch,
    enable: LoadingSwitch,
    disable: LoadingSwitch,
}

const LOADING_LEVERS: [LoadingLever; 3] = [
    LoadingLever {
        name: "fast_loading",
        wanted: |levers| levers.fast_loading,
        preflight: er_loading::preflight_fps,
        enable: er_loading::enable_fps,
        disable: er_loading::disable_fps,
    },
    LoadingLever {
        name: "parallel_loading_setup",
        wanted: |levers| levers.parallel_loading_setup,
        preflight: er_loading::preflight_geom,
        enable: er_loading::enable_geom,
        disable: er_loading::disable_geom,
    },
    LoadingLever {
        name: "fast_weather_transitions",
        wanted: |levers| levers.fast_weather_transitions,
        preflight: er_loading::preflight_weather,
        enable: er_loading::enable_weather,
        disable: er_loading::disable_weather,
    },
];

/// Switches every loading lever whose setting differs between `from` and `to`. Needs the game
/// window (singleton registry ready) and a pinned DLL (the levers' polling thread runs our code
/// until exit).
pub(crate) fn switch_loading(supported: bool, from: LoadingLevers, to: LoadingLevers) {
    if from == to {
        return;
    }
    if !supported {
        if to.any() {
            logger::line(
                LogLevel::Error,
                "loading levers not enabled: unsupported executable version",
            );
        }
        return;
    }
    for lever in &LOADING_LEVERS {
        let (was, now) = ((lever.wanted)(&from), (lever.wanted)(&to));
        if was == now {
            continue;
        }
        let name = lever.name;
        let (result, done) = if now {
            (
                (lever.preflight)().and_then(|()| (lever.enable)()),
                "enabled",
            )
        } else {
            ((lever.disable)(), "disabled")
        };
        match result {
            Ok(()) => logger::line(LogLevel::Normal, &format!("{name} {done}")),
            Err(error) => logger::line(LogLevel::Error, &format!("{name} not {done}: {error}")),
        }
    }
}

/// Returns only when the game window never came; the game is then unchanged.
pub(crate) fn run(module: HMODULE) {
    let Some(dir) = window::module_dir(module) else {
        return;
    };
    let log_path = dir.join(LOG_FILE);
    let _ = std::fs::rename(&log_path, dir.join(PREVIOUS_LOG_FILE));
    let (config, warnings, config_stamp) = load_config(&dir);
    logger::init(log_path, config.log_level);
    logger::install_panic_hook();
    logger::line(
        LogLevel::Normal,
        &format!(
            "Quick Respawn {} starting: {}",
            env!("CARGO_PKG_VERSION"),
            config::describe(&config)
        ),
    );
    for warning in &warnings {
        logger::line(LogLevel::Normal, &format!("settings: {warning}"));
    }
    let busy_path = dir.join(BUSY_FILE);
    // Consumed even with quick respawn off, so a stale marker never disables a later launch.
    let crashed = monitor::crashed_last_time(&busy_path, config.disable_after_crash);
    if !config.quick_respawn.is_on() {
        logger::line(
            LogLevel::Normal,
            "quick respawn off in settings; deaths use the normal respawn",
        );
    }
    if !config.loading.any() {
        logger::line(
            LogLevel::Normal,
            "every loading-screen option off in settings",
        );
    }
    er_patch::log::set_sink(logger::library_note);
    // Before anything can publish the respawn cover: another DLL's loading levers read it.
    er_loading::connect();
    er_respawn::set_cover_observer(er_loading::publish_respawn_cover);
    er_respawn::configure(config.respawn);
    let window = match window::pin(module).and_then(|()| window::wait_for_game_window()) {
        Ok(tid) => tid,
        Err(error) => {
            logger::line(
                LogLevel::Error,
                &format!("not enabled: {error}; the game runs unchanged"),
            );
            return;
        }
    };
    let supported = supported_version();
    if supported {
        switch_loading(supported, LoadingLevers::all(false), config.loading);
    } else {
        logger::line(
            LogLevel::Error,
            &format!(
                "nothing enabled: {}; the game runs unchanged",
                unsupported_note()
            ),
        );
    }
    live::run(live::Watcher::new(
        dir.join(CONFIG_FILE),
        config_stamp,
        busy_path,
        window,
        config,
        crashed,
        supported,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_requires_the_same_ready_player_for_the_settling_interval() {
        let mut candidate = None;
        let s = Duration::from_secs;
        assert!(!player_stable(&mut candidate, None::<u32>, s(0)));
        assert!(!player_stable(&mut candidate, Some(1), s(10)));
        assert!(!player_stable(&mut candidate, Some(1), s(14)));
        assert!(!player_stable(&mut candidate, None, s(15)));
        assert!(!player_stable(&mut candidate, Some(1), s(16)));
        assert!(!player_stable(&mut candidate, Some(2), s(20)));
        assert!(player_stable(&mut candidate, Some(2), s(25)));
    }

    #[test]
    fn a_missing_settings_file_is_created_with_the_defaults() {
        let dir = std::env::temp_dir().join(format!("qr-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (config, notes, stamp) = load_config(&dir);
        assert_eq!(config, Config::default());
        assert!(notes[0].starts_with("created"), "{notes:?}");
        assert_eq!(stamp, live::stamp(&dir.join(CONFIG_FILE)));
        assert!(stamp.is_some(), "the new file counts as applied");
        assert_eq!(
            std::fs::read_to_string(dir.join(CONFIG_FILE)).unwrap(),
            config::default_file()
        );
        assert!(config::default_file().contains("respawn_speed"));
        let (again, notes, _) = load_config(&dir);
        assert_eq!(again, Config::default());
        assert!(notes.is_empty(), "{notes:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_settings_file_in_another_encoding_is_read_not_replaced() {
        let dir = std::env::temp_dir().join(format!("qr-encoding-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Windows-1252 (an accented comment), then UTF-16 with its BOM.
        let ansi = b"# d\xe9sactiv\xe9\nquick_respawn = disabled\n".to_vec();
        let utf16: Vec<u8> = [0xfeff_u16]
            .into_iter()
            .chain("quick_respawn = disabled\r\n".encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        for bytes in [ansi, utf16] {
            std::fs::write(dir.join(CONFIG_FILE), &bytes).unwrap();
            let (config, notes, _) = load_config(&dir);
            assert!(!config.quick_respawn.is_on(), "{notes:?}");
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(std::fs::read(dir.join(CONFIG_FILE)).unwrap(), bytes);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
