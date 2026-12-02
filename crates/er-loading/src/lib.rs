//! Shorter Elden Ring loading screens: changes that apply only while the screen is fully black.
//!
//! Three independent switches, driven by one polling thread (never a game thread):
//! - `fast_loading`: lift the 60 fps cap (more loading work per second);
//! - `parallel_loading_setup`: set up map geometry in one frame instead of ~70;
//! - `fast_weather_transitions`: finish weather fades instead of waiting up to 15 s.
//!
//! A loading screen is the fade plate fully black and not owned by a quick respawn
//! ([`publish_respawn_cover`]); only `fast_loading` also applies under a quick respawn's plate.
//! A value is changed only when it holds the stock value at load start, and restored only while
//! it still holds what was written, so other mods' changes are left alone.
//!
//! If several DLLs in one process embed this crate, the first to enable a lever owns all of
//! them and the others get an error from `enable_*`.
//!
//! All addresses are for Elden Ring 2.7.2.0. The caller checks the executable version before
//! `preflight_*` / `enable_*`.

mod claim;
mod decide;
mod poll;
mod value;
mod weather;

use er_patch::mem;
use value::ValueLever;

/// `mov dword [rbx+0x10], 5` sets the frame-rate mode; its immediate (byte 3) is the mode:
/// 5 = 60 fps lock, 6 = uncapped.
const FPS_ENTRY_RVA: usize = 0xe8602a;
const FPS_ENTRY: [u8; 7] = [0xc7, 0x43, 0x10, 5, 0, 0, 0];
const FPS_RVA: usize = FPS_ENTRY_RVA + 3;
const FPS_LOCKED: u8 = 5;
const FPS_UNLOCKED: u8 = 6;
/// Map-geometry setup batch per frame.
const GEOM_RVA: usize = 0x3b3_b470;
const GEOM_STOCK: u32 = 0x80;
const GEOM_FAST: u32 = 0x1_0000;

static FAST_LOADING: ValueLever<u8> =
    ValueLever::code_u8("fast_loading", FPS_RVA, FPS_LOCKED, FPS_UNLOCKED);
static PARALLEL_SETUP: ValueLever<u32> =
    ValueLever::data_u32("parallel_loading_setup", GEOM_RVA, GEOM_STOCK, GEOM_FAST);
#[cfg(feature = "devtools")]
pub use self::devtools::*;

/// Whether a global frame-rate unlock owns the FPS byte. Only `devtools` can register one.
#[cfg(not(feature = "devtools"))]
fn fps_unlocked() -> bool {
    false
}

#[cfg(feature = "devtools")]
use self::devtools::fps_unlocked;

/// Extra tooling (feature `devtools`) that release builds leave out: status lines, patched
/// ranges and a frame-rate unlock query.
#[cfg(feature = "devtools")]
mod devtools {
    use std::sync::OnceLock;

    use super::{FAST_LOADING, FPS_ENTRY, FPS_ENTRY_RVA, GEOM_RVA, PARALLEL_SETUP, weather};

    static FPS_UNLOCK_QUERY: OnceLock<fn() -> bool> = OnceLock::new();

    /// Registers a query for "a global frame-rate unlock owns the FPS byte" (first call wins).
    /// While it returns true, `fast_loading` neither writes nor checks that byte.
    pub fn set_fps_unlock_query(query: fn() -> bool) {
        let _ = FPS_UNLOCK_QUERY.set(query);
    }

    pub(super) fn fps_unlocked() -> bool {
        FPS_UNLOCK_QUERY.get().is_some_and(|query| query())
    }

    /// `fast_loading` state.
    pub fn status_fps() -> String {
        FAST_LOADING.status()
    }

    /// `parallel_loading_setup` state.
    pub fn status_geom() -> String {
        PARALLEL_SETUP.status()
    }

    /// `fast_weather_transitions` state.
    pub fn status_weather() -> String {
        weather::status()
    }

    /// Patched executable ranges `(rva, len)` of `fast_loading`.
    pub fn sites_fps() -> Vec<(usize, usize)> {
        vec![(FPS_ENTRY_RVA, FPS_ENTRY.len())]
    }

    /// Patched executable ranges of `parallel_loading_setup`.
    pub fn sites_geom() -> Vec<(usize, usize)> {
        vec![(GEOM_RVA, 4)]
    }

    /// Empty: `fast_weather_transitions` writes heap objects, not the executable.
    pub fn sites_weather() -> Vec<(usize, usize)> {
        Vec::new()
    }
}

/// Opens the process-wide coordination section. Call once from your own startup thread, even if
/// no lever is enabled: [`publish_respawn_cover`] is a no-op until then.
pub fn connect() {
    claim::connect();
}

/// Records whether a quick respawn owns the black plate and wakes the polling thread.
/// Lock-free and allocation-free: may be called from a game thread.
pub fn publish_respawn_cover(owned: bool) {
    if let Some(shared) = claim::shared() {
        shared.set_respawn_cover(owned);
    }
    poll::wake();
}

/// Checks the frame-rate mode instruction without writing.
pub fn preflight_fps() -> Result<(), String> {
    if fps_unlocked() {
        return Ok(());
    }
    let mut bytes = [0u8; FPS_ENTRY.len()];
    if !mem::read_bytes(mem::exe_base() + FPS_ENTRY_RVA, &mut bytes) || bytes != FPS_ENTRY {
        return Err(
            "the loading frame-rate setting is already changed (another mod may unlock the \
             frame rate); left alone"
                .into(),
        );
    }
    Ok(())
}

/// Checks the geometry batch value without writing.
pub fn preflight_geom() -> Result<(), String> {
    if PARALLEL_SETUP.current() != Some(GEOM_STOCK) {
        return Err("loading geometry batch differs from Elden Ring 2.7.2.0".into());
    }
    Ok(())
}

/// Checks the world-geometry manager used by weather transitions.
pub fn preflight_weather() -> Result<(), String> {
    weather::preflight()
}

/// Turns `fast_loading` on, starting the polling thread if needed.
pub fn enable_fps() -> Result<(), String> {
    poll::start()?;
    FAST_LOADING.enable();
    Ok(())
}

/// Turns `fast_loading` off; the polling thread restores the byte if it is ours.
pub fn disable_fps() -> Result<(), String> {
    FAST_LOADING.disable()
}

/// Turns `parallel_loading_setup` on.
pub fn enable_geom() -> Result<(), String> {
    poll::start()?;
    PARALLEL_SETUP.enable();
    Ok(())
}

/// Turns `parallel_loading_setup` off; the polling thread restores the value if it is ours.
pub fn disable_geom() -> Result<(), String> {
    PARALLEL_SETUP.disable()
}

/// Turns `fast_weather_transitions` on.
pub fn enable_weather() -> Result<(), String> {
    poll::start()?;
    weather::enable();
    Ok(())
}

/// Turns `fast_weather_transitions` off; the polling thread clears the flags it set.
pub fn disable_weather() -> Result<(), String> {
    weather::disable()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fps_byte_is_the_immediate_of_the_checked_instruction() {
        assert_eq!(FPS_ENTRY[FPS_RVA - FPS_ENTRY_RVA], FPS_LOCKED);
    }

    #[cfg(feature = "devtools")]
    #[test]
    fn without_a_registered_query_no_global_unlock_is_assumed() {
        assert!(!fps_unlocked());
    }
}
