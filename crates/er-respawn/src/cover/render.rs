//! Device objects (built on our worker thread) and the per-frame recording (game render thread).
//!
//! Each look is full-screen passes over the back buffer:
//! - the Grace lights: dual-source blending (`back buffer = light + back buffer x keep`), plus a
//!   brightening light-up pass behind the wave. The frame is copied only when `copies_frame`
//!   says so;
//! - the fogs (`ps_gate`): one alpha-blended pass reading two sheets that `ps_gate_bake` draws
//!   once per renderer; never copied;
//! - black: plain black alpha-blended over the frame.
//!
//! VRAM: one frame-sized copy and the 1024x1024 RG8 sheets (2 MB).

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use er_patch::log;
use windows::Win32::Foundation::{E_POINTER, E_UNEXPECTED, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGISwapChain, IDXGISwapChain3};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{HRESULT, Interface, PCSTR, s, w};

use super::control::spark_anchor;
use super::look::Look;
use super::state::*;
use super::timeline::{
    CONSTANT_COUNT, Constants, GRACE_FINAL_RAY_S, Plan, banner_alpha, grace_wave_runs,
};

/// Screen position of the character in the third-person camera (uv), where the flame burns and
/// the fog closes in.
const FOCUS: [f32; 2] = [0.5, 0.56];
/// Size and format of the fogs' sheets (r veins, g clouds).
const GATE_SIZE: u32 = 1024;
const GATE_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8_UNORM;
/// Descriptors (`shaders/common.hlsl`): SRV 0 the frame copy (t0), 1 the fogs' sheets (t1); RTV 0
/// the back buffer, 1 the sheets.
const DESCRIPTORS: u32 = 2;
const GATE_SLOT: usize = 1;
/// Command allocator / list pairs in flight. A busy slot skips that frame's cover; 5 covers the
/// game's frame latency with margin.
const RING: usize = 5;
/// `D3DCOMPILE_OPTIMIZATION_LEVEL3`.
const COMPILE_O3: u32 = 1 << 15;
/// A replaced renderer is leaked if the Present hooks or the GPU still use it after this long.
const RETIRE_LIMIT: Duration = Duration::from_secs(2);
/// How often the worker checks whether the back buffer changed.
const WORKER_POLL: Duration = Duration::from_millis(200);
/// With no Present through the hooks this long after install, the worker says why every cover
/// will use the black fade (a swap-chain wrapper may keep the game's Presents from the hooks).
const NO_PRESENT_NOTE_AFTER: Duration = Duration::from_secs(10);

pub(super) fn no_present_note_due(presents: u32, since_install: Duration, noted: bool) -> bool {
    !noted && presents == 0 && since_install >= NO_PRESENT_NOTE_AFTER
}

/// Our threads only.
pub(super) fn set_error(message: &str) {
    log::note(&format!("cover: {message}"));
}

// ---- Back buffer key ----

/// Bit of a back-buffer key set when the back buffer holds HDR10 (PQ) values.
const HDR10_BIT: u64 = 1 << 63;

/// Packs a back buffer's format, size and HDR10 colour space into one atomic value (0 = none).
pub(super) fn pack(format: DXGI_FORMAT, width: u64, height: u32, hdr10: bool) -> u64 {
    ((format.0 as u64 & 0x7fff) << 48)
        | ((width & 0xff_ffff) << 24)
        | (u64::from(height) & 0xff_ffff)
        | if hdr10 { HDR10_BIT } else { 0 }
}

/// Inverse of [`pack`] for the format and size.
pub(super) fn unpack(key: u64) -> (DXGI_FORMAT, u32, u32) {
    (
        DXGI_FORMAT(((key >> 48) & 0x7fff) as i32),
        ((key >> 24) & 0xff_ffff) as u32,
        (key & 0xff_ffff) as u32,
    )
}

pub(super) fn hdr10_of(key: u64) -> bool {
    key & HDR10_BIT != 0
}

/// How the back buffer encodes colour (the shaders' c2.z, `shaders/common.hlsl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Encoding {
    /// sRGB-encoded values (SDR).
    Srgb,
    /// Linear scRGB values (FP16).
    Linear,
    /// HDR10: PQ values in BT.2020 primaries.
    Pq,
}

impl Encoding {
    fn shader_value(self) -> f32 {
        match self {
            Encoding::Srgb => 0.0,
            Encoding::Linear => 1.0,
            Encoding::Pq => 2.0,
        }
    }
}

/// sRGB white on an HDR10 back buffer (nits): the BT.2408 reference white. The game's own HDR
/// brightness settings are not read.
pub(super) const HDR_PAPER_WHITE_NITS: f32 = 203.0;

/// Back-buffer formats the pass is built for, and their encoding; `hdr10` is the swap chain's
/// colour space (only 10-bit back buffers carry HDR10).
fn supported(format: DXGI_FORMAT, hdr10: bool) -> Option<Encoding> {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM => Some(Encoding::Srgb),
        DXGI_FORMAT_R10G10B10A2_UNORM if hdr10 => Some(Encoding::Pq),
        DXGI_FORMAT_R10G10B10A2_UNORM => Some(Encoding::Srgb),
        DXGI_FORMAT_R16G16B16A16_FLOAT => Some(Encoding::Linear),
        _ => None,
    }
}

/// Only a 10-bit back buffer holds HDR10: by the colour space the game last set (`set_space`),
/// else ([`NO_COLOR_SPACE`]: the game set it before the hooks went in) by whether its display
/// runs in HDR.
pub(super) fn is_hdr10(format: DXGI_FORMAT, set_space: u32, display_hdr: bool) -> bool {
    format == DXGI_FORMAT_R10G10B10A2_UNORM
        && if set_space == NO_COLOR_SPACE {
            display_hdr
        } else {
            set_space == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020.0 as u32
        }
}

/// [`is_hdr10`] with the hooks' current view.
pub(super) fn hdr10_now(format: DXGI_FORMAT) -> bool {
    is_hdr10(format, COLOR_SPACE.load(SeqCst), DISPLAY_HDR.load(SeqCst))
}

// ---- Shaders ----

/// Compiled shader bytecode (the root signature is embedded in each).
pub(super) struct Shaders {
    vs: Vec<u8>,
    grace: Vec<u8>,
    grace_light: Vec<u8>,
    gate: Vec<u8>,
    gate_bake: Vec<u8>,
    black: Vec<u8>,
}

/// The shader source: the shared part, then each look's (`shaders/*.hlsl` without comments,
/// joined by `build.rs`).
const SOURCE: &str = include_str!(concat!(env!("OUT_DIR"), "/cover.hlsl"));

type D3DCompileFn = unsafe extern "system" fn(
    *const c_void,
    usize,
    PCSTR,
    *const c_void,
    *mut c_void,
    PCSTR,
    PCSTR,
    u32,
    u32,
    *mut *mut c_void,
    *mut *mut c_void,
) -> HRESULT;

/// Copies a blob's bytes; takes ownership of the raw blob.
///
/// # Safety
/// `raw` is null or an `ID3DBlob` reference the caller owns.
unsafe fn blob_bytes(raw: *mut c_void) -> Vec<u8> {
    if raw.is_null() {
        return Vec::new();
    }
    // SAFETY: `raw` is an owned ID3DBlob; its buffer is valid for its size while it lives.
    unsafe {
        let blob = ID3DBlob::from_raw(raw);
        std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
            .to_vec()
    }
}

/// Compiles the shaders with the system's `d3dcompiler_47.dll` (our threads only).
pub(super) fn compile_shaders() -> Result<Shaders, String> {
    // SAFETY: loads a system DLL and looks up one export with the documented signature.
    let compile: D3DCompileFn = unsafe {
        let module =
            LoadLibraryW(w!("d3dcompiler_47.dll")).map_err(|e| format!("d3dcompiler_47: {e}"))?;
        let entry = GetProcAddress(module, s!("D3DCompile")).ok_or("no D3DCompile")?;
        std::mem::transmute::<unsafe extern "system" fn() -> isize, D3DCompileFn>(entry)
    };
    let one = |entry: PCSTR, target: PCSTR| compile_one(compile, entry, target);
    let ps = |entry: PCSTR| one(entry, s!("ps_5_0"));
    Ok(Shaders {
        vs: one(s!("vs_main"), s!("vs_5_0"))?,
        grace: ps(s!("ps_grace"))?,
        grace_light: ps(s!("ps_grace_light"))?,
        gate: ps(s!("ps_gate"))?,
        gate_bake: ps(s!("ps_gate_bake"))?,
        black: ps(s!("ps_black"))?,
    })
}

fn compile_one(compile: D3DCompileFn, entry: PCSTR, target: PCSTR) -> Result<Vec<u8>, String> {
    let (mut code, mut errors) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: the source is a live buffer of the given length; the outputs are owned blobs.
    let hr = unsafe {
        compile(
            SOURCE.as_ptr().cast(),
            SOURCE.len(),
            s!("cover"),
            std::ptr::null(),
            std::ptr::null_mut(),
            entry,
            target,
            COMPILE_O3,
            0,
            &mut code,
            &mut errors,
        )
    };
    // SAFETY: both are null or blobs D3DCompile handed over.
    let (code, errors) = unsafe { (blob_bytes(code), blob_bytes(errors)) };
    if hr.is_err() || code.is_empty() {
        return Err(format!(
            "shader compile {hr:?}: {}",
            String::from_utf8_lossy(&errors).trim()
        ));
    }
    Ok(code)
}

// ---- Renderer ----

/// Device objects for one back-buffer format and size.
pub(super) struct Renderer {
    device: ID3D12Device,
    root: ID3D12RootSignature,
    grace_pso: ID3D12PipelineState,
    grace_light_pso: ID3D12PipelineState,
    gate_pso: ID3D12PipelineState,
    gate_bake_pso: ID3D12PipelineState,
    black_pso: ID3D12PipelineState,
    /// The fogs' sheets (t1), and whether they were baked (on the first fog frame).
    gate_sheets: ID3D12Resource,
    gate_baked: AtomicBool,
    format: DXGI_FORMAT,
    encoding: Encoding,
    width: u32,
    height: u32,
    /// Copy of the back buffer (t0).
    copy: ID3D12Resource,
    /// [`DESCRIPTORS`] RTVs and shader-visible SRVs.
    rtv_heap: ID3D12DescriptorHeap,
    rtv_step: usize,
    srv_heap: ID3D12DescriptorHeap,
    allocators: [ID3D12CommandAllocator; RING],
    lists: [ID3D12GraphicsCommandList; RING],
    submit: [ID3D12CommandList; RING],
    fence: ID3D12Fence,
    /// Fence value each ring slot's last submission signals.
    pending: [AtomicU64; RING],
    next_fence: AtomicU64,
    frame: AtomicUsize,
}

fn bytecode(code: &[u8]) -> D3D12_SHADER_BYTECODE {
    D3D12_SHADER_BYTECODE {
        pShaderBytecode: code.as_ptr().cast(),
        BytecodeLength: code.len(),
    }
}

/// How a pass combines with its target (the back buffer's alpha is always kept).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Blend {
    /// Writes its output (the fogs' sheets bake).
    Replace,
    /// `src0 + dst * src1` per channel (dual source: the Grace lights).
    AddMultiply,
    /// `src * src.a + dst * (1 - src.a)` (the fogs).
    Alpha,
    /// `dst * src + dst` = `dst * (1 + src)`: brightens the frame in proportion to itself (the
    /// Grace wave's light-up). `src` is clamped to 0..1 on UNORM targets, so at most 2x.
    Brighten,
}

/// (source, destination); `None` for [`Blend::Replace`].
fn blend_factors(blend: Blend) -> Option<(D3D12_BLEND, D3D12_BLEND)> {
    match blend {
        Blend::Replace => None,
        Blend::AddMultiply => Some((D3D12_BLEND_ONE, D3D12_BLEND_SRC1_COLOR)),
        Blend::Alpha => Some((D3D12_BLEND_SRC_ALPHA, D3D12_BLEND_INV_SRC_ALPHA)),
        Blend::Brighten => Some((D3D12_BLEND_DEST_COLOR, D3D12_BLEND_ONE)),
    }
}

/// One pass's pipeline: `ps` over a full-screen triangle into one `format` target.
fn pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    (vs, ps): (&[u8], &[u8]),
    format: DXGI_FORMAT,
    blend: Blend,
) -> windows::core::Result<ID3D12PipelineState> {
    let mut target = D3D12_RENDER_TARGET_BLEND_DESC {
        RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
        ..Default::default()
    };
    if let Some((src, dst)) = blend_factors(blend) {
        target.BlendEnable = true.into();
        target.SrcBlend = src;
        target.DestBlend = dst;
        target.BlendOp = D3D12_BLEND_OP_ADD;
        target.SrcBlendAlpha = D3D12_BLEND_ZERO;
        target.DestBlendAlpha = D3D12_BLEND_ONE;
        target.BlendOpAlpha = D3D12_BLEND_OP_ADD;
    }
    let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
    formats[0] = format;
    let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        // SAFETY: a borrowed copy of the pointer; the descriptor never releases it.
        pRootSignature: unsafe { std::mem::transmute_copy(root) },
        VS: bytecode(vs),
        PS: bytecode(ps),
        BlendState: D3D12_BLEND_DESC {
            RenderTarget: [target; 8],
            ..Default::default()
        },
        SampleMask: u32::MAX,
        RasterizerState: D3D12_RASTERIZER_DESC {
            FillMode: D3D12_FILL_MODE_SOLID,
            CullMode: D3D12_CULL_MODE_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        },
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        NumRenderTargets: 1,
        RTVFormats: formats,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    };
    // SAFETY: the descriptor and the bytecode it points to outlive the call.
    unsafe { device.CreateGraphicsPipelineState(&desc) }
}

/// A texture in the default heap, starting as a pixel-shader resource.
fn texture(
    device: &ID3D12Device,
    format: DXGI_FORMAT,
    (width, height): (u32, u32),
    render_target: bool,
) -> windows::core::Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(width),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: if render_target {
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
        } else {
            D3D12_RESOURCE_FLAG_NONE
        },
        ..Default::default()
    };
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: plain descriptors on the stack; the out pointer is a local Option.
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
            None,
            &mut resource,
        )?;
    }
    resource.ok_or_else(|| windows::core::Error::from(E_POINTER))
}

/// `RING` objects made by `make`, or its first error.
fn ring<T>(
    mut make: impl FnMut(usize) -> windows::core::Result<T>,
) -> windows::core::Result<[T; RING]> {
    let items = (0..RING)
        .map(&mut make)
        .collect::<windows::core::Result<Vec<T>>>()?;
    items
        .try_into()
        .map_err(|_| windows::core::Error::from(E_UNEXPECTED))
}

/// Builds the device objects for back buffer `key` (our worker thread).
fn build(device: &ID3D12Device, shaders: &Shaders, key: u64) -> Result<Renderer, String> {
    let (format, width, height) = unpack(key);
    let encoding = supported(format, hdr10_of(key))
        .ok_or_else(|| format!("back buffer format {} not supported", format.0))?;
    let context = |what: &'static str| move |e: windows::core::Error| format!("{what}: {e}");
    // SAFETY: free-threaded device calls with descriptors that live on this stack; every object
    // created here is owned by the returned renderer.
    unsafe {
        let root: ID3D12RootSignature = device
            .CreateRootSignature(0, &shaders.vs)
            .map_err(context("root signature"))?;
        let vs = shaders.vs.as_slice();
        let pass = |ps: &[u8], target: DXGI_FORMAT, blend: Blend, what: &'static str| {
            pipeline(device, &root, (vs, ps), target, blend).map_err(context(what))
        };
        let grace_pso = pass(&shaders.grace, format, Blend::AddMultiply, "grace pipeline")?;
        let grace_light_pso = pass(
            &shaders.grace_light,
            format,
            Blend::Brighten,
            "grace light-up pipeline",
        )?;
        let gate_pso = pass(&shaders.gate, format, Blend::Alpha, "gate pipeline")?;
        let gate_bake_pso = pass(
            &shaders.gate_bake,
            GATE_FORMAT,
            Blend::Replace,
            "gate bake pipeline",
        )?;
        let black_pso = pass(&shaders.black, format, Blend::Alpha, "black pipeline")?;
        let copy =
            texture(device, format, (width, height), false).map_err(context("frame copy"))?;
        let gate_sheets = texture(device, GATE_FORMAT, (GATE_SIZE, GATE_SIZE), true)
            .map_err(context("gate sheets"))?;
        let rtv_heap: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: DESCRIPTORS,
                ..Default::default()
            })
            .map_err(context("RTV heap"))?;
        let srv_heap: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: DESCRIPTORS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                ..Default::default()
            })
            .map_err(context("SRV heap"))?;
        let rtv_step =
            device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize;
        let srv_step = device
            .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
            as usize;
        let srv_start = srv_heap.GetCPUDescriptorHandleForHeapStart();
        let rtv_start = rtv_heap.GetCPUDescriptorHandleForHeapStart();
        for (index, resource) in [&copy, &gate_sheets].into_iter().enumerate() {
            device.CreateShaderResourceView(
                resource,
                None,
                D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: srv_start.ptr + index * srv_step,
                },
            );
        }
        device.CreateRenderTargetView(
            &gate_sheets,
            None,
            D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: rtv_start.ptr + GATE_SLOT * rtv_step,
            },
        );
        let allocators: [ID3D12CommandAllocator; RING] =
            ring(|_| device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT))
                .map_err(context("command allocator"))?;
        let lists: [ID3D12GraphicsCommandList; RING] = ring(|slot| {
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                &allocators[slot],
                &grace_pso,
            )?;
            list.Close()?;
            Ok(list)
        })
        .map_err(context("command list"))?;
        let submit: [ID3D12CommandList; RING] =
            ring(|slot| lists[slot].cast()).map_err(context("command list interface"))?;
        let fence: ID3D12Fence = device
            .CreateFence(0, D3D12_FENCE_FLAG_NONE)
            .map_err(context("fence"))?;
        Ok(Renderer {
            device: device.clone(),
            root,
            grace_pso,
            grace_light_pso,
            gate_pso,
            gate_bake_pso,
            black_pso,
            gate_sheets,
            gate_baked: AtomicBool::new(false),
            format,
            encoding,
            width,
            height,
            copy,
            rtv_heap,
            rtv_step,
            srv_heap,
            allocators,
            lists,
            submit,
            fence,
            pending: std::array::from_fn(|_| AtomicU64::new(0)),
            next_fence: AtomicU64::new(0),
            frame: AtomicUsize::new(0),
        })
    }
}

/// Worker thread: builds device objects whenever the back buffer changes while no cover is
/// shown, and retires the replaced ones.
pub(super) fn worker(shaders: Shaders) {
    let installed = Instant::now();
    let mut no_present_noted = false;
    let mut broken_noted = false;
    loop {
        std::thread::sleep(WORKER_POLL);
        if BROKEN.load(SeqCst) {
            // A hook panicked on a game thread, which does not log: say it once from here.
            if !broken_noted {
                broken_noted = true;
                log::note("cover: internal error in a frame hook; using the black fade");
            }
            continue;
        }
        if no_present_note_due(PRESENTS.load(SeqCst), installed.elapsed(), no_present_noted) {
            no_present_noted = true;
            log::note(
                "cover: no frame has reached the cover's hooks; every effect uses the black \
                 fade (a swap-chain wrapper such as ReShade or Special K can cause this)",
            );
        }
        let key = WANT.load(SeqCst);
        let device = DEVICE.load(SeqCst);
        if super::control::showing()
            || device == 0
            || key == 0
            || key == BUILT.load(SeqCst)
            || key == FAILED.load(SeqCst)
        {
            continue;
        }
        let raw = device as *mut c_void;
        // SAFETY: DEVICE holds a reference taken from the game's swap chain or queue.
        let Some(device) = (unsafe { ID3D12Device::from_raw_borrowed(&raw) }) else {
            continue;
        };
        match build(device, &shaders, key) {
            Ok(renderer) => {
                let new = Box::into_raw(Box::new(renderer)) as usize;
                let old = RENDERER.swap(new, SeqCst);
                BUILT.store(key, SeqCst);
                let (format, width, height) = unpack(key);
                let space = match COLOR_SPACE.load(SeqCst) {
                    NO_COLOR_SPACE => "not set since the hooks".to_owned(),
                    space => space.to_string(),
                };
                log::note(&format!(
                    "cover: ready for {width}x{height} format {} ({}; swap-chain colour space \
                     {space}, display HDR {})",
                    format.0,
                    if hdr10_of(key) { "HDR10" } else { "SDR" },
                    DISPLAY_HDR.load(SeqCst)
                ));
                retire(old);
            }
            Err(error) => {
                FAILED.store(key, SeqCst);
                set_error(&error);
            }
        }
    }
}

/// Frees a replaced renderer once no Present uses it and the GPU is done with it; leaks it if
/// either does not happen within [`RETIRE_LIMIT`].
fn retire(old: usize) {
    if old == 0 {
        return;
    }
    let deadline = Instant::now() + RETIRE_LIMIT;
    // SAFETY: `old` came from Box::into_raw and is no longer published.
    let old = unsafe { Box::from_raw(old as *mut Renderer) };
    // The caller swapped RENDERER before this call, and `draw` raises BUSY before it loads
    // RENDERER (all SeqCst). Once BUSY reads 0 after the swap, no draw can still hold or pick up
    // `old`, so `next_fence` is final.
    while BUSY.load(SeqCst) != 0 {
        if Instant::now() >= deadline {
            std::mem::forget(old);
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let last = old.next_fence.load(SeqCst);
    // SAFETY: the fence is alive (owned by `old`).
    while unsafe { old.fence.GetCompletedValue() } < last {
        if Instant::now() >= deadline {
            std::mem::forget(old);
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ---- Drawing (game render thread) ----

fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed copy of the pointer; the barrier never releases it.
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

/// Counts a Present hook using [`RENDERER`] for its lifetime (see [`retire`]).
struct BusyGuard;

impl BusyGuard {
    fn enter() -> Self {
        BUSY.fetch_add(1, SeqCst);
        Self
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        BUSY.fetch_sub(1, SeqCst);
    }
}

/// Whether this frame is copied for the shaders. Grace: while it comes in, and while the wave
/// runs (the colour returns behind it). The fogs and black never.
pub(super) fn copies_frame(look: Look, plan: &Plan, wave: bool) -> bool {
    match look {
        Look::Grace => plan.phase < 0.5 || wave,
        // The veil keeps the death scene: copied while the cover comes in, frozen before the
        // game's black plate can show in it (the plate snaps at fade-in progress 0.85).
        Look::GraceVeil => plan.phase < 0.5 && plan.progress < VEIL_FREEZE,
        Look::GreyFog | Look::GoldFog | Look::Black => false,
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Clocks {
    /// The cover clock now (µs).
    pub(super) now: u64,
    /// Seconds since the cover started, seconds held covered.
    pub(super) time: f32,
    pub(super) held: f32,
}

/// The pass's c3.z for `look` (see `Constants::look_param`).
fn look_param(look: Look) -> f32 {
    match look {
        Look::Grace | Look::GraceVeil => PHASE_LEN.load(SeqCst) as f32 * 1e-6,
        Look::GreyFog | Look::GoldFog => look.palette(),
        Look::Black => 0.0,
    }
}

/// The veil's frame copy stops refreshing at this fade-in progress (before the black plate's snap
/// at 0.85), so it keeps the death scene for the rest of the cover.
const VEIL_FREEZE: f32 = 0.8;

/// Grace: the final ray's travel (s): none with fast cover (no waits of our own).
fn final_ray() -> f32 {
    if FAST_COVER.load(SeqCst) {
        0.0
    } else {
        GRACE_FINAL_RAY_S
    }
}

/// The root constants for one frame (every pass of it).
pub(super) fn constants(
    look: Look,
    plan: &Plan,
    clocks: Clocks,
    (width, height, encoding): (u32, u32, Encoding),
    copied: bool,
) -> Constants {
    let grace = look.is_grace_story();
    let mut c = Constants {
        time: clocks.time,
        progress: plan.progress,
        phase: plan.phase,
        aspect: width as f32 / height.max(1) as f32,
        focus: FOCUS,
        encoding: encoding.shader_value(),
        paper_white: if encoding == Encoding::Pq {
            HDR_PAPER_WHITE_NITS
        } else {
            0.0
        },
        frame_copied: if copied { 1.0 } else { 0.0 },
        look_param: look_param(look),
        held: clocks.held,
        ..Constants::default()
    };
    if look.is_fog() {
        c.seed = SEED.load(SeqCst) as f32 * 0.37;
    }
    if grace {
        c.anchor = spark_anchor(clocks.now);
        c.slow = CLEAR_SLOW.load(SeqCst) as f32;
        c.final_ray = final_ray();
        c.banner = banner_alpha(BANNER_AT.load(SeqCst), clocks.now);
        c.veil = if look == Look::GraceVeil { 1.0 } else { 0.0 };
    }
    c
}

/// Records and submits one cover frame on the game's queue; false when nothing was submitted.
///
/// # Safety
/// `swap` is the swap chain whose Present is being called.
pub(super) unsafe fn draw(swap: &IDXGISwapChain, look: Look, plan: &Plan, clocks: Clocks) -> bool {
    let _busy = BusyGuard::enter();
    let renderer = RENDERER.load(SeqCst);
    let queue = QUEUE.load(SeqCst) as *mut c_void;
    if renderer == 0 || queue.is_null() {
        return false;
    }
    // SAFETY: published renderers are only freed after BUSY drops to 0 (`retire`).
    let r = unsafe { &*(renderer as *const Renderer) };
    // SAFETY: QUEUE is the game's live direct queue on the renderer's device (captured in the
    // ExecuteCommandLists hook).
    let Some(queue) = (unsafe { ID3D12CommandQueue::from_raw_borrowed(&queue) }) else {
        return false;
    };
    // SAFETY: COM calls on the live swap chain inside its Present call.
    let back = unsafe {
        let Ok(swap3) = swap.cast::<IDXGISwapChain3>() else {
            return false;
        };
        swap.GetBuffer::<ID3D12Resource>(swap3.GetCurrentBackBufferIndex())
    };
    let Ok(back) = back else {
        return false;
    };
    // SAFETY: GetDesc only reads the resource description.
    let desc = unsafe { back.GetDesc() };
    let hdr10 = hdr10_now(desc.Format);
    if desc.Format != r.format
        || desc.Width != u64::from(r.width)
        || desc.Height != r.height
        || hdr10 != (r.encoding == Encoding::Pq)
    {
        WANT.store(pack(desc.Format, desc.Width, desc.Height, hdr10), SeqCst);
        return false;
    }
    let slot = r.frame.fetch_add(1, SeqCst) % RING;
    let (Some(allocator), Some(list), Some(submit), Some(pending)) = (
        r.allocators.get(slot),
        r.lists.get(slot),
        r.submit.get(slot),
        r.pending.get(slot),
    ) else {
        return false;
    };
    // SAFETY: the fence is alive; GetCompletedValue only reads it.
    if unsafe { r.fence.GetCompletedValue() } < pending.load(SeqCst) {
        return false;
    }
    let wave = look.is_grace_story()
        && grace_wave_runs(
            plan,
            clocks.held,
            PHASE_LEN.load(SeqCst) as f32 * 1e-6,
            final_ray(),
        );
    let copied = copies_frame(look, plan, wave);
    let constants = constants(look, plan, clocks, (r.width, r.height, r.encoding), copied);
    let bake = look.is_fog() && !r.gate_baked.load(SeqCst);
    let frame = Frame {
        look,
        constants: &constants,
        copied,
        light_up: wave,
        bake,
    };
    // SAFETY: the allocator's previous list finished on the GPU (fence checked above); all
    // objects recorded are owned by the renderer or are the back buffer being presented, which
    // is returned to PRESENT before submission.
    let recorded = unsafe {
        allocator
            .Reset()
            .and_then(|()| list.Reset(allocator, &r.grace_pso))
            .and_then(|()| record(r, list, &back, &frame))
    };
    if recorded.is_err() {
        // SAFETY: closing a list that failed mid-recording so the allocator can be reset later.
        let _ = unsafe { list.Close() };
        return false;
    }
    let value = r.next_fence.fetch_add(1, SeqCst) + 1;
    // SAFETY: the game's queue is free-threaded; the list is closed and its objects live.
    unsafe {
        queue.ExecuteCommandLists(&[Some(submit.clone())]);
        if bake {
            // Later frames on this queue run after this one: the sheets are ready for them.
            r.gate_baked.store(true, SeqCst);
        }
        if queue.Signal(&r.fence, value).is_err() {
            // Never wait on a value that will not be signalled.
            pending.store(0, SeqCst);
            return true;
        }
    }
    pending.store(value, SeqCst);
    true
}

struct Frame<'a> {
    look: Look,
    constants: &'a Constants,
    copied: bool,
    /// Grace: the wave's light-up pass draws after the main pass.
    light_up: bool,
    /// Fogs: the sheets are baked first (once per renderer).
    bake: bool,
}

impl Renderer {
    /// RTV `index` (0 the back buffer, [`GATE_SLOT`] the fogs' sheets).
    fn rtv(&self, index: usize) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        // SAFETY: reads the heap's start handle; the heap is alive.
        let start = unsafe { self.rtv_heap.GetCPUDescriptorHandleForHeapStart() };
        D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: start.ptr + index * self.rtv_step,
        }
    }

    fn pso(&self, look: Look) -> &ID3D12PipelineState {
        match look {
            Look::Grace | Look::GraceVeil => &self.grace_pso,
            Look::GreyFog | Look::GoldFog => &self.gate_pso,
            Look::Black => &self.black_pso,
        }
    }
}

/// Sets a full-target viewport and scissor of `width` x `height`.
///
/// # Safety
/// `list` is open for recording.
unsafe fn viewport(list: &ID3D12GraphicsCommandList, width: u32, height: u32) {
    // SAFETY: recording calls on an open list, per the contract.
    unsafe {
        list.RSSetViewports(&[D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: width as f32,
            Height: height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]);
        list.RSSetScissorRects(&[RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        }]);
    }
}

/// Records one cover frame on `back` (in PRESENT state before and after) and closes `list`.
///
/// # Safety
/// `list` was just reset; `back` has the renderer's format and size and is not in use by another
/// queue during this submission.
unsafe fn record(
    r: &Renderer,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    frame: &Frame,
) -> windows::core::Result<()> {
    let present = D3D12_RESOURCE_STATE_PRESENT;
    let shader = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
    let target = D3D12_RESOURCE_STATE_RENDER_TARGET;
    let copy_source = D3D12_RESOURCE_STATE_COPY_SOURCE;
    let constants = |list: &ID3D12GraphicsCommandList, c: &Constants| {
        // SAFETY: an open list; the constants live on the caller's stack for the call.
        unsafe {
            list.SetGraphicsRoot32BitConstants(0, CONSTANT_COUNT, (c as *const Constants).cast(), 0)
        };
    };
    // SAFETY: recording calls on an open list, per the contract.
    unsafe {
        list.SetGraphicsRootSignature(&r.root);
        list.SetDescriptorHeaps(&[Some(r.srv_heap.clone())]);
        list.SetGraphicsRootDescriptorTable(1, r.srv_heap.GetGPUDescriptorHandleForHeapStart());
        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        if frame.copied {
            list.ResourceBarrier(&[
                transition(back, present, copy_source),
                transition(&r.copy, shader, D3D12_RESOURCE_STATE_COPY_DEST),
            ]);
            list.CopyResource(&r.copy, back);
            list.ResourceBarrier(&[
                transition(&r.copy, D3D12_RESOURCE_STATE_COPY_DEST, shader),
                transition(back, copy_source, target),
            ]);
        } else {
            list.ResourceBarrier(&[transition(back, present, target)]);
        }
        if frame.bake {
            // The fogs' sheets, once: then they are only read.
            list.ResourceBarrier(&[transition(&r.gate_sheets, shader, target)]);
            list.SetPipelineState(&r.gate_bake_pso);
            viewport(list, GATE_SIZE, GATE_SIZE);
            let rtv = r.rtv(GATE_SLOT);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            constants(list, frame.constants);
            list.DrawInstanced(3, 1, 0, 0);
            list.ResourceBarrier(&[transition(&r.gate_sheets, target, shader)]);
        }
        let rtv = r.rtv(0);
        r.device.CreateRenderTargetView(back, None, rtv);
        list.SetPipelineState(r.pso(frame.look));
        viewport(list, r.width, r.height);
        list.OMSetRenderTargets(1, Some(&rtv), false, None);
        constants(list, frame.constants);
        list.DrawInstanced(3, 1, 0, 0);
        if frame.light_up {
            list.SetPipelineState(&r.grace_light_pso);
            list.DrawInstanced(3, 1, 0, 0);
        }
        list.ResourceBarrier(&[transition(back, target, present)]);
        list.Close()
    }
}

#[cfg(test)]
mod preview;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_present_is_reported_once_after_the_wait() {
        let after = NO_PRESENT_NOTE_AFTER;
        assert!(no_present_note_due(0, after, false));
        assert!(!no_present_note_due(0, after, true), "said once");
        assert!(!no_present_note_due(1, after, false), "frames come");
        assert!(!no_present_note_due(0, after / 2, false), "too early");
    }

    #[test]
    fn back_buffer_key_round_trips() {
        let key = pack(DXGI_FORMAT_R10G10B10A2_UNORM, 3840, 2160, false);
        assert_eq!(unpack(key), (DXGI_FORMAT_R10G10B10A2_UNORM, 3840, 2160));
        assert_ne!(key, 0);
        assert!(!hdr10_of(key));
        let hdr = pack(DXGI_FORMAT_R10G10B10A2_UNORM, 3840, 2160, true);
        assert_eq!(unpack(hdr), unpack(key));
        assert!(hdr10_of(hdr));
        assert_ne!(hdr, key, "a colour-space change rebuilds the renderer");
    }

    #[test]
    fn each_back_buffer_gets_its_encoding() {
        let pq10 = DXGI_FORMAT_R10G10B10A2_UNORM;
        assert_eq!(
            supported(DXGI_FORMAT_R16G16B16A16_FLOAT, false),
            Some(Encoding::Linear)
        );
        assert_eq!(
            supported(DXGI_FORMAT_B8G8R8A8_UNORM, false),
            Some(Encoding::Srgb)
        );
        assert_eq!(supported(pq10, false), Some(Encoding::Srgb));
        assert_eq!(supported(pq10, true), Some(Encoding::Pq));
        assert_eq!(supported(DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, false), None);
    }

    #[test]
    fn hdr10_follows_the_set_colour_space_else_the_display() {
        let ten = DXGI_FORMAT_R10G10B10A2_UNORM;
        let pq = DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020.0 as u32;
        let srgb = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709.0 as u32;
        assert!(is_hdr10(ten, pq, false), "set by the game");
        assert!(!is_hdr10(ten, srgb, true), "set SDR on an HDR display");
        assert!(is_hdr10(ten, NO_COLOR_SPACE, true), "not seen: the display");
        assert!(!is_hdr10(ten, NO_COLOR_SPACE, false));
        assert!(
            !is_hdr10(DXGI_FORMAT_B8G8R8A8_UNORM, pq, true),
            "only 10-bit"
        );
        assert!(!is_hdr10(
            DXGI_FORMAT_R16G16B16A16_FLOAT,
            NO_COLOR_SPACE,
            true
        ));
    }

    fn plan_at(phase: f32) -> Plan {
        Plan {
            phase,
            progress: 0.5,
        }
    }

    #[test]
    fn grace_copies_the_frame_while_it_comes_in_and_under_the_wave() {
        let g = Look::Grace;
        assert!(copies_frame(g, &plan_at(0.0), false), "coming in");
        assert!(!copies_frame(g, &plan_at(1.0), false), "held");
        assert!(
            !copies_frame(g, &plan_at(2.0), false),
            "clearing, the wave not yet running"
        );
        assert!(
            copies_frame(g, &plan_at(2.0), true),
            "the wave: the colour returns behind it"
        );
    }

    #[test]
    fn the_fogs_and_black_never_copy() {
        for look in [Look::GreyFog, Look::GoldFog, Look::Black] {
            for phase in [0.0, 1.0, 2.0] {
                assert!(
                    !copies_frame(look, &plan_at(phase), true),
                    "{look:?} never reads the frame"
                );
            }
        }
    }

    #[test]
    fn each_look_reads_only_its_own_constants() {
        let clocks = Clocks {
            now: 1,
            time: 2.0,
            held: 0.5,
        };
        let plan = plan_at(2.0);
        let srgb = Encoding::Srgb;
        let gold = constants(Look::GoldFog, &plan, clocks, (200, 100, srgb), true);
        assert_eq!(gold.look_param, 1.0);
        assert_eq!((gold.aspect, gold.frame_copied), (2.0, 1.0));
        assert_eq!(gold.anchor, [0.0; 4], "no Grace inputs");
        assert_eq!((gold.encoding, gold.paper_white), (0.0, 0.0));
        let grey = constants(
            Look::GreyFog,
            &plan,
            clocks,
            (200, 100, Encoding::Linear),
            false,
        );
        assert_eq!((grey.look_param, grey.encoding), (0.0, 1.0));
        assert_eq!(grey.paper_white, 0.0);
        let hdr = constants(Look::Black, &plan, clocks, (200, 100, Encoding::Pq), false);
        assert_eq!((hdr.encoding, hdr.paper_white), (2.0, HDR_PAPER_WHITE_NITS));
        let grace = constants(Look::Grace, &plan_at(1.0), clocks, (200, 100, srgb), false);
        assert_eq!((grace.held, grace.seed), (0.5, 0.0), "no fog inputs");
        assert_eq!(grace.veil, 0.0);
        let veil = constants(
            Look::GraceVeil,
            &plan_at(1.0),
            clocks,
            (200, 100, srgb),
            false,
        );
        assert_eq!(veil.veil, 1.0);
        // The unused slots stay 0 for every look.
        for c in [gold, grey, hdr, grace, veil] {
            assert_eq!((c._c1z, c._c2y, c._c4, c._c6x), (0.0, 0.0, [0.0; 3], 0.0));
        }
    }

    #[test]
    fn the_passes_blend_as_their_looks_need() {
        assert_eq!(blend_factors(Blend::Replace), None);
        assert_eq!(
            blend_factors(Blend::AddMultiply),
            Some((D3D12_BLEND_ONE, D3D12_BLEND_SRC1_COLOR))
        );
        assert_eq!(
            blend_factors(Blend::Alpha),
            Some((D3D12_BLEND_SRC_ALPHA, D3D12_BLEND_INV_SRC_ALPHA))
        );
        assert_eq!(
            blend_factors(Blend::Brighten),
            Some((D3D12_BLEND_DEST_COLOR, D3D12_BLEND_ONE))
        );
    }

    #[test]
    fn a_ring_makes_one_object_per_slot() {
        let made = ring(|slot| Ok(slot * 10)).unwrap();
        assert_eq!(made, [0, 10, 20, 30, 40]);
        assert!(
            ring(|slot| if slot == 3 {
                Err(E_POINTER.into())
            } else {
                Ok(slot)
            })
            .is_err()
        );
    }

    #[test]
    fn shaders_compile() {
        let shaders = compile_shaders().unwrap();
        for (name, code) in [
            ("vs_main", &shaders.vs),
            ("ps_grace", &shaders.grace),
            ("ps_grace_light", &shaders.grace_light),
            ("ps_gate", &shaders.gate),
            ("ps_gate_bake", &shaders.gate_bake),
            ("ps_black", &shaders.black),
        ] {
            assert!(!code.is_empty(), "{name}");
        }
    }
}
