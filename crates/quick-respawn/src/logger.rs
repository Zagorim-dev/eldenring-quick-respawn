//! `quick_respawn.log` next to the DLL. Written only from our own threads, never a game thread;
//! one append per line, capped at [`MAX_LINES`].

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering::Relaxed};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::LogLevel;

/// Per session: a stuck loop must not fill the disk.
const MAX_LINES: u32 = 10_000;

struct Logger {
    path: PathBuf,
    /// A [`LogLevel`] code.
    level: AtomicU8,
    lines: AtomicU32,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// First call wins.
pub(crate) fn init(path: PathBuf, level: LogLevel) {
    if level > LogLevel::Off {
        let _ = std::fs::File::create(&path);
    }
    let _ = LOGGER.set(Logger {
        path,
        level: AtomicU8::new(level.code()),
        lines: AtomicU32::new(0),
    });
}

pub(crate) fn set_level(level: LogLevel) {
    if let Some(logger) = LOGGER.get() {
        logger.level.store(level.code(), Relaxed);
    }
}

/// `HH:MM:SS` UTC for a Unix time.
fn utc_clock(unix_seconds: u64) -> String {
    let day = unix_seconds % 86_400;
    format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}

fn tag(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Error => "ERROR",
        LogLevel::Verbose => "detail",
        LogLevel::Off | LogLevel::Normal => "info",
    }
}

/// `index`: 0-based line number in the session.
fn accepts(configured: LogLevel, level: LogLevel, index: u32) -> bool {
    level <= configured && index < MAX_LINES
}

/// Appends one line (dropped before [`init`], above the configured level, or past the cap).
pub(crate) fn line(level: LogLevel, message: &str) {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    let configured = LogLevel::from_code(logger.level.load(Relaxed));
    if level > configured || !accepts(configured, level, logger.lines.fetch_add(1, Relaxed)) {
        return;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    // One write per line: `writeln!` writes in pieces that another thread's line could split.
    let text = format!("{}Z [{}] {message}\n", utc_clock(now), tag(level));
    // `create`: the log may have been off at launch.
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&logger.path)
    {
        let _ = file.write_all(text.as_bytes());
    }
}

/// The last panic, kept for a thread that may log ([`take_panic`]).
static PANIC: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Keeps the message, location and thread of every panic in this DLL, then runs the previous
/// hook. The panic may be on a game thread, which never writes files: the text is only stored
/// (`try_lock`, never waits) and one of our threads writes it.
pub(crate) fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map_or_else(String::new, |at| format!(" at {}:{}", at.file(), at.line()));
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .map(|text| (*text).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        let thread = std::thread::current();
        let text = format!(
            "panic{location} on thread {} ({:?}): {message}",
            thread.name().unwrap_or("unnamed"),
            thread.id(),
        );
        if let Ok(mut slot) = PANIC.try_lock() {
            *slot = Some(text);
        }
        previous(info);
    }));
}

/// Our own threads only.
pub(crate) fn take_panic() -> Option<String> {
    PANIC.lock().ok()?.take()
}

/// Lines from the libraries. Notes about the cover are rare and players need them; the rest is
/// detail.
pub(crate) fn library_note(message: &str) {
    let level = if is_cover_note(message) {
        LogLevel::Normal
    } else {
        LogLevel::Verbose
    };
    line(level, message);
}

fn is_cover_note(message: &str) -> bool {
    message.starts_with("cover:") || message.contains("cover unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_formats_utc_time_of_day() {
        assert_eq!(utc_clock(0), "00:00:00");
        assert_eq!(utc_clock(86_400 + 3_723), "01:02:03");
        assert_eq!(utc_clock(86_399), "23:59:59");
    }

    #[test]
    fn levels_filter_and_the_cap_ends_the_log() {
        assert!(accepts(LogLevel::Normal, LogLevel::Error, 0));
        assert!(accepts(LogLevel::Normal, LogLevel::Normal, 0));
        assert!(!accepts(LogLevel::Normal, LogLevel::Verbose, 0));
        assert!(!accepts(LogLevel::Off, LogLevel::Error, 0));
        assert!(accepts(LogLevel::Verbose, LogLevel::Verbose, MAX_LINES - 1));
        assert!(!accepts(LogLevel::Verbose, LogLevel::Error, MAX_LINES));
    }

    #[test]
    fn tags_name_the_level() {
        assert_eq!(tag(LogLevel::Error), "ERROR");
        assert_eq!(tag(LogLevel::Normal), "info");
        assert_eq!(tag(LogLevel::Verbose), "detail");
    }

    #[test]
    fn cover_notes_reach_the_normal_log() {
        assert!(is_cover_note("cover: ready for 2560x1440 format 24"));
        assert!(is_cover_note(
            "quick respawn: cover unavailable (x); using the black fade"
        ));
        assert!(!is_cover_note(
            "quick respawn: installed death update hook at exe+0xafbeb0"
        ));
    }
}
