//! Minimal inline hook and single-store code patches.
//!
//! Only 8-byte aligned functions with known entry bytes are accepted. The entry becomes a
//! `jmp rel32` to a relay page (`mov rax, target; jmp rax`) in one aligned 8-byte store, so a
//! thread entering the function sees the old or the new bytes, never a mix. The first `steal`
//! bytes (5..=8, whole position-independent instructions) go to a trampoline that jumps back
//! after them; the hook calls it as "the original".

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{exec, mem};

#[cfg(feature = "devtools")]
pub use self::devtools::*;

const ENTRY_LEN: usize = 8;

/// `jmp rel32` followed by the unchanged tail of the original entry.
pub fn patched_entry(orig: [u8; ENTRY_LEN], rel: i32) -> [u8; ENTRY_LEN] {
    let mut out = orig;
    out[0] = 0xe9;
    out[1..5].copy_from_slice(&rel.to_le_bytes());
    out
}

/// Checks alignment and the 8 entry bytes at `exe_base + rva`; writes nothing.
pub fn check_entry(rva: usize, expect: [u8; ENTRY_LEN]) -> Result<(), String> {
    check_entry_at(mem::exe_base() + rva, expect)
}

/// `check_entry` for an absolute address (a function in a system DLL).
pub fn check_entry_at(at: usize, expect: [u8; ENTRY_LEN]) -> Result<(), String> {
    if !at.is_multiple_of(ENTRY_LEN) {
        return Err(format!("detour: {at:#x} is not 8-byte aligned"));
    }
    let mut cur = [0u8; ENTRY_LEN];
    if !mem::read_bytes(at, &mut cur) {
        return Err(format!("detour: cannot read {at:#x}"));
    }
    if cur != expect {
        return Err(format!(
            "detour: {at:#x} starts {cur:02x?}, expected {expect:02x?} (other build, or already hooked)"
        ));
    }
    Ok(())
}

/// Hooks the function at `exe_base + rva` if its entry is `expect`; `steal` of those bytes are
/// relocated. The trampoline goes into `orig` before the entry is patched (a game thread can
/// enter the hook the moment the jump is written) and is also returned.
pub fn install(
    rva: usize,
    expect: [u8; ENTRY_LEN],
    steal: usize,
    target: usize,
    orig: &AtomicUsize,
) -> Result<usize, String> {
    install_at(mem::exe_base() + rva, expect, steal, target, orig)
}

/// `install` for an absolute address (a function in a system DLL, e.g. `ntdll!LdrLoadDll`).
pub fn install_at(
    at: usize,
    expect: [u8; ENTRY_LEN],
    steal: usize,
    target: usize,
    orig: &AtomicUsize,
) -> Result<usize, String> {
    if !(5..=ENTRY_LEN).contains(&steal) {
        return Err(format!("detour: steal {steal} outside 5..=8"));
    }
    check_entry_at(at, expect)?;
    let tramp = exec::trampoline(at, &expect[..steal]).ok_or("detour: no trampoline memory")?;
    let relay = exec::relay_near(at, target).ok_or("detour: no relay page within rel32 reach")?;
    let rel = i32::try_from(relay as i128 - (at as i128 + 5))
        .map_err(|_| "detour: relay out of reach")?;
    let new = u64::from_le_bytes(patched_entry(expect, rel));
    // Release: visible to any thread that sees the new entry bytes.
    orig.store(tramp, Ordering::Release);
    if !store_entry(at, new) {
        orig.store(0, Ordering::Relaxed); // callers test `orig != 0` for "installed"
        return Err(format!("detour: cannot write {at:#x}"));
    }
    Ok(tramp)
}

/// Replaces the 8 aligned bytes at `exe_base + rva` with `new` if they are `expect`, in one store.
pub fn swap_entry(rva: usize, expect: [u8; ENTRY_LEN], new: [u8; ENTRY_LEN]) -> Result<(), String> {
    let at = mem::exe_base() + rva;
    if !at.is_multiple_of(ENTRY_LEN) {
        return Err(format!("patch: {at:#x} is not 8-byte aligned"));
    }
    let mut cur = [0u8; ENTRY_LEN];
    if !mem::read_bytes(at, &mut cur) {
        return Err(format!("patch: cannot read {at:#x}"));
    }
    if cur != expect {
        return Err(format!(
            "patch: exe+{rva:#x} holds {cur:02x?}, expected {expect:02x?}"
        ));
    }
    if !store_entry(at, u64::from_le_bytes(new)) {
        return Err(format!("patch: cannot write {at:#x}"));
    }
    Ok(())
}

/// `word` with byte `off` replaced by `b`; None when `off` is outside the word.
pub fn with_byte(mut word: [u8; 8], off: usize, b: u8) -> Option<[u8; 8]> {
    *word.get_mut(off)? = b;
    Some(word)
}

/// The aligned word holding byte `rva`, and the byte's offset in it.
fn split_byte(rva: usize) -> (usize, usize) {
    (rva & !7, rva & 7)
}

/// Replaces the byte at `exe_base + rva` if it is `expect`, by storing the aligned word around it.
pub fn swap_byte(rva: usize, expect: u8, new: u8) -> Result<(), String> {
    let (word_rva, off) = split_byte(rva);
    let mut cur = [0u8; ENTRY_LEN];
    if !mem::read_bytes(mem::exe_base() + word_rva, &mut cur) {
        return Err(format!("patch: cannot read exe+{word_rva:#x}"));
    }
    let held = cur.get(off).copied().unwrap_or_default();
    if held != expect {
        return Err(format!(
            "patch: exe+{rva:#x} holds {held:#04x}, expected {expect:#04x}"
        ));
    }
    let new_word = with_byte(cur, off, new).ok_or("patch: byte offset outside its word")?;
    swap_entry(word_rva, cur, new_word)
}

/// One aligned 8-byte store into code; page protection is restored after.
fn store_entry(at: usize, value: u64) -> bool {
    use std::sync::atomic::AtomicU64;
    use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows::Win32::System::Memory::{
        PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, VirtualProtect,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut old = PAGE_PROTECTION_FLAGS(0);
    // SAFETY: `at` is 8-byte aligned game code that was just read and matched; an aligned 8-byte
    // store is atomic on x86-64, so other threads see the old or the new entry bytes.
    unsafe {
        if VirtualProtect(at as *const _, ENTRY_LEN, PAGE_EXECUTE_READWRITE, &mut old).is_err() {
            return false;
        }
        (*(at as *const AtomicU64)).store(value, Ordering::SeqCst);
        let _ = VirtualProtect(at as *const _, ENTRY_LEN, old, &mut old);
        let _ = FlushInstructionCache(GetCurrentProcess(), Some(at as *const _), ENTRY_LEN);
    }
    true
}

/// Extra tooling (feature `devtools`) that release builds leave out: hooks over another hook's
/// jump, unhooking and `call` retargeting.
#[cfg(feature = "devtools")]
mod devtools {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{ENTRY_LEN, patched_entry, store_entry, swap_entry};
    use crate::{exec, mem};

    /// Destination of the `jmp rel32` that starts the 8 bytes `entry` at `at`, if it is one.
    pub fn jump_target(at: usize, entry: [u8; ENTRY_LEN]) -> Option<usize> {
        (entry[0] == 0xe9).then(|| {
            let rel = i32::from_le_bytes([entry[1], entry[2], entry[3], entry[4]]);
            (at as i128 + 5 + rel as i128) as usize
        })
    }

    /// Hooks a function whose entry is already another hook's `jmp rel32`. `orig` gets a
    /// trampoline to that jump's destination, so the other hook still runs after ours. Its owner
    /// may rewrite the entry later and drop ours.
    pub fn install_over_jump_at(
        at: usize,
        target: usize,
        orig: &AtomicUsize,
    ) -> Result<usize, String> {
        if !at.is_multiple_of(ENTRY_LEN) {
            return Err(format!("detour: {at:#x} is not 8-byte aligned"));
        }
        let mut cur = [0u8; ENTRY_LEN];
        if !mem::read_bytes(at, &mut cur) {
            return Err(format!("detour: cannot read {at:#x}"));
        }
        let dest = jump_target(at, cur)
            .ok_or_else(|| format!("detour: {at:#x} starts {cur:02x?}, not a jmp rel32"))?;
        let tramp = exec::trampoline(dest, &[]).ok_or("detour: no trampoline memory")?;
        let relay =
            exec::relay_near(at, target).ok_or("detour: no relay page within rel32 reach")?;
        let rel = i32::try_from(relay as i128 - (at as i128 + 5))
            .map_err(|_| "detour: relay out of reach")?;
        orig.store(tramp, Ordering::Release);
        if !store_entry(at, u64::from_le_bytes(patched_entry(cur, rel))) {
            orig.store(0, Ordering::Relaxed);
            return Err(format!("detour: cannot write {at:#x}"));
        }
        Ok(tramp)
    }

    /// Undoes `install` at `rva`: writes `expect` back if the entry is still our jump (not a
    /// later hook of another mod). A thread inside the hook finishes through the trampoline.
    pub fn restore(rva: usize, expect: [u8; ENTRY_LEN]) -> Result<(), String> {
        let at = mem::exe_base() + rva;
        let mut cur = [0u8; ENTRY_LEN];
        if !mem::read_bytes(at, &mut cur) {
            return Err(format!("detour: cannot read {at:#x}"));
        }
        if !is_jump_over(cur, expect) {
            return Err(format!(
                "detour: exe+{rva:#x} holds {cur:02x?}, not our jump over {expect:02x?}"
            ));
        }
        if !store_entry(at, u64::from_le_bytes(expect)) {
            return Err(format!("detour: cannot write {at:#x}"));
        }
        Ok(())
    }

    /// Whether `cur` is what [`install`](super::install) wrote over `expect`.
    fn is_jump_over(cur: [u8; ENTRY_LEN], expect: [u8; ENTRY_LEN]) -> bool {
        cur[0] == 0xe9 && cur[5..] == expect[5..]
    }

    /// Aligned word holding the rel32 of the `call` at `call_addr`, and the operand's offset in
    /// it; None when the operand crosses an 8-byte boundary.
    pub fn operand_word(call_addr: usize) -> Option<(usize, usize)> {
        let op = call_addr + 1;
        let word = op & !7;
        let off = op - word;
        (off + 4 <= 8).then_some((word, off))
    }

    /// rel32 of a 5-byte `call` at `call_addr` to `target`, or None when out of reach.
    pub fn call_rel(call_addr: usize, target: usize) -> Option<i32> {
        i32::try_from(target as i128 - (call_addr as i128 + 5)).ok()
    }

    /// `word` with the 4 bytes at `off` replaced by `rel`; None when they do not fit in the word.
    pub fn with_rel(mut word: [u8; 8], off: usize, rel: i32) -> Option<[u8; 8]> {
        word.get_mut(off..off.checked_add(4)?)?
            .copy_from_slice(&rel.to_le_bytes());
        Some(word)
    }

    /// (aligned word address, its 8 bytes, operand offset, call address) of the `call rel32` at
    /// `exe_base + call_rva`, if it currently reaches `from`.
    fn read_call(
        name: &str,
        call_rva: usize,
        from: usize,
    ) -> Result<(usize, [u8; 8], usize, usize), String> {
        let base = mem::exe_base();
        let call = base + call_rva;
        let (word, off) = operand_word(call).ok_or(format!("{name}: operand unaligned"))?;
        let mut op = [0u8; 1];
        let mut cur = [0u8; 8];
        if !mem::read_bytes(call, &mut op) || !mem::read_bytes(word, &mut cur) {
            return Err(format!("{name}: cannot read {call:#x}"));
        }
        let rel = i32::from_le_bytes([cur[off], cur[off + 1], cur[off + 2], cur[off + 3]]);
        if op[0] != 0xe8 || call_rel(call, from) != Some(rel) {
            return Err(format!(
                "{name}: exe+{call_rva:#x} is not `call {from:#x}` (other exe version or hooked)"
            ));
        }
        Ok((word, cur, off, call))
    }

    /// Checks that the `call rel32` at `exe_base + call_rva` reaches `from`; writes nothing.
    pub fn check_call(name: &str, call_rva: usize, from: usize) -> Result<(), String> {
        read_call(name, call_rva, from).map(|_| ())
    }

    /// Points the `call rel32` at `exe_base + call_rva` from `from` to `to` (absolute addresses)
    /// in one aligned store. `name` labels errors.
    pub fn retarget_call(
        name: &str,
        call_rva: usize,
        from: usize,
        to: usize,
    ) -> Result<(), String> {
        let (word, cur, off, call) = read_call(name, call_rva, from)?;
        let new_rel = call_rel(call, to).ok_or(format!("{name}: target out of reach"))?;
        let new_word = with_rel(cur, off, new_rel).ok_or(format!("{name}: operand unaligned"))?;
        swap_entry(word - mem::exe_base(), cur, new_word)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn jump_target_follows_the_displacement() {
            let e = [0xe9, 0x10, 0, 0, 0, 0x5b, 0x10, 0x56];
            assert_eq!(jump_target(0x1000, e), Some(0x1015));
            let back = [0xe9, 0xfb, 0xff, 0xff, 0xff, 0, 0, 0];
            assert_eq!(jump_target(0x1000, back), Some(0x1000));
            assert_eq!(jump_target(0x1000, [0x4c, 0x8b, 0xdc, 0, 0, 0, 0, 0]), None);
        }

        #[test]
        fn operand_word_rejects_a_split_operand() {
            assert_eq!(operand_word(0x1000), Some((0x1000, 1)));
            assert_eq!(operand_word(0x1003), Some((0x1000, 4)));
            assert_eq!(operand_word(0x1004), None);
        }

        #[test]
        fn rel_roundtrip() {
            let call = 0x140b518a7usize;
            let rel = call_rel(call, 0x141f0edc0).unwrap();
            assert_eq!((call as i64 + 5 + rel as i64) as usize, 0x141f0edc0);
            assert_eq!(call_rel(0, 1usize << 33), None);
        }

        #[test]
        fn with_rel_keeps_other_bytes() {
            let w = [1, 2, 3, 4, 5, 6, 7, 8];
            assert_eq!(
                with_rel(w, 2, -1),
                Some([1, 2, 0xff, 0xff, 0xff, 0xff, 7, 8])
            );
            assert_eq!(with_rel(w, 4, 0), Some([1, 2, 3, 4, 0, 0, 0, 0]));
            assert_eq!(with_rel(w, 5, 0), None, "operand would leave the word");
            assert_eq!(with_rel(w, usize::MAX, 0), None);
        }

        #[test]
        fn restore_removes_only_our_own_jump() {
            let expect = [0x40, 0x55, 0x53, 0x56, 0x57, 0x41, 0x54, 0x41];
            assert!(is_jump_over(patched_entry(expect, 0x1234), expect));
            assert!(!is_jump_over(expect, expect), "not hooked");
            let mut other_tail = patched_entry(expect, 0x1234);
            other_tail[7] = 0x90;
            assert!(!is_jump_over(other_tail, expect), "another mod's patch");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patched_entry_keeps_the_tail() {
        let orig = [0x40, 0x55, 0x53, 0x56, 0x57, 0x41, 0x54, 0x41];
        let p = patched_entry(orig, 0x1234);
        assert_eq!(p, [0xe9, 0x34, 0x12, 0, 0, 0x41, 0x54, 0x41]);
        assert_eq!(patched_entry(orig, -5)[1..5], (-5i32).to_le_bytes());
    }

    #[test]
    fn with_byte_changes_one_byte() {
        assert_eq!(
            with_byte([1, 2, 3, 4, 5, 6, 7, 8], 5, 0),
            Some([1, 2, 3, 4, 5, 0, 7, 8])
        );
        assert_eq!(with_byte([0; 8], 8, 1), None);
    }

    #[test]
    fn a_byte_patch_uses_the_aligned_word_around_it() {
        assert_eq!(split_byte(0xe8602d), (0xe86028, 5));
        assert_eq!(split_byte(0x1000), (0x1000, 0));
        assert_eq!(split_byte(0x1007), (0x1000, 7));
    }

    #[test]
    fn check_entry_reads_without_writing_and_names_the_mismatch() {
        let code = [u64::from_le_bytes([0x40, 0x55, 0x53, 0x56, 0x57, 0x41, 0x54, 0x41]); 2];
        let at = code.as_ptr() as usize;
        let expect = code[0].to_le_bytes();
        assert_eq!(check_entry_at(at, expect), Ok(()));
        let mut other = expect;
        other[7] = 0;
        assert!(check_entry_at(at, other).unwrap_err().contains("expected"));
        assert!(
            check_entry_at(at + 1, expect)
                .unwrap_err()
                .contains("aligned")
        );
        assert!(check_entry_at(0, expect).is_err());
        assert_eq!(code[0].to_le_bytes(), expect, "nothing written");
    }

    static TEST_ORIG: AtomicUsize = AtomicUsize::new(0);

    /// Calls the original (`mov eax, 1; ret`) and adds 10.
    extern "system" fn hooked_add_ten() -> u32 {
        // SAFETY: TEST_ORIG holds the trampoline of a `fn() -> u32` (published before the patch).
        let original: extern "system" fn() -> u32 =
            unsafe { std::mem::transmute(TEST_ORIG.load(Ordering::Acquire)) };
        original() + 10
    }

    #[test]
    fn an_installed_hook_runs_and_calls_the_original_through_its_trampoline() {
        use windows::Win32::System::Memory::{
            MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_PROTECTION_FLAGS, PAGE_READWRITE,
            VirtualAlloc, VirtualProtect,
        };
        // `mov eax, 1` (5 bytes, relocatable: the stolen part), `ret`, two `nop`s.
        let entry = [0xb8, 0x01, 0x00, 0x00, 0x00, 0xc3, 0x90, 0x90];
        // SAFETY: a fresh private page, written while RW, then made RX. Never freed: the relay
        // and trampoline point into it.
        let at = unsafe {
            let page = VirtualAlloc(None, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(entry.as_ptr(), page.cast::<u8>(), entry.len());
            let mut old = PAGE_PROTECTION_FLAGS(0);
            assert!(VirtualProtect(page, 0x1000, PAGE_EXECUTE_READ, &mut old).is_ok());
            page as usize
        };
        // SAFETY: `at` is the RX function written above.
        let call = || unsafe { std::mem::transmute::<usize, extern "system" fn() -> u32>(at)() };
        assert_eq!(call(), 1, "the function before the hook");
        let target = hooked_add_ten as *const () as usize;
        let tramp = install_at(at, entry, 5, target, &TEST_ORIG).unwrap();
        assert_eq!(TEST_ORIG.load(Ordering::Relaxed), tramp);
        assert_eq!(call(), 11, "the hook ran and called the original");
        let mut now = [0u8; 8];
        assert!(mem::read_bytes(at, &mut now));
        assert_eq!(now[0], 0xe9, "entry is a jmp rel32");
        assert_eq!(now[5..], entry[5..], "tail unchanged");
        assert!(
            check_entry_at(at, entry).is_err(),
            "a second install would be refused"
        );
    }

    #[test]
    fn install_rejects_a_bad_steal_length() {
        let orig = AtomicUsize::new(0);
        assert!(install(0x1000, [0; 8], 4, 0, &orig).is_err());
        assert!(install(0x1000, [0; 8], 9, 0, &orig).is_err());
    }
}
