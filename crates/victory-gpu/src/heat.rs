//! The heat map (`VICTORY_HEAT=1`; off by default): how often each 64 KiB
//! page of title memory that draws use is read by the GPU and rewritten by
//! the CPU, counted on the title's own frame clock (`crate::frame`).
//!
//! The signals:
//! - **GPU reads:** every buffer range a draw or dispatch binds passes
//!   through [`crate::shadow::Shadow::refresh`]: one read for each page it
//!   covers, the first time in a frame (a range without a size reads to its
//!   copy's end: only its first [`READ_PAGES`] pages count).
//! - **CPU writes:** the refresh copies a page again when the title wrote it
//!   since the copy last took it ([`crate::shadow`]'s `copy_stale`): one
//!   write for that page, the first time in a frame.
//! - **The card's writes:** ranges shaders are declared to write
//!   (`Shadow::gpu_writes`, `crate::picked`). Until 2026-12-03 these were not
//!   counted, and what shaders only write looked cold.
//!
//! Each count is a moving average of "touched in this frame" (0 to 1),
//! decayed per frame ([`DECAY`]: half-life ~23 frames), worked out lazily
//! when a page is touched or looked at. From them each page has a class:
//! - **write-mostly:** the CPU rewrites it most frames (the live data);
//! - **read-mostly:** the GPU reads it often, the CPU hardly ever writes it;
//! - **mixed:** read and written now and then;
//! - **cold:** hardly touched.
//!
//! What uses it: placement ([`class_of`]: read-mostly hot data is worth a
//! copy in the card's memory, write-mostly is not) and the summary line
//! every 10 s ([`line`]).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const PAGE: u64 = 64 << 10;
/// Per frame, what a page's averages keep of the frame before.
const DECAY: f32 = 0.97;
/// Pages of one read counted, from its start.
const READ_PAGES: u64 = 64;
/// Shards of the table (by page), so recording threads seldom meet.
const SHARDS: usize = 64;

#[derive(Clone, Copy, Default)]
struct Entry {
    /// Moving averages of "read by the GPU this frame" and "written by the CPU".
    reads: f32,
    writes: f32,
    /// And of "a shader was declared to write it this frame".
    gpu: f32,
    /// And of how many asks a frame it had.
    asks: f32,
    /// The frame the averages are as of.
    at: u32,
    /// The last frame each was counted in (once a frame).
    read_frame: u32,
    write_frame: u32,
    gpu_frame: u32,
    /// Loaded from an earlier session ([`load`]): the hash its bytes had
    /// then, until [`verify`] has compared it with what they are now (0: not
    /// loaded, or checked).
    loaded_hash: u64,
}

impl Entry {
    /// The averages brought to `frame`.
    fn decayed(&self, frame: u32) -> (f32, f32) {
        let k = DECAY.powi(frame.saturating_sub(self.at).min(4096) as i32);
        (self.reads * k, self.writes * k)
    }
    /// The average of the card's own writes brought to `frame`.
    fn card_writes(&self, frame: u32) -> f32 {
        self.gpu * DECAY.powi(frame.saturating_sub(self.at).min(4096) as i32)
    }
    fn class(&self, frame: u32) -> Class {
        let (r, w) = self.decayed(frame);
        classify_all(r, w, self.card_writes(frame))
    }
    fn touch(&mut self, frame: u32, what: Touch) {
        let g = self.card_writes(frame);
        let (r, w) = self.decayed(frame);
        (self.reads, self.writes, self.gpu, self.at) = (r, w, g, frame);
        let (average, last) = match what {
            Touch::Read => (&mut self.reads, &mut self.read_frame),
            Touch::Write => (&mut self.writes, &mut self.write_frame),
            Touch::CardWrite => (&mut self.gpu, &mut self.gpu_frame),
        };
        if *last != frame {
            *last = frame;
            *average += 1.0 - DECAY;
        }
    }
    fn read(&mut self, frame: u32, asks: u32) {
        self.asks += (asks as f32 - self.asks) * (1.0 - DECAY);
        self.touch(frame, Touch::Read);
    }
}

/// What a page was used for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Touch {
    Read,
    Write,
    CardWrite,
}

/// What a page or range is, by its averages.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Class {
    WriteMostly,
    ReadMostly,
    Mixed,
    Cold,
    /// Shaders write it: it stays where it is written.
    CardWritten,
}

/// The class with the card's own writes counted ([`classify`] without).
pub(crate) fn classify_all(reads: f32, writes: f32, card: f32) -> Class {
    if card >= 0.05 { Class::CardWritten } else { classify(reads, writes) }
}

pub(crate) fn classify(reads: f32, writes: f32) -> Class {
    if writes >= 0.5 {
        Class::WriteMostly
    } else if reads >= 0.3 && writes < 0.05 {
        Class::ReadMostly
    } else if reads >= 0.05 || writes >= 0.05 {
        Class::Mixed
    } else {
        Class::Cold
    }
}

static TABLE: std::sync::LazyLock<Vec<Mutex<HashMap<u64, Entry>>>> =
    std::sync::LazyLock::new(|| (0..SHARDS).map(|_| Mutex::new(HashMap::new())).collect());

fn shard(page: u64) -> &'static Mutex<HashMap<u64, Entry>> {
    &TABLE[(page.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize % SHARDS]
}

/// Whether the heat map is kept: `VICTORY_HEAT=1`, or any switch that uses
/// it set to 1 (`VICTORY_HEAT_PLACE`, `VICTORY_HEAT_KEEP`,
/// `VICTORY_CARD_FIT`). Until 2026-12-02 only `VICTORY_HEAT` turned it on and
/// the Steel tiers set only the others, so placement and the scores kept
/// between sessions did nothing in steel-v2.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        crate::engine::on()
            || ["VICTORY_HEAT", "VICTORY_HEAT_PLACE", "VICTORY_HEAT_KEEP", "VICTORY_CARD_FIT", "VICTORY_TAGS", "VICTORY_ROUTER", "VICTORY_PAGES"]
            .iter()
            .any(|k| std::env::var_os(k).is_some_and(|v| v == "1"))
    })
}

/// `VICTORY_CARD_FIT=1` (the heat map comes on with it): the card's memory
/// kept by heat. Every 10 s ([`card_fit`]):
/// - each copy in the card's memory gets a residency priority by how often
///   the card reads it (high, normal, low), so when the process stands over
///   the card's budget the system moves the cold ones to the PC's memory
///   first, not the ones every frame reads;
/// - over the budget, cold copies on the card are let go (coldest first, at
///   most [`FIT_MB`] a pass), and come back in the PC's memory when used;
/// - the pool mirror's tiles ([`crate::mirror`]) get high priority: the card
///   reads them every frame.
pub(crate) fn fitting() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var_os("VICTORY_CARD_FIT").is_some_and(|v| v == "1"))
}

/// The most a card fit pass lets go (MB), and the share of the budget it aims under.
const FIT_MB: u64 = 128;
const FIT_PERCENT: u64 = 97;

/// Of [`card_fit`]: priorities set high, normal, low, refused; copies and
/// bytes let go; passes over the budget.
static FIT: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

/// One pass of [`fitting`].
fn card_fit() {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESIDENCY_PRIORITY_HIGH, D3D12_RESIDENCY_PRIORITY_LOW, D3D12_RESIDENCY_PRIORITY_NORMAL,
    };
    static GIVEN: std::sync::LazyLock<Mutex<HashMap<u64, u8>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
    let Some(host) = crate::host::host() else { return };
    let live: Vec<std::sync::Arc<crate::shadow::Shadow>> = {
        let copies = COPIES.lock().unwrap_or_else(|e| e.into_inner());
        copies.iter().filter_map(std::sync::Weak::upgrade).collect()
    };
    // (start, bytes, reads) of the copies in the card's own memory the map knows.
    let mut on_card: Vec<(u64, u64, f32)> = Vec::new();
    let mut given = GIVEN.lock().unwrap_or_else(|e| e.into_inner());
    let mut seen: std::collections::HashSet<u64> = std::collections::HashSet::new();
    for s in &live {
        let (start, len, _window, card, _wc, mapped, inplace) = s.usage_kind();
        if !card || mapped || inplace || len == 0 {
            continue;
        }
        seen.insert(s.id());
        let Some((reads, _, _)) = class_of(start, len) else { continue };
        if !s.written() {
            on_card.push((start, len, reads));
        }
        let level: u8 = if reads >= 0.3 {
            0
        } else if reads >= 0.05 {
            1
        } else {
            2
        };
        if given.get(&s.id()) == Some(&level) {
            continue;
        }
        let priority = [D3D12_RESIDENCY_PRIORITY_HIGH, D3D12_RESIDENCY_PRIORITY_NORMAL, D3D12_RESIDENCY_PRIORITY_LOW][level as usize];
        if crate::host::set_priority(&s.buffer, priority) {
            given.insert(s.id(), level);
            FIT[level as usize].fetch_add(1, Relaxed);
        } else {
            FIT[3].fetch_add(1, Relaxed);
        }
    }
    given.retain(|id, _| seen.contains(id));
    drop(given);
    // Over the budget: the coldest copies on the card go.
    let Some([budget, used, ..]) = host.video_memory() else { return };
    let line = budget / 100 * FIT_PERCENT;
    if used <= line {
        return;
    }
    FIT[6].fetch_add(1, Relaxed);
    let over = (used - line).min(FIT_MB << 20);
    on_card.retain(|k| k.2 < 0.05);
    on_card.sort_by(|a, b| a.2.total_cmp(&b.2));
    let mut freed = 0u64;
    let ranges: Vec<(u64, u64)> = on_card
        .iter()
        .take_while(|k| {
            let go = freed < over;
            freed += k.1;
            go
        })
        .map(|k| (k.0, k.1))
        .collect();
    if !ranges.is_empty() {
        let bytes = crate::shadow::heat_retire(&ranges, true);
        FIT[4].fetch_add(ranges.len() as u64, Relaxed);
        FIT[5].fetch_add(bytes, Relaxed);
    }
}

/// Saves the scores now, on this thread (the end of a run: the title is
/// suspended and the process ends after). Nothing with the map off or
/// `VICTORY_HEAT_KEEP=0`.
pub fn save_at_exit() {
    if !on() || std::env::var_os("VICTORY_HEAT_KEEP").is_some_and(|v| v == "0") {
        return;
    }
    let started = std::time::Instant::now();
    save();
    crate::tags::save();
    tracing::info!(ms = started.elapsed().as_millis() as u64, "heat map: scores saved for the next session");
}

fn frame() -> u32 {
    crate::frame::current() as u32
}

/// Since the start: reads and writes counted (for the line).
static COUNTED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Pages already counted this frame, one slot per hash of (page, read or
/// write): the page and the frame in one word. A page counts once a frame
/// anyway, and draws bind the same ranges thousands of times a frame (154
/// million reads in an 8-minute run, each taking a shard's lock: ~7 ms a
/// frame of the submitting thread, run fit-b1). With this, a repeat is one
/// atomic load; only the first touch of a frame takes the lock. A slot
/// another page took only costs a lock again (`touch` counts once a frame).
const SEEN_SLOTS: usize = 1 << 16;
static SEEN: [AtomicU64; SEEN_SLOTS] = [const { AtomicU64::new(0) }; SEEN_SLOTS];
/// Repeats found in each slot since a first touch took them (a rough count:
/// pages that share a slot share it).
static ASKS: [std::sync::atomic::AtomicU32; SEEN_SLOTS] = [const { std::sync::atomic::AtomicU32::new(0) }; SEEN_SLOTS];

/// Whether `page` was counted already this frame (as a read or a write);
/// marks it if not.
#[inline]
fn seen(page: u64, frame: u32, what: Touch) -> bool {
    let key = (page << 2) | what as u64;
    let word = (key << 32) | u64::from(frame);
    let slot = &SEEN[(key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 48) as usize % SEEN_SLOTS];
    if slot.load(Relaxed) == word {
        ASKS[(key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 48) as usize % SEEN_SLOTS].fetch_add(1, Relaxed);
        return true;
    }
    slot.store(word, Relaxed);
    false
}

/// How busy tiles are, for placement by page.
pub(crate) struct Busy {
    pub(crate) used: f32,
    pub(crate) rewritten: f32,
    pub(crate) asks: f32,
}

/// Of `[address, address + len)`; `None`: nothing touched it for a while.
pub(crate) fn busy(address: u64, len: u64) -> Option<Busy> {
    let f = frame();
    let mut b = Busy { used: 0.0, rewritten: 0.0, asks: 0.0 };
    for page in address / PAGE..=(address + len - 1) / PAGE {
        if let Some(e) = shard(page).lock().unwrap_or_else(|e| e.into_inner()).get(&page) {
            let (r, w) = e.decayed(f);
            b.used = b.used.max(r).max(e.card_writes(f));
            b.rewritten = b.rewritten.max(w);
            b.asks = b.asks.max(e.asks);
        }
    }
    (b.used >= 0.01 || b.rewritten >= 0.01).then_some(b)
}

fn asks(page: u64) -> u32 {
    let key = (page << 2) | Touch::Read as u64;
    ASKS[(key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 48) as usize % SEEN_SLOTS].swap(0, Relaxed) + 1
}

/// A draw or dispatch reads `[address, address + len)` (title memory).
pub(crate) fn gpu_read(address: u64, len: u64) {
    crate::moves::pages(crate::moves::Kind::Read, address, len);
    if !on() || len == 0 {
        return;
    }
    load();
    let f = frame();
    let first = address / PAGE;
    let last = ((address + len - 1) / PAGE).min(first + READ_PAGES - 1);
    for page in first..=last {
        if !seen(page, f, Touch::Read) {
            shard(page).lock().unwrap_or_else(|e| e.into_inner()).entry(page).or_default().read(f, asks(page));
        }
    }
    COUNTED[0].fetch_add(1, Relaxed);
}

/// The heap pass made `[address, address + len)` ready for shaders that pick
/// buffers by an index: they may read it. Not counted until 2026-12-03 where
/// the pass runs on its own thread (the usual way), so what only such shaders
/// read looked cold.
pub(crate) fn possible_read(address: u64, len: u64) {
    crate::moves::pages(crate::moves::Kind::Possible, address, len);
    if on() && len != 0 {
        let f = frame();
        for page in address / PAGE..=(address + len - 1) / PAGE {
            if !seen(page, f, Touch::Read) {
                shard(page).lock().unwrap_or_else(|e| e.into_inner()).entry(page).or_default().read(f, asks(page));
            }
        }
    }
}

/// The CPU rewrote the 64 KiB page `page` (an index: address / 64 KiB) since
/// its copy last took it.
pub(crate) fn cpu_write(page: u64) {
    crate::moves::pages(crate::moves::Kind::CpuWrite, page * PAGE, 1);
    if !on() {
        return;
    }
    let f = frame();
    if !seen(page, f, Touch::Write) {
        shard(page).lock().unwrap_or_else(|e| e.into_inner()).entry(page).or_default().touch(f, Touch::Write);
    }
    COUNTED[1].fetch_add(1, Relaxed);
}

/// Shaders are declared to write `[address, address + len)`.
pub(crate) fn card_write(address: u64, len: u64) {
    crate::moves::pages(crate::moves::Kind::CardWrite, address, len);
    if !on() || len == 0 {
        return;
    }
    let f = frame();
    let first = address / PAGE;
    let last = ((address + len - 1) / PAGE).min(first + READ_PAGES - 1);
    for page in first..=last {
        if !seen(page, f, Touch::CardWrite) {
            shard(page).lock().unwrap_or_else(|e| e.into_inner()).entry(page).or_default().touch(f, Touch::CardWrite);
        }
    }
}

/// The averages of `[address, address + len)`: the most-read page's reads
/// and the most-written page's writes (a range is as hot as its hottest
/// part), and its class. `None` with the map off or nothing known.
pub(crate) fn class_of(address: u64, len: u64) -> Option<(f32, f32, Class)> {
    if !on() || len == 0 {
        return None;
    }
    let f = frame();
    let (mut r, mut w, mut g, mut any) = (0f32, 0f32, 0f32, false);
    for page in address / PAGE..=(address + len - 1) / PAGE {
        if let Some(e) = shard(page).lock().unwrap_or_else(|e| e.into_inner()).get(&page) {
            let (pr, pw) = e.decayed(f);
            (r, w, g, any) = (r.max(pr), w.max(pw), g.max(e.card_writes(f)), true);
        }
    }
    any.then(|| (r.max(g), w, classify_all(r, w, g)))
}

/// `VICTORY_HEAT_PLACE=1` (with the map on): the card's memory goes by heat.
/// New copies of write-mostly or cold memory stay in the PC's memory
/// ([`keeps_off_card`]); every 10 s read-mostly copies in the PC's memory are
/// moved to the card where it has room, hottest first ([`promote`]), and
/// cold copies on the card make room when it has none.
pub(crate) fn placing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var_os("VICTORY_HEAT_PLACE").is_some_and(|v| v == "1"))
}

/// The class of `[address, address + len)`: what this session saw, else what
/// the tag file says of it (`crate::tags`, `VICTORY_ROUTER=1`).
fn known(address: u64, len: u64) -> Option<Class> {
    class_of(address, len).map(|k| k.2).or_else(|| crate::tags::routed(address, len))
}

/// The copies alive now.
pub(crate) fn copies() -> Vec<std::sync::Arc<crate::shadow::Shadow>> {
    COPIES.lock().unwrap_or_else(|e| e.into_inner()).iter().filter_map(std::sync::Weak::upgrade).collect()
}

/// A new copy of `[address, address + len)` is kept off the card: the map
/// says it is rewritten most frames or hardly read.
pub(crate) fn keeps_off_card(address: u64, len: u64) -> bool {
    placing() && matches!(known(address, len), Some(Class::WriteMostly | Class::Cold))
}

/// `VICTORY_HEAT_WINDOWS_MB=<n>` (with placement on; 0, the default: none):
/// card memory set aside for windows of title memory the map says are
/// read-mostly, whatever the budget's use: on a 4 GB card the budget is
/// always full, and a placement that waits for room never moved a copy (run
/// why-1: 943 MB of read-mostly pages in the PC's memory, 0 MB of room).
pub(crate) fn windows_aside() -> u64 {
    static MB: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MB.get_or_init(|| {
        if !placing() {
            return 0;
        }
        std::env::var("VICTORY_HEAT_WINDOWS_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0) << 20
    })
}

/// Whether a new window of `[address, address + len)` may take memory set
/// aside ([`windows_aside`]): with none set aside, as ever.
pub(crate) fn window_may(address: u64, len: u64) -> bool {
    windows_aside() == 0 || known(address, len) == Some(Class::ReadMostly)
}

/// The most a pass moves (MB), and the share of the card's budget it may fill.
const MOVE_MB: u64 = 96;
const ROOM_PERCENT: u64 = 90;

/// Since the start: copies and bytes moved to the card, made room for.
static MOVED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Copies moved to the card lately, by start, with when (ms): neither moved
/// again nor moved off for [`SETTLE_MS`], so that the same data does not go
/// back and forth (runs aside-a/b: 2.3 GB through 384 MB, 13.4 -> 11.5 FPS).
static SETTLING: std::sync::LazyLock<Mutex<HashMap<u64, u64>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
const SETTLE_MS: u64 = 300_000;

/// One pass of placement by heat ([`placing`]).
fn promote() {
    let Some(host) = crate::host::host() else { return };
    let Some([budget, used, ..]) = host.video_memory() else { return };
    let line = budget / 100 * ROOM_PERCENT;
    let live: Vec<std::sync::Arc<crate::shadow::Shadow>> = {
        let copies = COPIES.lock().unwrap_or_else(|e| e.into_inner());
        copies.iter().filter_map(std::sync::Weak::upgrade).collect()
    };
    // (start, bytes, reads, class, on the card) of every copy the map knows,
    // and which of them are windows outside buffers.
    let mut known: Vec<(u64, u64, f32, Class, bool)> = Vec::new();
    let mut windows: std::collections::HashSet<u64> = std::collections::HashSet::new();
    for s in &live {
        let (start, len, window, card, _wc, mapped, inplace) = s.usage_kind();
        if window {
            windows.insert(start);
        }
        if inplace || len < (64 << 10) || s.written() {
            continue;
        }
        if let Some((r, _, class)) = class_of(start, len) {
            known.push((start, len, r, class, card || mapped));
        }
    }
    let now = crate::host::now_ms();
    {
        let mut settling = SETTLING.lock().unwrap_or_else(|e| e.into_inner());
        settling.retain(|_, at| now < *at + SETTLE_MS);
        known.retain(|k| !settling.contains_key(&k.0));
    }
    // Hottest read-mostly copies in the PC's memory first.
    let mut up: Vec<&(u64, u64, f32, Class, bool)> = known.iter().filter(|k| k.3 == Class::ReadMostly && !k.4).collect();
    up.sort_by(|a, b| b.2.total_cmp(&a.2));
    let wanted: u64 = up.iter().map(|k| k.1).sum::<u64>().min(MOVE_MB << 20);
    // No room: cold copies on the card go first (coldest first).
    if used + wanted > line {
        // Write-mostly copies on the card too: their bytes go up every frame anyway.
        let mut down: Vec<&(u64, u64, f32, Class, bool)> = known.iter().filter(|k| matches!(k.3, Class::Cold | Class::WriteMostly) && k.4).collect();
        down.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut freed = 0u64;
        let ranges: Vec<(u64, u64)> = down
            .iter()
            .take_while(|k| {
                let go = freed < wanted;
                freed += k.1;
                go
            })
            .map(|k| (k.0, k.1))
            .collect();
        if !ranges.is_empty() {
            let bytes = crate::shadow::heat_retire(&ranges, true);
            MOVED[2].fetch_add(ranges.len() as u64, Relaxed);
            MOVED[3].fetch_add(bytes, Relaxed);
        }
    }
    // Only what a new copy would be given a place on the card for (each
    // kind's own most, the share of the budget copies may fill): a copy
    // retired without it is only made again in the PC's memory.
    let _ = line;
    let (mut buffers_left, mut windows_left) = crate::shadow::card_headroom();
    let mut moved = 0u64;
    let ranges: Vec<(u64, u64)> = up
        .iter()
        .filter(|k| {
            let left = if windows.contains(&k.0) { &mut windows_left } else { &mut buffers_left };
            let fits = moved + k.1 <= (MOVE_MB << 20) && k.1 <= *left;
            if fits {
                *left -= k.1;
                moved += k.1;
            }
            fits
        })
        .map(|k| (k.0, k.1))
        .collect();
    if !ranges.is_empty() {
        {
            let mut settling = SETTLING.lock().unwrap_or_else(|e| e.into_inner());
            settling.extend(ranges.iter().map(|r| (r.0, now)));
        }
        let bytes = crate::shadow::heat_retire(&ranges, false);
        MOVED[0].fetch_add(ranges.len() as u64, Relaxed);
        MOVED[1].fetch_add(bytes, Relaxed);
    }
}

/// Copies made while the map is on, for [`line`]'s split by where they live.
static COPIES: Mutex<Vec<std::sync::Weak<crate::shadow::Shadow>>> = Mutex::new(Vec::new());

/// A copy was made (`crate::usage::registered`).
pub(crate) fn track(shadow: &std::sync::Arc<crate::shadow::Shadow>) {
    if on() {
        crate::tags::born(shadow);
        crate::pages::born(shadow);
        COPIES.lock().unwrap_or_else(|e| e.into_inner()).push(std::sync::Arc::downgrade(shadow));
    }
}

/// By class, the bytes of live copies (each classed by its hottest pages)
/// that lie in the card's memory and in the PC's; in place ones apart.
fn by_place() -> [[u64; 2]; 5] {
    let mut out = [[0u64; 2]; 5];
    let live: Vec<std::sync::Arc<crate::shadow::Shadow>> = {
        let mut copies = COPIES.lock().unwrap_or_else(|e| e.into_inner());
        copies.retain(|w| w.strong_count() > 0);
        copies.iter().filter_map(std::sync::Weak::upgrade).collect()
    };
    for s in live {
        let (start, len, _window, card, _wc, mapped, inplace) = s.usage_kind();
        if inplace || len == 0 {
            continue;
        }
        if let Some((_, _, class)) = class_of(start, len) {
            out[class as usize][usize::from(!(card || mapped))] += len;
        }
    }
    out
}

/// Why placement can or cannot move a copy, by page (`VICTORY_HEAT_WHY=1`):
/// [write-mostly, read-mostly, mixed, cold or unknown, card-written] MB of live copies'
/// pages, for copies on the card shaders write, on the card and not written
/// by shaders, in RAM shaders write, in RAM not written by shaders. Whole
/// copies are classed by their hottest page elsewhere; here each page counts
/// for itself.
fn why() {
    if !std::env::var_os("VICTORY_HEAT_WHY").is_some_and(|v| v == "1") {
        return;
    }
    let f = frame();
    let live: Vec<std::sync::Arc<crate::shadow::Shadow>> = {
        let copies = COPIES.lock().unwrap_or_else(|e| e.into_inner());
        copies.iter().filter_map(std::sync::Weak::upgrade).collect()
    };
    let (mut mb, mut copies) = ([[0u64; 5]; 4], [0u64; 4]);
    for s in &live {
        let (start, len, _w, card, _wc, mapped, inplace) = s.usage_kind();
        if inplace || len == 0 {
            continue;
        }
        let side = usize::from(!(card || mapped)) * 2 + usize::from(!s.written());
        copies[side] += 1;
        for page in start / PAGE..=(start + len - 1) / PAGE {
            let part = (start + len).min((page + 1) * PAGE) - start.max(page * PAGE);
            let class = shard(page).lock().unwrap_or_else(|e| e.into_inner()).get(&page).map_or(Class::Cold as usize, |e| e.class(f) as usize);
            mb[side][class] += part;
        }
    }
    let m = mb.map(|s| s.map(|b| b >> 20));
    let (buffers, windows) = crate::shadow::card_headroom();
    tracing::warn!(
        card_shader_written = ?m[0],
        card_plain = ?m[1],
        ram_shader_written = ?m[2],
        ram_plain = ?m[3],
        copies = ?copies,
        room_for_buffers_mb = buffers >> 20,
        room_for_windows_mb = windows >> 20,
        "heat map, by page: MB of [write-mostly, read-mostly, mixed, cold, card-written] (VICTORY_HEAT_WHY)"
    );
}
/// The summary, every 10 s: pages and MB by class, and pages let go (cold
/// for long: dropped from the table so it does not grow without end).
pub(crate) fn line() {
    if !on() {
        return;
    }
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    let last = LAST.load(Relaxed);
    if now < last + 10_000 || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let f = frame();
    let mut by = [0u64; 5];
    let mut dropped = 0u64;
    for s in TABLE.iter() {
        let mut map = s.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, e| {
            let class = e.class(f);
            by[class as usize] += 1;
            // Cold for a long while: forgotten (it comes back if touched).
            let keep = !(class == Class::Cold && f.saturating_sub(e.read_frame.max(e.write_frame).max(e.gpu_frame)) > 600);
            dropped += u64::from(!keep);
            keep
        });
    }
    let mb = |n: u64| n * PAGE >> 20;
    let (verified, forgotten) = across_sessions();
    if placing() {
        promote();
    }
    if fitting() {
        card_fit();
    }
    why();
    crate::tags::pass();
    let place = by_place();
    let m = |b: u64| b >> 20;
    tracing::warn!(
        write_mostly_mb = mb(by[Class::WriteMostly as usize]),
        read_mostly_mb = mb(by[Class::ReadMostly as usize]),
        mixed_mb = mb(by[Class::Mixed as usize]),
        cold_mb = mb(by[Class::Cold as usize]),
        card_written_mb = mb(by[Class::CardWritten as usize]),
        card_written_in_vram_mb = m(place[Class::CardWritten as usize][0]),
        card_written_in_ram_mb = m(place[Class::CardWritten as usize][1]),
        pages_dropped = dropped,
        matched_by_content = verified,
        hashed_pages = forgotten,
        read_mostly_in_vram_mb = m(place[Class::ReadMostly as usize][0]),
        read_mostly_in_ram_mb = m(place[Class::ReadMostly as usize][1]),
        write_mostly_in_vram_mb = m(place[Class::WriteMostly as usize][0]),
        write_mostly_in_ram_mb = m(place[Class::WriteMostly as usize][1]),
        mixed_in_vram_mb = m(place[Class::Mixed as usize][0]),
        cold_in_vram_mb = m(place[Class::Cold as usize][0]),
        moved_to_card = MOVED[0].load(Relaxed),
        moved_to_card_mb = MOVED[1].load(Relaxed) >> 20,
        cold_moved_off_mb = MOVED[3].load(Relaxed) >> 20,
        reads_counted = COUNTED[0].load(Relaxed),
        writes_counted = COUNTED[1].load(Relaxed),
        fit_high = FIT[0].load(Relaxed),
        fit_normal = FIT[1].load(Relaxed),
        fit_low = FIT[2].load(Relaxed),
        fit_refused = FIT[3].load(Relaxed),
        fit_let_go = FIT[4].load(Relaxed),
        fit_let_go_mb = FIT[5].load(Relaxed) >> 20,
        fit_over_passes = FIT[6].load(Relaxed),
        mirror_tiles_mb = crate::mirror::card_bytes() >> 20,
        "heat map (VICTORY_HEAT=1): title memory draws use, by class, at this frame"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_follow_the_averages() {
        assert_eq!(classify(0.9, 0.9), Class::WriteMostly);
        assert_eq!(classify(0.9, 0.0), Class::ReadMostly);
        assert_eq!(classify(0.1, 0.1), Class::Mixed);
        assert_eq!(classify(0.0, 0.0), Class::Cold);
    }

    #[test]
    fn a_page_touched_every_frame_heats_up_and_cools_once_left() {
        let mut e = Entry::default();
        for f in 1..200 {
            e.touch(f, Touch::Read);
            e.touch(f, Touch::Read); // twice a frame counts once
        }
        let (r, w) = e.decayed(199);
        assert!(r > 0.95 && w == 0.0, "{r} {w}");
        assert_eq!(classify(r, w), Class::ReadMostly);
        let (r, _) = e.decayed(199 + 200);
        assert!(r < 0.01, "{r}");
    }

    #[test]
    fn what_shaders_write_is_not_cold() {
        let mut e = Entry::default();
        for f in 1..50 {
            e.touch(f, Touch::CardWrite);
        }
        assert_eq!(e.class(49), Class::CardWritten);
        assert_eq!(e.class(49 + 300), Class::Cold);
    }
}

// ---------------------------------------------------------------------------
// Across sessions: scores saved every minute, loaded at launch at half
// weight, kept only where the page's bytes still hash as they did.
// ---------------------------------------------------------------------------

/// The file the scores are kept in, for this game build: the executable's
/// size and time (`VICTORY_GAME_EXE`), so another build starts afresh.
pub(crate) fn store_path() -> Option<std::path::PathBuf> {
    let exe = std::env::var_os("VICTORY_GAME_EXE")?;
    let meta = std::fs::metadata(&exe).ok()?;
    let stamp = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("VIctory");
    Some(dir.join(format!("heat-{:x}-{:x}.bin", meta.len(), stamp)))
}

/// A page's bytes, hashed (FNV-1a over 64-bit words); `None` if it cannot be
/// read now (not mapped).
fn page_hash(page: u64) -> Option<u64> {
    let mut bytes = vec![0u8; PAGE as usize];
    if !crate::host::read_into((page * PAGE) as *const u8, &mut bytes) {
        return None;
    }
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for chunk in bytes.chunks_exact(8) {
        h ^= u64::from_le_bytes(chunk.try_into().ok()?);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    Some(h)
}

/// An earlier session's scores, by the hash of the page's bytes: the same data
/// lands at other addresses from one session to the next (the order things
/// stream in differs), so the address says nothing and the bytes say it all.
static SAVED: std::sync::LazyLock<Mutex<HashMap<u64, (f32, f32)>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// Loads the saved scores (once, when the map is first used).
fn load() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Some(path) = store_path() else { return };
        let Ok(data) = std::fs::read(&path) else { return };
        let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
        for rec in data.chunks_exact(24) {
            let reads = f32::from_le_bytes(rec[8..12].try_into().unwrap_or_default());
            let writes = f32::from_le_bytes(rec[12..16].try_into().unwrap_or_default());
            let hash = u64::from_le_bytes(rec[16..24].try_into().unwrap_or_default());
            saved.insert(hash, (reads, writes));
        }
        tracing::warn!(pages = saved.len(), file = %path.display(), "heat map: scores of an earlier session loaded, matched by content");
    });
}

/// Matches pages of this session against the saved scores (at most `most` a
/// call): a page in use for a few frames and not looked at yet has its bytes
/// hashed once; with a saved score for those bytes, its averages start from
/// half of it (blended: the higher of that and what this session saw).
/// `loaded_hash` marks a page looked at (1).
fn verify(most: usize) -> (u64, u64) {
    if SAVED.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        return (0, 0);
    }
    let f = frame();
    let mut todo: Vec<u64> = Vec::new();
    for s in TABLE.iter() {
        let map = s.lock().unwrap_or_else(|e| e.into_inner());
        // In use for at least 8 frames, so its bytes have settled.
        todo.extend(
            map.iter()
                .filter(|(_, e)| e.loaded_hash == 0 && e.read_frame.max(e.write_frame) > 0 && f.saturating_sub(e.at) < 64)
                .map(|(&p, _)| p)
                .take(most - todo.len().min(most)),
        );
        if todo.len() >= most {
            break;
        }
    }
    let (mut matched, mut looked) = (0, 0);
    for page in todo {
        let Some(hash) = page_hash(page) else { continue };
        looked += 1;
        let hit = SAVED.lock().unwrap_or_else(|e| e.into_inner()).get(&hash.max(1)).copied();
        let mut map = shard(page).lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = map.get_mut(&page) {
            e.loaded_hash = 1;
            if let Some((r, w)) = hit {
                let (now_r, now_w) = e.decayed(f);
                (e.reads, e.writes, e.at) = (now_r.max(r * 0.5), now_w.max(w * 0.5), f);
                matched += 1;
            }
        }
    }
    (matched, looked)
}

/// Saves the scores of every page not cold, with its bytes' hash.
fn save() {
    let Some(path) = store_path() else { return };
    let f = frame();
    let mut pages: Vec<(u64, f32, f32)> = Vec::new();
    for s in TABLE.iter() {
        let map = s.lock().unwrap_or_else(|e| e.into_inner());
        for (&p, e) in map.iter() {
            let (r, w) = e.decayed(f);
            // (What shaders write has other bytes every time: no content to match.)
            if !matches!(e.class(f), Class::Cold | Class::CardWritten) {
                pages.push((p, r, w));
            }
        }
    }
    let mut out = Vec::with_capacity(pages.len() * 24);
    for (p, r, w) in pages {
        let Some(h) = page_hash(p) else { continue };
        out.extend_from_slice(&p.to_le_bytes());
        out.extend_from_slice(&r.to_le_bytes());
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.max(1).to_le_bytes());
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, &out).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// Across sessions, every 10 s from [`line`]: loaded pages checked, and
/// every minute the scores saved. (`VICTORY_HEAT_KEEP=0`: neither.)
fn across_sessions() -> (u64, u64) {
    static KEEP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*KEEP.get_or_init(|| std::env::var_os("VICTORY_HEAT_KEEP").is_none_or(|v| v != "0")) {
        return (0, 0);
    }
    // (A few ms every 10 s: 128 pages, 8 MiB hashed.)
    let checked = verify(128);
    static SAVED: AtomicU64 = AtomicU64::new(0);
    let now = crate::host::now_ms();
    static SAVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if now >= SAVED.load(Relaxed) + 60_000 && !SAVING.swap(true, Relaxed) {
        SAVED.store(now, Relaxed);
        // Hashing the pages takes a while: on a thread of its own, never
        // the one that runs the frame.
        let _ = std::thread::Builder::new().name("victory-heat-save".into()).spawn(|| {
            save();
            SAVING.store(false, Relaxed);
        });
    }
    checked
}
