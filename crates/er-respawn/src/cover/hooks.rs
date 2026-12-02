//! The D3D12 hooks and their installation.
//!
//! [`install`] patches the shared vtables once, from one of our threads: `IDXGISwapChain::Present`
//! (8), `Present1` (22), `IDXGISwapChain3::SetColorSpace1` (38, the game's HDR10 switch) and
//! `ID3D12CommandQueue::ExecuteCommandLists` (10, finds the game's direct queue). They all run on
//! game threads and call the original either way. The game's boot-time SetColorSpace1 comes
//! before the hooks, so the idle probes also check whether the display runs in HDR.
//! Assumes the game keeps one D3D12 device and queue alive for the process (pointers are borrowed,
//! not reference counted). Untested: multi-GPU.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::SeqCst};

use er_patch::log;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_COLOR_SPACE_TYPE, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPED,
};
use windows::core::{GUID, HRESULT, Interface, s, w};

use super::control::{release_reveal_at, start_dissipate};
use super::render::{self, Clocks, compile_shaders, draw, pack};
use super::state::*;
use super::timeline::{CALM_GAP_US, COVERED, DISSIPATE, ENVELOP, IDLE, covered_seconds, plan};

/// Vtable slots: IDXGISwapChain::Present, IDXGISwapChain1::Present1,
/// IDXGISwapChain3::SetColorSpace1, ID3D12CommandQueue::ExecuteCommandLists.
const SLOT_PRESENT: usize = 8;
const SLOT_PRESENT1: usize = 22;
const SLOT_SET_COLOR_SPACE1: usize = 38;
const SLOT_EXECUTE: usize = 10;
/// `DXGI_PRESENT_TEST`: a Present that shows nothing.
const PRESENT_TEST: u32 = 0x1;
/// Idle Presents between back-buffer probes.
const PROBE_EVERY: u32 = 32;
/// A held reveal goes on by itself after waiting this long at its hold point (the respawn's own
/// cover watchdog normally releases it first).
const REVEAL_HOLD_LIMIT_US: u64 = 6_000_000;

/// Records the device and the back buffer the worker should build for.
///
/// # Safety
/// `swap` is the swap chain whose Present is being called.
unsafe fn probe(swap: &IDXGISwapChain) {
    // SAFETY: COM calls on the live swap chain inside its Present call.
    unsafe {
        if DEVICE.load(SeqCst) == 0
            && let Ok(device) = swap.GetDevice::<ID3D12Device>()
        {
            // Keep this reference for the process lifetime.
            if DEVICE
                .compare_exchange(0, device.as_raw() as usize, SeqCst, SeqCst)
                .is_ok()
            {
                std::mem::forget(device);
            }
        }
        let Ok(swap3) = swap.cast::<IDXGISwapChain3>() else {
            return;
        };
        if let Ok(back) = swap.GetBuffer::<ID3D12Resource>(swap3.GetCurrentBackBufferIndex()) {
            let desc = back.GetDesc();
            if desc.Format == DXGI_FORMAT_R10G10B10A2_UNORM
                && COLOR_SPACE.load(SeqCst) == NO_COLOR_SPACE
                && DISPLAY_PROBES
                    .fetch_add(1, SeqCst)
                    .is_multiple_of(DISPLAY_PROBE_EVERY)
                && let Some(hdr) = display_hdr(swap)
            {
                DISPLAY_HDR.store(hdr, SeqCst);
            }
            let hdr10 = render::hdr10_now(desc.Format);
            WANT.store(pack(desc.Format, desc.Width, desc.Height, hdr10), SeqCst);
        }
    }
}

/// Back-buffer probes between display checks (a 10-bit back buffer with no colour space seen).
const DISPLAY_PROBE_EVERY: u32 = 4;
static DISPLAY_PROBES: AtomicU32 = AtomicU32::new(0);

/// Whether the display holding most of the swap chain's window runs in HDR (BT.2100 PQ); `None`
/// when it cannot be told.
///
/// # Safety
/// `swap` is the swap chain whose Present is being called.
unsafe fn display_hdr(swap: &IDXGISwapChain) -> Option<bool> {
    // SAFETY: COM calls on the live swap chain inside its Present call, and on its output.
    unsafe {
        let output = swap.GetContainingOutput().ok()?;
        let desc = output.cast::<IDXGIOutput6>().ok()?.GetDesc1().ok()?;
        Some(desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)
    }
}

/// The clearing's animation time this frame: a held reveal stops at the clearing's `start`, and
/// is released from here after [`REVEAL_HOLD_LIMIT_US`] there or when a deferred release is due.
fn reveal_clock(state: u32, held: bool, now: u64, start: u64) -> u64 {
    if state != DISSIPATE || !held {
        return now;
    }
    let due = REVEAL_DUE.load(SeqCst);
    if due != 0 && now >= due {
        // This frame still draws the hold point; the next continues from it.
        release_reveal_at(now);
    }
    let hold_at = start;
    if now >= hold_at {
        let _ = REVEAL_REACHED.compare_exchange(0, now, SeqCst, SeqCst);
        let reached = REVEAL_REACHED.load(SeqCst);
        if reached != 0 && now.saturating_sub(reached) >= REVEAL_HOLD_LIMIT_US {
            // Nobody released it: go on from the hold point (lock-free, one winner).
            release_reveal_at(now);
        }
    }
    now.min(hold_at)
}

/// Whether a covered screen clears by itself now: held for [`HOLD_LIMIT_US`] with no `dissipate`.
fn hold_expired(state: u32, now: u64, covered_at: u64) -> bool {
    state == COVERED && now.saturating_sub(covered_at) >= HOLD_LIMIT_US
}

/// Only a frame actually drawn, fully opaque, while coming in counts as covered: a skipped frame
/// never does, so the scene cannot show under a cover reported opaque.
fn becomes_covered(state: u32, drawn: bool, progress: f32) -> bool {
    drawn && state == ENVELOP && progress >= 1.0
}

/// Start and length of the phase `state` (as read before): the envelop's own pair while it comes
/// in, so a `dissipate` racing this Present cannot draw the fade-in at the clearing's start.
fn phase_of(state: u32) -> (u64, u64) {
    if state == ENVELOP {
        (ENVELOP_START.load(SeqCst), ENVELOP_LEN.load(SeqCst))
    } else {
        (PHASE_START.load(SeqCst), PHASE_LEN.load(SeqCst))
    }
}

/// The Present hook's work, before the original Present.
///
/// # Safety
/// Called from a Present hook with the swap chain being presented.
unsafe fn on_present(raw: *mut c_void) {
    PRESENTS.fetch_add(1, SeqCst);
    // SAFETY: reads the calling thread's id; no other effect.
    PRESENT_TID.store(unsafe { GetCurrentThreadId() }, SeqCst);
    let wall = wall_us();
    clock_present(wall);
    let previous = LAST_PRESENT.swap(wall, SeqCst);
    if previous != 0 && wall.saturating_sub(previous) < CALM_GAP_US {
        CALM_PRESENTS.fetch_add(1, SeqCst);
    } else {
        CALM_PRESENTS.store(0, SeqCst);
    }
    // SAFETY: `raw` is the `this` of the Present call.
    let Some(swap) = (unsafe { IDXGISwapChain::from_raw_borrowed(&raw) }) else {
        return;
    };
    let mut state = STATE.load(SeqCst);
    if state == IDLE {
        if FRAMES.fetch_add(1, SeqCst).is_multiple_of(PROBE_EVERY) {
            // SAFETY: as above.
            unsafe { probe(swap) };
        }
        return;
    }
    let now = now_us();
    if hold_expired(state, now, COVERED_AT.load(SeqCst)) && STATE.load(SeqCst) == COVERED {
        start_dissipate(now);
        state = DISSIPATE;
    }
    // Hold read before the start: a release moves the start first and frees the hold after, so a
    // hold seen here draws at the hold point with either start.
    let held = REVEAL.load(SeqCst) != REVEAL_FREE;
    let (start, len) = phase_of(state);
    let at = reveal_clock(state, held, now, start);
    let look = look();
    let Some(plan) = plan(state, at, start, len) else {
        if state == DISSIPATE {
            let _ = STATE.compare_exchange(DISSIPATE, IDLE, SeqCst, SeqCst);
        }
        return;
    };
    let clocks = Clocks {
        now,
        time: now.saturating_sub(SESSION_START.load(SeqCst)) as f32 * 1e-6,
        held: covered_seconds(&plan, now, COVERED_AT.load(SeqCst)),
    };
    // SAFETY: as above.
    let drawn = unsafe { draw(swap, look, &plan, clocks) };
    if becomes_covered(state, drawn, plan.progress) {
        COVERED_AT.store(now, SeqCst);
        let _ = STATE.compare_exchange(ENVELOP, COVERED, SeqCst, SeqCst);
    }
}

type PresentFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT;
type Present1Fn = unsafe extern "system" fn(*mut c_void, u32, u32, *const c_void) -> HRESULT;
type ExecuteFn = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void);
type SetColorSpaceFn = unsafe extern "system" fn(*mut c_void, DXGI_COLOR_SPACE_TYPE) -> HRESULT;

/// Remembers the colour space the game sets on its swap chain (after the original call; a failed
/// call changes nothing). The renderer is rebuilt for it on the next idle probe.
unsafe extern "system" fn set_color_space_hook(
    this: *mut c_void,
    space: DXGI_COLOR_SPACE_TYPE,
) -> HRESULT {
    // SAFETY: ORIG_SET_COLOR_SPACE held the slot's previous entry before the patch.
    let result = unsafe {
        let orig: SetColorSpaceFn = std::mem::transmute(ORIG_SET_COLOR_SPACE.load(SeqCst));
        orig(this, space)
    };
    if result.is_ok() {
        COLOR_SPACE.store(space.0 as u32, SeqCst);
    }
    result
}

/// After a panic in a cover hook: the cover goes idle for good, so the screen is never left
/// covered. No logging here (game thread).
fn break_cover() {
    BROKEN.store(true, SeqCst);
    STATE.store(IDLE, SeqCst);
    REVEAL.store(REVEAL_FREE, SeqCst);
}

/// [`on_present`] inside `catch_unwind`, skipped once the cover is broken.
///
/// # Safety
/// As [`on_present`].
unsafe fn guarded_present(this: *mut c_void) {
    if BROKEN.load(SeqCst) {
        return;
    }
    // SAFETY: per the contract.
    let run = std::panic::AssertUnwindSafe(|| unsafe { on_present(this) });
    if std::panic::catch_unwind(run).is_err() {
        break_cover();
    }
}

unsafe extern "system" fn present_hook(this: *mut c_void, sync: u32, flags: u32) -> HRESULT {
    if flags & PRESENT_TEST == 0 {
        // SAFETY: `this` is the swap chain being presented.
        unsafe { guarded_present(this) };
    }
    // SAFETY: ORIG_PRESENT held the slot's previous entry before the patch.
    unsafe {
        let orig: PresentFn = std::mem::transmute(ORIG_PRESENT.load(SeqCst));
        orig(this, sync, flags)
    }
}

unsafe extern "system" fn present1_hook(
    this: *mut c_void,
    sync: u32,
    flags: u32,
    params: *const c_void,
) -> HRESULT {
    if flags & PRESENT_TEST == 0 {
        // SAFETY: `this` is the swap chain being presented.
        unsafe { guarded_present(this) };
    }
    // SAFETY: ORIG_PRESENT1 held the slot's previous entry before the patch.
    unsafe {
        let orig: Present1Fn = std::mem::transmute(ORIG_PRESENT1.load(SeqCst));
        orig(this, sync, flags, params)
    }
}

/// Queues that are not the cover's (other types, other devices, or a second direct queue), so
/// the ExecuteCommandLists hook does not query them again.
static OTHER_QUEUES: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static OTHER_QUEUE_NEXT: AtomicUsize = AtomicUsize::new(0);

fn remember_other_queue(address: usize) {
    let slot = OTHER_QUEUE_NEXT.fetch_add(1, SeqCst) % OTHER_QUEUES.len();
    if let Some(entry) = OTHER_QUEUES.get(slot) {
        entry.store(address, SeqCst);
    }
}

/// The first direct queue is taken; a later one replaces it only if it submits on the Present
/// thread and the current one was never seen there. Our list must run on the queue that renders
/// the frame being presented.
fn takes_queue(current: usize, on_present_thread: bool, current_on_present_thread: bool) -> bool {
    current == 0 || (on_present_thread && !current_on_present_thread)
}

/// Remembers the game's direct queue (game submit threads; after the original call).
unsafe extern "system" fn execute_hook(queue: *mut c_void, count: u32, lists: *const *mut c_void) {
    // SAFETY: ORIG_EXECUTE held the slot's previous entry before the patch.
    unsafe {
        let orig: ExecuteFn = std::mem::transmute(ORIG_EXECUTE.load(SeqCst));
        orig(queue, count, lists);
    }
    if BROKEN.load(SeqCst) {
        return;
    }
    // SAFETY: `queue` is the `this` of the call that just returned.
    let run = std::panic::AssertUnwindSafe(|| unsafe { note_queue(queue) });
    if std::panic::catch_unwind(run).is_err() {
        break_cover();
    }
}

/// [`execute_hook`]'s own part: keeps the game's direct queue.
///
/// # Safety
/// `queue` is the `this` of an `ExecuteCommandLists` call that just returned.
unsafe fn note_queue(queue: *mut c_void) {
    let address = queue as usize;
    let current = QUEUE.load(SeqCst);
    if address != current && OTHER_QUEUES.iter().any(|q| q.load(SeqCst) == address) {
        return;
    }
    // SAFETY: reads the calling thread's id; no other effect.
    let on_present_thread = unsafe { GetCurrentThreadId() } == PRESENT_TID.load(SeqCst);
    if address == current {
        if on_present_thread {
            QUEUE_ON_PRESENT_THREAD.store(true, SeqCst);
        }
        return;
    }
    // SAFETY: `queue` is the `this` of the call that just returned.
    let Some(borrowed) = (unsafe { ID3D12CommandQueue::from_raw_borrowed(&queue) }) else {
        return;
    };
    // SAFETY: GetDesc/GetDevice on a live queue.
    unsafe {
        if borrowed.GetDesc().Type != D3D12_COMMAND_LIST_TYPE_DIRECT {
            remember_other_queue(address);
            return;
        }
        let mut device: Option<ID3D12Device> = None;
        if borrowed.GetDevice(&mut device).is_err() {
            return;
        }
        let Some(device) = device else {
            return;
        };
        let raw = device.as_raw() as usize;
        let known = DEVICE.load(SeqCst);
        if known == 0 {
            if DEVICE.compare_exchange(0, raw, SeqCst, SeqCst).is_ok() {
                std::mem::forget(device);
            }
        } else if known != raw {
            remember_other_queue(address);
            return;
        }
    }
    let takes = takes_queue(
        current,
        on_present_thread,
        QUEUE_ON_PRESENT_THREAD.load(SeqCst),
    );
    let exchanged = takes
        && QUEUE
            .compare_exchange(current, address, SeqCst, SeqCst)
            .is_ok();
    match queue_choice(takes, exchanged) {
        QueueChoice::Taken => {
            QUEUE_ON_PRESENT_THREAD.store(on_present_thread, SeqCst);
            if current != 0 {
                remember_other_queue(current);
            }
        }
        QueueChoice::Other => remember_other_queue(address),
        QueueChoice::Retry => {}
    }
}

/// What [`note_queue`] does with a direct queue of the game's device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QueueChoice {
    Taken,
    /// Not the cover's: never queried again.
    Other,
    /// Lost the exchange to another submit: decided again on this queue's next submit.
    Retry,
}

fn queue_choice(takes: bool, exchanged: bool) -> QueueChoice {
    match (takes, exchanged) {
        (true, true) => QueueChoice::Taken,
        (true, false) => QueueChoice::Retry,
        (false, _) => QueueChoice::Other,
    }
}

// ---- Install (our thread) ----

/// Replaces `vtable[slot]` with `hook` and returns the previous entry (8-byte aligned store);
/// leaves a slot that already holds `hook`.
///
/// # Safety
/// `vtable` is a live COM vtable with at least `slot + 1` entries.
unsafe fn patch(
    vtable: *mut usize,
    slot: usize,
    hook: usize,
    orig: &AtomicUsize,
) -> Result<(), String> {
    // SAFETY: per the contract; the page is made writable for one aligned store.
    unsafe {
        let entry = vtable.add(slot);
        if *entry == hook {
            return Ok(());
        }
        let mut old = PAGE_PROTECTION_FLAGS(0);
        VirtualProtect(entry as *const c_void, 8, PAGE_READWRITE, &mut old)
            .map_err(|e| format!("VirtualProtect: {e}"))?;
        orig.store(*entry, SeqCst);
        std::ptr::write_volatile(entry, hook);
        let mut restored = PAGE_PROTECTION_FLAGS(0);
        let _ = VirtualProtect(entry as *const c_void, 8, old, &mut restored);
    }
    Ok(())
}

type CreateDeviceFn = unsafe extern "system" fn(
    *mut c_void,
    windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL,
    *const GUID,
    *mut *mut c_void,
) -> HRESULT;
type CreateFactoryFn = unsafe extern "system" fn(u32, *const GUID, *mut *mut c_void) -> HRESULT;

/// A device on the default adapter (d3d12.dll loaded at run time, never imported).
fn create_device() -> Result<ID3D12Device, String> {
    // SAFETY: a system DLL export with its documented signature; the out pointer is local and
    // owned by the returned interface.
    unsafe {
        let d3d12 = LoadLibraryW(w!("d3d12.dll")).map_err(|e| format!("d3d12.dll: {e}"))?;
        let create_device: CreateDeviceFn = std::mem::transmute(
            GetProcAddress(d3d12, s!("D3D12CreateDevice")).ok_or("no D3D12CreateDevice")?,
        );
        let mut raw = std::ptr::null_mut();
        create_device(
            std::ptr::null_mut(),
            D3D_FEATURE_LEVEL_11_0,
            &ID3D12Device::IID,
            &mut raw,
        )
        .ok()
        .map_err(|e| format!("D3D12CreateDevice: {e}"))?;
        Ok(ID3D12Device::from_raw(raw))
    }
}

/// Patches the hooks in through throw-away objects whose vtables are shared with the game's.
fn hook_vtables() -> Result<(), String> {
    let device = create_device()?;
    // SAFETY: system DLL exports with their documented signatures; the throw-away device, queue,
    // factory, window and swap chain are released before returning; vtables are patched one
    // aligned entry at a time.
    unsafe {
        let dxgi = LoadLibraryW(w!("dxgi.dll")).map_err(|e| format!("dxgi.dll: {e}"))?;
        let create_factory: CreateFactoryFn = std::mem::transmute(
            GetProcAddress(dxgi, s!("CreateDXGIFactory2")).ok_or("no CreateDXGIFactory2")?,
        );
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })
            .map_err(|e| format!("CreateCommandQueue: {e}"))?;
        let mut raw = std::ptr::null_mut();
        create_factory(0, &IDXGIFactory2::IID, &mut raw)
            .ok()
            .map_err(|e| format!("CreateDXGIFactory2: {e}"))?;
        let factory = IDXGIFactory2::from_raw(raw);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("er-cover-probe"),
            WS_OVERLAPPED,
            0,
            0,
            64,
            64,
            None,
            None,
            None,
            None,
        )
        .map_err(|e| format!("probe window: {e}"))?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: 64,
            Height: 64,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        let swap = factory.CreateSwapChainForHwnd(&queue, window, &desc, None, None);
        let result = match &swap {
            Ok(swap) => {
                let swap_vtable = *(swap.as_raw() as *const *mut usize);
                let queue_vtable = *(queue.as_raw() as *const *mut usize);
                patch(
                    swap_vtable,
                    SLOT_PRESENT,
                    present_hook as *const () as usize,
                    &ORIG_PRESENT,
                )
                .and_then(|()| {
                    patch(
                        swap_vtable,
                        SLOT_PRESENT1,
                        present1_hook as *const () as usize,
                        &ORIG_PRESENT1,
                    )
                })
                .and_then(|()| {
                    // The IDXGISwapChain3 view of the same object (its vtable holds slot 38).
                    let swap3 = swap
                        .cast::<IDXGISwapChain3>()
                        .map_err(|e| format!("IDXGISwapChain3: {e}"))?;
                    patch(
                        *(swap3.as_raw() as *const *mut usize),
                        SLOT_SET_COLOR_SPACE1,
                        set_color_space_hook as *const () as usize,
                        &ORIG_SET_COLOR_SPACE,
                    )
                })
                .and_then(|()| {
                    patch(
                        queue_vtable,
                        SLOT_EXECUTE,
                        execute_hook as *const () as usize,
                        &ORIG_EXECUTE,
                    )
                })
            }
            Err(e) => Err(format!("CreateSwapChainForHwnd: {e}")),
        };
        drop(swap);
        let _ = DestroyWindow(window);
        result
    }
}

/// Once, from one of our threads after the game created its swap chain; never from `DllMain` or a
/// game thread.
pub(crate) fn install() -> Result<(), String> {
    let _lock = INSTALL_LOCK
        .lock()
        .map_err(|_| "cover install lock poisoned")?;
    if INSTALLED.load(SeqCst) {
        return Ok(());
    }
    now_us();
    let shaders = compile_shaders()?;
    hook_vtables()?;
    std::thread::Builder::new()
        .name("er-cover".into())
        .spawn(move || {
            let run = std::panic::AssertUnwindSafe(|| render::worker(shaders));
            if std::panic::catch_unwind(run).is_err() {
                break_cover();
                log::note("cover: internal error in the cover worker; using the black fade");
            }
        })
        .map_err(|e| format!("cover worker: {e}"))?;
    INSTALLED.store(true, SeqCst);
    log::note("cover: hooks installed; device objects build after the next Present");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cover_counts_as_covered_only_after_a_drawn_opaque_frame() {
        assert!(becomes_covered(ENVELOP, true, 1.0));
        assert!(!becomes_covered(ENVELOP, false, 1.0), "skipped frame");
        assert!(!becomes_covered(ENVELOP, true, 0.99), "still coming in");
        assert!(
            !becomes_covered(DISSIPATE, true, 1.0),
            "a dissipate raced it"
        );
    }

    #[test]
    fn a_covered_screen_clears_by_itself_at_the_hold_limit() {
        assert!(!hold_expired(COVERED, HOLD_LIMIT_US - 1, 0));
        assert!(hold_expired(COVERED, HOLD_LIMIT_US, 0));
        assert!(!hold_expired(ENVELOP, HOLD_LIMIT_US, 0), "not covered yet");
        assert!(!hold_expired(COVERED, 10, 20), "clock behind the mark");
    }

    #[test]
    fn a_racing_dissipate_never_moves_the_fade_in() {
        // The envelop's own pair is used while it comes in; the clearing's start is elsewhere.
        ENVELOP_START.store(100, SeqCst);
        ENVELOP_LEN.store(50, SeqCst);
        PHASE_START.store(9_000, SeqCst);
        PHASE_LEN.store(10, SeqCst);
        assert_eq!(phase_of(ENVELOP), (100, 50));
        assert_eq!(phase_of(DISSIPATE), (9_000, 10));
    }

    #[test]
    fn the_first_direct_queue_is_kept_unless_the_frame_comes_from_another() {
        assert!(takes_queue(0, false, false), "first queue");
        assert!(
            !takes_queue(0x10, false, false),
            "not on the Present thread"
        );
        assert!(
            takes_queue(0x10, true, false),
            "renders the presented frame"
        );
        assert!(!takes_queue(0x10, true, true), "current one already does");
    }

    #[test]
    fn a_queue_that_loses_the_exchange_is_decided_again_not_written_off() {
        assert_eq!(queue_choice(true, true), QueueChoice::Taken);
        assert_eq!(
            queue_choice(true, false),
            QueueChoice::Retry,
            "another submit won the race: the Present thread's queue may still replace it"
        );
        assert_eq!(queue_choice(false, false), QueueChoice::Other);
    }
}
