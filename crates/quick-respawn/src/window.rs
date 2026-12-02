//! Finding the game window's thread (the game's main thread) and this DLL's own folder.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, RECT};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleFileNameW,
    GetModuleHandleExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClientRect, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::{BOOL, PCWSTR};

const WINDOW_TIMEOUT: Duration = Duration::from_secs(120);
const WINDOW_POLL: Duration = Duration::from_millis(250);
/// Smaller visible windows of the process are helpers, not the game.
const MIN_WIDTH: i64 = 320;
const MIN_HEIGHT: i64 = 240;

/// The largest visible window of this process seen so far.
#[derive(Debug, Default, PartialEq, Eq)]
struct WindowSearch {
    pid: u32,
    tid: u32,
    area: i64,
}

impl WindowSearch {
    fn consider(&mut self, tid: u32, width: i64, height: i64) {
        if tid != 0 && width >= MIN_WIDTH && height >= MIN_HEIGHT {
            let area = width.saturating_mul(height);
            if area > self.area {
                self.tid = tid;
                self.area = area;
            }
        }
    }
}

/// # Safety
/// Called by `EnumWindows` with the `WindowSearch` the caller passed in `context`.
unsafe extern "system" fn consider_window(window: HWND, context: LPARAM) -> BOOL {
    // SAFETY: this callback runs during the EnumWindows call that owns the search.
    let search = unsafe { &mut *(context.0 as *mut WindowSearch) };
    let mut pid = 0;
    let mut rect = RECT::default();
    // SAFETY: EnumWindows supplies the handle and the output buffers are local.
    unsafe {
        let tid = GetWindowThreadProcessId(window, Some(&mut pid));
        if pid == search.pid
            && IsWindowVisible(window).as_bool()
            && GetClientRect(window, &mut rect).is_ok()
        {
            let width = i64::from(rect.right) - i64::from(rect.left);
            let height = i64::from(rect.bottom) - i64::from(rect.top);
            search.consider(tid, width, height);
        }
    }
    BOOL(1)
}

/// Thread of this process's largest visible window.
fn window_thread() -> Option<u32> {
    let mut search = WindowSearch {
        pid: std::process::id(),
        ..WindowSearch::default()
    };
    // SAFETY: enumeration is synchronous and `search` remains live throughout.
    unsafe {
        let _ = EnumWindows(
            Some(consider_window),
            LPARAM((&mut search as *mut WindowSearch) as isize),
        );
    }
    (search.tid != 0).then_some(search.tid)
}

/// Returns the game window's thread.
pub(crate) fn wait_for_game_window() -> Result<u32, String> {
    let deadline = Instant::now() + WINDOW_TIMEOUT;
    loop {
        if let Some(tid) = window_thread() {
            return Ok(tid);
        }
        if Instant::now() >= deadline {
            return Err("no game window before startup timeout".into());
        }
        std::thread::sleep(WINDOW_POLL);
    }
}

/// Folder of this DLL, kept as Windows gives it (unpaired surrogates included).
pub(crate) fn module_dir(module: HMODULE) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut path = [0u16; 4096];
    // SAFETY: this is our module handle and `path` is a writable local buffer.
    let len = unsafe { GetModuleFileNameW(Some(module), &mut path) } as usize;
    let name = path.get(..len).filter(|_| len != 0 && len < path.len())?;
    PathBuf::from(std::ffi::OsString::from_wide(name))
        .parent()
        .map(Path::to_path_buf)
}

/// Keeps this DLL loaded until the process exits: the hooks and threads run its code.
pub(crate) fn pin(module: HMODULE) -> Result<(), String> {
    let mut pinned = HMODULE::default();
    // SAFETY: the module handle's address identifies the currently loaded DLL.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            PCWSTR(module.0.cast()),
            &mut pinned,
        )
    }
    .map_err(|error| format!("could not pin DLL: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_visible_window_wins_and_helpers_are_skipped() {
        let mut search = WindowSearch::default();
        search.consider(7, 200, 100);
        assert_eq!(search.tid, 0, "helper window");
        search.consider(0, 1920, 1080);
        assert_eq!(search.tid, 0, "no thread");
        search.consider(3, 800, 600);
        search.consider(5, 2560, 1440);
        search.consider(9, 1280, 720);
        assert_eq!((search.tid, search.area), (5, 2560 * 1440));
    }
}
