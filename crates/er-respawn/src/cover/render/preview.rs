//! Offline render of a cover (ignored test, no game): draws a look with the cover's own pipelines
//! and recording over two screenshots (the death site, then the respawn site) at chosen points of
//! its timeline, and writes the frames. Run
//! `cargo test -p er-respawn render_preview -- --ignored --nocapture` with:
//! - `FOG_PREVIEW_DIR`: holds `a.rgba` / `b.rgba` (death / respawn site, RGBA8 rows) and
//!   `size.txt` ("width height"); receives `frame_NN.rgba` and `frames.txt` ("file label" lines);
//! - `FOG_PREVIEW_LOOK`: `grace` (default), `veil`, `gold`, `grey` or `black`;
//! - `FOG_PREVIEW_CASE`: Grace: `default`, `early`, `long` or `ripples` (when the reveal is
//!   released); fogs and black: `default` (in, held, out) or `motion` (dense frames while held);
//! - `FOG_PREVIEW_REPS` (default 1): renders per frame; each frame's median GPU cost is printed.

use std::path::PathBuf;
use std::time::Duration;

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;

use super::*;

const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
/// Grace: the fade-in's length (s) and the clearing's length (s, `timeline::SPARKS_END_US`).
const IN_S: f32 = 0.6;
const CLEAR_S: f32 = 2.98;
/// The fogs' default in and out times (s, `fog_in_seconds` / `fog_out_seconds`).
const FOG_IN_S: f32 = 0.55;
const FOG_OUT_S: f32 = 0.9;

/// One frame to draw: label, phase (0 in, 1 hold, 2 clearing), phase progress, covered seconds.
struct Shot {
    label: String,
    phase: f32,
    progress: f32,
    held: f32,
    time: f32,
}

fn grace_schedule(case: &str) -> (Vec<Shot>, f32) {
    let (release, slow, held_at, tr_at): (f32, f32, &[f32], &[f32]) = match case {
        "early" => (
            0.5,
            1.0,
            &[0.0, 0.2, 0.35, 0.45],
            &[0.0, 0.08, 0.16, 0.24, 0.32, 0.4, 0.47, 0.55, 0.65, 0.8, 1.2],
        ),
        "ripples" => (
            3.2,
            4.0,
            &[
                1.94, 2.0, 2.06, 2.12, 2.2, 2.3, 2.4, 2.47, 2.55, 2.66, 2.8, 3.1,
            ],
            &[0.06, 0.3],
        ),
        "long" => (
            3.0,
            4.0,
            &[0.45, 0.96, 1.48, 2.0, 2.26, 2.52, 2.78, 2.99],
            &[0.06, 0.12, 0.3, 0.5, 0.75, 1.0],
        ),
        _ => (
            1.46,
            4.0,
            &[
                0.0, 0.2, 0.35, 0.45, 0.6, 0.7, 0.8, 0.96, 1.1, 1.22, 1.35, 1.45,
            ],
            &[0.06, 0.12, 0.3, 0.5, 0.75, 1.0, 1.5, 2.5],
        ),
    };
    let mut shots = Vec::new();
    for p in [0.5, 1.0] {
        shots.push(Shot {
            label: format!("in p{p:.1}"),
            phase: 0.0,
            progress: p,
            held: 0.0,
            time: p * IN_S,
        });
    }
    for &held in held_at {
        shots.push(Shot {
            label: format!("held {held:.2}"),
            phase: 1.0,
            progress: 0.5,
            held,
            time: IN_S + held,
        });
    }
    for &tr in tr_at {
        shots.push(Shot {
            label: format!("rel +{tr:.2}"),
            phase: 2.0,
            progress: tr / CLEAR_S,
            held: release + tr,
            time: IN_S + release + tr,
        });
    }
    (shots, slow)
}

/// The fogs and black: in, held, out at the default times (`motion`: held frames 0.1 s apart).
fn fog_schedule(case: &str) -> Vec<Shot> {
    let (ins, held_at, outs): (&[f32], &[f32], &[f32]) = match case {
        "motion" => (
            &[],
            &[0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 1.5, 1.6, 3.0, 3.1],
            &[],
        ),
        _ => (
            &[0.15, 0.3, 0.45, 0.6, 0.75, 0.9],
            &[0.2, 1.0],
            &[0.05, 0.15, 0.25, 0.35, 0.5, 0.65, 0.8, 0.92],
        ),
    };
    let release = 1.2;
    let mut shots = Vec::new();
    for &p in ins {
        shots.push(Shot {
            label: format!("in p{p:.2}"),
            phase: 0.0,
            progress: p,
            held: 0.0,
            time: p * FOG_IN_S,
        });
    }
    for &held in held_at {
        shots.push(Shot {
            label: format!("held {held:.2}"),
            phase: 1.0,
            progress: 1.0,
            held,
            time: FOG_IN_S + held,
        });
    }
    for &p in outs {
        shots.push(Shot {
            label: format!("out p{p:.2}"),
            phase: 2.0,
            progress: p,
            held: release + p * FOG_OUT_S,
            time: FOG_IN_S + release + p * FOG_OUT_S,
        });
    }
    shots
}

fn heap(kind: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: kind,
        ..Default::default()
    }
}

fn buffer(device: &ID3D12Device, kind: D3D12_HEAP_TYPE, size: u64) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let state = if kind == D3D12_HEAP_TYPE_UPLOAD {
        D3D12_RESOURCE_STATE_GENERIC_READ
    } else {
        D3D12_RESOURCE_STATE_COPY_DEST
    };
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: descriptors on the stack; the out pointer is a local Option.
    unsafe {
        device
            .CreateCommittedResource(
                &heap(kind),
                D3D12_HEAP_FLAG_NONE,
                &desc,
                state,
                None,
                &mut resource,
            )
            .unwrap();
    }
    resource.unwrap()
}

fn target(device: &ID3D12Device, width: u32, height: u32) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(width),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: FORMAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: as in `buffer`; starts in PRESENT (COMMON), as `record` expects a back buffer.
    unsafe {
        device
            .CreateCommittedResource(
                &heap(D3D12_HEAP_TYPE_DEFAULT),
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_PRESENT,
                None,
                &mut resource,
            )
            .unwrap();
    }
    resource.unwrap()
}

fn footprint(
    resource: &ID3D12Resource,
    width: u32,
    height: u32,
    pitch: u32,
) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed copy of the pointer; the location never releases it.
        pResource: unsafe { std::mem::transmute_copy(resource) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: FORMAT,
                    Width: width,
                    Height: height,
                    Depth: 1,
                    RowPitch: pitch,
                },
            },
        },
    }
}

fn subresource(resource: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: as in `footprint`.
        pResource: unsafe { std::mem::transmute_copy(resource) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: 0,
        },
    }
}

fn shot_constants(look: Look, shot: &Shot, (width, height): (u32, u32), slow: f32) -> Constants {
    let base = Constants {
        time: shot.time,
        progress: shot.progress,
        phase: shot.phase,
        aspect: width as f32 / height as f32,
        focus: FOCUS,
        held: shot.held,
        ..Constants::default()
    };
    match look {
        Look::Grace | Look::GraceVeil => Constants {
            look_param: if shot.phase < 0.5 { IN_S } else { CLEAR_S },
            slow,
            banner: -1.0,
            veil: if look == Look::GraceVeil { 1.0 } else { 0.0 },
            ..base
        },
        Look::GreyFog | Look::GoldFog => Constants {
            look_param: look.palette(),
            seed: 101.0 * 0.37,
            ..base
        },
        Look::Black => base,
    }
}

#[test]
#[ignore = "renders on the GPU; needs FOG_PREVIEW_DIR (see the module docs)"]
fn render_preview() {
    let dir = PathBuf::from(std::env::var("FOG_PREVIEW_DIR").expect("FOG_PREVIEW_DIR"));
    let case = std::env::var("FOG_PREVIEW_CASE").unwrap_or_else(|_| "default".into());
    let look = match std::env::var("FOG_PREVIEW_LOOK").as_deref() {
        Ok("veil") => Look::GraceVeil,
        Ok("gold") => Look::GoldFog,
        Ok("grey") => Look::GreyFog,
        Ok("black") => Look::Black,
        _ => Look::Grace,
    };
    let size = std::fs::read_to_string(dir.join("size.txt")).unwrap();
    let mut dims = size.split_whitespace().map(|v| v.parse::<u32>().unwrap());
    let (width, height) = (dims.next().unwrap(), dims.next().unwrap());
    let scenes = [
        std::fs::read(dir.join("a.rgba")).unwrap(),
        std::fs::read(dir.join("b.rgba")).unwrap(),
    ];
    let row = width as usize * 4;
    let pitch = (width * 4).next_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT);
    let bytes = u64::from(pitch) * u64::from(height);

    let shaders = compile_shaders().unwrap();
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: the default adapter; the out pointer is a local Option.
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device).unwrap() };
    let device = device.unwrap();
    let r = build(
        &device,
        &shaders,
        pack(FORMAT, u64::from(width), height, false),
    )
    .unwrap();
    // SAFETY: device calls with descriptors on the stack.
    let queue: ID3D12CommandQueue = unsafe {
        device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })
            .unwrap()
    };
    let back = target(&device, width, height);
    let uploads = scenes.each_ref().map(|scene| {
        let upload = buffer(&device, D3D12_HEAP_TYPE_UPLOAD, bytes);
        // SAFETY: the mapped upload buffer holds `bytes`; each row copy stays inside it.
        unsafe {
            let mut mapped = std::ptr::null_mut();
            upload.Map(0, None, Some(&mut mapped)).unwrap();
            for y in 0..height as usize {
                std::ptr::copy_nonoverlapping(
                    scene[y * row..].as_ptr(),
                    mapped.cast::<u8>().add(y * pitch as usize),
                    row,
                );
            }
            upload.Unmap(0, None);
        }
        upload
    });
    let readback = buffer(&device, D3D12_HEAP_TYPE_READBACK, bytes);
    // SAFETY: device calls on the live device.
    let (pre_alloc, post_alloc): (ID3D12CommandAllocator, ID3D12CommandAllocator) = unsafe {
        (
            device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .unwrap(),
            device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .unwrap(),
        )
    };
    // SAFETY: lists on live allocators, closed at once (reset per frame).
    let (pre, post): (ID3D12GraphicsCommandList, ID3D12GraphicsCommandList) = unsafe {
        let make = |allocator: &ID3D12CommandAllocator| {
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, allocator, None)
                .unwrap();
            list.Close().unwrap();
            list
        };
        (make(&pre_alloc), make(&post_alloc))
    };
    // SAFETY: a plain device call.
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap() };
    // GPU timestamps around the cover's pass; single renders vary, so the median is reported.
    let reps = std::env::var("FOG_PREVIEW_REPS")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(1)
        .max(1);
    let mut stamps: Option<ID3D12QueryHeap> = None;
    // SAFETY: a descriptor on the stack; the out pointer is a local Option.
    unsafe {
        device
            .CreateQueryHeap(
                &D3D12_QUERY_HEAP_DESC {
                    Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                    Count: 2,
                    NodeMask: 0,
                },
                &mut stamps,
            )
            .unwrap();
    }
    let stamps = stamps.unwrap();
    let stamp_buffer = buffer(&device, D3D12_HEAP_TYPE_READBACK, 16);
    // SAFETY: a plain query on the live queue.
    let ticks_per_s = unsafe { queue.GetTimestampFrequency().unwrap() } as f64;
    let mut fence_value = 0u64;
    let mut worst_ms = 0.0f64;

    let (shots, slow) = if look.is_grace_story() {
        grace_schedule(&case)
    } else {
        (fog_schedule(&case), 1.0)
    };
    let mut index_lines = String::new();
    // The fogs bake their sheets in the first frame: one extra render, reported on its own.
    let mut to_bake = look.is_fog();
    for (n, shot) in shots.iter().enumerate() {
        let constants = shot_constants(look, shot, (width, height), slow);
        let mut frame = Frame {
            look,
            constants: &constants,
            copied: false,
            light_up: false,
            bake: false,
        };
        let upload = &uploads[usize::from(shot.phase >= 1.5)];
        let present = D3D12_RESOURCE_STATE_PRESENT;
        let mut times = Vec::with_capacity(reps as usize);
        // SAFETY: every list's previous submission finished (fence waited below); all objects
        // live for the whole test.
        unsafe {
            for _ in 0..reps + u32::from(to_bake) {
                frame.bake = to_bake;
                pre_alloc.Reset().unwrap();
                pre.Reset(&pre_alloc, None).unwrap();
                pre.ResourceBarrier(&[transition(&back, present, D3D12_RESOURCE_STATE_COPY_DEST)]);
                pre.CopyTextureRegion(
                    &subresource(&back),
                    0,
                    0,
                    0,
                    &footprint(upload, width, height, pitch),
                    None,
                );
                pre.ResourceBarrier(&[transition(&back, D3D12_RESOURCE_STATE_COPY_DEST, present)]);
                pre.EndQuery(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                pre.Close().unwrap();
                r.allocators[0].Reset().unwrap();
                r.lists[0].Reset(&r.allocators[0], &r.grace_pso).unwrap();
                record(&r, &r.lists[0], &back, &frame).unwrap();
                post_alloc.Reset().unwrap();
                post.Reset(&post_alloc, None).unwrap();
                post.EndQuery(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                post.ResolveQueryData(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &stamp_buffer, 0);
                post.ResourceBarrier(&[transition(
                    &back,
                    present,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
                post.CopyTextureRegion(
                    &footprint(&readback, width, height, pitch),
                    0,
                    0,
                    0,
                    &subresource(&back),
                    None,
                );
                post.ResourceBarrier(&[transition(
                    &back,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    present,
                )]);
                post.Close().unwrap();
                let lists: [Option<ID3D12CommandList>; 3] = [
                    Some(pre.cast().unwrap()),
                    Some(r.submit[0].clone()),
                    Some(post.cast().unwrap()),
                ];
                queue.ExecuteCommandLists(&lists);
                fence_value += 1;
                queue.Signal(&fence, fence_value).unwrap();
                while fence.GetCompletedValue() < fence_value {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let mut mapped = std::ptr::null_mut();
                stamp_buffer.Map(0, None, Some(&mut mapped)).unwrap();
                let [start, end] = mapped.cast::<[u64; 2]>().read_unaligned();
                stamp_buffer.Unmap(0, None);
                let ms = end.saturating_sub(start) as f64 * 1000.0 / ticks_per_s;
                if to_bake {
                    println!("fog preview cost bake + first frame: {ms:.3} ms");
                    to_bake = false;
                } else {
                    times.push(ms);
                }
            }
            times.sort_by(f64::total_cmp);
            let frame_ms = times[times.len() / 2];
            worst_ms = worst_ms.max(frame_ms);
            println!(
                "fog preview cost {}: median {frame_ms:.3} ms (min {:.3}, max {:.3})",
                shot.label,
                times[0],
                times[times.len() - 1]
            );
            let mut mapped = std::ptr::null_mut();
            readback.Map(0, None, Some(&mut mapped)).unwrap();
            let mut out = vec![0u8; row * height as usize];
            for y in 0..height as usize {
                std::ptr::copy_nonoverlapping(
                    mapped.cast::<u8>().add(y * pitch as usize),
                    out[y * row..].as_mut_ptr(),
                    row,
                );
            }
            readback.Unmap(0, None);
            let name = format!("frame_{n:02}.rgba");
            std::fs::write(dir.join(&name), out).unwrap();
            index_lines.push_str(&format!("{name} {}\n", shot.label));
        }
    }
    std::fs::write(dir.join("frames.txt"), index_lines).unwrap();
    println!(
        "fog preview: {} frames ({look:?} {case}), {width}x{height}, worst frame median \
         {worst_ms:.3} ms ({reps} renders per frame)",
        shots.len()
    );
}
