//! Placement by page (`VICTORY_PAGES=1`; off by default, the heat map comes
//! on with it): title memory's copies keep their busy 64 KiB tiles in the
//! card's memory and the others in the PC's, whatever copy they are in.
//!
//! A copy used to lie whole in one memory or the other. By page (run tags-2)
//! 384 MB of the copies on a 4 GB card were not used, while 1,098 MB that
//! draws read nearly every frame lay in the PC's memory.
//!
//! - A copy on the card ([`card_buffer`]) is a reserved buffer, its tiles in
//!   heaps on the card. Tiles the map calls cold go to a heap in the PC's
//!   memory (shaders may have written them: the card copies the bytes first).
//! - A window in the PC's memory ([`window`]) has its CPU side in a heap of its
//!   own, and what shaders see is a reserved buffer over that same memory:
//!   nothing is held twice. Its busy tiles get tiles on the card; let go,
//!   they show the CPU side again, which always has the bytes.
//! - The card's tiles for windows are only those the copies' cold tiles left
//!   (and `VICTORY_PAGES_EXTRA_MB`): the card holds no more than before.
//! - What to move is worked out every [`PLAN_MS`] on a thread of its own and
//!   moved [`PER_SUBMISSION`] tiles at a time, ahead of a submission's lists
//!   ([`tick`]): copies and mappings go on the queue in order, so lists sent
//!   before read the old place and lists sent after the new one.
//!
//! Windows shaders were declared to write stay as they are.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::core::Interface;

use crate::shadow::Shadow;

const TILE: u64 = 64 << 10;
const CHUNK: u64 = 16 << 20;
const CHUNK_TILES: u32 = (CHUNK / TILE) as u32;
const PER_SUBMISSION: usize = 16;
const PLAN_MS: u64 = 5_000;
/// A copy is looked at once it is this old; a tile moved stays this long.
const SETTLE_MS: u64 = 45_000;
const LISTS: usize = 64;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_PAGES").is_some_and(|v| v == "1"))
}

/// `VICTORY_PAGES_PARTS` (7, all): 1 card copies made of tiles, 2 their cold
/// tiles moved off, 4 windows. To find which part a fault is in.
fn part(bit: u32) -> bool {
    static PARTS: OnceLock<u32> = OnceLock::new();
    *PARTS.get_or_init(|| std::env::var("VICTORY_PAGES_PARTS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(7)) & bit != 0
}

fn extra_tiles() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| {
        let mb = std::env::var("VICTORY_PAGES_EXTRA_MB").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
        (mb << 20) / TILE as usize
    })
}

/// Where a tile's bytes are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Home {
    Card(u32, u32),
    Pc(u32, u32),
    /// In the window's own CPU side.
    Own,
}

/// Tiles of heaps of one memory.
#[derive(Default)]
struct Pool {
    heaps: Vec<ID3D12Heap>,
    free: Vec<(u32, u32)>,
}

impl Pool {
    fn grow(&mut self, device: &ID3D12Device, card: bool) -> bool {
        let properties = if card {
            D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }
        } else {
            pc_memory(D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE)
        };
        let Some(heap) = heap(device, properties, CHUNK) else { return false };
        let n = self.heaps.len() as u32;
        self.heaps.push(heap);
        self.free.extend((0..CHUNK_TILES).rev().map(|t| (n, t)));
        true
    }
    fn take(&mut self, device: &ID3D12Device, card: bool) -> Option<(u32, u32)> {
        if self.free.is_empty() && !self.grow(device, card) {
            return None;
        }
        self.free.pop()
    }
}

fn pc_memory(page: D3D12_CPU_PAGE_PROPERTY) -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_CUSTOM, CPUPageProperty: page, MemoryPoolPreference: D3D12_MEMORY_POOL_L0, ..Default::default() }
}

fn heap(device: &ID3D12Device, properties: D3D12_HEAP_PROPERTIES, size: u64) -> Option<ID3D12Heap> {
    let mut heap: Option<ID3D12Heap> = None;
    let desc = D3D12_HEAP_DESC { SizeInBytes: size, Properties: properties, Alignment: 0, Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS };
    // SAFETY: plain creation.
    unsafe { device.CreateHeap(&desc, &mut heap) }.ok()?;
    heap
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

struct Paged {
    /// Not held: the idle sweep lets a copy go only when its buffer has one
    /// holder (`crate::shadow::let_go_idle`). Alive while this entry is: the
    /// copy takes the entry out ([`gone`]) before it lets the buffer go.
    buffer: usize,
    tiles: Vec<Home>,
    /// When each tile was last moved (ms; 0: never).
    moved: Vec<u64>,
    /// A window's CPU side.
    own: Option<ID3D12Heap>,
    /// Its mappings are on the queue.
    mapped: bool,
    copy: Weak<Shadow>,
    born: u64,
}

#[derive(Clone, Copy)]
struct Move {
    buffer: usize,
    tile: u32,
    to_card: bool,
}

#[derive(Default)]
struct State {
    card: Pool,
    pc: Pool,
    all: HashMap<usize, Paged>,
    /// Buffers made whose tiles are not mapped yet.
    new: Vec<usize>,
    /// Moves to make, next last.
    plan: Vec<Move>,
    /// Card tiles windows hold, and how many cold tiles left the card.
    lent: usize,
    left: usize,
    mover: Option<ID3D12Resource>,
    lists: Vec<(ID3D12CommandAllocator, ID3D12GraphicsCommandList, u64)>,
    next: usize,
    fence: Option<ID3D12Fence>,
    fenced: u64,
}

// SAFETY: D3D12 objects are free-threaded; all of it is used under the lock.
unsafe impl Send for State {}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Tiles moved to the card, off it, moves dropped, buffers on the card made,
/// windows made, not made.
static STATS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(State::default))
}

fn ready() -> Option<&'static crate::host::Host> {
    static TIERED: OnceLock<bool> = OnceLock::new();
    if !on() {
        return None;
    }
    let host = crate::host::host()?;
    let tiered = *TIERED.get_or_init(|| {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
        // SAFETY: writes `options` of the given size.
        let asked = unsafe { host.device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS, (&raw mut options).cast(), size_of_val(&options) as u32) };
        let there = asked.is_ok() && options.TiledResourcesTier.0 >= 1 && !host.unified() && crate::host::late();
        tracing::warn!(there, "placement by page (VICTORY_PAGES)");
        there
    });
    tiered.then_some(host)
}

/// A buffer on the card for a copy of `size` bytes, its tiles placed by page;
/// `None`: not with this, as before.
pub(crate) fn card_buffer(size: u64) -> Option<ID3D12Resource> {
    let host = ready().filter(|_| part(1))?;
    let size = size.next_multiple_of(TILE);
    let buffer = reserved(&host.device, size)?;
    let made = with(|s| {
        let mut tiles = Vec::new();
        for _ in 0..size / TILE {
            match s.card.take(&host.device, true) {
                Some((h, t)) => tiles.push(Home::Card(h, t)),
                None => {
                    s.give_back(&tiles);
                    return false;
                }
            }
        }
        s.add(buffer.clone(), tiles, None);
        true
    });
    STATS[if made { 3 } else { 5 }].fetch_add(1, Relaxed);
    made.then_some(buffer)
}

/// For a window of `size` bytes: the buffer shaders see, the CPU's side and
/// where it is mapped. The window's one memory, in the PC's, until tiles of
/// it are given places on the card.
pub(crate) fn window(size: u64) -> Option<(ID3D12Resource, ID3D12Resource, *mut u8)> {
    let host = ready()?;
    if size < TILE {
        return None;
    }
    let size = size.next_multiple_of(TILE);
    let own = heap(&host.device, pc_memory(D3D12_CPU_PAGE_PROPERTY_WRITE_BACK), size)?;
    let mut side: Option<ID3D12Resource> = None;
    let mut data = std::ptr::null_mut();
    // SAFETY: a buffer over the whole of our heap, mapped.
    unsafe {
        host.device.CreatePlacedResource(&own, 0, &buffer_desc(size), D3D12_RESOURCE_STATE_COMMON, None, &mut side).ok()?;
        side.as_ref()?.Map(0, None, Some(&mut data)).ok()?;
    }
    let buffer = reserved(&host.device, size)?;
    with(|s| s.add(buffer.clone(), vec![Home::Own; (size / TILE) as usize], Some(own)));
    STATS[4].fetch_add(1, Relaxed);
    Some((buffer, side?, data.cast()))
}

/// Whether a window of `[start, start + len)` made now is to be placed by
/// page: half its tiles or more are busy with reads, and the card has tiles
/// for windows. The others stay as they always were (a copy with two sides
/// costs the submitting thread more, and changes how it is written).
pub(crate) fn wanted(start: u64, len: u64) -> bool {
    if !on() || !part(4) || len < TILE || with(|s| s.room()) == 0 {
        return false;
    }
    let tiles = len.div_ceil(TILE);
    busy_tiles(start, len).0 * 2 >= tiles
}

/// Of a window: tiles busy with reads and seldom rewritten, and the most asks of one.
fn busy_tiles(start: u64, len: u64) -> (u64, f32) {
    let (mut n, mut most) = (0, 0f32);
    for i in 0..len.div_ceil(TILE) {
        if let Some(h) = crate::heat::busy(start + i * TILE, TILE)
            && h.used >= 0.3
            && h.rewritten < 0.05
        {
            n += 1;
            most = most.max(h.asks);
        }
    }
    (n, most)
}

/// Offsets of a paged copy that are to go to the card's side: not those whose
/// tiles show the CPU's side itself. Such a send would put an older state of
/// the bytes over what the CPU wrote since.
pub(crate) fn to_send(buffer: &ID3D12Resource, ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    if !on() {
        return ranges;
    }
    with(|s| {
        let Some(p) = s.all.get(&(buffer.as_raw() as usize)).filter(|p| p.own.is_some()) else { return ranges };
        let tile = TILE as usize;
        let mut kept: Vec<(usize, usize)> = Vec::new();
        for (a, b) in ranges {
            let mut at = a;
            while at < b {
                let end = b.min((at / tile + 1) * tile);
                if p.tiles.get(at / tile).is_some_and(|t| *t != Home::Own) {
                    match kept.last_mut() {
                        Some((_, e)) if *e == at => *e = end,
                        _ => kept.push((at, end)),
                    }
                }
                at = end;
            }
        }
        kept
    })
}

/// The copy a paged buffer belongs to (`crate::heat::track`).
pub(crate) fn born(shadow: &Arc<Shadow>) {
    if !on() {
        return;
    }
    let raw = shadow.buffer.as_raw() as usize;
    with(|s| {
        if let Some(p) = s.all.get_mut(&raw) {
            p.copy = Arc::downgrade(shadow);
            p.born = crate::host::now_ms();
        }
    });
}

/// A copy is dropped (nothing on the card uses it any more): its tiles are free.
pub(crate) fn gone(buffer: &ID3D12Resource) {
    if !on() {
        return;
    }
    let old = with(|s| {
        let p = s.all.remove(&(buffer.as_raw() as usize))?;
        let lent = if p.own.is_some() { p.tiles.iter().filter(|t| matches!(t, Home::Card(..))).count() } else { 0 };
        let left = if p.own.is_none() { p.tiles.iter().filter(|t| matches!(t, Home::Pc(..))).count() } else { 0 };
        s.lent -= lent;
        s.left = s.left.saturating_sub(left);
        s.give_back(&p.tiles);
        Some(p)
    });
    drop(old);
}

impl Paged {
    /// The buffer, held for now.
    fn buffer(&self) -> Option<ID3D12Resource> {
        let raw = self.buffer as *mut std::ffi::c_void;
        // SAFETY: alive while the entry is (see `buffer`), and the entry is
        // looked at under the lock `gone` takes.
        unsafe { ID3D12Resource::from_raw_borrowed(&raw) }.cloned()
    }
}

impl State {
    fn add(&mut self, buffer: ID3D12Resource, tiles: Vec<Home>, own: Option<ID3D12Heap>) {
        let raw = buffer.as_raw() as usize;
        let moved = vec![0; tiles.len()];
        self.new.push(raw);
        self.all.insert(raw, Paged { buffer: raw, tiles, moved, own, mapped: false, copy: Weak::new(), born: crate::host::now_ms() });
    }

    fn give_back(&mut self, tiles: &[Home]) {
        for t in tiles {
            match *t {
                Home::Card(h, t) => self.card.free.push((h, t)),
                Home::Pc(h, t) => self.pc.free.push((h, t)),
                Home::Own => {}
            }
        }
    }

    fn place<'a>(&'a self, p: &'a Paged, home: Home, tile: u32) -> Option<(&'a ID3D12Heap, u32)> {
        match home {
            Home::Card(h, t) => Some((self.card.heaps.get(h as usize)?, t)),
            Home::Pc(h, t) => Some((self.pc.heaps.get(h as usize)?, t)),
            Home::Own => Some((p.own.as_ref()?, tile)),
        }
    }

    /// Tiles the card may still give windows.
    fn room(&self) -> usize {
        (self.left + extra_tiles()).saturating_sub(self.lent)
    }
}

/// Tiles `[first, first + count)` of `resource` shown to `heap` from `at` on.
fn map(queue: &ID3D12CommandQueue, resource: &ID3D12Resource, first: u32, count: u32, heap: &ID3D12Heap, at: u32) {
    // SAFETY: a reserved buffer and a live heap, the tiles in both.
    unsafe {
        queue.UpdateTileMappings(
            resource,
            1,
            Some(&D3D12_TILED_RESOURCE_COORDINATE { X: first, ..Default::default() }),
            Some(&D3D12_TILE_REGION_SIZE { NumTiles: count, ..Default::default() }),
            heap,
            1,
            Some(&D3D12_TILE_RANGE_FLAG_NONE),
            Some(&at),
            Some(&count),
            D3D12_TILE_MAPPING_FLAG_NONE,
        );
    }
}

/// Ahead of a submission's lists, on the submitting thread: new buffers'
/// tiles mapped, and the plan's next moves made.
pub(crate) fn tick(device: &ID3D12Device, queue: &ID3D12CommandQueue) {
    if ready().is_none() {
        return;
    }
    new_tiles(queue);
    // Copies to be let go after the lock (the last holder drops them).
    let mut held: Vec<Arc<Shadow>> = Vec::new();
    with(|s| {
        if !s.plan.is_empty() {
            moves(device, queue, s, &mut held);
        }
    });
    drop(held);
    plan();
}

/// New buffers' tiles mapped (again just before the lists: what was made since).
pub(crate) fn new_tiles(queue: &ID3D12CommandQueue) {
    if !on() {
        return;
    }
    with(|s| {
        for raw in std::mem::take(&mut s.new) {
            let Some(p) = s.all.get(&raw) else { continue };
            let Some(buffer) = p.buffer() else { continue };
            // Runs of tiles that follow each other in one heap: one call.
            let mut i = 0;
            while i < p.tiles.len() {
                let Some((heap, at)) = s.place(p, p.tiles[i], i as u32) else { break };
                let mut n = 1;
                while i + n < p.tiles.len()
                    && s.place(p, p.tiles[i + n], (i + n) as u32).is_some_and(|(h, t)| h.as_raw() == heap.as_raw() && t == at + n as u32)
                {
                    n += 1;
                }
                map(queue, &buffer, i as u32, n as u32, heap, at);
                i += n;
            }
            if let Some(p) = s.all.get_mut(&raw) {
                p.mapped = true;
            }
        }
    });
}

fn moves(device: &ID3D12Device, queue: &ID3D12CommandQueue, s: &mut State, held: &mut Vec<Arc<Shadow>>) {
    if s.mover.is_none() {
        s.mover = reserved(device, PER_SUBMISSION as u64 * TILE);
        // SAFETY: plain creation.
        s.fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.ok();
    }
    let (Some(mover), Some(fence)) = (s.mover.clone(), s.fence.clone()) else { return };
    let now = crate::host::now_ms();
    // (buffer, tile, from, to)
    let mut doing: Vec<(usize, u32, Home, Home)> = Vec::new();
    while doing.len() < PER_SUBMISSION {
        let Some(m) = s.plan.pop() else { break };
        let room = s.room();
        let Some(p) = s.all.get(&m.buffer) else { continue };
        let (Some(copy), Some(&from)) = (p.copy.upgrade(), p.tiles.get(m.tile as usize)) else { continue };
        let window = p.own.is_some();
        let written = copy.written();
        held.push(copy);
        if !p.mapped || (window && written) {
            STATS[2].fetch_add(1, Relaxed);
            continue;
        }
        let to = match (m.to_card, from, window) {
            (true, Home::Own, true) if room > 0 => s.card.take(device, true).map(|(h, t)| Home::Card(h, t)),
            (true, Home::Pc(..), false) => s.card.take(device, true).map(|(h, t)| Home::Card(h, t)),
            (false, Home::Card(..), true) => Some(Home::Own),
            (false, Home::Card(..), false) => s.pc.take(device, false).map(|(h, t)| Home::Pc(h, t)),
            _ => None,
        };
        let Some(to) = to else {
            STATS[2].fetch_add(1, Relaxed);
            continue;
        };
        match (m.to_card, window) {
            (true, true) => s.lent += 1,
            (false, true) => s.lent -= 1,
            (true, false) => s.left = s.left.saturating_sub(1),
            (false, false) => s.left += 1,
        }
        doing.push((m.buffer, m.tile, from, to));
    }
    // The bytes first (not into a window's own side: they are there).
    let mut copies: Vec<(ID3D12Resource, u32, u32)> = Vec::new();
    for (i, &(raw, tile, _, to)) in doing.iter().enumerate() {
        let Some(p) = s.all.get(&raw) else { continue };
        if to == Home::Own {
            continue;
        }
        if let Some((heap, at)) = s.place(p, to, tile) {
            map(queue, &mover, i as u32, 1, heap, at);
            copies.extend(p.buffer().map(|b| (b, tile, i as u32)));
        }
    }
    if !copies.is_empty() && !send(device, queue, &fence, s, &mover, &copies) {
        // Nothing moved: the places go back.
        for (raw, _, from, to) in doing {
            s.give_back(&[to]);
            let window = s.all.get(&raw).is_some_and(|p| p.own.is_some());
            match (matches!(from, Home::Card(..)), window) {
                (false, true) => s.lent -= 1,
                (true, true) => s.lent += 1,
                (false, false) => s.left += 1,
                (true, false) => s.left = s.left.saturating_sub(1),
            }
        }
        return;
    }
    for (raw, tile, from, to) in doing {
        if let Some(p) = s.all.get(&raw)
            && let Some((heap, at)) = s.place(p, to, tile)
            && let Some(buffer) = p.buffer()
        {
            map(queue, &buffer, tile, 1, heap, at);
        }
        if let Some(p) = s.all.get_mut(&raw) {
            p.tiles[tile as usize] = to;
            p.moved[tile as usize] = now;
        }
        s.give_back(&[from]);
        STATS[usize::from(!matches!(to, Home::Card(..)))].fetch_add(1, Relaxed);
    }
}

fn send(device: &ID3D12Device, queue: &ID3D12CommandQueue, fence: &ID3D12Fence, s: &mut State, mover: &ID3D12Resource, copies: &[(ID3D12Resource, u32, u32)]) -> bool {
    // SAFETY: lists of ours whose last run finished; live buffers, tiles inside.
    unsafe {
        let i = if s.lists.len() < LISTS {
            let made = (|| -> windows::core::Result<_> {
                let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                list.Close()?;
                Ok((allocator, list, 0))
            })();
            let Ok(made) = made else { return false };
            s.lists.push(made);
            s.lists.len() - 1
        } else {
            s.next = (s.next + 1) % LISTS;
            s.next
        };
        // All in the air: the next submission tries again.
        if fence.GetCompletedValue() < s.lists[i].2 {
            return false;
        }
        let (allocator, list) = (s.lists[i].0.clone(), s.lists[i].1.clone());
        let recorded = (|| -> windows::core::Result<()> {
            allocator.Reset()?;
            list.Reset(&allocator, None)?;
            for (buffer, tile, at) in copies {
                list.CopyBufferRegion(mover, u64::from(*at) * TILE, buffer, u64::from(*tile) * TILE, TILE);
            }
            list.Close()?;
            queue.ExecuteCommandLists(&[Some(list.cast()?)]);
            s.fenced += 1;
            s.lists[i].2 = s.fenced;
            queue.Signal(fence, s.fenced)
        })();
        recorded.is_ok()
    }
}

/// Every [`PLAN_MS`]: what is to move, on a thread of its own.
fn plan() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    static BUSY: AtomicBool = AtomicBool::new(false);
    let now = crate::host::now_ms();
    let last = LAST.load(Relaxed);
    if now < last + PLAN_MS || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() || BUSY.swap(true, Relaxed) {
        return;
    }
    let spawned = std::thread::Builder::new().name("victory-pages".into()).spawn(|| {
        work_out();
        BUSY.store(false, Relaxed);
    });
    if spawned.is_err() {
        BUSY.store(false, Relaxed);
    }
}

/// Busy windows that are not placed by page are let go, hottest first and no
/// more than the card has `room` for, so that the next use makes them so
/// ([`wanted`]); one at most every five minutes each.
fn again(room: usize, now: u64) {
    static DONE: Mutex<Option<HashMap<u64, u64>>> = Mutex::new(None);
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    let done = done.get_or_insert_with(HashMap::new);
    done.retain(|_, at| now < *at + 300_000);
    let mut hot: Vec<(f32, u64, u64, u64)> = Vec::new();
    for s in crate::heat::copies() {
        let (start, len, window, card, _wc, mapped, inplace) = s.usage_kind();
        if !window || card || mapped || inplace || s.written() || len < TILE || done.contains_key(&start) {
            continue;
        }
        let (n, asks) = busy_tiles(start, len);
        if n * 2 >= len.div_ceil(TILE) {
            hot.push((asks, start, len, n));
        }
    }
    hot.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut left = (room as u64).min(1024);
    let mut go: Vec<(u64, u64)> = Vec::new();
    for (_, start, len, n) in hot {
        if n <= left && go.len() < 128 {
            left -= n;
            done.insert(start, now);
            go.push((start, len));
        }
    }
    if !go.is_empty() {
        crate::shadow::heat_retire(&go, false);
    }
}

fn work_out() {
    let now = crate::host::now_ms();
    // What is there, taken out of the lock: copies, their tiles.
    let mut there: Vec<(usize, Arc<Shadow>, bool, Vec<Home>, Vec<u64>)> = Vec::new();
    with(|s| {
        for (&raw, p) in &s.all {
            // (A window was made for what is known of it.)
            if now < p.born + if p.own.is_some() { 1_000 } else { SETTLE_MS } {
                continue;
            }
            if let Some(copy) = p.copy.upgrade() {
                there.push((raw, copy, p.own.is_some(), p.tiles.clone(), p.moved.clone()));
            }
        }
    });
    let mut up: Vec<(f32, Move)> = Vec::new();
    let mut back: Vec<Move> = Vec::new();
    let mut down: Vec<Move> = Vec::new();
    let mut hot_pc = 0usize;
    let mut cold_card = 0usize;
    for (raw, copy, window, tiles, moved) in &there {
        let (start, ..) = copy.usage_kind();
        if *window && copy.written() {
            continue;
        }
        for (i, home) in tiles.iter().enumerate() {
            let heat = crate::heat::busy(start + i as u64 * TILE, TILE);
            let m = |to_card| Move { buffer: *raw, tile: i as u32, to_card };
            let rested = now >= moved[i] + SETTLE_MS || moved[i] == 0;
            let on_card = matches!(home, Home::Card(..));
            // Read in three frames of ten, or written by shaders: busy.
            match (on_card, heat) {
                (true, None) => {
                    cold_card += 1;
                    if rested && (*window || part(2)) {
                        down.push(m(false));
                    }
                }
                (false, Some(h)) if h.used >= 0.3 => {
                    hot_pc += 1;
                    if !*window {
                        // A cold tile that came back.
                        back.push(m(true));
                    } else if rested && h.rewritten < 0.5 {
                        up.push((h.asks, m(true)));
                    }
                }
                _ => {}
            }
        }
    }
    drop(there);
    up.sort_by(|a, b| a.0.total_cmp(&b.0));
    if part(4) {
        again(with(|s| s.room()).saturating_sub(up.len()), now);
    }
    let (room, card_mb, pc_mb, lent, left) = with(|s| {
        let room = s.room() + down.len();
        // The next is the last: back first, then down, then up, hottest first.
        let skip = up.len().saturating_sub(room);
        s.plan = up.iter().skip(skip).map(|u| u.1).collect();
        s.plan.extend(down.iter().copied());
        s.plan.extend(back.iter().copied());
        (room, s.card.heaps.len() as u64 * CHUNK >> 20, s.pc.heaps.len() as u64 * CHUNK >> 20, s.lent, s.left)
    });
    let mb = |tiles: usize| tiles as u64 * TILE >> 20;
    let n = |i: usize| STATS[i].load(Relaxed);
    tracing::warn!(
        card_mb,
        pc_mb,
        hot_in_pc_mb = mb(hot_pc),
        cold_on_card_mb = mb(cold_card),
        windows_on_card_mb = mb(lent),
        cold_moved_off_mb = mb(left),
        room_mb = mb(room),
        to_go_up = up.len(),
        to_go_down = down.len(),
        to_come_back = back.len(),
        moved_up_mb = mb(n(0) as usize),
        moved_down_mb = mb(n(1) as usize),
        moves_dropped = n(2),
        card_buffers = n(3),
        windows = n(4),
        not_made = n(5),
        "placement by page (VICTORY_PAGES)"
    );
}
