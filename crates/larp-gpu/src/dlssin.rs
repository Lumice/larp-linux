//! DLSS's colour input made what FidelityFX takes it to be
//! (`LARP_DLSS_SANITIZE`, on by default; `0` hands DLSS the title's
//! texture as before).
//!
//! The title's upscaler is FidelityFX's FSR, and FSR never sees the colour
//! as the title wrote it: its first pass (`PrepareRgb`,
//! `ffx_fsr2_common.h`/`ffx_fsr3upscaler_common.h`) divides by the
//! pre-exposure, multiplies by the exposure and clamps every channel to
//! [0, 65504], the half float's largest. A pixel that is not finite (NaN,
//! an infinity) or below 0 is thus harmless there, and the title has no
//! reason to keep them out. DLSS clamps nothing: such a pixel enters its
//! history and, with the title's auto exposure, the exposure it finds,
//! and stays there until the feature is made again; colours far out of
//! range at an edge are what the history then keeps (seen in play on
//! 2026-12-05: bright saturated outlines on foliage, a boat, the shore,
//! gone when the feature was made again).
//!
//! The pass ([`record`]) copies the render area of the title's colour into
//! a texture of ours with what FSR's clamp leaves: a channel that is not
//! finite becomes 0, the others are clamped to [0, 65504]; the alpha is
//! kept (made 0 where not finite). DLSS is given our texture. It counts the
//! pixels it changed (a channel not finite; one below 0) in a buffer on the
//! card, never cleared, which each pass copies to a read-back buffer: the
//! counts are read at later dispatches and logged when they grow
//! ([`said`]), so a run's log says whether the title hands such pixels.
//!
//! Our texture rests in the common layout, which holds DLSS's read, and is
//! taken to the unordered access layout and back around the pass; the
//! title's colour is read in the layout the title hands it in (shaders
//! read it there, as NGX does). Root signature, pipeline and the
//! shader-visible heap are ours; the title's next draw or dispatch sets
//! its own again (`crate::draw::State::after_foreign`, as after NGX).
//!
//! A failure (the compiler, the host's objects, a format the host cannot
//! read and store) is said once and gives the pass up for the run: DLSS is
//! then given the title's texture, as before.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::host::HostList;

/// Whether the pass runs (`LARP_DLSS_SANITIZE`, on unless `0`, `off` or
/// `false`).
pub(crate) fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_DLSS_SANITIZE")
            .map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false"));
        tracing::info!(
            on,
            "DLSS: colour input clamped as FidelityFX clamps it (not finite to 0, then 0..65504) before each \
             evaluation (LARP_DLSS_SANITIZE)"
        );
        on
    })
}

const SHADER: &str = r#"
Texture2D<float4> src : register(t0);
RWTexture2D<float4> dst : register(u0);
RWByteAddressBuffer seen : register(u1);
cbuffer Area : register(b0) { uint width; uint height; };

groupshared uint g_bad;
groupshared uint g_negative;

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID, uint index : SV_GroupIndex)
{
    if (index == 0) { g_bad = 0; g_negative = 0; }
    GroupMemoryBarrierWithGroupSync();
    if (id.x < width && id.y < height)
    {
        float4 c = src[id.xy];
        float4 o = c;
        bool any_bad = false;
        bool any_negative = false;
        [unroll] for (uint i = 0; i < 4; i++)
        {
            uint b = asuint(c[i]);
            // Exponent all ones: an infinity or NaN (tested on the bits,
            // which no compiler folds away).
            bool bad = (b & 0x7F800000u) == 0x7F800000u;
            // Sign set and not a zero, of a finite channel.
            bool negative = !bad && (b & 0x80000000u) != 0 && (b & 0x7FFFFFFFu) != 0;
            o[i] = bad ? 0.0 : (i < 3 ? clamp(c[i], 0.0, 65504.0) : c[i]);
            if (i < 3)
            {
                any_bad = any_bad || bad;
                any_negative = any_negative || negative;
            }
        }
        dst[id.xy] = o;
        if (any_bad) { InterlockedAdd(g_bad, 1u); }
        if (any_negative) { InterlockedAdd(g_negative, 1u); }
    }
    GroupMemoryBarrierWithGroupSync();
    if (index == 0)
    {
        if (g_bad != 0) { seen.InterlockedAdd(0, g_bad); }
        if (g_negative != 0) { seen.InterlockedAdd(4, g_negative); }
    }
}
"#;

const GROUP: u32 = 8;
/// Views in our heap, used as a ring: a pass writes three (the title's
/// colour, our texture, the counts), which last until its list has run.
const VIEWS: u32 = 96;
/// The counts' bytes: not finite, below 0.
const COUNTS: u64 = 8;

/// Why the pass was given up for the run.
static GIVEN_UP: OnceLock<String> = OnceLock::new();
/// Passes since the start; textures of ours made since the start.
static PASSES: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!("DLSS: the colour input's clamp given up for the run; DLSS reads the title's colour as is: {why}");
    }
}

struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    /// The counts on the card (unordered access) and their read-back copy,
    /// mapped for good.
    counts: ID3D12Resource,
    read_back: ID3D12Resource,
    mapped: usize,
    texture: Mutex<Option<ID3D12Resource>>,
}

// SAFETY: D3D12 objects are free-threaded; `mapped` is a mapping of the
// read-back buffer, which lives as long as the pass (the process).
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

/// The pass's objects, made at the first evaluation it runs for.
static PASS: OnceLock<Option<Pass>> = OnceLock::new();

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    PASS.get_or_init(|| Pass::new(device).map_err(|e| give_up(format!("its objects ({e})"))).ok()).as_ref()
}

/// The pass's objects if they were made.
fn made() -> Option<&'static Pass> {
    PASS.get().and_then(Option::as_ref)
}

fn buffer(device: &ID3D12Device, kind: D3D12_HEAP_TYPE, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES) -> windows::core::Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: 256,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        Alignment: 0,
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a buffer.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made)? };
    let made = made.ok_or_else(windows::core::Error::empty)?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    Ok(made)
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        use windows::core::s;
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let range = |kind, count, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: count,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: at,
        };
        // t0, then u0 and u1.
        let ranges = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 2, 1)];
        let params = [
            crate::host::root_param_constants(0, 2),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 0,
            pStaticSamplers: std::ptr::null(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let code = crate::host::compile(SHADER, s!("main"), s!("cs_5_1"))?;
        // SAFETY: the descriptions point at live parameters, ranges and
        // code through the calls; the blob's bytes are used before it is
        // dropped; plain creation, queries and a map of a read-back buffer.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let pipeline: ID3D12PipelineState = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            })?;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: VIEWS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            // The counts start at 0: a committed buffer is zeroed.
            let counts = buffer(
                device,
                D3D12_HEAP_TYPE_DEFAULT,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COMMON,
            )?;
            let read_back = buffer(device, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST)?;
            let mut mapped = std::ptr::null_mut();
            read_back.Map(0, None, Some(&mut mapped))?;
            std::ptr::write_bytes(mapped.cast::<u8>(), 0, COUNTS as usize);
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
                root,
                pipeline,
                counts,
                read_back,
                mapped: mapped as usize,
                texture: Mutex::new(None),
            })
        }
    }

    /// Our texture for a colour of `desc`: the one there is if it has the
    /// size and format, else a new one in the common layout.
    fn texture(&self, device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC) -> Option<ID3D12Resource> {
        let mut texture = self.texture.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = texture.as_ref() {
            // SAFETY: a live resource.
            let d = unsafe { t.GetDesc() };
            if (d.Width, d.Height, d.Format) == (desc.Width, desc.Height, desc.Format) {
                return Some(t.clone());
            }
        }
        if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.DepthOrArraySize != 1 || desc.SampleDesc.Count != 1 {
            give_up(format!("the colour is no plain 2D texture ({desc:?})"));
            return None;
        }
        if !usable(device, desc.Format) {
            give_up(format!("the colour's format {} cannot be read and stored by shaders on this host", desc.Format.0));
            return None;
        }
        let made_desc = D3D12_RESOURCE_DESC {
            MipLevels: 1,
            Alignment: 0,
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..*desc
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a texture; the common state is the
        // common layout.
        let result = unsafe {
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &made_desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)
        };
        let made = match (result, made) {
            (Ok(()), Some(t)) => t,
            (result, _) => {
                give_up(format!("a texture for the colour ({}x{}, format {}: {result:?})", desc.Width, desc.Height, desc.Format.0));
                return None;
            }
        };
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
        MADE.fetch_add(1, Relaxed);
        tracing::info!(
            size = format_args!("{}x{}", desc.Width, desc.Height),
            format = desc.Format.0,
            "DLSS: a texture made for the clamped colour input (LARP_DLSS_SANITIZE)"
        );
        *texture = Some(made.clone());
        Some(made)
    }

    /// The counts as last copied back: pixels with a channel not finite,
    /// with one below 0, since the start (as far as the card has run).
    fn counts(&self) -> [u32; 2] {
        let p = self.mapped as *const u32;
        // SAFETY: the mapped read-back buffer, 256 bytes; the card may be
        // writing it, which at worst gives an older count.
        unsafe { [p.read_volatile(), p.add(1).read_volatile()] }
    }
}

/// Whether shaders on the host can load `format` and store to it through a
/// typed unordered access view.
fn usable(device: &ID3D12Device, format: DXGI_FORMAT) -> bool {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: format, ..Default::default() };
    // SAFETY: a plain query into a struct of its size.
    let asked = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut support).cast(), size_of_val(&support) as u32)
    };
    asked.is_ok()
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_SHADER_LOAD.0 != 0
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW.0 != 0
        && support.Support2.0 & D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE.0 != 0
}

/// A texture barrier of the first subresource of `texture`.
fn texture_barrier(texture: &ID3D12Resource, sync: [D3D12_BARRIER_SYNC; 2], access: [D3D12_BARRIER_ACCESS; 2], layout: [D3D12_BARRIER_LAYOUT; 2]) -> D3D12_TEXTURE_BARRIER {
    D3D12_TEXTURE_BARRIER {
        SyncBefore: sync[0],
        SyncAfter: sync[1],
        AccessBefore: access[0],
        AccessAfter: access[1],
        LayoutBefore: layout[0],
        LayoutAfter: layout[1],
        // SAFETY: a borrowed pointer the barrier never releases.
        pResource: unsafe { std::mem::transmute_copy(texture) },
        Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE {
            IndexOrFirstMipLevel: 0,
            NumMipLevels: 1,
            FirstArraySlice: 0,
            NumArraySlices: 1,
            FirstPlane: 0,
            NumPlanes: 1,
        },
        Flags: D3D12_TEXTURE_BARRIER_FLAGS(0),
    }
}

fn buffer_barrier(buffer: &ID3D12Resource, sync: [D3D12_BARRIER_SYNC; 2], access: [D3D12_BARRIER_ACCESS; 2]) -> D3D12_BUFFER_BARRIER {
    D3D12_BUFFER_BARRIER {
        SyncBefore: sync[0],
        SyncAfter: sync[1],
        AccessBefore: access[0],
        AccessAfter: access[1],
        // SAFETY: a borrowed pointer the barrier never releases.
        pResource: unsafe { std::mem::transmute_copy(buffer) },
        Offset: 0,
        Size: u64::MAX,
    }
}

fn barriers(list: &ID3D12GraphicsCommandList7, textures: &[D3D12_TEXTURE_BARRIER], buffers: &[D3D12_BUFFER_BARRIER]) {
    let mut groups = Vec::with_capacity(2);
    if !textures.is_empty() {
        groups.push(D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_TEXTURE,
            NumBarriers: textures.len() as u32,
            Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: textures.as_ptr() },
        });
    }
    if !buffers.is_empty() {
        groups.push(D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_BUFFER,
            NumBarriers: buffers.len() as u32,
            Anonymous: D3D12_BARRIER_GROUP_0 { pBufferBarriers: buffers.as_ptr() },
        });
    }
    // SAFETY: an open list; the barriers and the resources they borrow
    // outlive the call.
    unsafe { list.Barrier(&groups) };
}

/// The colour DLSS is to read for the title's colour `colour` (its host
/// texture) with a render area of `area`: our clamped copy, recorded into
/// `list` where it stands (module comment), or `colour` itself where the
/// pass is off or given up. The title's state is set again by its next
/// draw or dispatch.
pub(crate) fn record(list: &HostList, state: &mut crate::draw::State, colour: *mut c_void, area: [u32; 2]) -> *mut c_void {
    if !wanted() || GIVEN_UP.get().is_some() {
        return colour;
    }
    let _zone = larp_tracy::zone!("upscaler: clamp the colour input");
    // SAFETY: the host texture of the title's colour, alive while the
    // title's resource is, through this call.
    let Some(source) = (unsafe { ID3D12Resource::from_raw_borrowed(&colour) }) else { return colour };
    let Some(host) = crate::host::host() else { return colour };
    let Some(pass) = pass(&host.device) else { return colour };
    // SAFETY: a live resource.
    let desc = unsafe { source.GetDesc() };
    let Some(texture) = pass.texture(&host.device, &desc) else { return colour };
    let list7 = match list.list.cast::<ID3D12GraphicsCommandList7>() {
        Ok(l) => l,
        Err(e) => {
            give_up(format!("a host list is no ID3D12GraphicsCommandList7 ({e})"));
            return colour;
        }
    };
    let (width, height) = (area[0].min(desc.Width as u32), area[1].min(desc.Height));
    let slot = pass.next.fetch_add(1, Relaxed) % (VIEWS / 3) * 3;
    let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((slot + at) * pass.step) as usize };
    let read = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let write = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
    };
    let raw = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_UAV {
                FirstElement: 0,
                NumElements: 64,
                StructureByteStride: 0,
                CounterOffsetInBytes: 0,
                Flags: D3D12_BUFFER_UAV_FLAG_RAW,
            },
        },
    };
    let (all, compute, copy) = (D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_SYNC_COMPUTE_SHADING, D3D12_BARRIER_SYNC_COPY);
    let (common, unordered, copy_source) =
        (D3D12_BARRIER_ACCESS_COMMON, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS, D3D12_BARRIER_ACCESS_COPY_SOURCE);
    let (layout_common, layout_unordered) = (D3D12_BARRIER_LAYOUT_COMMON, D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS);
    crate::cardzones::own(list, "layer: DLSS's colour input clamped");
    #[cfg(feature = "diagnostics")]
    list.note_op(|| "DLSS colour input clamped (ours): the title's colour copied, not finite to 0, 0..65504".to_owned());
    let l = &list.list;
    // SAFETY: an open list; slots of our heap; the title's colour, live,
    // and our texture and buffers, which the list keeps or the process
    // does; our heap, root signature and pipeline, live as long as the
    // process; two constants, the root signature's count.
    unsafe {
        host.device.CreateShaderResourceView(source, Some(&read), cpu(0));
        crate::shows::wrote(cpu(0), Some(source), "as the clamp's view of DLSS's colour input");
        host.device.CreateUnorderedAccessView(&texture, None::<&ID3D12Resource>, Some(&write), cpu(1));
        crate::shows::wrote(cpu(1), Some(&texture), "as the clamp's view of its copy of DLSS's colour input");
        host.device.CreateUnorderedAccessView(&pass.counts, None::<&ID3D12Resource>, Some(&raw), cpu(2));
        crate::shows::wrote(cpu(2), Some(&pass.counts), "as the clamp's counts");
        barriers(
            &list7,
            &[texture_barrier(&texture, [all, compute], [common, unordered], [layout_common, layout_unordered])],
            &[buffer_barrier(&pass.counts, [all, compute], [common, unordered])],
        );
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pipeline);
        let constants = [width, height];
        l.SetComputeRoot32BitConstants(0, 2, constants.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) });
        l.Dispatch(width.div_ceil(GROUP), height.div_ceil(GROUP), 1);
        barriers(
            &list7,
            &[texture_barrier(&texture, [compute, all], [unordered, common], [layout_unordered, layout_common])],
            &[buffer_barrier(&pass.counts, [compute, copy], [unordered, copy_source])],
        );
        l.CopyBufferRegion(&pass.read_back, 0, &pass.counts, 0, COUNTS);
        barriers(&list7, &[], &[buffer_barrier(&pass.counts, [copy, all], [copy_source, common])]);
    }
    list.keep(&texture);
    state.after_foreign(list);
    PASSES.fetch_add(1, Relaxed);
    said();
    texture.as_raw()
}

/// The counts read back, logged when they have grown since the last line
/// (at most one line every 2 seconds, the first 200 lines; then a line a
/// minute).
fn said() {
    static LAST: Mutex<([u32; 2], Option<std::time::Instant>, u32)> = Mutex::new(([0; 2], None, 0));
    let Some(pass) = made() else { return };
    let now = pass.counts();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if now == last.0 || now[0] < last.0[0] || now[1] < last.0[1] {
        return;
    }
    let wait = if last.2 >= 200 { 60 } else { 2 };
    if last.1.is_some_and(|t| t.elapsed().as_secs() < wait) {
        return;
    }
    tracing::warn!(
        frame = crate::frame::current(),
        not_finite = now[0] - last.0[0],
        below_zero = now[1] - last.0[1],
        not_finite_total = now[0],
        below_zero_total = now[1],
        "DLSS: the title's colour input had pixels FidelityFX would have clamped (a channel NaN or infinite; one \
         below 0), since the last line; clamped before DLSS (LARP_DLSS_SANITIZE)"
    );
    *last = (now, Some(std::time::Instant::now()), last.2 + 1);
}

/// For the settings menu (`crate::dlss::status`): what the pass did.
pub(crate) fn status() -> String {
    if !wanted() {
        return "Colour input clamp off (LARP_DLSS_SANITIZE=0).".to_owned();
    }
    if let Some(why) = GIVEN_UP.get() {
        return format!("Colour input clamp failed: {why}.");
    }
    let counts = made().map_or([0; 2], Pass::counts);
    format!(
        "Colour input clamped ({} passes, {} textures made); pixels clamped since the start: {} not finite, {} below 0.",
        PASSES.load(Relaxed),
        MADE.load(Relaxed),
        counts[0],
        counts[1]
    )
}
