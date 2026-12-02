//! Quick Respawn: an offline Elden Ring mod DLL.
//!
//! - Deaths respawn without a loading screen when the destination is already loaded
//!   (`er-respawn`); other deaths use the game's own respawn.
//! - Loading screens are shorter (`er-loading`).
//!
//! `DllMain` only starts a worker thread ([`startup`]). Settings come from `quick_respawn.ini`
//! next to the DLL ([`config`]).

mod config;
mod live;
mod logger;
mod monitor;
mod startup;
mod window;

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, HMODULE};
use windows::Win32::System::Threading::{CreateThread, THREAD_CREATION_FLAGS};
use windows::core::BOOL;

use config::LogLevel;

/// `DllMain` reasons.
const DLL_PROCESS_ATTACH: u32 = 1;
const DLL_PROCESS_DETACH: u32 = 0;

/// # Safety
/// Windows calls this worker with the DLL handle supplied by `DllMain`.
unsafe extern "system" fn startup_thread(parameter: *mut c_void) -> u32 {
    let module = HMODULE(parameter);
    if std::panic::catch_unwind(|| startup::run(module)).is_err() {
        // The game keeps running; only our worker stops.
        let _ = std::panic::catch_unwind(|| {
            if let Some(panic) = logger::take_panic() {
                logger::line(LogLevel::Error, &panic);
            }
            logger::line(
                LogLevel::Error,
                "startup worker stopped after an internal error; settings changes are no longer \
                 read until the game restarts",
            );
        });
    }
    0
}

/// Starts installation outside the loader lock.
///
/// # Safety
/// Called only by the Windows loader with this DLL's module handle.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllMain(module: HMODULE, reason: u32, reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_DETACH && !reserved.is_null() {
        // Normal process exit; a crash never reaches this.
        monitor::remove_marker_at_exit();
    }
    if reason == DLL_PROCESS_ATTACH {
        // SAFETY: no wait under the loader lock. The thread starts after DLL initialization and
        // receives this DLL's opaque handle.
        unsafe {
            if let Ok(thread) = CreateThread(
                None,
                0,
                Some(startup_thread),
                Some(module.0.cast_const()),
                THREAD_CREATION_FLAGS(0),
                None,
            ) {
                let _ = CloseHandle(thread);
            }
        }
    }
    BOOL(1)
}
