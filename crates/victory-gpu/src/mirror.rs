//! Native Frame Gen Engine: the title's pool mirrored in the card's memory
//! (`VICTORY_POOL_MIRROR=<MiB>`, the size of the allocation to mirror, 1277
//! on Series S; off by default). The idea is VIctory-SandBar's (GPL-3.0,
//! `arena/mirror.rs`); this is a port of the idea onto this fork's copies.
//!
//! Why, measured (copy census, RTX 3050 Ti laptop): three refreshes in four
//! are of the title's 1277 MiB pool, ~300 a frame of ~13 KB, each with its
//! asking and bookkeeping on the submitting thread; and the card reads those
//! copies over PCIe.
//!
//! How:
//! - The pool's 64 KiB tiles get card memory (default heaps of [`CHUNK`])
//!   the first time a copy over them is made, up to
//!   `VICTORY_POOL_MIRROR_CARD_MB` (768).
//! - A copy over the pool is a reserved buffer of its own whose tiles are
//!   mapped to those tiles ([`placed`]): to the copies it is in place (no
//!   refresh, the title's memory as its CPU side), and each has its own
//!   buffer for its states.
//! - At each submission, before its lists ([`before`]): new tiles are mapped
//!   and filled whole, and pages the title's CPU wrote since (the write
//!   watch's journal, one look per run of mirrored tiles, and the writers'
//!   notices, [`wrote`]) are sent in one list.
//! - After its lists, before its fence ([`after`]): what shaders were
//!   declared to write in mirrored copies is copied by the card into the
//!   title's memory, opened as heaps over it. So what waits for the fence
//!   sees what it would with the copy in place. A page with such writes in
//!   the air is not sent from the title's memory until they have landed.
//!
//! Needs the submissions sent ahead (`crate::host::late`); refused (a copy
//! as before) over a window's edge, past the budget, or where the title's
//! memory cannot be opened.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::core::Interface;

const TILE: usize = 64 << 10;
/// One canonical reserved buffer per window of the pool.
const WINDOW: usize = 1 << 30;
const CHUNK: u64 = 64 << 20;
const CHUNK_TILES: u32 = (CHUNK / TILE as u64) as u32;
/// Title memory opened for the copies back, in pieces of this.
const BACK_CHUNK: usize = 2 << 20;
/// Of those, kept open at most (each pins its pages).
const BACK_KEPT: usize = 64;
/// Lists (and upload buffers) in the air at most: two a submission (the
/// send ahead, the copy back), ~17 submissions a frame, up to two frames in
/// the air. With 8 the submitting thread waited for the card at every
/// fourth submission (8.6% of it, profile prof4).
const RING: usize = 64;

fn asked_bytes() -> Option<usize> {
    static ASKED: OnceLock<Option<usize>> = OnceLock::new();
    *ASKED.get_or_init(|| {
        std::env::var("VICTORY_POOL_MIRROR").ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|&mb| mb > 0).map(|mb| mb << 20)
    })
}

fn budget_tiles() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| {
        let mb = std::env::var("VICTORY_POOL_MIRROR_CARD_MB").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(768);
        (mb << 20) / TILE
    })
}

/// The pool: start and bytes.
static POOL: OnceLock<(usize, usize)> = OnceLock::new();

/// The runtime gave the title `[at, at + len)`: the pool if it is the size asked for.
pub(crate) fn allocated(at: usize, len: usize) {
    if asked_bytes() != Some(len) || POOL.get().is_some() {
        return;
    }
    if !crate::host::late() {
        tracing::warn!("pool mirror (VICTORY_POOL_MIRROR): needs submissions sent ahead (VICTORY_RELAY / VICTORY_LATE_WAIT); not made");
        return;
    }
    if POOL.set((at, len)).is_ok() {
        tracing::warn!(at = format_args!("{at:#x}"), mib = len >> 20, budget_mib = budget_tiles() * TILE >> 20, "pool mirror (VICTORY_POOL_MIRROR): the title's pool mirrored in the card's memory");
    }
}

#[inline]
fn pool() -> Option<(usize, usize)> {
    POOL.get().copied()
}

/// Whether `[at, at + len)` lies in the pool.
pub(crate) fn in_pool(at: usize, len: usize) -> bool {
    pool().is_some_and(|(p, n)| p <= at && at.saturating_add(len) <= p + n)
}

struct Slot {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    upload: Option<(ID3D12Resource, *mut u8, usize)>,
    ran: u64,
}

struct State {
    /// Canonical reserved buffer of each window (made on first use).
    windows: Vec<Option<ID3D12Resource>>,
    heaps: Vec<ID3D12Heap>,
    /// Tiles taken in the last heap.
    used: u32,
    /// For each tile of the pool: its heap and tile there, if it has one.
    tiles: Vec<Option<(u32, u32)>>,
    mapped: usize,
    /// The journal's asking after which each tile was last sent (0: never).
    taken: Vec<u64>,
    /// Submission number until which shaders' writes there are in the air.
    gpu_until: Vec<u64>,
    /// Mappings to make: resource, its first tile, (pool tile) per tile.
    pending: Vec<(ID3D12Resource, Vec<usize>)>,
    /// Tiles to send whole (new), ranges told written.
    fresh: Vec<usize>,
    notices: Vec<(usize, usize)>,
    /// The copies' own buffers (by raw pointer): theirs is a mirrored copy.
    ours: HashMap<usize, ID3D12Resource>,
    slots: Vec<Slot>,
    next: usize,
    fence: Option<ID3D12Fence>,
    fenced: u64,
    /// Title memory opened for copies back: chunk -> (heap, buffer, last use).
    back: HashMap<usize, (ID3D12Heap, ID3D12Resource, u64)>,
}

// SAFETY: D3D12 objects are free-threaded; the raw upload pointers are only
// used under the lock.
unsafe impl Send for State {}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// placed, refused (edge, budget, not openable, no card memory), tiles mapped,
/// bytes sent new, bytes sent written, sends skipped for writes in the air,
/// bytes copied back.
static STATS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];

fn state<'a>(g: &'a mut Option<State>) -> &'a mut State {
    g.get_or_insert_with(|| {
        let tiles = pool().map_or(0, |(_, n)| n / TILE);
        State {
            windows: Vec::new(),
            heaps: Vec::new(),
            used: CHUNK_TILES,
            tiles: vec![None; tiles],
            mapped: 0,
            taken: vec![0; tiles],
            gpu_until: vec![0; tiles],
            pending: Vec::new(),
            fresh: Vec::new(),
            notices: Vec::new(),
            ours: Default::default(),
            slots: Vec::new(),
            next: 0,
            fence: None,
            fenced: 0,
            back: HashMap::new(),
        }
    })
}

fn buffer_desc(bytes: u64) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    }
}

fn reserved(device: &ID3D12Device, bytes: u64) -> Option<ID3D12Resource> {
    let mut r: Option<ID3D12Resource> = None;
    // SAFETY: plain creation.
    unsafe { device.CreateReservedResource(&buffer_desc(bytes), D3D12_RESOURCE_STATE_COMMON, None, &mut r) }.ok()?;
    r
}

/// A copy of title memory `[start, start + len)` over the pool's mirror, if
/// it lies in the pool and can be had.
pub(crate) fn placed(start: u64, len: u64) -> Option<crate::inplace::Placed> {
    let (pool, _) = pool()?;
    let (at, end) = (start as usize, (start + len.max(1)) as usize);
    if !in_pool(at, end - at) {
        return None;
    }
    let (a, e) = (at & !(TILE - 1), end.next_multiple_of(TILE));
    if (a - pool) / WINDOW != (e - 1 - pool) / WINDOW {
        STATS[1].fetch_add(1, Relaxed);
        return None;
    }
    // Its shaders' writes are copied back into the title's memory, opened as
    // a heap: it must be openable.
    if !crate::inplace::private_whole(a, e - a) {
        STATS[3].fetch_add(1, Relaxed);
        return None;
    }
    let host = crate::host::host()?;
    if host.unified() {
        return None;
    }
    let device = &host.device;
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let s = state(&mut g);
    let w = (a - pool) / WINDOW;
    let (first, last) = ((a - pool) / TILE, (e - pool) / TILE);
    let new = (first..last).filter(|&t| s.tiles[t].is_none()).count();
    if s.mapped + new > budget_tiles() {
        STATS[2].fetch_add(1, Relaxed);
        return None;
    }
    if s.windows.len() <= w {
        s.windows.resize(w + 1, None);
    }
    if s.windows[w].is_none() {
        let window_bytes = (pool_len() - w * WINDOW).min(WINDOW) as u64;
        let Some(r) = reserved(device, window_bytes.next_multiple_of(TILE as u64)) else {
            STATS[4].fetch_add(1, Relaxed);
            return None;
        };
        crate::host::name(&r, || format!("pool mirror window {w}"));
        s.windows[w] = Some(r);
    }
    for t in first..last {
        if s.tiles[t].is_some() {
            continue;
        }
        if s.used == CHUNK_TILES {
            let mut heap: Option<ID3D12Heap> = None;
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: CHUNK,
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                Alignment: 0,
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
            };
            // SAFETY: plain creation.
            if unsafe { device.CreateHeap(&desc, &mut heap) }.is_err() || heap.is_none() {
                STATS[4].fetch_add(1, Relaxed);
                return None;
            }
            let heap = heap?;
            // The card reads these every frame: last to go to the PC's
            // memory, after the render targets (`VICTORY_CARD_FIT`).
            if crate::heat::fitting() {
                crate::host::set_priority(&heap, D3D12_RESIDENCY_PRIORITY_HIGH);
            }
            s.heaps.push(heap);
            s.used = 0;
        }
        s.tiles[t] = Some(((s.heaps.len() - 1) as u32, s.used));
        s.used += 1;
        s.mapped += 1;
        s.fresh.push(t);
        let window = s.windows[w].clone()?;
        s.pending.push((window, vec![t]));
        STATS[5].fetch_add(1, Relaxed);
    }
    let buffer = reserved(device, (e - a) as u64)?;
    crate::host::name(&buffer, || format!("title memory {start:#x}+{len:#x} on the pool mirror"));
    s.pending.push((buffer.clone(), (first..last).collect()));
    s.ours.insert(buffer.as_raw() as usize, buffer.clone());
    let heap = s.heaps.last()?.clone();
    STATS[0].fetch_add(1, Relaxed);
    drop(g);
    let bias = (at - a) as u64;
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() } + bias;
    Some(crate::inplace::Placed { buffer, heap, gpu, bias })
}

/// Bytes of the card's memory the mirror's tiles have taken (heaps made).
pub(crate) fn card_bytes() -> u64 {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, |s| s.heaps.len() as u64 * CHUNK)
}

fn pool_len() -> usize {
    pool().map_or(0, |(_, n)| n)
}

/// Whether `buffer` is a mirrored copy's.
pub(crate) fn is_ours(buffer: &ID3D12Resource) -> bool {
    if pool().is_none() {
        return false;
    }
    STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.ours.contains_key(&(buffer.as_raw() as usize)))
}

/// A writer told that `[at, at + len)` changed (DirectStorage, file reads,
/// our landings): sent at the next submission where mirrored.
pub(crate) fn wrote(at: usize, len: usize) {
    crate::moves::note(crate::moves::Kind::Told, (len >> 10) as u32, at as u64);
    let Some((p, n)) = pool() else { return };
    let (from, to) = (at.max(p), at.saturating_add(len).min(p + n));
    if from >= to {
        return;
    }
    if let Some(s) = STATE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        s.notices.push((from, to));
    }
}

/// `VICTORY_MIRROR_FOLD=1` (off by default): the mirror's two lists go into
/// the submission's own send instead of one each. The card stood ~5 ms a frame
/// before the mirror's lists and ~2.5 around its copies back (run gaps-1).
pub(crate) fn fold() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_MIRROR_FOLD").is_some_and(|v| v == "1"))
}

/// Folded: the lists to go ahead of and behind the submission's.
static FOLDED: Mutex<[Option<ID3D12CommandList>; 2]> = Mutex::new([None, None]);

/// The folded lists of this submission, taken.
pub(crate) fn folded() -> [Option<ID3D12CommandList>; 2] {
    std::mem::take(&mut *FOLDED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Folded: the submission's lists are sent; the mirror's fence after them.
pub(crate) fn sent(queue: &ID3D12CommandQueue) {
    let g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = g.as_ref()
        && let Some(fence) = &s.fence
    {
        // SAFETY: our fence on the host's queue.
        let _ = unsafe { queue.Signal(fence, s.fenced) };
    }
}

/// Everything before has run, and what it wrote is seen through any buffer
/// over the same tiles: within one send the card is not told so by itself.
fn all_tiles_seen(list: &ID3D12GraphicsCommandList) {
    let barriers = [
        D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Aliasing: std::mem::ManuallyDrop::new(D3D12_RESOURCE_ALIASING_BARRIER {
                    pResourceBefore: std::mem::ManuallyDrop::new(None),
                    pResourceAfter: std::mem::ManuallyDrop::new(None),
                }),
            },
        },
        D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER { pResource: std::mem::ManuallyDrop::new(None) }),
            },
        },
    ];
    // SAFETY: an open list; null resources are "any".
    unsafe { list.ResourceBarrier(&barriers) };
}

/// Back to the common state (a buffer keeps a promoted state between the
/// lists of one send).
fn to_common(list: &ID3D12GraphicsCommandList, buffers: &[ID3D12Resource], from: D3D12_RESOURCE_STATES) {
    let mut seen = std::collections::HashSet::new();
    let barriers: Vec<D3D12_RESOURCE_BARRIER> = buffers
        .iter()
        .filter(|b| seen.insert(b.as_raw() as usize))
        .map(|b| crate::host::transition(b, from, D3D12_RESOURCE_STATE_COMMON))
        .collect();
    if !barriers.is_empty() {
        // SAFETY: an open list, live buffers it used in `from`.
        unsafe { list.ResourceBarrier(&barriers) };
    }
}

/// Before a submission's lists, on the host's queue: new tiles mapped, and
/// what changed sent, in a list of its own. `reads`: the title ranges the
/// submission's lists read through mirrored copies. `finished`: the newest
/// submission the card has finished.
pub(crate) fn before(device: &ID3D12Device, queue: &ID3D12CommandQueue, finished: u64, reads: &[(usize, usize)]) {
    let Some((pool, _)) = pool() else { return };
    let started = std::time::Instant::now();
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = g.as_mut() else { return };
    map_pending(queue, s);
    // Pages to send: new tiles whole, notices, then the journal over the
    // mirrored tiles' runs.
    let mut send: Vec<(usize, usize)> = Vec::new();
    let fresh = std::mem::take(&mut s.fresh);
    for &t in &fresh {
        send.push((pool + t * TILE, pool + (t + 1) * TILE));
    }
    let new_bytes = (fresh.len() * TILE) as u64;
    let notices = std::mem::take(&mut s.notices);
    // The tiles this submission's lists read (their refresh steps of mirrored
    // copies), joined: asking the kernel about every mirrored tile at each
    // submission was a fifth of the submitting thread (`GetWriteWatch` over
    // ~265 MB, 17 times a frame). A tile not read now keeps its asking, and
    // what was written there is found when a submission reads it.
    let mut tiles_read: Vec<(usize, usize)> = reads
        .iter()
        .filter_map(|&(a, b)| {
            let (a, b) = (a.max(pool), b.min(pool + s.tiles.len() * TILE));
            (a < b).then(|| ((a - pool) / TILE, (b - pool).div_ceil(TILE)))
        })
        .collect();
    tiles_read.sort_unstable();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (from, to) in tiles_read {
        match runs.last_mut() {
            Some((_, end)) if from <= *end + 4 => *end = (*end).max(to),
            _ => runs.push((from, to)),
        }
    }
    let mut written = 0u64;
    let mut skipped = 0u64;
    // Only the 4 KiB parts the CPU wrote since the tile was last sent: what
    // shaders wrote beside them in the mirror stays (the pool is
    // write-combined: `VICTORY_WC_NO_BACK` leaves shaders' writes on the
    // card, and the precise refreshes this replaces never sent over them).
    const PART: usize = 4096;
    for (from, to) in runs {
        let Some((now, pages)) = crate::watch::writes(pool + from * TILE, pool + to * TILE, false) else { continue };
        let mut due: Vec<(usize, u64)> = Vec::new();
        let mut tiles: Vec<usize> = Vec::new();
        for (page, asking) in pages {
            let t = (page * crate::watch::PAGE - pool) / TILE;
            if t >= s.taken.len() || s.tiles[t].is_none() || asking <= s.taken[t] {
                continue;
            }
            if s.gpu_until[t] > finished {
                skipped += 1;
                continue;
            }
            due.push((page, s.taken[t]));
            tiles.push(t);
        }
        let masks = crate::watch::parts_written(&due);
        for (&t, mask) in tiles.iter().zip(masks) {
            let base = pool + t * TILE;
            let mut k = 0;
            while k < TILE / PART {
                if mask >> k & 1 == 0 {
                    k += 1;
                    continue;
                }
                let first = k;
                while k < TILE / PART && mask >> k & 1 != 0 {
                    k += 1;
                }
                send.push((base + first * PART, base + k * PART));
                written += ((k - first) * PART) as u64;
            }
        }
        for t in from..to {
            if s.tiles[t].is_some() && s.gpu_until[t] <= finished && s.taken[t] < now {
                s.taken[t] = now;
            }
        }
    }
    for (from, to) in notices {
        // Exactly what was told, in whole 4 KiB parts, where mirrored.
        let (a, e) = (from & !(PART - 1), to.next_multiple_of(PART));
        let mut at = a;
        while at < e {
            let t = (at - pool) / TILE;
            let end = e.min(pool + (t + 1) * TILE);
            if t < s.tiles.len() && s.tiles[t].is_some() {
                send.push((at, end));
                written += (end - at) as u64;
            }
            at = end;
        }
    }
    STATS[6].fetch_add(new_bytes, Relaxed);
    STATS[7].fetch_add(written, Relaxed);
    STATS[8].fetch_add(skipped, Relaxed);
    if send.is_empty() {
        drop(g);
        line(started);
        return;
    }
    send.sort_unstable();
    send.dedup();
    let bytes: usize = send.iter().map(|(a, b)| b - a).sum();
    for &(a, b) in &send {
        crate::moves::note(crate::moves::Kind::Mirror, (b - a) as u32, a as u64);
    }
    let Some(slot) = take_slot(device, s, bytes) else {
        tracing::warn!(bytes, "pool mirror: no list or upload memory to send with; the mirror is behind");
        return;
    };
    let windows = s.windows.clone();
    let slot = &mut s.slots[slot];
    let Some((upload, data, _)) = slot.upload.clone() else { return };
    // SAFETY: our list and allocator, their last run finished; the title's
    // memory is committed (the pool), the upload buffer is ours and big
    // enough, the mirror's windows are live.
    unsafe {
        if slot.allocator.Reset().is_err() || slot.list.Reset(&slot.allocator, None).is_err() {
            return;
        }
        let timed = crate::cardmeter::begin(&slot.list, crate::cardmeter::Kind::Sync);
        let mut used: Vec<ID3D12Resource> = Vec::new();
        let mut at = 0usize;
        for &(from, to) in &send {
            let n = to - from;
            std::ptr::copy_nonoverlapping(from as *const u8, data.add(at), n);
            let w = (from - pool) / WINDOW;
            if let Some(Some(window)) = windows.get(w) {
                slot.list.CopyBufferRegion(window, (from - pool - w * WINDOW) as u64, &upload, at as u64, n as u64);
                if used.last().is_none_or(|u| u.as_raw() != window.as_raw()) {
                    used.push(window.clone());
                }
            }
            at += n;
        }
        if fold() {
            to_common(&slot.list, &used, D3D12_RESOURCE_STATE_COPY_DEST);
            all_tiles_seen(&slot.list);
        }
        crate::cardmeter::end(&slot.list, timed);
        if slot.list.Close().is_err() {
            return;
        }
        if fold() {
            FOLDED.lock().unwrap_or_else(|e| e.into_inner())[0] = slot.list.cast().ok();
        } else {
            queue.ExecuteCommandLists(&[Some(slot.list.cast().expect("a command list"))]);
        }
        s.fenced += 1;
        if !fold()
            && let Some(fence) = &s.fence
        {
            let _ = queue.Signal(fence, s.fenced);
        }
        slot.ran = s.fenced;
    }
    drop(g);
    line(started);
}

/// Mappings the copies made since the last submission, made now from the
/// submitting thread (made from the title's recording threads beside the
/// queue's other calls they lost the device: VIctory-SandBar, 2026-12-01).
fn map_pending(queue: &ID3D12CommandQueue, s: &mut State) {
    for (resource, tiles) in std::mem::take(&mut s.pending) {
        // The canonical window takes its tile at the tile's place in the
        // window; a copy's buffer from its first tile on.
        let window_tile = tiles.len() == 1 && s.windows.iter().flatten().any(|w| w.as_raw() == resource.as_raw());
        for (i, &t) in tiles.iter().enumerate() {
            let Some((heap, heap_tile)) = s.tiles[t] else { continue };
            let x = if window_tile { (t % (WINDOW / TILE)) as u32 } else { i as u32 };
            let start = D3D12_TILED_RESOURCE_COORDINATE { X: x, ..Default::default() };
            let size = D3D12_TILE_REGION_SIZE { NumTiles: 1, UseBox: false.into(), ..Default::default() };
            let flags = D3D12_TILE_RANGE_FLAG_NONE;
            let count = 1u32;
            // SAFETY: a reserved resource of ours and a live heap; one tile.
            unsafe {
                queue.UpdateTileMappings(
                    &resource,
                    1,
                    Some(&start),
                    Some(&size),
                    &s.heaps[heap as usize],
                    1,
                    Some(&flags),
                    Some(&heap_tile),
                    Some(&count),
                    D3D12_TILE_MAPPING_FLAG_NONE,
                );
            }
        }
    }
}

/// A list slot whose last run finished, with upload memory of `bytes` or more.
fn take_slot(device: &ID3D12Device, s: &mut State, bytes: usize) -> Option<usize> {
    if s.fence.is_none() {
        // SAFETY: plain creation.
        s.fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.ok();
    }
    if s.slots.len() < RING {
        // SAFETY: plain creation.
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).ok()?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).ok()?;
            list.Close().ok()?;
            s.slots.push(Slot { allocator, list, upload: None, ran: 0 });
        }
    }
    let i = s.next % s.slots.len();
    s.next += 1;
    let fence = s.fence.clone()?;
    let slot = &mut s.slots[i];
    // SAFETY: our fence; waits until the slot's last run finished.
    unsafe {
        if fence.GetCompletedValue() < slot.ran {
            fence.SetEventOnCompletion(slot.ran, windows::Win32::Foundation::HANDLE::default()).ok()?;
        }
    }
    if bytes > 0 && slot.upload.as_ref().is_none_or(|u| u.2 < bytes) {
        let size = bytes.next_power_of_two().max(4 << 20);
        let mut r: Option<ID3D12Resource> = None;
        let desc = D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_NONE, ..buffer_desc(size as u64) };
        // SAFETY: plain creation and a map of our own upload buffer.
        unsafe {
            device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                    None,
                    &mut r,
                )
                .ok()?;
            let r = r?;
            let mut data = std::ptr::null_mut();
            r.Map(0, None, Some(&mut data)).ok()?;
            slot.upload = Some((r, data.cast(), size));
        }
    }
    Some(i)
}

/// After a submission's lists, before its fence: what shaders were declared
/// to write in mirrored copies (`(copy's buffer, title ranges)`) copied by
/// the card into the title's memory. `number`: the submission's.
pub(crate) fn after(device: &ID3D12Device, queue: &ID3D12CommandQueue, written: &[(ID3D12Resource, Vec<(usize, usize)>)], number: u64) {
    let Some((pool, _)) = pool() else { return };
    if written.is_empty() {
        return;
    }
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = g.as_mut() else { return };
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for (buffer, rs) in written {
        if !s.ours.contains_key(&(buffer.as_raw() as usize)) {
            continue;
        }
        for &(a, b) in rs {
            let (a, b) = (a.max(pool), b.min(pool + pool_len()));
            if a < b {
                ranges.push((a, b));
            }
        }
    }
    if ranges.is_empty() {
        return;
    }
    ranges.sort_unstable();
    // One range per run that touches.
    let mut joined: Vec<(usize, usize)> = Vec::new();
    for (a, b) in ranges {
        match joined.last_mut() {
            Some((_, e)) if a <= *e => *e = (*e).max(b),
            _ => joined.push((a, b)),
        }
    }
    joined.iter().for_each(|&(a, b)| crate::server::copied_back(a, b));
    let windows = s.windows.clone();
    let Some(slot) = take_slot(device, s, 0) else { return };
    let mut copied = 0u64;
    // The title's memory each range lies in, opened (kept, the least used let go).
    let mut targets: Vec<(usize, usize, ID3D12Resource, u64)> = Vec::new();
    for &(a, b) in &joined {
        let mut at = a;
        while at < b {
            let chunk = at & !(BACK_CHUNK - 1);
            let end = b.min(chunk + BACK_CHUNK);
            let entry = match s.back.get_mut(&chunk) {
                Some(e) => {
                    e.2 = number;
                    Some(e.1.clone())
                }
                None => crate::inplace::open(device, crate::inplace::From::Part(chunk, BACK_CHUNK))
                    .ok()
                    .and_then(|heap| crate::inplace::place(device, &heap, 0, BACK_CHUNK as u64).ok().map(|buf| (heap, buf)))
                    .map(|(heap, buf)| {
                        s.back.insert(chunk, (heap, buf.clone(), number));
                        buf
                    }),
            };
            match entry {
                Some(buf) => targets.push((at, end, buf, (at - chunk) as u64)),
                None => tracing::warn!(at = format_args!("{at:#x}"), "pool mirror: the title's memory could not be opened for a copy back; its shaders' writes stay on the card"),
            }
            at = end;
        }
        // The tiles under it are not sent from the title's memory until this lands.
        for t in (a - pool) / TILE..(b - pool).div_ceil(TILE) {
            if t < s.gpu_until.len() {
                s.gpu_until[t] = number;
            }
        }
    }
    if s.back.len() > BACK_KEPT {
        let mut by_use: Vec<(u64, usize)> = s.back.iter().map(|(&c, e)| (e.2, c)).collect();
        by_use.sort_unstable();
        for (used, c) in by_use.into_iter().take(s.back.len() - BACK_KEPT) {
            // (Held by the list that last used it until it ran: kept a while.)
            if used + RING as u64 * 4 < number {
                s.back.remove(&c);
            }
        }
    }
    let fenced = s.fenced + 1;
    let slot_ref = &mut s.slots[slot];
    // SAFETY: our list, its last run finished; live buffers, ranges inside.
    unsafe {
        if slot_ref.allocator.Reset().is_err() || slot_ref.list.Reset(&slot_ref.allocator, None).is_err() {
            return;
        }
        let timed = crate::cardmeter::begin(&slot_ref.list, crate::cardmeter::Kind::Check);
        if fold() {
            all_tiles_seen(&slot_ref.list);
        }
        let (mut read, mut put): (Vec<ID3D12Resource>, Vec<ID3D12Resource>) = (Vec::new(), Vec::new());
        for (a, b, buf, off) in &targets {
            let w = (a - pool) / WINDOW;
            if let Some(Some(window)) = windows.get(w) {
                slot_ref.list.CopyBufferRegion(buf, *off, window, (a - pool - w * WINDOW) as u64, (b - a) as u64);
                read.push(window.clone());
                put.push(buf.clone());
                copied += (b - a) as u64;
            }
        }
        if fold() {
            to_common(&slot_ref.list, &read, D3D12_RESOURCE_STATE_COPY_SOURCE);
            to_common(&slot_ref.list, &put, D3D12_RESOURCE_STATE_COPY_DEST);
        }
        crate::cardmeter::end(&slot_ref.list, timed);
        if slot_ref.list.Close().is_err() {
            return;
        }
        if fold() {
            FOLDED.lock().unwrap_or_else(|e| e.into_inner())[1] = slot_ref.list.cast().ok();
        } else {
            queue.ExecuteCommandLists(&[Some(slot_ref.list.cast().expect("a command list"))]);
        }
        slot_ref.ran = fenced;
    }
    s.fenced = fenced;
    if !fold()
        && let Some(fence) = &s.fence
    {
        // SAFETY: our fence on the host's queue.
        let _ = unsafe { queue.Signal(fence, fenced) };
    }
    STATS[9].fetch_add(copied, Relaxed);
}

fn line(_started: std::time::Instant) {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    let last = LAST.load(Relaxed);
    if now < last + 10_000 || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let s: Vec<u64> = STATS.iter().map(|s| s.load(Relaxed)).collect();
    let mapped = STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, |s| s.mapped);
    tracing::warn!(
        copies_placed = s[0],
        refused_window_edge = s[1],
        refused_budget = s[2],
        refused_not_openable = s[3],
        refused_no_card_memory = s[4],
        tiles = mapped,
        card_mib = mapped * TILE >> 20,
        sent_new_mb = s[6] >> 20,
        sent_written_mb = s[7] >> 20,
        held_for_writes_in_the_air = s[8],
        copied_back_mb = s[9] >> 20,
        "pool mirror (VICTORY_POOL_MIRROR): since the start"
    );
}

/// Whether the pool is mirrored in this run.
pub(crate) fn in_use() -> bool {
    pool().is_some()
}

/// `VICTORY_POOL_MIRROR_BACK=0`: what shaders write in mirrored copies stays
/// on the card, none of it copied into title memory (VIctory-SandBar's
/// `VICTORY_POOL_BACK=0`: the title reads back almost nothing of what the
/// card writes there). On (1) by default: off broke the picture here (black
/// frames, then the whole scene washed out white, as if the exposure the
/// title reads back went missing; RTX 3050 Ti laptop, 2026-12-02).
pub(crate) fn back() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_POOL_MIRROR_BACK").is_none_or(|v| v != "0"))
}
