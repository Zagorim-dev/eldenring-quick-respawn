//! Executable memory the patches jump through: relay pages and trampolines.
//!
//! Written while read-write, then switched to read-execute. Never freed: a game thread may still
//! be inside one after a patch is turned off.

use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_PROTECTION_FLAGS, PAGE_READWRITE,
    VirtualAlloc, VirtualProtect,
};
use windows::Win32::System::Threading::GetCurrentProcess;

#[cfg(feature = "devtools")]
pub use self::devtools::is_ours;

/// Extra tooling (feature `devtools`) that release builds leave out: a registry of the pages
/// made here.
#[cfg(feature = "devtools")]
mod devtools {
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Pages beyond this are not recorded.
    const MAX_PAGES: usize = 128;
    static PAGES: [AtomicUsize; MAX_PAGES] = [const { AtomicUsize::new(0) }; MAX_PAGES];
    static PAGE_COUNT: AtomicUsize = AtomicUsize::new(0);

    pub(super) fn record(p: usize) {
        let i = PAGE_COUNT.fetch_add(1, Ordering::Relaxed);
        if let Some(slot) = PAGES.get(i) {
            slot.store(p >> 12, Ordering::Relaxed);
        }
    }

    /// Whether `addr` lies in a relay page or trampoline made here. Lock-free and
    /// allocation-free: callable from an exception handler.
    pub fn is_ours(addr: usize) -> bool {
        let n = PAGE_COUNT.load(Ordering::Relaxed).min(MAX_PAGES);
        PAGES[..n]
            .iter()
            .any(|p| p.load(Ordering::Relaxed) == addr >> 12)
    }
}

/// Copies `code` to `p`, then makes the allocation RX.
///
/// # Safety
/// `p` is a committed read-write allocation of at least `size` bytes and `code.len() <= size`.
unsafe fn seal(p: *mut core::ffi::c_void, size: usize, code: &[u8]) -> bool {
    // SAFETY: per the contract, `p` holds `size >= code.len()` writable bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), p as *mut u8, code.len());
        let mut old = PAGE_PROTECTION_FLAGS(0);
        if VirtualProtect(p, size, PAGE_EXECUTE_READ, &mut old).is_err() {
            return false;
        }
        let _ = FlushInstructionCache(GetCurrentProcess(), Some(p), code.len());
    }
    #[cfg(feature = "devtools")]
    devtools::record(p as usize);
    true
}

/// Allocates `mov rax, target; jmp rax` within rel32 reach (below) of `near`.
pub fn relay_near(near: usize, target: usize) -> Option<usize> {
    let base = near & !0xffff;
    for i in 1..0x7000usize {
        let want = base.checked_sub(i * 0x10000)?;
        // SAFETY: a fresh allocation at a free address (a taken address just fails).
        let p = unsafe {
            VirtualAlloc(
                Some(want as *const _),
                0x1000,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        if p.is_null() {
            continue;
        }
        let mut code = [0x48u8, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xe0];
        code[2..10].copy_from_slice(&target.to_le_bytes());
        // SAFETY: `p` is the RW page just allocated, 0x1000 bytes.
        return unsafe { seal(p, 0x1000, &code) }.then_some(p as usize);
    }
    None
}

/// Copies `prologue` to an executable trampoline that jumps back to `at + prologue.len()`.
pub fn trampoline(at: usize, prologue: &[u8]) -> Option<usize> {
    let mut code = prologue.to_vec();
    code.extend_from_slice(&[0xff, 0x25, 0, 0, 0, 0]); // jmp [rip+0]
    code.extend_from_slice(&(at + prologue.len()).to_le_bytes());
    // SAFETY: fresh allocation of 0x40 bytes, written while RW, then switched to RX.
    unsafe {
        let p = VirtualAlloc(None, 0x40, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if p.is_null() {
            return None;
        }
        seal(p, 0x40, &code).then_some(p as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trampoline_ends_with_the_jump_back() {
        let t = trampoline(0x1000, &[0x90, 0x90, 0x90, 0x90, 0x90]).unwrap();
        let mut code = [0u8; 19];
        assert!(crate::mem::read_bytes(t, &mut code));
        assert_eq!(&code[..5], &[0x90; 5]);
        assert_eq!(&code[5..11], &[0xff, 0x25, 0, 0, 0, 0]);
        assert_eq!(&code[11..], &0x1005usize.to_le_bytes());
    }

    #[cfg(feature = "devtools")]
    #[test]
    fn made_pages_are_recognised() {
        let t = trampoline(0x1000, &[0x90; 5]).unwrap();
        assert!(is_ours(t));
        assert!(is_ours(t + 0x10));
        assert!(!is_ours(0x1000));
    }

    #[test]
    fn relay_loads_the_target_into_rax() {
        let near = crate::mem::exe_base();
        let r = relay_near(near, 0xdead_beef).unwrap();
        assert!(r < near && near - r < 0x8000_0000);
        let mut code = [0u8; 12];
        assert!(crate::mem::read_bytes(r, &mut code));
        assert_eq!(&code[..2], &[0x48, 0xb8]);
        assert_eq!(&code[2..10], &0xdead_beefusize.to_le_bytes());
        assert_eq!(&code[10..], &[0xff, 0xe0]);
    }
}
