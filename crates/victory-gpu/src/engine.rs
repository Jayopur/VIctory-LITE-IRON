//! The Operative Engine (`VICTORY_OPERATIVE=watch` or `act`; off by default):
//! the parts that learn about the title's memory and work, joined, with one
//! thread that decides.
//!
//! - **Recorder, fact cards, copy-back and command watchers:** `crate::server`.
//! - **Heat map and tags:** `crate::heat`, `crate::tags` (on with the engine).
//! - **Gatherer, pool mirror:** workers as before; their numbers come in here.
//! - **Predictor:** which copies will have new bytes ("as in the last 3
//!   frames"); scored. Copies back: `crate::server`'s two rules; scored.
//! - **Decider, placement learner:** this thread. With `act`
//!   (`VICTORY_OPERATIVE_PARTS`, a sum, 3 unless given: 1 placement, 2
//!   textures):
//!   1. Candidates are copies in the PC's memory that the card reads most
//!      frames, the CPU hardly rewrites and shaders do not write. A batch of
//!      the most asked goes on trial: off, on, off, on the card, each timed
//!      by the card's own clock. It stays only if both times on it were
//!      faster than both times off, by [`WORTH_US`]; else it is put back.
//!      At most `VICTORY_OPERATIVE_MB` (256) are kept so.
//!   2. What a trial found is kept between runs, by what does not change
//!      from run to run: the place in the title's allocations, and the
//!      shaders that read it with its size. What was good starts on the card,
//!      and is put to the same trial once a run (a wrong memory goes).
//!   3. A texture whose guard saw no write is hashed every eighth frame all
//!      the same. One found unchanged [`STABLE`] times in a row that way is
//!      hashed every 32nd. A change found that way after that ends the rule
//!      for the run.
//!
//! Copies back are not left out and gathering is not steered: no gain was
//! measured for it (docs/BUILD-LEDGER.md), and a wrong guess hands the title
//! old bytes.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use crate::heat::Class;
use crate::shadow::Shadow;

const BATCH: u64 = 64 << 20;
const LEAST: u64 = 256 << 10;
/// A time of a trial, and what is left out after each change.
const SPAN: std::time::Duration = std::time::Duration::from_millis(4500);
const SETTLE: std::time::Duration = std::time::Duration::from_millis(3500);
const WORTH_US: f64 = 250.0;
/// The scene holds still enough for a trial: the card's times of the last
/// seconds lie this close together.
const STILL: f64 = 0.12;
const TRIES: u32 = 2;
const STABLE: u32 = 16;
/// The card's time a frame from which the world is taken as running.
const WORLD_US: f64 = 25_000.0;
const JOBS: usize = 24;

fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("VICTORY_OPERATIVE").ok().as_deref() {
        Some("watch") => 1,
        Some("act") => 2,
        _ => 0,
    })
}

#[inline]
pub(crate) fn on() -> bool {
    mode() > 0
}

fn acts(part: u32) -> bool {
    static PARTS: OnceLock<u32> = OnceLock::new();
    mode() == 2 && *PARTS.get_or_init(|| std::env::var("VICTORY_OPERATIVE_PARTS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3)) & part != 0
}

fn most() -> u64 {
    static MOST: OnceLock<u64> = OnceLock::new();
    *MOST.get_or_init(|| std::env::var("VICTORY_OPERATIVE_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(256) << 20)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// --- What the other parts tell it -------------------------------------------

/// The shaders that read each copy (by the copy's number).
static READERS: Mutex<Option<HashMap<u64, HashSet<u64>>>> = Mutex::new(None);

/// The job this thread binds reads the copy.
#[inline]
pub(crate) fn reads(copy: u64) {
    if !on() {
        return;
    }
    let job = crate::server::current();
    if job == 0 {
        return;
    }
    thread_local!(static KNOWN: std::cell::RefCell<HashSet<u64>> = Default::default());
    let word = job ^ copy.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let new = KNOWN.with(|k| {
        let mut k = k.borrow_mut();
        if k.len() > 200_000 {
            k.clear();
        }
        k.insert(word)
    });
    if new {
        let mut all = lock(&READERS);
        let of = all.get_or_insert_default().entry(copy).or_default();
        if of.len() < JOBS {
            of.insert(job);
        }
    }
}

/// The predictor: frames each copy last had new bytes in.
static CHANGED: Mutex<Option<HashMap<u64, u64>>> = Mutex::new(None);
/// Refreshes looked into; with new bytes; foreseen; foreseen rightly.
static FORESEEN: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

pub(crate) fn refreshed(copy: u64, copied: usize) {
    if !on() {
        return;
    }
    let now = FRAMES.load(Relaxed);
    let mut all = lock(&CHANGED);
    let last = all.get_or_insert_default().entry(copy).or_insert(0);
    let said = *last != 0 && now - *last <= 3;
    FORESEEN[0].fetch_add(1, Relaxed);
    FORESEEN[1].fetch_add(u64::from(copied != 0), Relaxed);
    FORESEEN[2].fetch_add(u64::from(said), Relaxed);
    FORESEEN[3].fetch_add(u64::from(said && copied != 0), Relaxed);
    if copied != 0 {
        *last = now.max(1);
    }
}

/// Textures: hashed in turn and unchanged (times, bytes), found changed that
/// way, passed over by the longer turn; found changed after being stable.
static TEXTURES: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
static LATE: AtomicBool = AtomicBool::new(false);

/// Frames between the turns of a texture found unchanged `stable` times.
pub(crate) fn turn_every(stable: u32) -> u64 {
    if stable >= STABLE && acts(2) && !LATE.load(Relaxed) { 32 } else { 8 }
}

pub(crate) fn turn_passed() {
    TEXTURES[3].fetch_add(1, Relaxed);
}

pub(crate) fn turn_unchanged(stable: &mut u32, bytes: usize) {
    *stable = stable.saturating_add(1);
    TEXTURES[0].fetch_add(1, Relaxed);
    TEXTURES[1].fetch_add(bytes as u64, Relaxed);
}

pub(crate) fn turn_changed(stable: &mut u32) {
    TEXTURES[2].fetch_add(1, Relaxed);
    if std::mem::take(stable) >= STABLE {
        TEXTURES[4].fetch_add(1, Relaxed);
        if acts(2) && !LATE.swap(true, Relaxed) {
            tracing::warn!("Operative Engine: a texture that had been stable changed unseen by its guard; every texture is checked every eighth frame again");
        }
    }
}

/// The gatherer's: pages moved, left, MB copied, since the start.
static GATHERED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Told by the runtime's gathering.
pub fn gathered(moved: u64, left: u64, copied_mb: u64) {
    for (a, n) in GATHERED.iter().zip([moved, left, copied_mb]) {
        a.store(n, Relaxed);
    }
}

static FRAMES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn presented() {
    if on() {
        FRAMES.fetch_add(1, Relaxed);
        static STARTED: std::sync::Once = std::sync::Once::new();
        STARTED.call_once(|| {
            let _ = std::thread::Builder::new().name("victory-operative".into()).spawn(run);
        });
    }
}

// --- What it remembers ------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
struct Memory {
    len: u64,
    window: bool,
    place: u64,
    jobs: Vec<u64>,
    good: bool,
    tries: u32,
    gain_us: i64,
}

impl Memory {
    /// The same piece of the title's data: by place, or by size and readers.
    fn is(&self, len: u64, window: bool, place: u64, jobs: &HashSet<u64>) -> bool {
        if self.len != len || self.window != window {
            return false;
        }
        if place != 0 && self.place == place {
            return true;
        }
        let same = self.jobs.iter().filter(|j| jobs.contains(j)).count();
        same >= 2 && same * 2 >= self.jobs.len().max(jobs.len())
    }
    fn line(&self) -> String {
        let jobs: Vec<String> = self.jobs.iter().map(|j| format!("{j:x}")).collect();
        format!(
            "P\t{}\t{}\t{:x}\t{}\t{}\t{}\t{}\n",
            self.len,
            u8::from(self.window),
            self.place,
            u8::from(self.good),
            self.tries,
            self.gain_us,
            jobs.join(",")
        )
    }
    fn read(line: &str) -> Option<Memory> {
        let mut f = line.strip_prefix("P\t")?.split('\t');
        Some(Memory {
            len: f.next()?.parse().ok()?,
            window: f.next()? == "1",
            place: u64::from_str_radix(f.next()?, 16).ok()?,
            good: f.next()? == "1",
            tries: f.next()?.parse().ok()?,
            gain_us: f.next()?.parse().ok()?,
            jobs: f.next()?.split(',').filter_map(|j| u64::from_str_radix(j, 16).ok()).collect(),
        })
    }
}

fn path() -> Option<std::path::PathBuf> {
    Some(crate::heat::store_path()?.with_extension("operative2"))
}

/// Read once. Places that start on the card are read from here at a copy's
/// birth.
fn remembered() -> &'static Mutex<Vec<Memory>> {
    static ALL: OnceLock<Mutex<Vec<Memory>>> = OnceLock::new();
    ALL.get_or_init(|| {
        let text = path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let all: Vec<Memory> = text.lines().filter_map(Memory::read).collect();
        if on() {
            tracing::warn!(
                pieces = all.len(),
                good = all.iter().filter(|m| m.good).count(),
                "Operative Engine (VICTORY_OPERATIVE): what earlier runs learned"
            );
        }
        Mutex::new(all)
    })
}

fn save() {
    let Some(path) = path() else { return };
    let text: String = lock(remembered()).iter().map(Memory::line).collect();
    let tmp = path.with_extension("operative-tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

// --- Placement --------------------------------------------------------------

/// What is to be on the card (start, bytes).
static WANTED: RwLock<Option<HashSet<(u64, u64)>>> = RwLock::new(None);

fn want(ranges: &[(u64, u64)], yes: bool) {
    let mut w = WANTED.write().unwrap_or_else(|e| e.into_inner());
    let w = w.get_or_insert_default();
    for r in ranges {
        if yes {
            w.insert(*r);
        } else {
            w.remove(r);
        }
    }
}

fn wanted_bytes() -> u64 {
    WANTED.read().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, |w| w.iter().map(|r| r.1).sum())
}

/// A new copy of `[start, start + len)` is to be on the card.
pub(crate) fn wants(start: u64, len: u64, window: bool) -> bool {
    if !acts(1) || len < LEAST {
        return false;
    }
    if WANTED.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|w| w.contains(&(start, len))) {
        return true;
    }
    // Learned in an earlier run, known by its place.
    let place = crate::tags::keys(start, len)[0];
    if place == 0 || REFUSED.lock().unwrap_or_else(|e| e.into_inner()).contains(&(start, len)) {
        return false;
    }
    let good = lock(remembered()).iter().any(|m| m.good && m.place == place && m.len == len && m.window == window);
    if good && wanted_bytes() + len <= most() {
        STARTED.fetch_add(1, Relaxed);
        want(&[(start, len)], true);
        return true;
    }
    false
}

/// Being tried off the card, or found not worth it: not wanted by memory.
static REFUSED: Mutex<std::collections::BTreeSet<(u64, u64)>> = Mutex::new(std::collections::BTreeSet::new());
/// Copies that began on the card by memory, by place.
static STARTED: AtomicU64 = AtomicU64::new(0);

/// Puts copies on the card or takes them off; the next use makes them anew.
fn put(ranges: &[(u64, u64)], on_card: bool) {
    want(ranges, on_card);
    {
        let mut no = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
        for r in ranges {
            if on_card {
                no.remove(r);
            } else {
                no.insert(*r);
            }
        }
    }
    crate::shadow::heat_retire(ranges, !on_card);
}

struct Piece {
    start: u64,
    len: u64,
    window: bool,
    card: bool,
    place: u64,
    jobs: HashSet<u64>,
    heat: f32,
}

/// Copies worth a look: big enough, not shaders' to write, not rewritten.
fn pieces() -> Vec<Piece> {
    let live: Vec<Arc<Shadow>> = crate::heat::copies();
    // (What is gone is forgotten.)
    let alive: HashSet<u64> = live.iter().map(|s| s.id()).collect();
    if let Some(c) = lock(&CHANGED).as_mut() {
        c.retain(|id, _| alive.contains(id));
    }
    let readers = {
        let mut r = lock(&READERS);
        let r = r.get_or_insert_default();
        r.retain(|id, _| alive.contains(id));
        r.clone()
    };
    let mut out: Vec<Piece> = Vec::new();
    for s in &live {
        let (start, len, window, card, _wc, mapped, inplace) = s.usage_kind();
        if inplace || mapped || len < LEAST || s.written() {
            continue;
        }
        let Some((used, _, class)) = crate::heat::class_of(start, len) else { continue };
        if used < 0.3 || matches!(class, Class::WriteMostly | Class::CardWritten) {
            continue;
        }
        let asks = crate::heat::busy(start, len).map_or(0.0, |b| b.asks);
        out.push(Piece {
            start,
            len,
            window,
            card,
            place: crate::tags::keys(start, len)[0],
            jobs: readers.get(&s.id()).cloned().unwrap_or_default(),
            heat: used * (1.0 + asks),
        });
    }
    out
}

fn say_learned(p: &Piece, good: bool, gain_us: i64) {
    let mut all = lock(remembered());
    let mut jobs: Vec<u64> = p.jobs.iter().copied().collect();
    jobs.sort_unstable();
    match all.iter_mut().find(|m| m.is(p.len, p.window, p.place, &p.jobs)) {
        Some(m) => {
            m.tries = if good { 1 } else if m.good { 1 } else { m.tries + 1 };
            (m.good, m.gain_us, m.place, m.jobs) = (good, gain_us, p.place, jobs);
        }
        None => all.push(Memory { len: p.len, window: p.window, place: p.place, jobs, good, tries: 1, gain_us }),
    }
}

/// What a trial's four times (off, on, off, on; microseconds a frame) say.
#[derive(Debug, PartialEq)]
enum Verdict {
    Good(i64),
    Bad(i64),
    /// The scene changed more than the trial did.
    Unclear,
}

fn verdict(t: [f64; 4]) -> Verdict {
    let gain = (t[0] + t[2] - t[1] - t[3]) / 2.0;
    // Off and off again should agree: else it was the scene.
    let drift = (t[0] - t[2]).abs().max((t[1] - t[3]).abs());
    if drift > gain.max(0.02 * t[0]) {
        Verdict::Unclear
    } else if gain >= WORTH_US && t[1].max(t[3]) < t[0].min(t[2]) {
        Verdict::Good(gain as i64)
    } else {
        Verdict::Bad(gain as i64)
    }
}

struct Trial {
    pieces: Vec<Piece>,
    ranges: Vec<(u64, u64)>,
    times: Vec<f64>,
    /// How much of it lay on the card each time, MB.
    on_card: Vec<u64>,
    since: std::time::Instant,
    from: Option<(u64, u64)>,
}

fn clock() -> (u64, u64) {
    (crate::cardmeter::lists_us(), FRAMES.load(Relaxed))
}

fn us_a_frame(from: (u64, u64), to: (u64, u64)) -> Option<f64> {
    (to.1 > from.1 + 10).then(|| (to.0 - from.0) as f64 / (to.1 - from.1) as f64)
}

#[derive(Default)]
struct Told {
    trials: u64,
    good: u64,
    bad: u64,
    unclear: u64,
    kept: u64,
    by_readers: u64,
}

fn run() {
    let _ = remembered();
    let mut trial: Option<Trial> = None;
    let mut told = Told::default();
    let mut tried: HashSet<(u64, u64)> = HashSet::new();
    let mut unclear: HashMap<(u64, u64), u32> = HashMap::new();
    let mut verified = false;
    let mut world = 0u32;
    let mut last = clock();
    let mut lately: std::collections::VecDeque<f64> = Default::default();
    let mut said = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let now = clock();
        let us = us_a_frame(last, now);
        if us.is_some() {
            last = now;
        }
        if let Some(us) = us {
            world = if us >= WORLD_US { world + 1 } else { 0 };
            lately.push_back(us);
            if lately.len() > 8 {
                lately.pop_front();
            }
        }
        let (low, high) = lately.iter().fold((f64::MAX, 0f64), |(l, h), &u| (l.min(u), h.max(u)));
        let still = lately.len() == 8 && high - low <= STILL * low;
        if acts(1) && world >= 20 && (trial.is_some() || still) {
            step(&mut trial, &mut told, &mut tried, &mut unclear, &mut verified);
        } else if world < 20 && let Some(t) = trial.take() {
            // The world went (a menu, a loading): off again, judged another time.
            put(&t.ranges, false);
            told.unclear += 1;
        }
        if said.elapsed().as_secs() >= 10 {
            said = std::time::Instant::now();
            report(&told, &trial);
        }
    }
}

fn step(
    trial: &mut Option<Trial>,
    told: &mut Told,
    tried: &mut HashSet<(u64, u64)>,
    unclear: &mut HashMap<(u64, u64), u32>,
    verified: &mut bool,
) {
    if let Some(t) = trial.as_mut() {
        if t.since.elapsed() < SETTLE {
            return;
        }
        let from = *t.from.get_or_insert_with(clock);
        if t.since.elapsed() < SETTLE + SPAN {
            return;
        }
        let Some(us) = us_a_frame(from, clock()) else { return };
        t.times.push(us);
        t.on_card.push(pieces().iter().filter(|p| p.card && t.ranges.contains(&(p.start, p.len))).map(|p| p.len).sum::<u64>() >> 20);
        if t.times.len() < 4 {
            put(&t.ranges, t.times.len() % 2 == 1);
            t.since = std::time::Instant::now();
            t.from = None;
            return;
        }
        let t = trial.take().expect("just there");
        let v = verdict([t.times[0], t.times[1], t.times[2], t.times[3]]);
        told.trials += 1;
        tracing::warn!(
            pieces = t.ranges.len(),
            mb = t.ranges.iter().map(|r| r.1).sum::<u64>() >> 20,
            off_on_off_on_us = ?t.times.iter().map(|t| *t as u64).collect::<Vec<_>>(),
            mb_on_card_each_time = ?t.on_card,
            verdict = ?v,
            "Operative Engine: a trial of data on the card"
        );
        match v {
            Verdict::Good(g) => {
                told.good += 1;
                t.pieces.iter().for_each(|p| say_learned(p, true, g));
                tried.extend(&t.ranges);
            }
            Verdict::Bad(g) => {
                told.bad += 1;
                put(&t.ranges, false);
                t.pieces.iter().for_each(|p| say_learned(p, false, g));
                tried.extend(&t.ranges);
            }
            Verdict::Unclear => {
                told.unclear += 1;
                put(&t.ranges, false);
                for r in &t.ranges {
                    let n = unclear.entry(*r).or_insert(0);
                    *n += 1;
                    if *n >= 4 {
                        tried.insert(*r);
                    }
                }
            }
        }
        told.kept = wanted_bytes();
        save();
        return;
    }
    let all = pieces();
    // Learned good in an earlier run: on the card, known by place or readers.
    let memory = lock(remembered()).clone();
    let of = |p: &Piece| memory.iter().find(|m| m.is(p.len, p.window, p.place, &p.jobs));
    let mut by_memory: Vec<(u64, u64)> = Vec::new();
    let mut room = most().saturating_sub(wanted_bytes());
    for p in all.iter().filter(|p| !p.card && !tried.contains(&(p.start, p.len))) {
        if of(p).is_some_and(|m| m.good) && p.len <= room && !*verified {
            room -= p.len;
            by_memory.push((p.start, p.len));
        }
    }
    if !by_memory.is_empty() {
        told.by_readers += by_memory.len() as u64;
        put(&by_memory, true);
        return;
    }
    // What memory put there is tried once a run, as one batch.
    let is_wanted = |p: &Piece| WANTED.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|w| w.contains(&(p.start, p.len)));
    let batch: Vec<Piece> = if !*verified {
        *verified = true;
        all.into_iter().filter(|p| is_wanted(p) && !tried.contains(&(p.start, p.len))).collect()
    } else {
        let mut room = most().saturating_sub(wanted_bytes()).min(BATCH);
        let mut c: Vec<Piece> = all
            .into_iter()
            .filter(|p| !p.card && !tried.contains(&(p.start, p.len)) && !is_wanted(p))
            .filter(|p| of(p).is_none_or(|m| m.good || m.tries < TRIES))
            .collect();
        c.sort_by(|a, b| b.heat.total_cmp(&a.heat));
        c.into_iter()
            .filter(|p| {
                let fits = p.len <= room;
                if fits {
                    room -= p.len;
                }
                fits
            })
            .collect()
    };
    if batch.is_empty() {
        return;
    }
    let ranges: Vec<(u64, u64)> = batch.iter().map(|p| (p.start, p.len)).collect();
    // The first time is off the card.
    put(&ranges, false);
    *trial = Some(Trial { pieces: batch, ranges, times: Vec::new(), on_card: Vec::new(), since: std::time::Instant::now(), from: None });
}

fn report(told: &Told, trial: &Option<Trial>) {
    let n = |a: &[AtomicU64], i: usize| a[i].load(Relaxed);
    let frames = FRAMES.load(Relaxed).max(1) as f64;
    let share = |a: u64, b: u64| 100.0 * a as f64 / b.max(1) as f64;
    tracing::warn!(
        "Operative Engine ({}), since the start: placement: {} trials, {} good, {} not, {} unclear, {} MB kept on the card, {} pieces began there by place, \
         {} put there by their readers, one running: {}; predictor of copies' new bytes: {:.0}% of {:.0} a frame have some, foreseen {:.0}% of those, {:.0}% of what it foresees is right; \
         textures hashed in turn a frame: {:.1} unchanged ({:.2} MB), {:.2} changed, {:.1} passed over, {} late; gatherer: {} pages moved, {} left, {} MB copied; \
         card {:.1} ms a frame in the title's lists over all",
        if mode() == 2 { "acting" } else { "watching" },
        told.trials,
        told.good,
        told.bad,
        told.unclear,
        wanted_bytes() >> 20,
        STARTED.load(Relaxed),
        told.by_readers,
        trial.is_some(),
        share(n(&FORESEEN, 1), n(&FORESEEN, 0)),
        n(&FORESEEN, 0) as f64 / frames,
        share(n(&FORESEEN, 3), n(&FORESEEN, 1)),
        share(n(&FORESEEN, 3), n(&FORESEEN, 2)),
        n(&TEXTURES, 0) as f64 / frames,
        n(&TEXTURES, 1) as f64 / 1e6 / frames,
        n(&TEXTURES, 2) as f64 / frames,
        n(&TEXTURES, 3) as f64 / frames,
        n(&TEXTURES, 4),
        n(&GATHERED, 0),
        n(&GATHERED, 1),
        n(&GATHERED, 2),
        crate::cardmeter::lists_us() as f64 / 1e3 / frames
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_faster_both_times_is_good() {
        assert_eq!(verdict([60_000.0, 57_000.0, 61_000.0, 58_000.0]), Verdict::Good(3000));
        // Small and steady counts; as small as the scene's own changes does not.
        assert_eq!(verdict([61_300.0, 60_900.0, 61_400.0, 60_900.0]), Verdict::Good(450));
        // Faster on the whole, but not both times.
        assert_eq!(verdict([60_000.0, 60_100.0, 61_000.0, 59_900.0]), Verdict::Bad(500));
        assert_eq!(verdict([60_000.0, 59_800.0, 65_000.0, 60_500.0]), Verdict::Unclear);
        assert!(matches!(verdict([60_000.0, 59_800.0, 60_100.0, 59_900.0]), Verdict::Bad(_)));
        assert_eq!(verdict([60_000.0, 50_000.0, 40_000.0, 30_000.0]), Verdict::Unclear);
    }

    #[test]
    fn a_piece_is_known_again_by_place_or_by_its_readers() {
        let m = Memory { len: 4096, window: false, place: 7, jobs: vec![1, 2, 3], good: true, tries: 1, gain_us: 900 };
        assert_eq!(Memory::read(m.line().trim_end()), Some(m.clone()));
        let set = |j: &[u64]| j.iter().copied().collect::<HashSet<u64>>();
        assert!(m.is(4096, false, 7, &set(&[])));
        assert!(m.is(4096, false, 0, &set(&[1, 2])));
        assert!(!m.is(4096, false, 8, &set(&[1])));
        assert!(!m.is(8192, false, 7, &set(&[1, 2, 3])));
        assert!(!m.is(4096, false, 8, &set(&[1, 2, 10, 11, 12, 13])));
    }
}
