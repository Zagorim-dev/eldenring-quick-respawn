//! The settings watcher: once the game window exists, the startup thread polls
//! `quick_respawn.ini` and applies every change without a restart. It also enables the quick
//! respawn once a live player has settled.
//!
//! - Respawn options are queued in `er-respawn`, which applies them between deaths.
//! - `quick_respawn = disabled` pauses the respawn between deaths; the other modes resume or
//!   enable it. A respawn that switched itself off after a panic, or that an unsupported
//!   executable keeps off, stays off until the game restarts.
//! - The crash check's block is lifted by a settings change ([`lifts_crash_block`]).
//!
//! A file that cannot be read or is removed keeps the current settings.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[cfg(test)]
use crate::config::Mode;
use crate::config::{self, Config, LogLevel};
use crate::startup::{self, player_stable};
use crate::{logger, monitor};

const POLL: Duration = Duration::from_millis(250);
/// Polls a changed file must stay unchanged before it is read (an editor may write it in parts).
const SETTLE_POLLS: u32 = 4;
/// Polls a resume may wait for the pause to come to rest on the game thread.
const RESUME_POLLS: u32 = 40;

/// A change means "read the file again".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Stamp {
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

/// Debounce. Returns the stamp seen with its poll count, and whether to read the file now.
pub(crate) fn settle(
    applied: Option<Stamp>,
    seen: Option<(Stamp, u32)>,
    current: Option<Stamp>,
) -> (Option<(Stamp, u32)>, bool) {
    let Some(current) = current.filter(|&current| Some(current) != applied) else {
        return (None, false);
    };
    let polls = match seen {
        Some((stamp, polls)) if stamp == current => polls + 1,
        _ => 1,
    };
    (Some((current, polls)), polls >= SETTLE_POLLS)
}

/// The quick respawn as the watcher drives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Respawn {
    /// Not wanted, and never enabled this launch.
    Off,
    /// Waiting for a live player to settle before the first enable.
    Waiting,
    Armed,
    /// Pause requested; the game thread applies it between deaths.
    Pausing,
    Paused,
    /// Off until the game restarts. The crash check's block is not this state: it can be lifted.
    Stopped,
}

/// The player chose to run the quick respawn again: check switched off, or respawn turned on.
pub(crate) fn lifts_crash_block(old: &Config, new: &Config) -> bool {
    !new.disable_after_crash || (new.quick_respawn.is_on() && !old.quick_respawn.is_on())
}

/// Only an unsupported executable stops the respawn for good; the crash check keeps it `Off`,
/// held back by `crash_blocked`.
pub(crate) fn initial_state(supported: bool) -> Respawn {
    if supported {
        Respawn::Off
    } else {
        Respawn::Stopped
    }
}

/// What the watcher does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Nothing,
    StartWaiting,
    StopWaiting,
    ArmWhenSettled,
    Pause,
    /// The pause took effect.
    Paused,
    Resume,
    /// It went off without our pause: a panic in its hook. A failed revive or the stall watchdog
    /// leaves it armed.
    SwitchedOff,
}

pub(crate) fn step(state: Respawn, want: bool, armed: bool) -> Step {
    match (state, want) {
        (Respawn::Off, true) => Step::StartWaiting,
        (Respawn::Waiting, false) => Step::StopWaiting,
        (Respawn::Waiting, true) => Step::ArmWhenSettled,
        (Respawn::Armed, _) if !armed => Step::SwitchedOff,
        (Respawn::Armed, false) => Step::Pause,
        (Respawn::Pausing, true) => Step::Resume,
        (Respawn::Pausing, false) if !armed => Step::Paused,
        (Respawn::Paused, true) => Step::Resume,
        _ => Step::Nothing,
    }
}

/// Startup thread only.
pub(crate) struct Watcher {
    path: PathBuf,
    busy_path: PathBuf,
    window: u32,
    applied: Config,
    applied_stamp: Option<Stamp>,
    seen: Option<(Stamp, u32)>,
    /// Logged once until the file changes again.
    unreadable: bool,
    respawn: Respawn,
    /// The crash check keeps the respawn off until a settings change lifts it.
    crash_blocked: bool,
    /// Executable version check, made once at startup.
    supported: bool,
    candidate: Option<((usize, usize), Duration)>,
    start: Instant,
    resume_polls: u32,
    monitor_started: bool,
}

impl Watcher {
    pub(crate) fn new(
        path: PathBuf,
        applied_stamp: Option<Stamp>,
        busy_path: PathBuf,
        window: u32,
        config: Config,
        crashed: bool,
        supported: bool,
    ) -> Self {
        Self {
            applied_stamp,
            path,
            busy_path,
            window,
            respawn: initial_state(supported),
            applied: config,
            seen: None,
            unreadable: false,
            crash_blocked: crashed,
            supported,
            candidate: None,
            start: Instant::now(),
            resume_polls: 0,
            monitor_started: false,
        }
    }

    fn reload(&mut self) {
        let current = stamp(&self.path);
        if current.is_none() && self.applied_stamp.is_some() && !self.unreadable {
            self.unreadable = true;
            logger::line(
                LogLevel::Normal,
                "settings: quick_respawn.ini is gone; the current settings stay",
            );
        }
        let (seen, due) = settle(self.applied_stamp, self.seen, current);
        self.seen = seen;
        if !due {
            return;
        }
        self.seen = None;
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) => {
                // The applied stamp is kept, so the file is read again once it settles.
                if !self.unreadable {
                    self.unreadable = true;
                    logger::line(
                        LogLevel::Normal,
                        &format!(
                            "settings: could not read quick_respawn.ini ({error}); the current \
                             settings stay until it can be read"
                        ),
                    );
                }
                return;
            }
        };
        self.applied_stamp = current;
        self.unreadable = false;
        let (config, notes) = config::parse(&config::decode(&bytes));
        for note in &notes {
            logger::line(LogLevel::Normal, &format!("settings: {note}"));
        }
        if config == self.applied {
            return;
        }
        self.apply(config);
    }

    fn apply(&mut self, config: Config) {
        let old = std::mem::replace(&mut self.applied, config);
        let new = &self.applied;
        if new.log_level != old.log_level {
            logger::set_level(new.log_level);
        }
        logger::line(
            LogLevel::Normal,
            &format!("settings changed: {}", config::describe(new)),
        );
        if new.respawn != old.respawn {
            // Applied by the game thread between deaths.
            er_respawn::reconfigure(new.respawn);
        }
        startup::switch_loading(self.supported, old.loading, new.loading);
        let turned_on = new.quick_respawn.is_on() && !old.quick_respawn.is_on();
        if !self.supported {
            if turned_on {
                logger::line(
                    LogLevel::Error,
                    &format!("quick respawn not enabled: {}", startup::unsupported_note()),
                );
            }
        } else if self.crash_blocked && lifts_crash_block(&old, new) {
            self.crash_blocked = false;
            logger::line(
                LogLevel::Normal,
                if new.quick_respawn.is_on() {
                    "settings: quick respawn allowed again after last launch's crash; it is \
                     enabled once your character is in game"
                } else {
                    "settings: quick respawn allowed again after last launch's crash; set \
                     quick_respawn = boss_only or enabled to enable it"
                },
            );
        } else if new.disable_after_crash != old.disable_after_crash {
            logger::line(
                LogLevel::Normal,
                "settings: disable_after_crash is checked at the next launch",
            );
        }
        if turned_on && self.supported && self.respawn == Respawn::Stopped {
            logger::line(
                LogLevel::Normal,
                "quick respawn stays off until the game restarts (see the lines above)",
            );
        }
    }

    fn start_monitor(&mut self) {
        if self.monitor_started {
            return;
        }
        self.monitor_started = true;
        let busy_path = self.busy_path.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("quick-respawn-monitor".into())
            .spawn(move || {
                if std::panic::catch_unwind(|| {
                    monitor::run(&busy_path);
                })
                .is_err()
                {
                    let _ = std::panic::catch_unwind(|| {
                        if let Some(panic) = logger::take_panic() {
                            logger::line(LogLevel::Error, &panic);
                        }
                        logger::line(
                            LogLevel::Error,
                            "respawn monitor stopped after an internal error; respawns are no \
                             longer logged until the game restarts",
                        );
                    });
                }
            })
        {
            logger::line(
                LogLevel::Error,
                &format!("respawn monitor not started: {error}"),
            );
        }
    }

    fn drive_respawn(&mut self) {
        let want = self.applied.quick_respawn.is_on() && self.supported && !self.crash_blocked;
        let armed = er_respawn::snapshot().enabled;
        match step(self.respawn, want, armed) {
            Step::Nothing => {}
            Step::StartWaiting => {
                self.respawn = Respawn::Waiting;
                self.candidate = None;
                logger::line(
                    LogLevel::Normal,
                    "waiting for a stable in-game player before enabling quick respawn",
                );
            }
            Step::StopWaiting => self.respawn = Respawn::Off,
            Step::ArmWhenSettled => {
                if !player_stable(
                    &mut self.candidate,
                    er_respawn::startup_player(),
                    self.start.elapsed(),
                ) {
                    return;
                }
                match er_respawn::enable_on_thread(self.window) {
                    Ok(()) => {
                        self.respawn = Respawn::Armed;
                        logger::line(LogLevel::Normal, "enabled");
                        self.start_monitor();
                    }
                    Err(error) => {
                        self.respawn = Respawn::Stopped;
                        logger::line(
                            LogLevel::Error,
                            &format!("not enabled: {error}; deaths use the normal respawn"),
                        );
                    }
                }
            }
            Step::Pause => {
                let _ = er_respawn::set_active(false, self.window);
                self.respawn = Respawn::Pausing;
            }
            Step::Paused => {
                self.respawn = Respawn::Paused;
                self.resume_polls = 0;
                logger::line(
                    LogLevel::Normal,
                    "quick respawn paused (quick_respawn = disabled); deaths use the normal \
                     respawn",
                );
            }
            Step::Resume => match er_respawn::set_active(true, self.window) {
                Ok(()) => {
                    self.respawn = Respawn::Armed;
                    logger::line(LogLevel::Normal, "quick respawn resumed");
                }
                // The respawn needs a game frame after a pause: try again next poll.
                Err(_) if self.resume_polls < RESUME_POLLS && !er_respawn::snapshot().faulted => {
                    self.resume_polls += 1;
                    self.respawn = Respawn::Paused;
                }
                Err(error) => {
                    self.respawn = Respawn::Stopped;
                    logger::line(
                        LogLevel::Error,
                        &format!(
                            "quick respawn not resumed: {error}; it stays off until the game \
                             restarts"
                        ),
                    );
                }
            },
            Step::SwitchedOff => {
                self.respawn = Respawn::Stopped;
                logger::line(
                    LogLevel::Normal,
                    "quick respawn switched itself off; it stays off until the game restarts",
                );
            }
        }
    }
}

/// Runs on the startup thread until the game exits.
pub(crate) fn run(mut watcher: Watcher) -> ! {
    loop {
        watcher.reload();
        watcher.drive_respawn();
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(len: u64) -> Stamp {
        Stamp {
            len,
            modified: None,
        }
    }

    #[test]
    fn a_changed_file_is_read_once_it_has_settled() {
        let applied = Some(at(10));
        // Unchanged or gone: nothing to read.
        assert_eq!(settle(applied, None, Some(at(10))), (None, false));
        assert_eq!(settle(applied, None, None), (None, false));
        // Changed: read after SETTLE_POLLS polls of the same stamp.
        let mut seen = None;
        for poll in 1..SETTLE_POLLS {
            let (next, due) = settle(applied, seen, Some(at(20)));
            assert!(!due, "poll {poll}");
            seen = next;
        }
        assert!(settle(applied, seen, Some(at(20))).1);
        // Still being written: the count starts again.
        let (next, due) = settle(applied, seen, Some(at(30)));
        assert_eq!((next, due), (Some((at(30), 1)), false));
    }

    #[test]
    fn a_change_that_cannot_be_read_yet_is_read_once_it_can() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("qr-reload-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("quick_respawn.ini");
        std::fs::write(&path, "").unwrap();
        let mut watcher = Watcher::new(
            path.clone(),
            stamp(&path),
            dir.join("busy"),
            0,
            Config::default(),
            false,
            true,
        );
        let before = watcher.applied_stamp;
        // Same settings (comments only), so nothing is applied; only the stamp is followed.
        std::fs::write(&path, "; edited\n").unwrap();
        let changed = stamp(&path);
        assert_ne!(changed, before);
        // Held open without sharing, as an editor or a virus scan may.
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        for _ in 0..SETTLE_POLLS {
            watcher.reload();
        }
        assert_eq!(
            watcher.applied_stamp, before,
            "read failed: change not taken"
        );
        assert!(watcher.unreadable);
        drop(lock);
        for _ in 0..SETTLE_POLLS {
            watcher.reload();
        }
        assert_eq!(watcher.applied_stamp, changed, "read again once it settled");
        assert!(!watcher.unreadable);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_crash_check_block_is_lifted_by_switching_it_off_or_turning_the_respawn_on() {
        let on = Config::default();
        assert!(on.quick_respawn.is_on() && on.disable_after_crash);
        let off = Config {
            quick_respawn: Mode::Disabled,
            ..on.clone()
        };
        let every_death = Config {
            quick_respawn: Mode::Enabled,
            ..on.clone()
        };
        assert!(
            lifts_crash_block(&off, &every_death),
            "enabled from disabled"
        );
        assert!(
            !lifts_crash_block(&on, &every_death),
            "boss_only to enabled: already on"
        );
        let no_check = Config {
            disable_after_crash: false,
            ..on.clone()
        };
        assert!(lifts_crash_block(&on, &no_check), "check switched off");
        assert!(lifts_crash_block(&off, &on), "turned on again");
        assert!(!lifts_crash_block(&on, &on), "an unrelated edit");
        assert!(!lifts_crash_block(&on, &off), "turned off");
    }

    #[test]
    fn only_an_unsupported_executable_stops_the_respawn_at_launch() {
        assert_eq!(initial_state(false), Respawn::Stopped);
        assert_eq!(initial_state(true), Respawn::Off, "crash check: liftable");
        // Stopped never arms, whatever the settings later ask for.
        assert_eq!(step(Respawn::Stopped, true, false), Step::Nothing);
    }

    #[test]
    fn a_crash_blocked_respawn_is_enabled_once_the_settings_allow_it() {
        let dir = std::env::temp_dir().join(format!("qr-crash-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("quick_respawn.ini");
        std::fs::write(&path, "").unwrap();
        let stamp = stamp(&path);
        let mut watcher = Watcher::new(
            path,
            stamp,
            dir.join("busy"),
            0,
            Config::default(),
            true,
            true,
        );
        assert!(watcher.crash_blocked);
        assert_eq!(watcher.respawn, Respawn::Off);
        watcher.apply(Config {
            disable_after_crash: false,
            ..Config::default()
        });
        assert!(!watcher.crash_blocked, "lifted by the settings");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_respawn_follows_the_setting_and_never_restarts_after_switching_itself_off() {
        use Respawn::*;
        assert_eq!(step(Off, false, false), Step::Nothing);
        assert_eq!(step(Off, true, false), Step::StartWaiting);
        assert_eq!(step(Waiting, true, false), Step::ArmWhenSettled);
        assert_eq!(step(Waiting, false, false), Step::StopWaiting);
        assert_eq!(step(Armed, true, true), Step::Nothing);
        assert_eq!(step(Armed, false, true), Step::Pause);
        assert_eq!(step(Pausing, false, true), Step::Nothing, "not applied yet");
        assert_eq!(step(Pausing, false, false), Step::Paused);
        assert_eq!(step(Pausing, true, true), Step::Resume, "cancel the pause");
        assert_eq!(step(Paused, false, false), Step::Nothing);
        assert_eq!(step(Paused, true, false), Step::Resume);
        assert_eq!(step(Armed, true, false), Step::SwitchedOff);
        assert_eq!(step(Armed, false, false), Step::SwitchedOff);
        for want in [false, true] {
            for armed in [false, true] {
                assert_eq!(step(Stopped, want, armed), Step::Nothing);
            }
        }
    }
}
