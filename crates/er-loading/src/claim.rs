//! Process-wide coordination between DLLs that embed this crate.
//!
//! Every copy maps the same named section, `Local\er-loading-levers-<pid>`:
//! - an owner flag: only the first copy that starts the loading levers runs them;
//! - a respawn-cover flag: set while a quick respawn owns the black plate (no map load runs
//!   under it), so the levers leave that plate alone.
//!
//! [`connect`] opens it on our own threads; after that every access is one atomic, safe on a
//! game thread. The mapping is never closed.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{GetLastError, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MapViewOfFile, PAGE_READWRITE,
};
use windows::core::PCWSTR;

/// Layout tag; any other non-zero tag is an incompatible copy's.
const MAGIC: u32 = 0x4c44_4c31; // "1LDL"

/// A fresh section is zero-filled by the system.
#[repr(C)]
pub(crate) struct Shared {
    magic: AtomicU32,
    owner: AtomicU32,
    respawn_cover: AtomicU32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    Compatible,
    /// Tagged by an incompatible copy: do not interpret it.
    Foreign,
}

impl Shared {
    /// Tags a fresh section, or checks the tag of an existing one.
    pub(crate) fn adopt(&self) -> Layout {
        match self
            .magic
            .compare_exchange(0, MAGIC, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => Layout::Compatible,
            Err(MAGIC) => Layout::Compatible,
            Err(_) => Layout::Foreign,
        }
    }

    /// False when another copy already owns the loading levers.
    pub(crate) fn try_own(&self) -> bool {
        self.owner
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(crate) fn set_respawn_cover(&self, on: bool) {
        self.respawn_cover.store(u32::from(on), Ordering::Release);
    }

    /// Whether a quick respawn owns the black plate.
    pub(crate) fn respawn_cover(&self) -> bool {
        self.respawn_cover.load(Ordering::Acquire) != 0
    }
}

static SHARED: OnceLock<Option<&'static Shared>> = OnceLock::new();

/// Creates or opens the section named `name`.
fn map(name: &str) -> Result<&'static Shared, String> {
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let size = u32::try_from(size_of::<Shared>()).map_err(|_| "claim: section size")?;
    // SAFETY: an unnamed-file (pagefile) section; `wide` is a NUL-terminated local buffer.
    let section = unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            None,
            PAGE_READWRITE,
            0,
            size,
            PCWSTR(wide.as_ptr()),
        )
    }
    .map_err(|e| format!("claim: section {name}: {e}"))?;
    // SAFETY: `section` is the valid handle just returned; the view covers the whole section.
    let view = unsafe { MapViewOfFile(section, FILE_MAP_ALL_ACCESS, 0, 0, size_of::<Shared>()) };
    if view.Value.is_null() {
        // SAFETY: reads this thread's last error; no arguments.
        return Err(format!("claim: view of {name}: {:?}", unsafe {
            GetLastError()
        }));
    }
    // SAFETY: the view is page-aligned, at least `size_of::<Shared>()` bytes, zero-filled when
    // new, and never unmapped; `Shared` is only atomics, valid for any bit pattern.
    Ok(unsafe { &*view.Value.cast::<Shared>() })
}

/// Opens the section once. Our own threads only (kernel calls). False when it cannot be mapped
/// or has an incompatible layout; the levers then run uncoordinated.
pub(crate) fn connect() -> bool {
    SHARED
        .get_or_init(|| {
            let name = format!("Local\\er-loading-levers-{}", std::process::id());
            match map(&name) {
                Ok(shared) if shared.adopt() == Layout::Compatible => Some(shared),
                Ok(_) => {
                    er_patch::log::note(
                        "loading: shared section has an unknown layout; not shared",
                    );
                    None
                }
                Err(error) => {
                    er_patch::log::note(&format!("loading: {error}; not shared"));
                    None
                }
            }
        })
        .is_some()
}

/// The section if [`connect`] has opened it. Lock-free; safe on a game thread.
pub(crate) fn shared() -> Option<&'static Shared> {
    SHARED.get().copied().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_section(tag: &str) -> &'static Shared {
        map(&format!(
            "Local\\er-loading-test-{tag}-{}",
            std::process::id()
        ))
        .unwrap()
    }

    #[test]
    fn two_copies_share_one_owner_and_one_cover_flag() {
        let first = test_section("owner");
        let second = test_section("owner");
        assert!(!std::ptr::eq(first, second), "two separate views");
        assert_eq!(first.adopt(), Layout::Compatible);
        assert_eq!(second.adopt(), Layout::Compatible);
        assert!(first.try_own());
        assert!(!second.try_own(), "the second copy must yield");
        assert!(!first.try_own(), "ownership is taken once");
        assert!(!second.respawn_cover());
        first.set_respawn_cover(true);
        assert!(second.respawn_cover());
        first.set_respawn_cover(false);
        assert!(!second.respawn_cover());
    }

    #[test]
    fn a_section_of_another_layout_is_not_used() {
        let section = test_section("foreign");
        section.magic.store(0x1234, Ordering::Relaxed);
        assert_eq!(section.adopt(), Layout::Foreign);
    }
}
