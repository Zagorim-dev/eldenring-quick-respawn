//! Fault-tolerant memory access (and, with the `devtools` feature, module bookkeeping).
//!
//! Reads and writes go through `ReadProcessMemory` / `WriteProcessMemory` on our own process, so
//! a bad address yields `None` / `false` instead of an access violation. A stale pointer is still
//! not safe to follow: callers validate what they read before using it as an object.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQuery,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::{s, w};

#[cfg(feature = "devtools")]
pub use self::devtools::*;

/// Base address of the main executable (0 if it cannot be queried).
pub fn exe_base() -> usize {
    // SAFETY: a null module name asks for the process image; no pointer is passed in.
    unsafe { GetModuleHandleW(None) }
        .map(|h| h.0 as usize)
        .unwrap_or(0)
}

fn this_process() -> HANDLE {
    // SAFETY: returns a pseudo-handle; nothing to validate or close.
    unsafe { GetCurrentProcess() }
}

/// Fills `buf` from `addr`; false if any byte is unreadable.
pub fn read_bytes(addr: usize, buf: &mut [u8]) -> bool {
    if addr == 0 {
        return false;
    }
    let mut read = 0usize;
    // SAFETY: `buf` is a live writable slice of the given length; the source is only read by the
    // kernel, which fails (instead of faulting) on unreadable pages.
    unsafe {
        ReadProcessMemory(
            this_process(),
            addr as *const c_void,
            buf.as_mut_ptr() as *mut c_void,
            buf.len(),
            Some(&mut read),
        )
    }
    .is_ok()
        && read == buf.len()
}

/// Types [`read`] may build from arbitrary game bytes: integers, floats and arrays of them.
/// Sealed, because a `bool`, `char`, enum or reference could hold an invalid bit pattern.
pub trait Pod: Copy + Default + sealed::Sealed {}

mod sealed {
    /// Keeps [`super::Pod`] to the types listed here.
    pub trait Sealed {}
}

macro_rules! pod {
    ($($t:ty),*) => {$(
        impl sealed::Sealed for $t {}
        impl Pod for $t {}
    )*};
}
pod!(
    u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize, f32, f64
);
impl<T: Pod, const N: usize> sealed::Sealed for [T; N] where [T; N]: Default {}
impl<T: Pod, const N: usize> Pod for [T; N] where [T; N]: Default {}

/// Reads a `T` at `addr`; None if unreadable.
pub fn read<T: Pod>(addr: usize) -> Option<T> {
    let mut v = T::default();
    // SAFETY: `v` is a live local of `size_of::<T>()` bytes; `T: Pod` has no drop glue, no
    // padding and no invalid bit patterns.
    let buf = unsafe {
        std::slice::from_raw_parts_mut(&mut v as *mut T as *mut u8, std::mem::size_of::<T>())
    };
    read_bytes(addr, buf).then_some(v)
}

/// PE section flags.
const SCN_MEM_WRITE: u32 = 0x8000_0000;
const SCN_MEM_EXECUTE: u32 = 0x2000_0000;
const MAX_DATA_SECTIONS: usize = 8;

/// The main executable's writable, non-executable sections as `(start, end)` addresses.
struct ImageData {
    ranges: [(usize, usize); MAX_DATA_SECTIONS],
    len: usize,
}

static IMAGE_DATA: OnceLock<ImageData> = OnceLock::new();

/// Empty if the section table is unreadable.
fn image_data_at(base: usize) -> ImageData {
    let mut data = ImageData {
        ranges: [(0, 0); MAX_DATA_SECTIONS],
        len: 0,
    };
    let Some(nt) = read::<u32>(base + 0x3c).map(|offset| base + offset as usize) else {
        return data;
    };
    if read::<u32>(nt) != Some(0x4550) {
        return data; // "PE\0\0"
    }
    let (Some(count), Some(optional)) = (read::<u16>(nt + 6), read::<u16>(nt + 0x14)) else {
        return data;
    };
    let table = nt + 0x18 + usize::from(optional);
    for index in 0..usize::from(count) {
        let header = table + index * 40;
        let (Some(size), Some(rva), Some(flags)) = (
            read::<u32>(header + 8),
            read::<u32>(header + 0xc),
            read::<u32>(header + 0x24),
        ) else {
            return data;
        };
        if flags & SCN_MEM_WRITE != 0
            && flags & SCN_MEM_EXECUTE == 0
            && data.len < MAX_DATA_SECTIONS
        {
            let start = base + rva as usize;
            data.ranges[data.len] = (start, start + size as usize);
            data.len += 1;
        }
    }
    data
}

/// Whether `[addr, addr + size)` lies in one writable data section of the main executable. Those
/// pages stay mapped and readable for the process lifetime, so a direct load cannot fault.
fn in_image_data(addr: usize, size: usize) -> bool {
    let data = IMAGE_DATA.get_or_init(|| image_data_at(exe_base()));
    let Some(end) = addr.checked_add(size) else {
        return false;
    };
    data.ranges[..data.len]
        .iter()
        .any(|&(start, stop)| addr >= start && end <= stop)
}

/// Reads a pointer-sized static of the main executable (such as a singleton pointer). An
/// aligned slot in a writable data section is loaded directly, without a system call; any other
/// address falls back to [`read`].
pub fn read_image_slot(addr: usize) -> Option<usize> {
    if addr.is_multiple_of(std::mem::align_of::<usize>())
        && in_image_data(addr, std::mem::size_of::<usize>())
    {
        // SAFETY: aligned and inside a writable data section of the loaded image, which stays
        // mapped and readable; atomic because game threads may store the slot concurrently.
        let slot = unsafe { &*(addr as *const std::sync::atomic::AtomicUsize) };
        return Some(slot.load(std::sync::atomic::Ordering::Relaxed));
    }
    read(addr)
}

/// Writes `data` at `addr`, read-only and executable pages included; false on failure.
pub fn write_bytes(addr: usize, data: &[u8]) -> bool {
    let mut written = 0usize;
    // SAFETY: `data` is a live slice; the kernel fails (instead of faulting) on unwritable pages.
    unsafe {
        WriteProcessMemory(
            this_process(),
            addr as *const c_void,
            data.as_ptr() as *const c_void,
            data.len(),
            Some(&mut written),
        )
    }
    .is_ok()
        && written == data.len()
}

/// The system calls of [`write_data`]'s fast path.
struct FastWrite {
    /// `K32QueryWorkingSetEx`: per-page attributes, no region walk.
    query: QueryWorkingSetExFn,
    /// `NtWriteVirtualMemory`: copies only into writable pages, without the region query
    /// `WriteProcessMemory` makes first.
    write: NtWriteVirtualMemoryFn,
}

type ExportFn = unsafe extern "system" fn() -> isize;
type QueryWorkingSetExFn = unsafe extern "system" fn(HANDLE, *mut c_void, u32) -> i32;
type NtWriteVirtualMemoryFn =
    unsafe extern "system" fn(HANDLE, *mut c_void, *const c_void, usize, *mut usize) -> i32;

static FAST_WRITE: OnceLock<Option<FastWrite>> = OnceLock::new();

fn fast_write() -> Option<&'static FastWrite> {
    FAST_WRITE
        .get_or_init(|| {
            // SAFETY: looks up exports of system modules already loaded in every process; the
            // documented signatures match the fields' types.
            unsafe {
                let kernel32 = GetModuleHandleW(w!("kernel32.dll")).ok()?;
                let ntdll = GetModuleHandleW(w!("ntdll.dll")).ok()?;
                let query = GetProcAddress(kernel32, s!("K32QueryWorkingSetEx"))?;
                let write = GetProcAddress(ntdll, s!("NtWriteVirtualMemory"))?;
                Some(FastWrite {
                    query: std::mem::transmute::<ExportFn, QueryWorkingSetExFn>(query),
                    write: std::mem::transmute::<ExportFn, NtWriteVirtualMemoryFn>(write),
                })
            }
        })
        .as_ref()
}

/// `PSAPI_WORKING_SET_EX_INFORMATION`.
#[repr(C)]
#[derive(Clone, Copy)]
struct WorkingSetEx {
    address: *mut c_void,
    attributes: usize,
}

/// `PSAPI_WORKING_SET_EX_BLOCK`: bit 0 = resident (the other bits only count then),
/// bits 4..15 = Win32 protection.
const WS_VALID: usize = 1;
const WS_PROTECTION_SHIFT: u32 = 4;
const WS_PROTECTION_MASK: usize = 0x7ff;
const PAGE: usize = 0x1000;
/// Pages a fast-path write may span.
const FAST_PAGES: usize = 4;

/// `Some(true)` if every page of `addr..end` is resident RW or copy-on-write, `Some(false)` if
/// one is resident but not, `None` if a page is not resident or the range is too long.
fn resident_writable(fast: &FastWrite, addr: usize, end: usize) -> Option<bool> {
    let first = addr & !(PAGE - 1);
    let count = (end - 1 - first) / PAGE + 1;
    if count > FAST_PAGES {
        return None;
    }
    let mut pages = [WorkingSetEx {
        address: std::ptr::null_mut(),
        attributes: 0,
    }; FAST_PAGES];
    for (k, page) in pages.iter_mut().take(count).enumerate() {
        page.address = (first + k * PAGE) as *mut c_void;
    }
    // SAFETY: the buffer holds `count` entries the call fills in; no page is touched.
    let ok = unsafe {
        (fast.query)(
            this_process(),
            pages.as_mut_ptr().cast(),
            (count * std::mem::size_of::<WorkingSetEx>()) as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let mut all = true;
    for page in &pages[..count] {
        if page.attributes & WS_VALID == 0 {
            return None;
        }
        let protection = ((page.attributes >> WS_PROTECTION_SHIFT) & WS_PROTECTION_MASK) as u32;
        all &= protection == PAGE_READWRITE.0 || protection == PAGE_WRITECOPY.0;
    }
    Some(all)
}

/// Writes `data` at `addr` only if the whole range is committed read-write (or copy-on-write)
/// memory, so a stale pointer into code or constant data is refused instead of corrupted.
/// Does not stop another thread from freeing the object.
///
/// Resident pages take a fast path without a region query: that query walks the run of
/// same-protection pages around the address, which can be gigabytes inside one large allocator
/// arena and would stall the calling thread.
pub fn write_data(addr: usize, data: &[u8]) -> bool {
    if addr == 0 || data.is_empty() {
        return false;
    }
    let Some(end) = addr.checked_add(data.len()) else {
        return false;
    };
    if let Some(fast) = fast_write() {
        match resident_writable(fast, addr, end) {
            Some(false) => return false,
            Some(true) => {
                let mut written = 0usize;
                // SAFETY: `data` is a live slice; the kernel copies into writable pages only and
                // fails (instead of faulting) on any other.
                let status = unsafe {
                    (fast.write)(
                        this_process(),
                        addr as *mut c_void,
                        data.as_ptr().cast(),
                        data.len(),
                        &mut written,
                    )
                };
                return status >= 0 && written == data.len();
            }
            None => {}
        }
    }
    write_data_queried(addr, end, data)
}

/// [`write_data`] through a region query (pages not resident, or no fast path).
fn write_data_queried(addr: usize, end: usize, data: &[u8]) -> bool {
    let mut info = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: VirtualQuery writes only into our local info; it does not touch the queried bytes.
    let queried = unsafe {
        VirtualQuery(
            Some(addr as *const c_void),
            &mut info,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    let in_region = (info.BaseAddress as usize)
        .checked_add(info.RegionSize)
        .is_some_and(|region_end| end <= region_end);
    queried == std::mem::size_of::<MEMORY_BASIC_INFORMATION>()
        && writable_data(&info)
        && in_region
        && write_bytes(addr, data)
}

fn writable_data(info: &MEMORY_BASIC_INFORMATION) -> bool {
    info.State == MEM_COMMIT && (info.Protect == PAGE_READWRITE || info.Protect == PAGE_WRITECOPY)
}

/// Extra tooling (feature `devtools`) that release builds leave out: module lists, address
/// symbolization and compare-exchange helpers.
#[cfg(feature = "devtools")]
mod devtools {
    use std::ffi::c_void;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};

    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE,
    };
    use windows::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY,
        VirtualProtect, VirtualQuery,
    };

    use super::{exe_base, read, writable_data};

    /// File name of the main executable; `game.exe` if it cannot be found.
    pub fn exe_name() -> String {
        let base = exe_base();
        modules()
            .into_iter()
            .find(|m| m.base == base)
            .map(|m| m.name)
            .unwrap_or_else(|| "game.exe".into())
    }

    /// Compare-exchange of an aligned u32 in committed writable, non-executable memory, without
    /// changing page protection. The inner result is the observed value; the outer error is a
    /// failed preflight.
    ///
    /// # Safety
    /// No thread may unmap or reprotect the four bytes between the preflight and the exchange.
    pub unsafe fn write_compare_u32(
        addr: usize,
        expected: u32,
        new: u32,
    ) -> Result<Result<u32, u32>, &'static str> {
        if addr == 0 || !addr.is_multiple_of(4) {
            return Err("address is null or not 4-byte aligned");
        }
        let end = addr.checked_add(4).ok_or("address overflow")?;
        let mut info = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: VirtualQuery writes only into our local info.
        let queried = unsafe {
            VirtualQuery(
                Some(addr as *const c_void),
                &mut info,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        let region_end = (info.BaseAddress as usize)
            .checked_add(info.RegionSize)
            .ok_or("region overflow")?;
        if queried != std::mem::size_of::<MEMORY_BASIC_INFORMATION>()
            || !writable_data(&info)
            || end > region_end
        {
            return Err("memory is not committed writable non-executable data");
        }
        if read::<u32>(addr).is_none() {
            return Err("memory is unreadable");
        }
        // SAFETY: the address is aligned, fully within a committed RW or copy-on-write
        // region, and the caller guarantees that its allocation/protection stay stable.
        let atom = unsafe { &*(addr as *const AtomicU32) };
        Ok(atom.compare_exchange(expected, new, Ordering::SeqCst, Ordering::SeqCst))
    }

    /// Failure of [`compare_data_u32`].
    #[derive(Debug, PartialEq, Eq)]
    pub enum DataCompareError {
        /// The page failed a preflight or protection change; nothing was written.
        Preflight(&'static str),
        /// The page changed between querying and protecting; no exchange occurred.
        ProtectionRace {
            /// Our own protection change could not be undone either.
            restore_failed: bool,
        },
        /// The exchange completed, but the original page protection could not be restored.
        RestoreFailed {
            /// Result of the compare-exchange (`Ok(old)` = written).
            exchange: Result<u32, u32>,
        },
        /// The exchange completed and restore succeeded, but protection had changed meanwhile.
        RestoreRace {
            /// Result of the compare-exchange (`Ok(old)` = written).
            exchange: Result<u32, u32>,
        },
    }

    static DATA_PROTECT: Mutex<()> = Mutex::new(());

    /// Compare-exchange of an aligned u32 in committed non-executable data; a READONLY page is
    /// made READWRITE for the exchange and restored. A failed restore still reports the exchange
    /// result.
    ///
    /// # Safety
    /// No other thread may unmap or reprotect the allocation during the call: the query and
    /// VirtualProtect are not atomic.
    pub unsafe fn compare_data_u32(
        addr: usize,
        expected: u32,
        new: u32,
    ) -> Result<Result<u32, u32>, DataCompareError> {
        let _guard = DATA_PROTECT
            .lock()
            .map_err(|_| DataCompareError::Preflight("protection lock poisoned"))?;
        if addr == 0 || !addr.is_multiple_of(4) {
            return Err(DataCompareError::Preflight(
                "address is null or not 4-byte aligned",
            ));
        }
        let end = addr
            .checked_add(4)
            .ok_or(DataCompareError::Preflight("address overflow"))?;
        let mut info = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: VirtualQuery writes to a local structure, not the target memory.
        let queried = unsafe {
            VirtualQuery(
                Some(addr as *const c_void),
                &mut info,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        let region_end = (info.BaseAddress as usize)
            .checked_add(info.RegionSize)
            .ok_or(DataCompareError::Preflight("region overflow"))?;
        if queried != std::mem::size_of::<MEMORY_BASIC_INFORMATION>()
            || info.State != MEM_COMMIT
            || !matches!(
                info.Protect,
                PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY
            )
            || end > region_end
            || read::<u32>(addr).is_none()
        {
            return Err(DataCompareError::Preflight(
                "memory is not readable committed non-executable data",
            ));
        }
        let changed = info.Protect == PAGE_READONLY;
        if changed {
            let mut previous = PAGE_READONLY;
            // SAFETY: the caller keeps the allocation and protection stable; this
            // non-executable page is temporarily writable for the aligned exchange.
            unsafe { VirtualProtect(addr as *const c_void, 4, PAGE_READWRITE, &mut previous) }
                .map_err(|_| DataCompareError::Preflight("cannot make read-only data writable"))?;
            if previous != PAGE_READONLY {
                let mut ignored = PAGE_READWRITE;
                // SAFETY: restore the protection actually displaced by our call.
                let restored =
                    unsafe { VirtualProtect(addr as *const c_void, 4, previous, &mut ignored) }
                        .is_ok();
                return Err(DataCompareError::ProtectionRace {
                    restore_failed: !restored,
                });
            }
        }
        // SAFETY: the stable address is aligned and in committed writable data;
        // READONLY pages were made writable above without execute permission.
        let exchange = unsafe { &*(addr as *const AtomicU32) }.compare_exchange(
            expected,
            new,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        if changed {
            let mut previous = PAGE_READWRITE;
            // SAFETY: restore the read-only protection before returning.
            if unsafe { VirtualProtect(addr as *const c_void, 4, PAGE_READONLY, &mut previous) }
                .is_err()
            {
                return Err(DataCompareError::RestoreFailed { exchange });
            }
            if previous != PAGE_READWRITE {
                return Err(DataCompareError::RestoreRace { exchange });
            }
        }
        Ok(exchange)
    }

    /// One loaded module.
    #[derive(Clone, Debug)]
    pub struct Module {
        /// File name, e.g. `eldenring.exe`.
        pub name: String,
        /// Load address.
        pub base: usize,
        /// Image size in bytes.
        pub size: usize,
    }

    /// Loaded modules of this process, sorted by base address.
    pub fn modules() -> Vec<Module> {
        let mut out = Vec::new();
        // SAFETY: the snapshot handle is ours and closed below; the entry has its size set.
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, 0) else {
                return out;
            };
            let mut e = MODULEENTRY32W {
                dwSize: std::mem::size_of::<MODULEENTRY32W>() as u32,
                ..Default::default()
            };
            if Module32FirstW(snap, &mut e).is_ok() {
                loop {
                    let len = e.szModule.iter().position(|&c| c == 0).unwrap_or(0);
                    out.push(Module {
                        name: String::from_utf16_lossy(&e.szModule[..len]),
                        base: e.modBaseAddr as usize,
                        size: e.modBaseSize as usize,
                    });
                    if Module32NextW(snap, &mut e).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
        out.sort_by_key(|m| m.base);
        out
    }

    /// Formats an address as `module+0xoffset` using a sorted module list.
    pub fn symbolize(mods: &[Module], addr: usize) -> String {
        let idx = mods.partition_point(|m| m.base <= addr);
        if idx > 0 {
            let m = &mods[idx - 1];
            if addr < m.base + m.size {
                return format!("{}+{:#x}", m.name, addr - m.base);
            }
        }
        format!("{addr:#x}")
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::System::Memory::{
            MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, VirtualAlloc, VirtualFree,
        };

        #[test]
        fn symbolize_names_the_module_that_contains_the_address() {
            let module = |name: &str, base, size| Module {
                name: name.into(),
                base,
                size,
            };
            let mods = [
                module("a.dll", 0x1000, 0x100),
                module("b.dll", 0x2000, 0x10),
            ];
            assert_eq!(symbolize(&mods, 0x800), "0x800", "below the first module");
            assert_eq!(symbolize(&mods, 0x1000), "a.dll+0x0");
            assert_eq!(symbolize(&mods, 0x10ff), "a.dll+0xff");
            assert_eq!(symbolize(&mods, 0x1100), "0x1100", "gap after a module");
            assert_eq!(symbolize(&mods, 0x2008), "b.dll+0x8");
            assert_eq!(symbolize(&mods, 0x3000), "0x3000", "past the last module");
            assert_eq!(symbolize(&[], 0x1000), "0x1000");
        }

        #[test]
        fn compare_u32_checks_alignment_and_expected_value() {
            let target = AtomicU32::new(5);
            let addr = (&target as *const AtomicU32) as usize;
            // SAFETY: target lives on this thread's stack and stays mapped and writable.
            assert_eq!(unsafe { write_compare_u32(addr, 5, 3) }, Ok(Ok(5)));
            assert_eq!(target.load(Ordering::SeqCst), 3);
            // SAFETY: same stable target.
            assert_eq!(unsafe { write_compare_u32(addr, 5, 7) }, Ok(Err(3)));
            assert_eq!(target.load(Ordering::SeqCst), 3);
            // SAFETY: misaligned address is rejected before access.
            assert!(unsafe { write_compare_u32(addr + 1, 0, 1) }.is_err());
        }

        #[test]
        fn readonly_compare_restores_protection_on_success_and_mismatch() {
            // SAFETY: reserve one private page, used only by this test.
            let page =
                unsafe { VirtualAlloc(None, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
            assert!(!page.is_null());
            // SAFETY: the new page is aligned writable memory for one u32.
            unsafe { page.cast::<u32>().write(5) };
            let mut old = PAGE_READWRITE;
            // SAFETY: make this private page read-only to exercise the helper.
            assert!(unsafe { VirtualProtect(page, 4, PAGE_READONLY, &mut old) }.is_ok());
            let addr = page as usize;
            // SAFETY: this test owns the page and its protection for the entire call.
            assert_eq!(unsafe { compare_data_u32(addr, 5, 3) }, Ok(Ok(5)));
            let mut info = MEMORY_BASIC_INFORMATION::default();
            // SAFETY: query the private page into a local structure.
            assert_ne!(
                unsafe {
                    VirtualQuery(
                        Some(page),
                        &mut info,
                        std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
                    )
                },
                0
            );
            assert_eq!(info.Protect, PAGE_READONLY);
            // SAFETY: same stable private page.
            assert_eq!(unsafe { compare_data_u32(addr, 5, 9) }, Ok(Err(3)));
            // SAFETY: query the page again after the failed compare.
            assert_ne!(
                unsafe {
                    VirtualQuery(
                        Some(page),
                        &mut info,
                        std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
                    )
                },
                0
            );
            assert_eq!(info.Protect, PAGE_READONLY);
            // SAFETY: change this private page to a disallowed protection for testing.
            assert!(unsafe { VirtualProtect(page, 4, PAGE_EXECUTE_READ, &mut old) }.is_ok());
            // SAFETY: the helper must reject this page before it can exchange.
            assert!(matches!(
                unsafe { compare_data_u32(addr, 3, 7) },
                Err(DataCompareError::Preflight(_))
            ));
            assert_eq!(read::<u32>(addr), Some(3));
            // SAFETY: release this test's private allocation.
            assert!(unsafe { VirtualFree(page, 0, MEM_RELEASE) }.is_ok());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Memory::{
        MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_GUARD, PAGE_READONLY, VirtualAlloc,
        VirtualFree, VirtualProtect,
    };

    static IMAGE_SLOT: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0x1234_5678);

    #[test]
    fn a_static_of_the_executable_is_read_directly() {
        let addr = &IMAGE_SLOT as *const _ as usize;
        assert!(
            in_image_data(addr, 8),
            "a writable static is in a data section"
        );
        assert_eq!(read_image_slot(addr), Some(0x1234_5678));
    }

    #[test]
    fn other_addresses_fall_back_to_the_checked_read() {
        let local = 0xabcd_usize;
        let addr = &local as *const usize as usize;
        assert!(!in_image_data(addr, 8), "the stack is not in the image");
        assert_eq!(read_image_slot(addr), Some(0xabcd));
        assert!(!in_image_data(0, 8));
        assert_eq!(read_image_slot(0), None);
        assert!(!in_image_data(usize::MAX - 3, 8), "no overflow");
        let code = exe_base() + 0x1000;
        assert!(!in_image_data(code, 8), "headers / code are not data");
    }

    #[test]
    fn null_addresses_are_refused() {
        let mut buf = [0u8; 4];
        assert!(!read_bytes(0, &mut buf));
        assert_eq!(read::<u32>(0), None);
    }

    #[test]
    fn writable_data_rejects_executable_readonly_and_guarded() {
        let mut info = MEMORY_BASIC_INFORMATION {
            State: MEM_COMMIT,
            Protect: PAGE_READWRITE,
            ..Default::default()
        };
        assert!(writable_data(&info));
        info.Protect = PAGE_WRITECOPY;
        assert!(writable_data(&info));
        for protection in [
            PAGE_EXECUTE_READWRITE,
            PAGE_READONLY,
            PAGE_READWRITE | PAGE_GUARD,
        ] {
            info.Protect = protection;
            assert!(!writable_data(&info));
        }
    }

    #[test]
    fn write_data_refuses_readonly_pages_that_write_bytes_would_change() {
        // SAFETY: one private page, used only by this test and released below.
        let page = unsafe { VirtualAlloc(None, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        assert!(!page.is_null());
        let addr = page as usize;
        assert!(write_data(addr, &7_u32.to_le_bytes()));
        assert_eq!(read::<u32>(addr), Some(7));
        // A range that leaves the region is refused.
        assert!(!write_data(addr + 4094, &[1, 2, 3, 4]));
        assert!(!write_data(0, &[1]));
        let mut old = PAGE_READWRITE;
        // SAFETY: change this private page to read-only for the test.
        assert!(unsafe { VirtualProtect(page, 4096, PAGE_READONLY, &mut old) }.is_ok());
        assert!(!write_data(addr, &9_u32.to_le_bytes()));
        assert_eq!(read::<u32>(addr), Some(7));
        // SAFETY: release this test's private allocation.
        assert!(unsafe { VirtualFree(page, 0, MEM_RELEASE) }.is_ok());
    }

    #[test]
    fn the_fast_path_reads_page_protection_without_a_region_query() {
        let fast = fast_write().expect("K32QueryWorkingSetEx / NtWriteVirtualMemory");
        // SAFETY: one private page, used only by this test and released below.
        let page = unsafe { VirtualAlloc(None, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        assert!(!page.is_null());
        let addr = page as usize;
        // Not touched yet: not resident, so the caller falls back to the region query.
        assert_eq!(resident_writable(fast, addr, addr + 4), None);
        assert!(write_data(addr, &3_u32.to_le_bytes()), "fallback writes");
        assert_eq!(resident_writable(fast, addr, addr + 4), Some(true));
        assert!(
            write_data(addr + 8, &5_u32.to_le_bytes()),
            "fast path writes"
        );
        assert_eq!(read::<u32>(addr + 8), Some(5));
        let mut old = PAGE_READWRITE;
        // SAFETY: change this private page to read-only for the test.
        assert!(unsafe { VirtualProtect(page, 4096, PAGE_READONLY, &mut old) }.is_ok());
        assert_eq!(resident_writable(fast, addr, addr + 4), Some(false));
        assert!(!write_data(addr, &9_u32.to_le_bytes()));
        assert_eq!(read::<u32>(addr), Some(3));
        // Code (this function's own page, resident and executable) is refused too.
        let code = the_fast_path_reads_page_protection_without_a_region_query as *const () as usize;
        assert_eq!(resident_writable(fast, code, code + 1), Some(false));
        assert!(!write_data(code, &[0xcc]));
        // SAFETY: release this test's private allocation.
        assert!(unsafe { VirtualFree(page, 0, MEM_RELEASE) }.is_ok());
    }
}
