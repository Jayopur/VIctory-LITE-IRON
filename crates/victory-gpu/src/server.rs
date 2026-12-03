//! The smart server's first step: it only watches (`VICTORY_SERVER=watch`;
//! off by default). It decides which copies back from the pool's mirror
//! (`crate::mirror::after`) it would have left out, acts on none of it, and
//! is scored on what the title's CPU then did.
//!
//! How a use is seen with no fault and no guard: a sampled page is taken out
//! of the process's working set right after its copy back was sent
//! (`VirtualUnlock` of memory that is not locked). Its contents stay; the
//! next touch by the CPU, ours or the title's or the kernel's on its behalf,
//! brings it back, and `QueryWorkingSetEx` says so. The card's own writes do
//! not. A touch may be a write or our own reading, so "used" is an upper
//! bound and "not used" holds; but only at the pool's own address: a use
//! through another address, or by the card from that memory, is not seen.
//!
//! Two predictors, scored on the same samples: by page (not used the last
//! [`SURE`] times) and by job (nothing the same shader wrote was used the
//! last [`SURE_JOB`] times). What each shader binds and what became of what
//! it wrote is kept in `<VICTORY_SERVER_FACTS>` (a line each), if given.
//!
//! The submitting thread only leaves the ranges here; the thread below does
//! the rest, at most [`MOST`] pages a frame.

pub(crate) mod steps;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use victory_shader::ResourceType;

const PAGE: usize = 4096;
/// Pages sampled a frame at most.
const MOST: usize = 2048;
const SURE: u8 = 3;
const SURE_JOB: u32 = 64;
/// Ranges waiting at most (the thread is behind: left out, and counted).
const WAITING: usize = 1 << 16;

enum Event {
    /// A job was bound to write `[from, to)`.
    Wrote(usize, usize, u64),
    /// `[from, to)` was copied back.
    Back(usize, usize),
    Frame,
}

static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static LOST: AtomicU64 = AtomicU64::new(0);

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_SERVER").is_ok_and(|v| v == "watch") || crate::engine::on();
        if on {
            tracing::warn!("smart server (VICTORY_SERVER=watch): watching copies back; it acts on nothing");
            let _ = std::thread::Builder::new().name("victory-server".into()).spawn(run);
        }
        on
    })
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn push(e: Event) {
    let mut q = lock(&EVENTS);
    if q.len() < WAITING {
        q.push(e);
    } else {
        LOST.fetch_add(1, Relaxed);
    }
}

thread_local!(static JOB: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });

/// The facts of a shader's job: what it binds.
#[derive(Default, Clone)]
struct Card {
    name: String,
    binds: String,
}

fn cards() -> &'static Mutex<HashMap<u64, Card>> {
    static CARDS: OnceLock<Mutex<HashMap<u64, Card>>> = OnceLock::new();
    CARDS.get_or_init(Default::default)
}

/// The job this thread binds from here on.
pub(crate) fn job(p: &crate::pipeline::host::HostPipeline) {
    if !on() {
        return;
    }
    let id = p.name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)) | 1;
    JOB.set(id);
    thread_local!(static KNOWN: std::cell::RefCell<HashSet<u64>> = Default::default());
    if !KNOWN.with(|k| k.borrow_mut().insert(id)) {
        return;
    }
    let mut kinds = [0u32; 3];
    let mut unnamed = false;
    for s in &p.stages {
        let t = s.translated();
        unnamed |= t.host.root_srvs.contains(&victory_shader::emit::SLOT_STRIDES)
            || t.host.root_srvs.contains(&victory_shader::emit::SLOT_MEMORY);
        for u in &t.used {
            match u.kind {
                ResourceType::Cbv => kinds[0] += 1,
                ResourceType::Uav => kinds[2] += 1,
                _ => kinds[1] += 1,
            }
        }
    }
    let stage = if p.compute { "compute" } else if p.mesh { "mesh" } else { "graphics" };
    let binds = format!("{stage}\tconstants={}\treads={}\twrites={}\tpicks_by_index={}", kinds[0], kinds[1], kinds[2], u8::from(unnamed));
    lock(cards()).entry(id).or_insert_with(|| Card { name: p.name.replace(['\n', '\t'], " "), binds });
}

/// The job this thread binds (0: none).
pub(crate) fn current() -> u64 {
    JOB.get()
}

/// The job being bound may write `[at, at + len)`.
pub(crate) fn writes(at: usize, len: usize) {
    if on() && len != 0 && crate::mirror::in_pool(at, 1) {
        push(Event::Wrote(at, at + len, JOB.get()));
    }
}

/// `[from, to)` is being copied back.
pub(crate) fn copied_back(from: usize, to: usize) {
    if on() {
        push(Event::Back(from, to));
    }
}

pub(crate) fn presented() {
    if on() {
        steps::presented();
        push(Event::Frame);
    }
}

#[derive(Default)]
struct Page {
    /// Times in a row it was not used.
    unused: u8,
    /// Who wrote what is being watched (0: not watched).
    armed: bool,
    by: u64,
    /// What each predictor said when it was armed.
    said: [bool; 2],
    frame: u64,
}

#[derive(Default, Clone, Copy)]
struct Tally {
    used: u32,
    unused: u32,
    in_a_row: u32,
}

/// Scores since the start: of sampled pages.
#[derive(Default)]
struct Score {
    judged: u64,
    used: u64,
    /// By predictor: would have been left out, and of those used.
    left: [u64; 2],
    wrong: [u64; 2],
    pages: u64,
    asked_us: u64,
}

#[derive(Default)]
struct Watch {
    pages: HashMap<usize, Page>,
    jobs: HashMap<u64, Tally>,
    /// The last job bound to write each 64 KiB tile.
    writers: HashMap<usize, u64>,
    score: Score,
    frame: u64,
}

impl Watch {
    /// A copy back's page was used or not since it was armed.
    fn judge(&mut self, at: usize, used: bool) {
        let Some(p) = self.pages.get_mut(&at).filter(|p| p.armed) else { return };
        p.armed = false;
        let s = &mut self.score;
        s.judged += 1;
        s.used += u64::from(used);
        for k in 0..2 {
            s.left[k] += u64::from(p.said[k]);
            s.wrong[k] += u64::from(p.said[k] && used);
        }
        p.unused = if used { 0 } else { p.unused.saturating_add(1) };
        let t = self.jobs.entry(p.by).or_default();
        if used {
            t.used += 1;
            t.in_a_row = 0;
        } else {
            t.unused += 1;
            t.in_a_row += 1;
        }
    }

    fn arm(&mut self, at: usize) {
        let by = self.writers.get(&(at >> 16)).copied().unwrap_or(0);
        let sure_job = by != 0 && self.jobs.get(&by).is_some_and(|t| t.in_a_row >= SURE_JOB);
        let frame = self.frame;
        let p = self.pages.entry(at).or_default();
        p.said = [p.unused >= SURE, sure_job];
        p.by = by;
        p.armed = true;
        p.frame = frame;
    }

    /// What was copied back this frame: the watched are judged, some are
    /// watched anew. `touched`: whether each page was used; `drop`: takes
    /// one out of the working set.
    fn frame(&mut self, backs: &[(usize, usize)], touched: impl Fn(&[usize]) -> Vec<bool>, drop: impl Fn(usize)) {
        self.frame += 1;
        let mut all: Vec<usize> = backs.iter().flat_map(|&(a, b)| (a / PAGE..b.div_ceil(PAGE)).map(|p| p * PAGE)).collect();
        all.sort_unstable();
        all.dedup();
        self.score.pages += all.len() as u64;
        // Every page at the same odds over time: the frame picks a part of
        // them by a hash, the watched always.
        let parts = all.len().div_ceil(MOST).max(1) as u64;
        let pick: Vec<usize> = all
            .into_iter()
            .filter(|&p| ((p as u64 / PAGE as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) % parts == self.frame / 8 % parts)
            .take(MOST)
            .collect();
        // Watched since an earlier frame: judged.
        let due: Vec<usize> = pick.iter().copied().filter(|p| self.pages.get(p).is_some_and(|p| p.armed && p.frame < self.frame)).collect();
        for (&at, used) in due.iter().zip(touched(&due)) {
            self.judge(at, used);
        }
        for at in pick {
            drop(at);
            self.arm(at);
        }
    }
}

fn touched(at: &[usize]) -> Vec<bool> {
    use windows_sys::Win32::System::ProcessStatus::{K32QueryWorkingSetEx, PSAPI_WORKING_SET_EX_INFORMATION};
    if at.is_empty() {
        return Vec::new();
    }
    let mut asked: Vec<PSAPI_WORKING_SET_EX_INFORMATION> = at
        .iter()
        .map(|&a| {
            // SAFETY: plain data.
            let mut i: PSAPI_WORKING_SET_EX_INFORMATION = unsafe { std::mem::zeroed() };
            i.VirtualAddress = a as *mut _;
            i
        })
        .collect();
    // SAFETY: an array of the size told; addresses are only asked about.
    let ok = unsafe {
        K32QueryWorkingSetEx(
            windows_sys::Win32::System::Threading::GetCurrentProcess(),
            asked.as_mut_ptr().cast(),
            std::mem::size_of_val(&asked[..]) as u32,
        )
    };
    // (Not known counts as used.) Bit 0: it is in the working set.
    // SAFETY: plain bits.
    asked.iter().map(|i| ok == 0 || unsafe { i.VirtualAttributes.Flags } & 1 != 0).collect()
}

fn drop_page(at: usize) {
    // SAFETY: the page is not locked by us: this only takes it out of the
    // working set (it fails with "not locked"); its contents stay.
    unsafe { windows_sys::Win32::System::Memory::VirtualUnlock(at as *const _, PAGE) };
}

fn run() {
    let mut w = Watch::default();
    // What an earlier run learned of each shader.
    let before = facts().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    for line in before.lines() {
        let Some((id, t)) = fact(line) else { continue };
        w.jobs.insert(id, t);
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() > 4 && !f[1].is_empty() {
            let card = Card { name: f[1].into(), binds: f[2..f.len() - 2].join("\t") };
            lock(cards()).entry(id).or_insert(card);
        }
    }
    if !w.jobs.is_empty() {
        tracing::warn!(shaders = w.jobs.len(), "smart server: fact cards of earlier runs");
    }
    let mut backs: Vec<(usize, usize)> = Vec::new();
    let mut reported = 0;
    let mut said = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(8));
        let events = std::mem::take(&mut *lock(&EVENTS));
        for e in events {
            match e {
                Event::Wrote(a, b, job) => {
                    for tile in a >> 16..=(b - 1) >> 16 {
                        w.writers.insert(tile, job);
                    }
                }
                Event::Back(a, b) => backs.push((a, b)),
                Event::Frame => {
                    let started = std::time::Instant::now();
                    w.frame(&std::mem::take(&mut backs), touched, drop_page);
                    w.score.asked_us += started.elapsed().as_micros() as u64;
                }
            }
        }
        if said.elapsed().as_secs() >= 10 {
            said = std::time::Instant::now();
            report(&w);
            steps::report((w.frame - reported) as f64);
            reported = w.frame;
        }
    }
}

/// Where the fact cards are kept.
fn facts() -> Option<std::path::PathBuf> {
    let given = std::env::var_os("VICTORY_SERVER_FACTS").filter(|p| !p.is_empty()).map(std::path::PathBuf::from);
    given.or_else(|| crate::engine::on().then(crate::heat::store_path).flatten().map(|p| p.with_extension("facts")))
}

/// A fact card's line: the shader and how often what it wrote was used.
fn fact(line: &str) -> Option<(u64, Tally)> {
    let id = u64::from_str_radix(line.split('\t').next()?, 16).ok()?;
    let of = |name: &str| line.split('\t').find_map(|f| f.strip_prefix(name)?.parse::<u32>().ok());
    Some((id, Tally { used: of("pages_used=")?, unused: of("pages_unused=")?, in_a_row: 0 }))
}

fn report(w: &Watch) {
    let s = &w.score;
    let share = |n: u64| 100.0 * n as f64 / s.judged.max(1) as f64;
    tracing::warn!(
        "smart server (watch only), since the start: {:.0} MB copied back seen; {} page samples judged; used by the CPU {:.1}%, not {:.1}%; \
         by page it would leave out {:.1}% of all, {:.2}% of all wrongly; by job {:.1}%, {:.2}% wrongly; {} jobs known; \
         {:.2} ms a frame on its own thread; {} ranges lost",
        (s.pages * PAGE as u64) as f64 / 1e6,
        s.judged,
        share(s.used),
        100.0 - share(s.used),
        share(s.left[0]),
        share(s.wrong[0]),
        share(s.left[1]),
        share(s.wrong[1]),
        w.jobs.len(),
        s.asked_us as f64 / 1e3 / w.frame.max(1) as f64,
        LOST.load(Relaxed)
    );
    let Some(path) = facts() else { return };
    let cards = lock(cards());
    let mut jobs: Vec<_> = w.jobs.iter().collect();
    jobs.sort_unstable_by_key(|(_, t)| std::cmp::Reverse(t.used + t.unused));
    let lines: String = jobs
        .iter()
        .map(|(id, t)| {
            let c = cards.get(id).cloned().unwrap_or_default();
            format!("{id:x}\t{}\t{}\tpages_used={}\tpages_unused={}\n", c.name, c.binds, t.used, t.unused)
        })
        .collect();
    let _ = std::fs::write(path, lines);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_never_used_is_left_out_after_three_times_and_a_use_is_counted_wrong() {
        let mut w = Watch::default();
        w.writers.insert(1, 7);
        let back = [(0x1_0000, 0x1_1000)];
        for _ in 0..6 {
            w.frame(&back, |p| vec![false; p.len()], |_| {});
        }
        // Five judged; from the fourth arming on it says "leave out".
        assert_eq!((w.score.judged, w.score.left[0], w.score.wrong[0]), (5, 2, 0));
        w.frame(&back, |p| vec![true; p.len()], |_| {});
        assert_eq!((w.score.left[0], w.score.wrong[0]), (3, 1));
        assert_eq!((w.jobs[&7].used, w.jobs[&7].unused, w.jobs[&7].in_a_row), (1, 5, 0));
    }

    #[test]
    fn a_dropped_page_is_seen_used_only_after_it_is_touched() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        const MEM_WRITE_WATCH: u32 = 0x20_0000;
        // SAFETY: our own memory, freed at the end.
        unsafe {
            let at = VirtualAlloc(std::ptr::null(), PAGE, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) as usize;
            std::ptr::write_volatile(at as *mut u8, 5);
            assert_eq!(touched(&[at]), [true]);
            drop_page(at);
            assert_eq!(touched(&[at]), [false]);
            assert_eq!(std::ptr::read_volatile(at as *const u8), 5);
            assert_eq!(touched(&[at]), [true]);
            VirtualFree(at as *mut _, 0, MEM_RELEASE);
        }
    }
}
