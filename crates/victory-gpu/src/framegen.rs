//! Native Frame Gen Engine, layer 1: frame generation at the present
//! (`VICTORY_FRAME_GEN=1`).
//!
//! The game renders a real frame every ~80-130 ms on a 4 GB laptop card.
//! Between two real frames this shows a made one: the scene halfway between
//! them, so twice the frames reach the screen.
//!
//! How, per real frame N (all on the card, a few ms at most):
//! 1. The scene plane (and the interface plane, on Series S) is copied into
//!    textures of ours, so the title may reuse its own at once.
//! 2. Motion: for each 16x16 block, the motion from frame N-1 to N that makes
//!    the two agree best halfway (a symmetric search: N-1 a half step back,
//!    N a half step forward), coarse to fine, preferring small motion.
//! 3. The made frame: each pixel tries its block's and its 8 neighbours'
//!    motion and keeps the one whose two halves agree best, blending them;
//!    where nothing agrees (things appearing or disappearing) it leans on
//!    frame N. The interface plane is laid over unchanged from frame N, so
//!    text and the map never smear.
//! 4. The made frame is shown now, and frame N half a real frame later (a
//!    pacing thread), which costs half a real frame of delay.
//!
//! Only the presented image is used: no game data, nothing about the title.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{Interface, PCSTR, s};

use crate::host::{Host, transition};

/// `VICTORY_FRAME_GEN=1`.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_FRAME_GEN").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::warn!("Native Frame Gen Engine: frame generation on (VICTORY_FRAME_GEN=1): a made frame between every two real ones");
        }
        on
    })
}

/// Pixels a side of a motion block (16 cost ~20 ms of card time a frame on
/// a 3050 Ti laptop; 32 is a quarter of the blocks).
const BLOCK: u32 = 32;
/// Descriptor sets in flight at most.
const RING: usize = 32;
/// Pacing lists.
const LISTS: usize = 4;

const SOURCE: &str = r#"
#define RSM "RootConstants(num32BitConstants=4, b0), DescriptorTable(SRV(t0, numDescriptors=3)), DescriptorTable(UAV(u0, numDescriptors=2)), StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_LINEAR, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP)"
#define RSS "RootConstants(num32BitConstants=8, b0, visibility=SHADER_VISIBILITY_PIXEL), DescriptorTable(SRV(t0, numDescriptors=5), visibility=SHADER_VISIBILITY_PIXEL), StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_LINEAR, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP)"
SamplerState lin : register(s0);
float luma(float3 c) { return dot(c, float3(0.299, 0.587, 0.114)); }

cbuffer M : register(b0) { uint2 size; uint block; uint has_gmv; };
Texture2D<float4> prevm : register(t0);
Texture2D<float4> curm : register(t1);
Texture2D<float2> gmvm : register(t2);
RWTexture2D<float2> motion : register(u0);
RWTexture2D<float4> pairs : register(u1);

float cost(float2 c, float2 v, float step, float2 px) {
    float sad = 0;
    [unroll] for (int j = 0; j < 4; j++) {
        [unroll] for (int i = 0; i < 4; i++) {
            float2 p = c + (float2(i, j) - 1.5) * step;
            float a = luma(prevm.SampleLevel(lin, (p - v * 0.5) * px, 0).rgb);
            float b = luma(curm.SampleLevel(lin, (p + v * 0.5) * px, 0).rgb);
            sad += abs(a - b);
        }
    }
    return sad + length(v) * 0.004;
}

[RootSignature(RSM)]
[numthreads(8, 8, 1)]
void cs(uint3 id : SV_DispatchThreadID) {
    uint2 blocks = (size + block - 1) / block;
    if (any(id.xy >= blocks)) return;
    float2 px = 1.0 / float2(size);
    float2 c = (float2(id.xy) + 0.5) * block;
    float step = block / 4.0;
    float2 best_v = 0;
    float best = cost(c, 0, step, px);
    // Coarse to fine: +-24 px in steps of 6, then +-4 in 2, then +-0.5.
    float spans[3] = { 6.0, 2.0, 0.5 };
    int reach[3] = { 4, 2, 1 };
    [loop] for (int level = 0; level < 3; level++) {
        float2 base = best_v;
        [loop] for (int y = -reach[level]; y <= reach[level]; y++) {
            [loop] for (int x = -reach[level]; x <= reach[level]; x++) {
                float2 v = base + float2(x, y) * spans[level];
                float e = cost(c, v, step, px);
                if (e < best) { best = e; best_v = v; }
            }
        }
    }
    motion[id.xy] = best_v;
    // For the calibration of the title's motion vectors: its vector at the
    // block's centre beside the block's motion found here (and how well the
    // search matched, in w).
    float2 m = has_gmv != 0 ? gmvm.SampleLevel(lin, c * px, 0) : float2(0, 0);
    pairs[id.xy] = float4(m, best_v);
}

cbuffer S : register(b0) { float t; uint sblock; uint overlay; float lean; uint use_gmv; float gsx; float gsy; float unused2; };
Texture2D<float4> prevs : register(t0);
Texture2D<float4> curs : register(t1);
Texture2D<float2> gmvs : register(t2);
Texture2D<float2> motions : register(t3);
Texture2D<float4> over : register(t4);
struct V { float4 at : SV_Position; float2 uv : TEXCOORD0; };

[RootSignature(RSS)]
V vs(uint id : SV_VertexID) {
    V v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.at = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

[RootSignature(RSS)]
float4 ps(V v) : SV_Target {
    float3 col = curs.SampleLevel(lin, v.uv, 0).rgb;
    if (t < 1.0) {
        uint w, h, mw, mh;
        curs.GetDimensions(w, h);
        motions.GetDimensions(mw, mh);
        float2 px = 1.0 / float2(w, h);
        float2 p = v.uv * float2(w, h);
        // The title's own motion vectors, calibrated (exact per pixel), or
        // one smooth field of the blocks' motion found from the pictures.
        float2 mv = use_gmv != 0
            ? gmvs.SampleLevel(lin, v.uv, 0) * float2(gsx, gsy)
            : motions.SampleLevel(lin, p / (float2(mw, mh) * sblock), 0);
        float3 a = prevs.SampleLevel(lin, (p - mv * t) * px, 0).rgb;
        float3 c = curs.SampleLevel(lin, (p + mv * (1 - t)) * px, 0).rgb;
        float best = dot(abs(a - c), float3(1, 1, 1));
        float3 made = lerp(a, c, t);
        // The halves disagree (appearing, disappearing, or motion the
        // search missed): the newest frame as it is, never a guess.
        col = lerp(made, col, saturate((best - lean) / lean));
    }
    if (overlay != 0) {
        float4 o = over.SampleLevel(lin, v.uv, 0);
        col = saturate(o.rgb + col * (1 - saturate(o.a)));
    }
    return float4(col, 1);
}
"#;

fn compile(entry: PCSTR, target: PCSTR) -> windows::core::Result<ID3DBlob> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: the source and names live through the call; out pointers ours.
    let done = unsafe {
        D3DCompile(SOURCE.as_ptr().cast(), SOURCE.len(), s!("framegen"), None, None, entry, target, 0, 0, &mut code, Some(&mut errors))
    };
    if let Err(e) = done {
        if let Some(errors) = errors {
            // SAFETY: the blob's own bytes.
            let text = unsafe { std::slice::from_raw_parts(errors.GetBufferPointer().cast::<u8>(), errors.GetBufferSize()) };
            tracing::warn!(errors = %String::from_utf8_lossy(text), "frame generation: shader not compiled");
        }
        return Err(e);
    }
    code.ok_or_else(windows::core::Error::empty)
}

fn bytes(b: &ID3DBlob) -> &[u8] {
    // SAFETY: the blob's own bytes, alive as long as it is.
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()) }
}

fn code(b: &ID3DBlob) -> D3D12_SHADER_BYTECODE {
    // SAFETY: as above.
    D3D12_SHADER_BYTECODE { pShaderBytecode: unsafe { b.GetBufferPointer() }, BytecodeLength: unsafe { b.GetBufferSize() } }
}

/// Our copy of a presented plane.
struct Plane {
    texture: ID3D12Resource,
    format: DXGI_FORMAT,
    view: DXGI_FORMAT,
    size: (u64, u32),
}

/// What [`FrameGen::record`] put in the back buffer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shown {
    /// A made frame: the real one is due later ([`FrameGen::due`]).
    Made,
    /// The real frame itself (no frame before it yet, or a size change).
    Real,
}

/// Shader-visible state between our textures.
const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(0x40 | 0x80);

pub(crate) struct FrameGen {
    motion_root: ID3D12RootSignature,
    motion_pso: ID3D12PipelineState,
    made_root: ID3D12RootSignature,
    made_ps: (ID3DBlob, ID3DBlob),
    /// The made-frame pipeline, by back buffer format.
    made_pso: Option<(DXGI_FORMAT, ID3D12PipelineState)>,
    heaps: Vec<ID3D12DescriptorHeap>,
    next_heap: usize,
    step: u32,
    /// Scenes: the newest is `frames[newest]`, the one before the other.
    frames: [Option<Plane>; 2],
    newest: usize,
    /// Frames in `frames`: 2 once there is one before the newest.
    have: u32,
    over: Option<Plane>,
    /// Whether the newest frame came with an interface plane.
    with_over: bool,
    motion: Option<(ID3D12Resource, (u32, u32))>,
    /// Per block: the title's motion vector there and the motion found from
    /// the pictures (for the calibration), and its read-backs (ring).
    pairs: Option<(ID3D12Resource, (u32, u32))>,
    readbacks: Vec<(ID3D12Resource, *mut u8, u32, (u32, u32))>,
    rb_next: usize,
    /// The title's motion vectors as pixels of the scene: scale per axis,
    /// how well they agree with the pictures (0..1), whether they are used.
    gmv_scale: (f32, f32),
    gmv_quality: f32,
    use_gmv: bool,
    /// Pacing: lists for the real frame shown later, and when each last ran.
    lists: Vec<(ID3D12CommandAllocator, ID3D12GraphicsCommandList, u64)>,
    next_list: usize,
    fence: ID3D12Fence,
    fenced: u64,
    /// When the real frame now held back is due.
    pub(crate) due: Option<Instant>,
    last_real: Option<Instant>,
    /// Smoothed time between real frames, in seconds.
    interval: f32,
    stats: Stats,
}

#[derive(Default)]
struct Stats {
    since: Option<Instant>,
    made: u32,
    real_later: u32,
    real_early: u32,
    plain: u32,
}

// SAFETY: D3D12 objects are free-threaded; the presenter's lock guards use.
unsafe impl Send for FrameGen {}
// SAFETY: as above.
unsafe impl Sync for FrameGen {}

impl FrameGen {
    pub(crate) fn new(host: &Host) -> windows::core::Result<FrameGen> {
        let cs = compile(s!("cs"), s!("cs_5_1"))?;
        let vs = compile(s!("vs"), s!("vs_5_1"))?;
        let ps = compile(s!("ps"), s!("ps_5_1"))?;
        let device = &host.device;
        // SAFETY: plain object creation from our compiled blobs.
        unsafe {
            let motion_root: ID3D12RootSignature = device.CreateRootSignature(0, bytes(&cs))?;
            let motion_pso = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&motion_root),
                CS: code(&cs),
                ..Default::default()
            })?;
            let made_root: ID3D12RootSignature = device.CreateRootSignature(0, bytes(&vs))?;
            let mut lists = Vec::new();
            for _ in 0..LISTS {
                let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let list: ID3D12GraphicsCommandList =
                    device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                list.Close()?;
                lists.push((allocator, list, 0));
            }
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            Ok(FrameGen {
                motion_root,
                motion_pso,
                made_root,
                made_ps: (vs, ps),
                made_pso: None,
                heaps: Vec::new(),
                next_heap: 0,
                step: device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV),
                frames: [None, None],
                newest: 0,
                have: 0,
                over: None,
                with_over: false,
                motion: None,
                pairs: None,
                readbacks: Vec::new(),
                rb_next: 0,
                gmv_scale: (0.0, 0.0),
                gmv_quality: 0.0,
                use_gmv: false,
                lists,
                next_list: 0,
                fence,
                fenced: 0,
                due: None,
                last_real: None,
                interval: 0.1,
                stats: Stats::default(),
            })
        }
    }

    fn made_pso(&mut self, host: &Host, format: DXGI_FORMAT) -> windows::core::Result<ID3D12PipelineState> {
        if let Some((f, pso)) = &self.made_pso
            && *f == format
        {
            return Ok(pso.clone());
        }
        let (vs, ps) = &self.made_ps;
        let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            // SAFETY: a borrowed pointer to a live root signature.
            pRootSignature: unsafe { std::mem::transmute_copy(&self.made_root) },
            VS: code(vs),
            PS: code(ps),
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, ..Default::default() },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        desc.RTVFormats[0] = format;
        desc.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        // SAFETY: a complete description.
        let pso: ID3D12PipelineState = unsafe { host.device.CreateGraphicsPipelineState(&desc)? };
        self.made_pso = Some((format, pso.clone()));
        Ok(pso)
    }

    /// Our texture like `source` (one level), kept in [`READ`].
    fn plane(host: &Host, source: &D3D12_RESOURCE_DESC) -> Option<Plane> {
        let view = crate::compose::view(source)?;
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: source.Width,
            Height: source.Height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: source.Format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let mut texture: Option<ID3D12Resource> = None;
        // SAFETY: plain creation.
        unsafe {
            host.device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    READ,
                    None,
                    &mut texture,
                )
                .ok()?;
        }
        Some(Plane { texture: texture?, format: source.Format, view, size: (source.Width, source.Height) })
    }

    fn fits(plane: &Option<Plane>, d: &D3D12_RESOURCE_DESC) -> bool {
        plane.as_ref().is_some_and(|p| p.format == d.Format && p.size == (d.Width, d.Height))
    }

    /// Copies subresource 0 of `source` (in `state`) into `plane`.
    ///
    /// # Safety
    /// An open list; live resources.
    unsafe fn copy_in(list: &ID3D12GraphicsCommandList, source: &ID3D12Resource, state: D3D12_RESOURCE_STATES, plane: &Plane) {
        let copy_source = D3D12_RESOURCE_STATE_COPY_SOURCE;
        let mut pre = vec![transition(&plane.texture, READ, D3D12_RESOURCE_STATE_COPY_DEST)];
        if state != copy_source {
            pre.push(transition(source, state, copy_source));
        }
        // SAFETY: per the caller.
        unsafe {
            list.ResourceBarrier(&pre);
            let at = |r: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(r),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            list.CopyTextureRegion(&at(&plane.texture), 0, 0, 0, &at(source), None);
            let mut post = vec![transition(&plane.texture, D3D12_RESOURCE_STATE_COPY_DEST, READ)];
            if state != copy_source {
                post.push(transition(source, copy_source, state));
            }
            list.ResourceBarrier(&post);
        }
    }

    /// A descriptor set: 0 older frame, 1 newest frame, 2 the title's motion
    /// vectors (our copy, [`gmv`], or a null view), 3 block motion, 4
    /// interface plane (or a null view), 5 block motion for writing, 6 the
    /// calibration pairs for writing.
    fn views(&mut self, host: &Host) -> windows::core::Result<(ID3D12DescriptorHeap, u64)> {
        if self.heaps.len() < RING {
            // SAFETY: plain creation.
            let heap: ID3D12DescriptorHeap = unsafe {
                host.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 7,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })?
            };
            self.heaps.push(heap);
        }
        let heap = self.heaps[self.next_heap % self.heaps.len()].clone();
        self.next_heap += 1;
        let cpu = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * self.step as usize };
        let srv = |resource: Option<&ID3D12Resource>, format: DXGI_FORMAT, i: usize| {
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
            };
            // SAFETY: a slot of our heap; a live resource or a typed null view.
            unsafe { host.device.CreateShaderResourceView(resource, Some(&desc), at(i)) };
        };
        let uav = |resource: &ID3D12Resource, format: DXGI_FORMAT, i: usize| {
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC { Format: format, ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D, ..Default::default() };
            // SAFETY: a slot of our heap; a live resource.
            unsafe { host.device.CreateUnorderedAccessView(resource, None, Some(&desc), at(i)) };
        };
        let newest = self.frames[self.newest].as_ref();
        let older = if self.have >= 2 { self.frames[1 - self.newest].as_ref() } else { newest };
        if let (Some(o), Some(n)) = (older, newest) {
            srv(Some(&o.texture), o.view, 0);
            srv(Some(&n.texture), n.view, 1);
        }
        match gmv() {
            Some(g) => srv(Some(&g), DXGI_FORMAT_R16G16_FLOAT, 2),
            None => srv(None, DXGI_FORMAT_R16G16_FLOAT, 2),
        }
        match &self.motion {
            Some((m, _)) => {
                srv(Some(m), DXGI_FORMAT_R16G16_FLOAT, 3);
                uav(m, DXGI_FORMAT_R16G16_FLOAT, 5);
            }
            None => srv(None, DXGI_FORMAT_R16G16_FLOAT, 3),
        }
        match (&self.over, self.with_over) {
            (Some(o), true) => srv(Some(&o.texture), o.view, 4),
            _ => srv(None, DXGI_FORMAT_R8G8B8A8_UNORM, 4),
        }
        if let Some((p, _)) = &self.pairs {
            uav(p, DXGI_FORMAT_R32G32B32A32_FLOAT, 6);
        }
        let gpu = unsafe { heap.GetGPUDescriptorHandleForHeapStart() }.ptr;
        Ok((heap, gpu))
    }

    /// Draws into `back` (render target state): the frame at `t` between
    /// the older and newest (1: the newest itself), the interface plane over.
    ///
    /// # Safety
    /// An open list; `back` a live render target in `format`.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw(
        &mut self,
        host: &Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        (width, height): (u32, u32),
        t: f32,
        motion_first: bool,
    ) -> windows::core::Result<()> {
        let pso = self.made_pso(host, format)?;
        let (heap, gpu) = self.views(host)?;
        let step = self.step as u64;
        let has_gmv = gmv().is_some();
        // SAFETY: per the caller.
        unsafe {
            list.SetDescriptorHeaps(&[Some(heap)]);
            if motion_first
                && let (Some((motion, (mw, mh))), Some((pairs, _))) = (&self.motion, &self.pairs)
            {
                let newest = self.frames[self.newest].as_ref().map_or((0, 0), |p| (p.size.0 as u32, p.size.1));
                list.ResourceBarrier(&[
                    transition(motion, READ, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
                    transition(pairs, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
                ]);
                list.SetComputeRootSignature(&self.motion_root);
                list.SetPipelineState(&self.motion_pso);
                let constants = [newest.0, newest.1, BLOCK, u32::from(has_gmv)];
                list.SetComputeRoot32BitConstants(0, 4, constants.as_ptr().cast(), 0);
                list.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: gpu });
                list.SetComputeRootDescriptorTable(2, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: gpu + 5 * step });
                list.Dispatch(mw.div_ceil(8), mh.div_ceil(8), 1);
                list.ResourceBarrier(&[
                    transition(motion, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, READ),
                    transition(pairs, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE),
                ]);
                // The pairs to the CPU, read some frames later (`calibrate`).
                let n = self.readbacks.len();
                if has_gmv && n > 0 {
                    let (rb, _, pitch, size) = &self.readbacks[self.rb_next % n];
                    let dst = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(rb),
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                                Offset: 0,
                                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                    Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                                    Width: size.0,
                                    Height: size.1,
                                    Depth: 1,
                                    RowPitch: *pitch,
                                },
                            },
                        },
                    };
                    let src = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(pairs),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                    };
                    list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
                    self.rb_next += 1;
                }
            }
            let rtv = host.rtv(Some(back), None);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            list.SetGraphicsRootSignature(&self.made_root);
            list.SetPipelineState(&pso);
            let use_gmv = self.use_gmv && has_gmv;
            let constants = [
                t.to_bits(),
                BLOCK,
                u32::from(self.with_over),
                lean().to_bits(),
                u32::from(use_gmv),
                self.gmv_scale.0.to_bits(),
                self.gmv_scale.1.to_bits(),
                0,
            ];
            list.SetGraphicsRoot32BitConstants(0, 8, constants.as_ptr().cast(), 0);
            list.SetGraphicsRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: gpu });
            list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            list.RSSetViewports(&[D3D12_VIEWPORT { Width: width as f32, Height: height as f32, MaxDepth: 1.0, ..Default::default() }]);
            list.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 }]);
            list.DrawInstanced(3, 1, 0, 0);
        }
        Ok(())
    }

    /// The title's motion vectors against the motion found from the pictures,
    /// from a read-back some presents old: a scale per axis (least squares,
    /// sign included) and how well they agree, smoothed. They are used once
    /// they agree well (`VICTORY_FRAME_GEN_GMV=0`: never).
    fn calibrate(&mut self) {
        let n = self.readbacks.len();
        if n == 0 || self.rb_next < n {
            return;
        }
        // The oldest of the ring: written n - 1 presents ago.
        let (_, data, pitch, (w, h)) = self.readbacks[self.rb_next % n];
        let (mut mm, mut mv, mut vv) = ([0f64; 2], [0f64; 2], [0f64; 2]);
        let mut count = 0u32;
        for y in 0..h {
            for x in 0..w {
                // SAFETY: inside our mapped read-back buffer.
                let p = unsafe { std::slice::from_raw_parts(data.add((y * pitch) as usize + x as usize * 16).cast::<f32>(), 4) };
                let (m, v) = ([p[0] as f64, p[1] as f64], [p[2] as f64, p[3] as f64]);
                if !(m[0].is_finite() && m[1].is_finite() && v[0].is_finite() && v[1].is_finite()) || v[0].abs() + v[1].abs() < 0.75 {
                    continue;
                }
                count += 1;
                for k in 0..2 {
                    mm[k] += m[k] * m[k];
                    mv[k] += m[k] * v[k];
                    vv[k] += v[k] * v[k];
                }
            }
        }
        if count < 32 || mm[0] < 1e-12 || mm[1] < 1e-12 {
            return;
        }
        let scale = [mv[0] / mm[0], mv[1] / mm[1]];
        // Correlation per axis, the weaker of the two.
        let r = (0..2).map(|k| (mv[k] / (mm[k] * vv[k]).sqrt().max(1e-12)).abs()).fold(1.0, f64::min);
        let a = 0.2f32;
        self.gmv_scale = (self.gmv_scale.0 * (1.0 - a) + scale[0] as f32 * a, self.gmv_scale.1 * (1.0 - a) + scale[1] as f32 * a);
        self.gmv_quality = self.gmv_quality * (1.0 - a) + r as f32 * a;
        let allowed = gmv_asked();
        self.use_gmv = allowed && self.gmv_quality > 0.6;
    }

    /// At a real frame's present: copies its planes in and draws into `back`
    /// (in COPY_DEST before and after, as the present path keeps it) the
    /// frame halfway from the one before, or the real one if there is none.
    /// `None`: frame generation cannot take this frame (the caller presents
    /// as before).
    ///
    /// # Safety
    /// An open list; live resources in the states given.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn record(
        &mut self,
        host: &Host,
        list: &ID3D12GraphicsCommandList,
        scene: (&ID3D12Resource, D3D12_RESOURCE_STATES),
        over: Option<(&ID3D12Resource, D3D12_RESOURCE_STATES)>,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        size: (u32, u32),
    ) -> Option<Shown> {
        // SAFETY: live resources.
        let desc = unsafe { scene.0.GetDesc() };
        let next = 1 - self.newest;
        if !Self::fits(&self.frames[next], &desc) {
            self.frames[next] = Self::plane(host, &desc);
            self.have = 0;
        }
        if !Self::fits(&self.frames[self.newest], &desc) {
            self.have = 0;
        }
        let plane = self.frames[next].as_ref()?;
        // SAFETY: per the caller.
        unsafe { Self::copy_in(list, scene.0, scene.1, plane) };
        self.newest = next;
        self.have = (self.have + 1).min(2);
        self.with_over = false;
        if let Some((o, state)) = over {
            // SAFETY: a live resource.
            let d = unsafe { o.GetDesc() };
            if !Self::fits(&self.over, &d) {
                self.over = Self::plane(host, &d);
            }
            if let Some(plane) = &self.over {
                // SAFETY: per the caller.
                unsafe { Self::copy_in(list, o, state, plane) };
                self.with_over = true;
            }
        }
        let blocks = ((desc.Width as u32).div_ceil(BLOCK), desc.Height.div_ceil(BLOCK));
        if self.motion.as_ref().is_none_or(|m| m.1 != blocks) {
            let mdesc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: blocks.0 as u64,
                Height: blocks.1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_R16G16_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            };
            let mut m: Option<ID3D12Resource> = None;
            // SAFETY: plain creation.
            let _ = unsafe {
                host.device.CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &mdesc,
                    READ,
                    None,
                    &mut m,
                )
            };
            self.motion = m.map(|m| (m, blocks));
            // The calibration pairs, the same size, kept in COPY_SOURCE between
            // uses, and a ring of read-backs of them.
            let pdesc = D3D12_RESOURCE_DESC { Format: DXGI_FORMAT_R32G32B32A32_FLOAT, ..mdesc };
            let mut p: Option<ID3D12Resource> = None;
            // SAFETY: plain creation.
            let _ = unsafe {
                host.device.CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &pdesc,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    None,
                    &mut p,
                )
            };
            self.pairs = p.map(|p| (p, blocks));
            self.readbacks.clear();
            self.rb_next = 0;
            let pitch = (blocks.0 * 16).next_multiple_of(256);
            for _ in 0..4 {
                let rdesc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: (pitch * blocks.1) as u64,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT_UNKNOWN,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                };
                let mut r: Option<ID3D12Resource> = None;
                // SAFETY: plain creation and a lasting map of our own read-back buffer.
                unsafe {
                    if host
                        .device
                        .CreateCommittedResource(
                            &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
                            D3D12_HEAP_FLAG_NONE,
                            &rdesc,
                            D3D12_RESOURCE_STATE_COPY_DEST,
                            None,
                            &mut r,
                        )
                        .is_ok()
                        && let Some(r) = r
                    {
                        let mut data = std::ptr::null_mut();
                        if r.Map(0, None, Some(&mut data)).is_ok() {
                            self.readbacks.push((r, data.cast(), pitch, blocks));
                        }
                    }
                }
            }
        }
        if self.have >= 2 {
            self.calibrate();
        }
        let made = self.have >= 2 && self.motion.is_some();
        let now = Instant::now();
        if let Some(last) = self.last_real.replace(now) {
            let gap = now.duration_since(last).as_secs_f32().min(0.5);
            self.interval = self.interval * 0.8 + gap * 0.2;
        }
        // SAFETY: per the caller.
        let drawn = unsafe {
            list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            let drawn = self.draw(host, list, back, format, size, if made { 0.5 } else { 1.0 }, made);
            list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST)]);
            drawn
        };
        if let Err(e) = drawn {
            tracing::warn!(error = %e, "frame generation: not drawn");
        }
        self.stats_line();
        if made {
            self.stats.made += 1;
            Some(Shown::Made)
        } else {
            self.stats.plain += 1;
            Some(Shown::Real)
        }
    }

    /// After a made frame was presented: the real one is due half a real
    /// frame later.
    pub(crate) fn hold_real(&mut self) {
        let half = Duration::from_secs_f32((self.interval * 0.4).clamp(0.004, 0.1));
        self.due = Some(Instant::now() + half);
    }

    /// Shows the real frame held back, now: records its draw, runs it on
    /// `queue` and presents. `early`: a newer real frame is here first.
    pub(crate) fn show_real(
        &mut self,
        host: &Host,
        queue: &ID3D12CommandQueue,
        swap_chain: &windows::Win32::Graphics::Dxgi::IDXGISwapChain3,
        format: DXGI_FORMAT,
        size: (u32, u32),
        early: bool,
    ) {
        if self.due.take().is_none() {
            return;
        }
        let i = self.next_list;
        self.next_list = (i + 1) % LISTS;
        // SAFETY: our fence, allocator and list; the list's last run is waited for.
        unsafe {
            let ran = self.lists[i].2;
            if self.fence.GetCompletedValue() < ran {
                let _ = self.fence.SetEventOnCompletion(ran, windows::Win32::Foundation::HANDLE::default());
            }
            let (allocator, list, _) = &self.lists[i];
            let (allocator, list) = (allocator.clone(), list.clone());
            if allocator.Reset().is_err() || list.Reset(&allocator, None).is_err() {
                return;
            }
            let index = swap_chain.GetCurrentBackBufferIndex();
            let Ok(back) = swap_chain.GetBuffer::<ID3D12Resource>(index) else {
                let _ = list.Close();
                return;
            };
            list.ResourceBarrier(&[transition(&back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            let drawn = self.draw(host, &list, &back, format, size, 1.0, false);
            list.ResourceBarrier(&[transition(&back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT)]);
            if list.Close().is_err() || drawn.is_err() {
                return;
            }
            queue.ExecuteCommandLists(&[Some(list.cast().expect("a command list"))]);
            self.fenced += 1;
            let _ = queue.Signal(&self.fence, self.fenced);
            self.lists[i].2 = self.fenced;
            let _ = swap_chain.Present(0, windows::Win32::Graphics::Dxgi::DXGI_PRESENT(0));
        }
        if early {
            self.stats.real_early += 1;
        } else {
            self.stats.real_later += 1;
        }
    }

    fn stats_line(&mut self) {
        let now = Instant::now();
        let since = *self.stats.since.get_or_insert(now);
        let secs = now.duration_since(since).as_secs_f32();
        if secs < 10.0 {
            return;
        }
        let s = &self.stats;
        let real = s.real_later + s.real_early + s.plain;
        tracing::warn!(
            shown_per_s = format_args!("{:.1}", (s.made + real) as f32 / secs),
            real_per_s = format_args!("{:.1}", real as f32 / secs),
            made = s.made,
            real_paced = s.real_later,
            real_early = s.real_early,
            delay_ms = format_args!("{:.0}", self.interval * 500.0),
            game_vectors = gmv().is_some(),
            game_vectors_used = self.use_gmv,
            game_vectors_scale = format_args!("{:.2},{:.2}", self.gmv_scale.0, self.gmv_scale.1),
            game_vectors_fit = format_args!("{:.2}", self.gmv_quality),
            "Native Frame Gen Engine: frames shown (made + real) in the last 10 s"
        );
        self.stats = Stats { since: Some(now), ..Stats::default() };
    }
}

/// `VICTORY_FRAME_GEN_LEAN` (0.15): how much two halves may disagree before
/// a made pixel leans on the newest frame.
fn lean() -> f32 {
    static LEAN: OnceLock<f32> = OnceLock::new();
    *LEAN.get_or_init(|| {
        std::env::var("VICTORY_FRAME_GEN_LEAN").ok().and_then(|v| v.trim().parse().ok()).filter(|v: &f32| v.is_finite()).unwrap_or(0.15)
    })
}

// ---------------------------------------------------------------------------
// The title's own motion vectors, for made frames without guessing.
//
// Found by the render-target census (RTX 3050 Ti laptop, Series S): a
// two-channel 16-bit float target at the scene's size, bound with five other
// targets of that size (the geometry pass), ~130 times a second. When a list
// leaves it as a target, it is copied into a texture of ours there, through
// the list's own state tracking (`crate::draw`'s `set_targets`), so the made
// frame at the present reads this frame's vectors in a state we know.
// ---------------------------------------------------------------------------

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The title resource that holds its motion vectors, once found (0: not yet).
static GMV_TITLE: AtomicUsize = AtomicUsize::new(0);
/// The target seen most lately as one, and how many times in a row.
static CANDIDATE: Mutex<(usize, u32)> = Mutex::new((0, 0));
/// Our copy of the vectors.
static GMV: Mutex<Option<ID3D12Resource>> = Mutex::new(None);

/// Our copy of the title's motion vectors, if there is one.
pub(crate) fn gmv() -> Option<ID3D12Resource> {
    GMV.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The title resource that holds its motion vectors (0: not found yet).
pub(crate) fn gmv_title() -> usize {
    GMV_TITLE.load(Ordering::Relaxed)
}

/// Title resource `title` (host texture `texture`) is bound as target
/// `slot` of `count`: a two-channel 16-bit float target in a pass of five
/// targets or more is a candidate; the same one 50 times is it.
pub(crate) fn note_target(title: usize, texture: &ID3D12Resource, count: usize) {
    if !on() || !gmv_asked() || count < 5 || GMV_TITLE.load(Ordering::Relaxed) != 0 {
        return;
    }
    // SAFETY: a live resource.
    let d = unsafe { texture.GetDesc() };
    if d.Format != DXGI_FORMAT_R16G16_FLOAT || d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D {
        return;
    }
    let mut c = CANDIDATE.lock().unwrap_or_else(|e| e.into_inner());
    if c.0 == title {
        c.1 += 1;
        if c.1 == 50 {
            GMV_TITLE.store(title, Ordering::Relaxed);
            tracing::warn!(
                width = d.Width,
                height = d.Height,
                "Native Frame Gen Engine: the title's motion vectors found (a two-channel 16-bit float target of the geometry pass); made frames calibrate them against the pictures"
            );
        }
    } else {
        *c = (title, 1);
    }
}

/// Copies the title's motion vectors (`from`, in COPY_SOURCE) into ours, in
/// `list` (ours is kept readable between uses).
///
/// # Safety
/// An open list; a live texture in COPY_SOURCE in it.
pub(crate) unsafe fn copy_vectors(list: &ID3D12GraphicsCommandList, from: &ID3D12Resource) {
    let Some(host) = crate::host::host() else { return };
    // SAFETY: a live resource.
    let d = unsafe { from.GetDesc() };
    let ours = {
        let mut g = GMV.lock().unwrap_or_else(|e| e.into_inner());
        let fits = g.as_ref().is_some_and(|o| {
            // SAFETY: a live resource.
            let od = unsafe { o.GetDesc() };
            od.Width == d.Width && od.Height == d.Height
        });
        if !fits {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: d.Width,
                Height: d.Height,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_R16G16_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            let mut t: Option<ID3D12Resource> = None;
            // SAFETY: plain creation.
            let _ = unsafe {
                host.device.CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    READ,
                    None,
                    &mut t,
                )
            };
            *g = t;
        }
        g.clone()
    };
    let Some(ours) = ours else { return };
    // SAFETY: per the caller; our texture is readable between uses.
    unsafe {
        list.ResourceBarrier(&[transition(&ours, READ, D3D12_RESOURCE_STATE_COPY_DEST)]);
        let at = |r: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(r),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        list.CopyTextureRegion(&at(&ours), 0, 0, 0, &at(from), None);
        list.ResourceBarrier(&[transition(&ours, D3D12_RESOURCE_STATE_COPY_DEST, READ)]);
    }
}

/// `VICTORY_FRAME_GEN_GMV=1`: look for the title's motion vectors and copy
/// them for the made frames. Off by default: the target this finds (a
/// two-channel 16-bit float target of the geometry pass) did not agree with
/// the pictures' motion (fit 0.05-0.11, the scale changing sign; RTX 3050 Ti
/// laptop, 2026-12-02): not motion vectors (likely packed normals; the title
/// may make its motion in a compute pass), and its copies cost card time.
fn gmv_asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_FRAME_GEN_GMV").is_some_and(|v| v == "1"))
}
