//! Sparse windows (`VICTORY_SPARSE_WINDOWS=1`; off by default): the memory saver,
//! after Darner's page buffers (`DARNER_PAGE_BUFFERS=3`, tyr0nsur's fork), made
//! smaller for this code.
//!
//! A window of title memory that the card reads from the PC's memory used to be one
//! buffer as big as the window. The empty-page count (`VICTORY_ZERO_CENSUS`, run
//! zeros-2, 2026-12-04) found about half of those bytes are pages of zeros: 0.8 to
//! 1.3 GB of the PC's memory that hold nothing.
//!
//! Here such a window is a reserved buffer (its full size and address, no memory)
//! whose 64 KiB tiles get memory only when a refresh carries bytes that are not all
//! zeros into them. The memory comes from 64 MiB heaps in the PC's memory, each with
//! one buffer placed over all of it and mapped once, so the CPU writes title bytes
//! straight into the tile ([`Sparse::write`]). A tile with no memory reads as zeros
//! on the card (tiled resources tier 2 and up), which is what it holds.
//!
//! The window's CPU side (`Shadow::data`) is only committed address space, never
//! written while the window is sparse, so it takes no RAM; a stray read finds zeros.
//!
//! The first time shaders are declared to write the window ([`Sparse::end`]), it
//! stops being sparse for good: every tile gets memory (zeros where it had none),
//! the CPU side is filled from the tiles, and from then on it is an ordinary copy
//! with two sides whose card side happens to lie in the PC's memory.
//!
//! Better than Darner's in one way: Darner fills a newly given tile from title memory
//! in full; here only the bytes asked for go in, the rest stays zeros as the copy held
//! them, so a refresh never carries bytes nobody asked to refresh.
//!
//! New mappings go to the queue ahead of the lists that read them ([`map_pending`],
//! called before a submission's lists are sent). Tiles of a window that is let go
//! return to the pool once the submissions that may read them are done
//! (`crate::host::retire`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};

const TILE: u64 = 64 << 10;
/// Tiles in one of a window's own heaps (256 KiB): its heaps go when it goes, so
/// no window's leftover tiles hold another's memory.
const HEAP_TILES: u32 = 4;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_SPARSE_WINDOWS").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::warn!("sparse windows (VICTORY_SPARSE_WINDOWS=1): windows in the PC's memory take memory only for tiles that hold something");
        }
        on
    })
}

/// Windows smaller than this stay as they were (`VICTORY_SPARSE_MIN_KB`, 1024).
pub(crate) fn floor() -> u64 {
    static MIN: OnceLock<u64> = OnceLock::new();
    *MIN.get_or_init(|| {
        std::env::var("VICTORY_SPARSE_MIN_KB").ok().and_then(|v| v.trim().parse::<u64>().ok()).map_or(1 << 20, |kb| kb.max(64) << 10)
    })
}

/// 0 windows made sparse; 1 their bytes whole; 2 tiles with memory now; 3 heaps;
/// 4 windows that ended (a shader write); 5 tiles given for bytes; 6 tiles given at
/// an end; 7 `UpdateTileMappings` calls; 8 their microseconds; 9 windows that could
/// not be made sparse; 10 bytes written straight into tiles; 11 writes of zeros into
/// tiles without memory, left out; 12 sparse windows alive.
static STATS: [AtomicU64; 13] = [const { AtomicU64::new(0) }; 13];

struct Heap {
    heap: ID3D12Heap,
    _placed: ID3D12Resource,
    /// Where the CPU sees the heap's first tile.
    cpu: usize,
    free: Vec<u32>,
}

// SAFETY: a heap of the device and a buffer over it, used only in device and queue
// calls (any thread) and through the mapping; the free list is behind its window's lock.
unsafe impl Send for Heap {}

impl Drop for Heap {
    fn drop(&mut self) {
        STATS[3].fetch_sub(1, Ordering::Relaxed);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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

fn new_heap(device: &ID3D12Device, tiles: u32) -> Option<Heap> {
    let bytes = u64::from(tiles) * TILE;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: bytes,
        Properties: D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    let mut placed: Option<ID3D12Resource> = None;
    let mut data = std::ptr::null_mut();
    // SAFETY: plain creation; a buffer placed over the whole heap, mapped once.
    unsafe {
        device.CreateHeap(&desc, &mut heap).ok()?;
        let heap = heap.as_ref()?;
        device.CreatePlacedResource(heap, 0, &buffer_desc(bytes), D3D12_RESOURCE_STATE_COMMON, None, &mut placed).ok()?;
        placed.as_ref()?.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut data)).ok()?;
    }
    if data.is_null() {
        return None;
    }
    STATS[3].fetch_add(1, Ordering::Relaxed);
    Some(Heap { heap: heap?, _placed: placed?, cpu: data as usize, free: (0..tiles).rev().collect() })
}

/// One tile from a window's own heaps, a new heap of up to [`HEAP_TILES`] tiles
/// (no more than the window has left) when they are full: (heap, tile in it, where
/// the CPU sees it).
fn take_tile(device: &ID3D12Device, heaps: &mut Vec<Heap>, left: u32) -> Option<(u32, u32, usize)> {
    if let Some((at, h)) = heaps.iter_mut().enumerate().rev().find(|(_, h)| !h.free.is_empty()) {
        let tile = h.free.pop()?;
        return Some((at as u32, tile, h.cpu + tile as usize * TILE as usize));
    }
    let mut h = new_heap(device, left.clamp(1, HEAP_TILES))?;
    let tile = h.free.pop()?;
    let cpu = h.cpu + tile as usize * TILE as usize;
    heaps.push(h);
    Some((heaps.len() as u32 - 1, tile, cpu))
}

const NONE: u64 = u64::MAX;

fn pack(heap: u32, tile: u32) -> u64 {
    (u64::from(heap) << 32) | u64::from(tile)
}

struct State {
    /// By tile of the window: where the CPU sees its memory (0: none).
    cpu: Vec<usize>,
    /// By tile: its heap and tile there ([`pack`]), or [`NONE`].
    at: Vec<u64>,
    /// Tiles given memory whose mapping is not on the queue yet.
    pending: Vec<u32>,
    /// The window's own heaps.
    heaps: Vec<Heap>,
    /// Tiles with memory.
    given: u32,
}

impl State {
    fn take(&mut self, device: &ID3D12Device) -> Option<(u32, u32, usize)> {
        let left = self.cpu.len() as u32 - self.given;
        let got = take_tile(device, &mut self.heaps, left)?;
        self.given += 1;
        Some(got)
    }
}

/// A sparse window's card side.
pub(crate) struct Sparse {
    buffer: ID3D12Resource,
    size: u64,
    state: Mutex<State>,
    /// Still sparse (no shader write declared yet).
    direct: AtomicBool,
    /// Writes hold it to read; [`Sparse::end`] to write.
    gate: RwLock<()>,
}

// SAFETY: the buffer is used only in queue calls; the rest is behind locks or atomic.
unsafe impl Send for Sparse {}
unsafe impl Sync for Sparse {}

/// Windows with mappings waiting for the queue.
static WAITING: Mutex<Vec<Weak<Sparse>>> = Mutex::new(Vec::new());

/// A sparse window of `size` bytes: the reserved buffer shaders see, its pages, and a
/// CPU side of committed address space (zeros, no RAM until written).
pub(crate) fn make(size: u64) -> Option<(ID3D12Resource, Arc<Sparse>, *mut u8)> {
    let host = crate::host::host()?;
    let bytes = size.next_multiple_of(TILE);
    let mut buffer: Option<ID3D12Resource> = None;
    // SAFETY: plain creation.
    if unsafe { host.device.CreateReservedResource(&buffer_desc(bytes), D3D12_RESOURCE_STATE_COMMON, None, &mut buffer) }.is_err() {
        STATS[9].fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let buffer = buffer?;
    let data = lazy_alloc(size as usize)?;
    let tiles = (bytes / TILE) as usize;
    STATS[0].fetch_add(1, Ordering::Relaxed);
    STATS[1].fetch_add(size, Ordering::Relaxed);
    STATS[12].fetch_add(1, Ordering::Relaxed);
    let sparse = Arc::new(Sparse {
        buffer: buffer.clone(),
        size,
        state: Mutex::new(State { cpu: vec![0; tiles], at: vec![NONE; tiles], pending: Vec::new(), heaps: Vec::new(), given: 0 }),
        direct: AtomicBool::new(true),
        gate: RwLock::new(()),
    });
    Some((buffer, sparse, data))
}

/// Committed, zero, private address space of `len` bytes: no RAM until a page is touched.
fn lazy_alloc(len: usize) -> Option<*mut u8> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
    // SAFETY: a fresh allocation of ours, freed by [`lazy_free`].
    let p = unsafe { VirtualAlloc(std::ptr::null(), len.max(1), MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    (!p.is_null()).then_some(p.cast())
}

/// Frees what [`lazy_alloc`] gave.
pub(crate) fn lazy_free(p: *mut u8) {
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
    // SAFETY: the base of an allocation of [`lazy_alloc`], freed once.
    unsafe { VirtualFree(p.cast(), 0, MEM_RELEASE) };
}

fn zeros(bytes: &[u8]) -> bool {
    // SAFETY: plain reinterpretation for the middle; ends checked byte by byte.
    let (head, words, tail) = unsafe { bytes.align_to::<u64>() };
    head.iter().all(|&b| b == 0) && words.iter().all(|&w| w == 0) && tail.iter().all(|&b| b == 0)
}

impl Sparse {
    /// Still sparse.
    pub(crate) fn direct(&self) -> bool {
        self.direct.load(Ordering::Acquire)
    }

    fn span(&self, tile: u32) -> (usize, usize) {
        let a = tile as usize * TILE as usize;
        (a, (a + TILE as usize).min(self.size as usize))
    }

    /// Writes the window's offsets `[from, to)` from `src` (the bytes for `from`
    /// onward: title memory, read as zeros where it has no pages, or `mapped == false`
    /// a plain buffer). `false`: the window is no longer sparse, nothing was written.
    pub(crate) fn write(self: &Arc<Self>, from: usize, to: usize, src: *const u8, mapped: bool) -> bool {
        thread_local! {
            static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let _gate = self.gate.read().unwrap_or_else(|e| e.into_inner());
        if !self.direct() {
            return false;
        }
        let to = to.min(self.size as usize);
        if from >= to {
            return true;
        }
        let Some(host) = crate::host::host() else {
            return false;
        };
        let read = |dst: *mut u8, at: usize, n: usize| {
            // SAFETY: `src` holds `[from, to)`; `at` lies in it.
            let s = unsafe { src.add(at - from) };
            if mapped {
                crate::host::copy_mapped(dst, s, n, false);
            } else {
                // SAFETY: as above, into memory of ours of `n` bytes.
                unsafe { std::ptr::copy_nonoverlapping(s, dst, n) };
            }
        };
        let (first, last) = ((from as u64 / TILE) as u32, ((to as u64 - 1) / TILE) as u32);
        let mut given = 0u32;
        for tile in first..=last {
            let (a, b) = self.span(tile);
            let (pa, pb) = (from.max(a), to.min(b));
            let held = lock(&self.state).cpu[tile as usize];
            let cpu = if held != 0 {
                held
            } else {
                // No memory yet: only if these bytes are not all zeros.
                let empty = SCRATCH.with_borrow_mut(|scratch| {
                    scratch.resize(pb - pa, 0);
                    read(scratch.as_mut_ptr(), pa, pb - pa);
                    zeros(scratch)
                });
                if empty {
                    STATS[11].fetch_add((pb - pa) as u64, Ordering::Relaxed);
                    continue;
                }
                let mut state = lock(&self.state);
                if state.cpu[tile as usize] != 0 {
                    state.cpu[tile as usize]
                } else {
                    let Some((heap, at, cpu)) = state.take(&host.device) else {
                        static SAID: AtomicBool = AtomicBool::new(false);
                        if !SAID.swap(true, Ordering::Relaxed) {
                            tracing::error!("sparse windows: no memory for a tile; shaders read zeros there");
                        }
                        continue;
                    };
                    // The tile holds what its last owner left: zeros first, as the copy held.
                    // SAFETY: the tile's own memory, mapped, nobody else's now.
                    unsafe { std::ptr::write_bytes(cpu as *mut u8, 0, TILE as usize) };
                    state.cpu[tile as usize] = cpu;
                    state.at[tile as usize] = pack(heap, at);
                    state.pending.push(tile);
                    given += 1;
                    cpu
                }
            };
            read((cpu + (pa - a)) as *mut u8, pa, pb - pa);
            STATS[10].fetch_add((pb - pa) as u64, Ordering::Relaxed);
        }
        if given != 0 {
            STATS[2].fetch_add(u64::from(given), Ordering::Relaxed);
            STATS[5].fetch_add(u64::from(given), Ordering::Relaxed);
            wait_for_queue(self);
        }
        true
    }

    /// Shaders are declared to write the window: it stops being sparse. Every tile
    /// gets memory (zeros where it had none) and `data`, the CPU side, gets the tiles'
    /// bytes, so the two sides agree as an ordinary copy's do.
    pub(crate) fn end(self: &Arc<Self>, data: *mut u8) {
        if !self.direct() {
            return;
        }
        let _gate = self.gate.write().unwrap_or_else(|e| e.into_inner());
        if !self.direct.swap(false, Ordering::AcqRel) {
            return;
        }
        STATS[4].fetch_add(1, Ordering::Relaxed);
        let Some(host) = crate::host::host() else {
            return;
        };
        let mut state = lock(&self.state);
        let mut given = 0u64;
        for tile in 0..state.cpu.len() as u32 {
            let (a, b) = self.span(tile);
            match state.cpu[tile as usize] {
                0 => {
                    let Some((heap, at, cpu)) = state.take(&host.device) else {
                        tracing::error!("sparse windows: no memory for a tile of a window shaders write; their writes there are lost");
                        continue;
                    };
                    // SAFETY: the tile's own memory, mapped.
                    unsafe { std::ptr::write_bytes(cpu as *mut u8, 0, TILE as usize) };
                    state.cpu[tile as usize] = cpu;
                    state.at[tile as usize] = pack(heap, at);
                    state.pending.push(tile);
                    given += 1;
                }
                cpu => {
                    // SAFETY: the tile's memory and the CPU side's, `b - a` bytes each.
                    unsafe { std::ptr::copy_nonoverlapping(cpu as *const u8, data.add(a), b - a) };
                }
            }
        }
        drop(state);
        STATS[2].fetch_add(given, Ordering::Relaxed);
        STATS[6].fetch_add(given, Ordering::Relaxed);
        if given != 0 {
            wait_for_queue(self);
        }
    }

    /// The pending mappings, on `queue`: one call per heap.
    fn map(&self, queue: &ID3D12CommandQueue) {
        let (pending, heaps): (Vec<(u32, u64)>, Vec<ID3D12Heap>) = {
            let mut state = lock(&self.state);
            let mut tiles = std::mem::take(&mut state.pending);
            tiles.sort_unstable();
            (tiles.into_iter().map(|t| (t, state.at[t as usize])).collect(), state.heaps.iter().map(|h| h.heap.clone()).collect())
        };
        if pending.is_empty() {
            return;
        }
        let mut used: Vec<u32> = pending.iter().map(|&(_, at)| (at >> 32) as u32).collect();
        used.sort_unstable();
        used.dedup();
        for heap in used {
            let Some(h) = heaps.get(heap as usize) else {
                continue;
            };
            let mine: Vec<(u32, u32)> = pending.iter().filter(|&&(_, at)| (at >> 32) as u32 == heap).map(|&(t, at)| (t, at as u32)).collect();
            let coordinates: Vec<D3D12_TILED_RESOURCE_COORDINATE> =
                mine.iter().map(|&(t, _)| D3D12_TILED_RESOURCE_COORDINATE { X: t, Y: 0, Z: 0, Subresource: 0 }).collect();
            let sizes: Vec<D3D12_TILE_REGION_SIZE> = mine.iter().map(|_| D3D12_TILE_REGION_SIZE { NumTiles: 1, UseBox: false.into(), Width: 1, Height: 1, Depth: 1 }).collect();
            let starts: Vec<u32> = mine.iter().map(|&(_, at)| at).collect();
            let counts: Vec<u32> = vec![1; mine.len()];
            let flags = vec![D3D12_TILE_RANGE_FLAG_NONE; mine.len()];
            let began = std::time::Instant::now();
            // SAFETY: a live reserved buffer and a live heap of ours; one tile a region
            // and a range, the arrays as long as each other and alive through the call.
            unsafe {
                queue.UpdateTileMappings(
                    &self.buffer,
                    coordinates.len() as u32,
                    Some(coordinates.as_ptr()),
                    Some(sizes.as_ptr()),
                    h,
                    flags.len() as u32,
                    Some(flags.as_ptr()),
                    Some(starts.as_ptr()),
                    Some(counts.as_ptr()),
                    D3D12_TILE_MAPPING_FLAG_NONE,
                );
            }
            STATS[7].fetch_add(1, Ordering::Relaxed);
            STATS[8].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
        }
    }
}

impl Drop for Sparse {
    fn drop(&mut self) {
        STATS[12].fetch_sub(1, Ordering::Relaxed);
        STATS[1].fetch_sub(self.size, Ordering::Relaxed);
        let state = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        STATS[2].fetch_sub(u64::from(state.given), Ordering::Relaxed);
        // The heaps go once the submissions that may read them are done.
        let heaps = std::mem::take(&mut state.heaps);
        if !heaps.is_empty() {
            crate::host::retire(heaps);
        }
    }
}

fn wait_for_queue(sparse: &Arc<Sparse>) {
    let mut waiting = lock(&WAITING);
    if waiting.iter().any(|w| w.as_ptr() == Arc::as_ptr(sparse)) {
        return;
    }
    waiting.push(Arc::downgrade(sparse));
}

/// Before a submission's lists go to `queue`: the tiles given memory since, mapped.
pub(crate) fn map_pending(queue: &ID3D12CommandQueue) {
    if !on() {
        return;
    }
    let waiting: Vec<Arc<Sparse>> = std::mem::take(&mut *lock(&WAITING)).iter().filter_map(Weak::upgrade).collect();
    for s in waiting {
        s.map(queue);
    }
}

/// The 5-second line.
pub(crate) fn line() {
    if !on() {
        return;
    }
    let s: Vec<u64> = STATS.iter().map(|s| s.load(Ordering::Relaxed)).collect();
    let mb = |b: u64| b >> 20;
    tracing::warn!(
        "sparse windows: {} alive ({} made, {} could not be), {} MB whole; tiles with memory {} MB in {} heaps of 256 KB; \
         tiles given for bytes {}, at shader writes {} (windows ended {}); zero bytes left out {} MB, bytes written straight in {} MB; \
         UpdateTileMappings {} calls, {} us",
        s[12],
        s[0],
        s[9],
        mb(s[1]),
        mb(s[2] * TILE),
        s[3],
        s[5],
        s[6],
        s[4],
        mb(s[11]),
        mb(s[10]),
        s[7],
        s[8]
    );
}
