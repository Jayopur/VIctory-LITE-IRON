//! The Operative Engine's watcher of drawing (`VICTORY_OPERATIVE=watch|act`,
//! or `VICTORY_IMAGES=watch`): which passes draw what nobody reads, which are
//! asked the same as a frame before, and which images could share memory.
//! It changes nothing.
//!
//! An image's life runs from one clear of all of it to the next. Used as
//! anything but a target in between (the title's own barriers say so, and so
//! do our state changes), it counts as read. A pass is *unread* if the lives
//! of all its targets ended unread, its shaders store nothing, and no other
//! pass used its depth. *Loosely* unread: announced as read, but never bound
//! by a name; a shader that picks by a computed index may have read it, so
//! that is only an upper bound.
//!
//! "Asked the same" compares pipelines, the number of draws and the
//! constants, not vertices, textures or arguments in buffers: an upper bound.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use crate::resource::HostTexture;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::engine::on() || std::env::var("VICTORY_IMAGES").is_ok_and(|v| v == "watch"))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A host copy: its serial tells those apart that had one address.
type Img = (usize, u64);

fn img(t: &Arc<HostTexture>) -> Img {
    (Arc::as_ptr(t) as usize, t.serial)
}

/// A target, or a depth image.
fn drawn(t: &HostTexture) -> bool {
    t.flags() & 3 != 0
}

#[derive(Clone, Copy, Default)]
struct Meta {
    flags: u32,
    bytes: u64,
    width: u64,
    height: u32,
    format: u32,
    /// A clear without rectangles clears all of it.
    single: bool,
}

#[derive(Clone)]
struct Drawn {
    id: u64,
    colors: Vec<Img>,
    depth: Option<Img>,
    stores: bool,
    draws: u32,
    sig: u64,
    key: u64,
}

enum Ev {
    Pass(Drawn),
    Clear(Img),
    /// Used as anything but a target.
    Used(Img),
    /// Bound by name for a shader to read, or copied.
    Bound(Img),
    Unordered(Img),
    /// A shader that picks views by an index it computes: it may read any
    /// image that is readable then.
    Picks,
}

/// What a list recorded, in order.
#[derive(Default)]
pub(crate) struct Log {
    events: Vec<Ev>,
    /// The title's targets and depth of the pass being recorded.
    open: Option<(Vec<usize>, usize)>,
    span: Option<crate::cardmeter::Span>,
    /// Uses said since the last pass or clear.
    said: HashSet<(Img, u8)>,
}

impl Log {
    /// What was recorded goes (the list is reset).
    pub(crate) fn clear(&mut self) {
        *self = Log::default();
    }
    fn leave(&mut self, list: &windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList) {
        self.open = None;
        if let Some(span) = self.span.take() {
            crate::cardmeter::end(list, span);
        }
    }
    fn say(&mut self, i: Img, kind: u8) {
        if self.said.insert((i, kind)) {
            self.events.push(match kind {
                0 => Ev::Used(i),
                1 => Ev::Bound(i),
                _ => Ev::Unordered(i),
            });
        }
    }
    fn holds(&self, i: Img) -> bool {
        self.open.is_some()
            && self.events.iter().rev().find_map(|e| match e {
                Ev::Pass(p) => Some(p.colors.contains(&i) || p.depth == Some(i)),
                _ => None,
            }) == Some(true)
    }
}

fn mix(h: u64, v: u64) -> u64 {
    crate::moves::mixed(h, v)
}

static NEXT: AtomicU64 = AtomicU64::new(1);

fn meta(t: &HostTexture) -> Meta {
    // SAFETY: a plain query of a live texture.
    let d = unsafe { t.texture.GetDesc() };
    Meta {
        flags: t.flags(),
        bytes: t.bytes,
        width: d.Width,
        height: d.Height,
        format: d.Format.0 as u32,
        single: d.MipLevels == 1 && d.DepthOrArraySize == 1,
    }
}

fn known(t: &Arc<HostTexture>) -> Meta {
    *lock(&STATE).meta.entry(img(t)).or_insert_with(|| meta(t))
}

/// Every state a list moves image `t` to.
pub(crate) fn state(list: &crate::host::HostList, t: &Arc<HostTexture>, wanted: u32) {
    if !on() || !drawn(t) {
        return;
    }
    const TARGET: u32 = 0x4;
    const DEPTH: u32 = 0x10;
    if wanted == TARGET || wanted == DEPTH {
        return;
    }
    let i = img(t);
    let mut log = lock(&list.images);
    if log.holds(i) && wanted & 0x20 == 0 {
        log.leave(&list.list);
    }
    log.say(i, 0);
    if wanted & 0x8 != 0 {
        log.say(i, 2);
    }
    // Copied from or resolved: read for certain.
    if wanted & (0x800 | 0x2000) != 0 {
        log.say(i, 1);
    }
}

/// A shader names `resource` to read it.
pub(crate) fn bound(list: &crate::host::HostList, resource: crate::object::This) {
    if !on() {
        return;
    }
    if let Some(t) = crate::resource::host_copy(resource).filter(|t| drawn(t)) {
        lock(&list.images).say(img(&t), 1);
    }
}

pub(crate) fn cleared(list: &crate::host::HostList, resource: crate::object::This, whole: bool) {
    if !on() {
        return;
    }
    let Some(t) = crate::resource::host_copy(resource) else { return };
    let whole = whole && known(&t).single;
    let mut log = lock(&list.images);
    log.leave(&list.list);
    log.said.clear();
    if whole {
        log.events.push(Ev::Clear(img(&t)));
    }
}

/// A draw is about to be recorded into these.
pub(crate) fn draw(
    list: &crate::host::HostList,
    targets: &[usize],
    depth: usize,
    depth_written: bool,
    name: &str,
    stores: bool,
    sig: u64,
) {
    let mut log = lock(&list.images);
    if !log.open.as_ref().is_some_and(|(t, d)| *d == depth && t == targets) {
        log.leave(&list.list);
        drop(log);
        let copies: Vec<_> = targets.iter().filter_map(|&t| crate::resource::host_copy(t as crate::object::This)).collect();
        let deep = (depth != 0).then(|| crate::resource::host_copy(depth as crate::object::This)).flatten();
        let mut key = 0;
        for t in copies.iter().chain(&deep) {
            let m = known(t);
            for v in [m.width, u64::from(m.height), u64::from(m.format)] {
                key = mix(key, v);
            }
        }
        name.bytes().for_each(|b| key = mix(key, u64::from(b)));
        let id = NEXT.fetch_add(1, Relaxed);
        let mut l = lock(&list.images);
        l.open = Some((targets.to_vec(), depth));
        l.said.clear();
        l.span = Some(crate::cardmeter::begin_pass(&list.list, id));
        l.events.push(Ev::Pass(Drawn {
            id,
            colors: copies.iter().map(img).collect(),
            depth: deep.as_ref().map(img),
            stores: false,
            draws: 0,
            sig: 0,
            key,
        }));
        if let Some(d) = deep.as_ref().filter(|_| !depth_written) {
            l.say(img(d), 0);
            l.say(img(d), 1);
        }
        log = l;
    }
    if let Some(Ev::Pass(p)) = log.events.iter_mut().rev().find(|e| matches!(e, Ev::Pass(_))) {
        p.draws += 1;
        p.stores |= stores;
        p.sig = mix(p.sig, sig);
    }
}

/// A shader that picks views by an index is bound.
pub(crate) fn picks(list: &crate::host::HostList) {
    if !on() {
        return;
    }
    let mut log = lock(&list.images);
    if !matches!(log.events.last(), Some(Ev::Picks)) {
        log.events.push(Ev::Picks);
    }
}

/// The pass ends here (a dispatch, or the list closes).
pub(crate) fn leave(list: &crate::host::HostList) {
    if on() {
        lock(&list.images).leave(&list.list);
    }
}

#[derive(Default)]
struct Life {
    began: bool,
    used: bool,
    bound: bool,
    /// Passes that drew into it as a colour or as depth.
    passes: Vec<(u64, bool)>,
    frame: u64,
    first: u64,
    last: u64,
    /// As `last`, with the shaders that pick by index counted as readers.
    maybe: u64,
}

struct Pass {
    key: u64,
    stores: bool,
    same: bool,
    us: Option<u64>,
    /// Targets whose lives have not ended.
    left: usize,
    used: bool,
    bound: bool,
    told: bool,
    /// All its targets were cleared whole before it.
    followed: bool,
    images: Vec<Img>,
}

#[derive(Default, Clone, Copy)]
struct Fact {
    n: u64,
    us: u64,
    unread: u64,
    unread_us: u64,
    ended: u64,
}

#[derive(Default)]
struct State {
    meta: HashMap<Img, Meta>,
    lives: HashMap<Img, Life>,
    passes: HashMap<u64, Pass>,
    facts: HashMap<u64, Fact>,
    sigs: [HashSet<(u64, u64)>; 2],
    unordered: HashSet<Img>,
    seen: HashMap<Img, u64>,
    spans: Vec<(u64, u64, u64)>,
    spans_maybe: Vec<(u64, u64, u64)>,
    frame: u64,
    seq: u64,
    /// Since the last report: frames, passes, draws, µs of passes, µs whose
    /// outcome is known, µs unread, µs loosely unread, µs asked the same,
    /// µs of passes whose shaders store.
    /// µs followed (all targets cleared whole first), µs of passes into
    /// images nothing has used so far.
    n: [u64; 11],
    used: HashSet<Img>,
    room: [u64; 5],
    learned: usize,
}

static STATE: std::sync::LazyLock<Mutex<State>> = std::sync::LazyLock::new(Default::default);

impl State {
    fn settle(&mut self, id: u64) {
        let Some(p) = self.passes.get_mut(&id) else { return };
        if p.left != 0 || p.told {
            return;
        }
        let Some(us) = p.us else { return };
        p.told = true;
        self.n[4] += us;
        if p.followed {
            self.n[9] += us;
        }
        if !p.stores && !p.images.is_empty() && p.images.iter().all(|i| !self.used.contains(i)) {
            self.n[10] += us;
        }
        let f = self.facts.entry(p.key).or_default();
        f.ended += 1;
        if !p.stores {
            if !p.used {
                self.n[5] += us;
                f.unread += 1;
                f.unread_us += us;
            }
            if !p.bound {
                self.n[6] += us;
            }
        }
        self.passes.remove(&id);
    }
    /// An image's life is over: all of it is cleared.
    fn over(&mut self, i: Img) {
        let Some(life) = self.lives.remove(&i) else { return };
        // A depth image that several passes used was tested by them.
        let shared = life.passes.len() > 1 && life.passes.iter().any(|p| !p.1);
        if life.began && life.frame == self.frame_of(life.last) {
            let bytes = self.meta.get(&i).map_or(0, |m| m.bytes);
            self.spans.push((life.first, life.last, bytes));
        }
        if life.began && life.frame == self.frame_of(life.maybe) {
            let bytes = self.meta.get(&i).map_or(0, |m| m.bytes);
            self.spans_maybe.push((life.first, life.maybe, bytes));
        }
        for (id, _) in life.passes {
            if let Some(p) = self.passes.get_mut(&id) {
                p.left = p.left.saturating_sub(1);
                p.used |= life.used || shared;
                p.bound |= life.bound || shared;
            }
            self.settle(id);
        }
    }
    fn frame_of(&self, seq: u64) -> u64 {
        seq >> 32
    }
    fn run(&mut self, events: Vec<Ev>) {
        for e in events {
            self.seq += 1;
            let at = (self.frame << 32) | (self.seq & 0xffff_ffff);
            let frame = self.frame;
            let mut touch = |lives: &mut HashMap<Img, Life>, i: Img| {
                let l = lives.entry(i).or_default();
                l.last = at;
                l.maybe = at;
            };
            match e {
                Ev::Clear(i) => {
                    self.over(i);
                    self.lives.insert(i, Life { began: true, frame, first: at, last: at, maybe: at, ..Life::default() });
                }
                Ev::Used(i) => {
                    self.used.insert(i);
                    touch(&mut self.lives, i);
                    self.lives.get_mut(&i).expect("just there").used = true;
                }
                Ev::Bound(i) => {
                    touch(&mut self.lives, i);
                    let l = self.lives.get_mut(&i).expect("just there");
                    (l.used, l.bound) = (true, true);
                    self.used.insert(i);
                }
                Ev::Picks => {
                    for l in self.lives.values_mut().filter(|l| l.used) {
                        l.maybe = at;
                    }
                }
                Ev::Unordered(i) => {
                    self.unordered.insert(i);
                }
                Ev::Pass(d) => {
                    self.n[1] += 1;
                    self.n[2] += u64::from(d.draws);
                    let mut left = 0;
                    let (mut used, mut bound) = (false, false);
                    for (i, color) in d.colors.iter().map(|&i| (i, true)).chain(d.depth.map(|i| (i, false))) {
                        touch(&mut self.lives, i);
                        self.seen.insert(i, frame);
                        let l = self.lives.get_mut(&i).expect("just there");
                        if l.began {
                            left += 1;
                        } else {
                            // Not drawn from a clear of all: not followed.
                            (used, bound) = (true, true);
                        }
                        l.passes.push((d.id, color));
                    }
                    let sig = mix(d.sig, u64::from(d.draws));
                    let same = self.sigs[1].contains(&(d.key, sig));
                    self.sigs[0].insert((d.key, sig));
                    self.passes.insert(
                        d.id,
                        Pass {
                            key: d.key,
                            stores: d.stores,
                            same,
                            us: None,
                            left,
                            used,
                            bound,
                            told: false,
                            followed: left == d.colors.len() + usize::from(d.depth.is_some()),
                            images: d.colors.iter().copied().chain(d.depth).collect(),
                        },
                    );
                }
            }
        }
    }
    fn timed(&mut self, id: u64, us: u64) {
        let Some(p) = self.passes.get_mut(&id) else { return };
        p.us = Some(us);
        let f = self.facts.entry(p.key).or_default();
        f.n += 1;
        f.us += us;
        self.n[3] += us;
        if p.same && !p.stores {
            self.n[7] += us;
        }
        if p.stores {
            self.n[8] += us;
        }
        self.settle(id);
    }
    fn presented(&mut self) {
        self.frame += 1;
        self.n[0] += 1;
        let [now, before] = &mut self.sigs;
        std::mem::swap(now, before);
        self.sigs[0].clear();
        // Lives that ended this frame, and how much memory they need at once.
        for (spans, into) in [(&mut self.spans, 0), (&mut self.spans_maybe, 3)] {
            let mut steps: Vec<(u64, i64)> = Vec::new();
            for &(a, b, bytes) in spans.iter() {
                steps.push((a, bytes as i64));
                steps.push((b + 1, -(bytes as i64)));
            }
            steps.sort_unstable();
            let (mut held, mut most) = (0i64, 0i64);
            for (_, d) in steps {
                held += d;
                most = most.max(held);
            }
            self.room[into] += spans.iter().map(|s| s.2).sum::<u64>();
            self.room[into + 1] += most as u64;
            spans.clear();
        }
        self.room[2] += 1;
        // What never ended (its image is not cleared again) goes.
        let old = NEXT.load(Relaxed).saturating_sub(20_000);
        self.passes.retain(|&id, _| id >= old);
        for l in self.lives.values_mut() {
            l.passes.retain(|p| p.0 >= old);
        }
        if self.frame % 256 == 0 {
            let f = self.frame;
            let seen = &self.seen;
            let gone: HashSet<Img> = self.meta.keys().filter(|i| seen.get(i).is_none_or(|&s| s + 2000 < f)).copied().collect();
            self.meta.retain(|i, _| !gone.contains(i));
            self.lives.retain(|i, _| !gone.contains(i));
            self.seen.retain(|i, _| !gone.contains(i));
            self.used.retain(|i| !gone.contains(i));
            self.unordered.retain(|i| !gone.contains(i));
        }
    }
}

/// A list was sent, in this order.
pub(crate) fn submitted(list: &crate::host::HostList) {
    if !on() {
        return;
    }
    let events = std::mem::take(&mut lock(&list.images).events);
    if !events.is_empty() {
        lock(&STATE).run(events);
    }
}

pub(crate) fn timed(times: Vec<(u64, u64)>) {
    if times.is_empty() {
        return;
    }
    let mut s = lock(&STATE);
    for (id, us) in times {
        s.timed(id, us);
    }
}

fn path() -> Option<std::path::PathBuf> {
    crate::heat::store_path().map(|p| p.with_extension("images"))
}

fn text(facts: &HashMap<u64, Fact>) -> String {
    facts.iter().map(|(k, f)| format!("{k:x} {} {} {} {} {}\n", f.n, f.us, f.ended, f.unread, f.unread_us)).collect()
}

fn read(text: &str) -> HashMap<u64, Fact> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let key = u64::from_str_radix(w.next()?, 16).ok()?;
            let mut n = || w.next()?.parse().ok();
            Some((key, Fact { n: n()?, us: n()?, ended: n()?, unread: n()?, unread_us: n()? }))
        })
        .collect()
}

pub(crate) fn presented() {
    if !on() {
        return;
    }
    static SAID: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let mut s = lock(&STATE);
    s.presented();
    let mut said = lock(&SAID);
    match *said {
        None => {
            *said = Some(std::time::Instant::now());
            if let Some(t) = path().and_then(|p| std::fs::read_to_string(p).ok()) {
                s.facts = read(&t);
                s.learned = s.facts.len();
            }
            return;
        }
        Some(t) if t.elapsed().as_secs() < 10 => return,
        _ => *said = Some(std::time::Instant::now()),
    }
    let n = std::mem::take(&mut s.n);
    let room = std::mem::take(&mut s.room);
    let f = n[0].max(1) as f64;
    let ms = |us: u64| us as f64 / 1e3 / f;
    let frame = s.frame;
    let lately: Vec<Meta> = s.seen.iter().filter(|(_, at)| **at + 60 > frame).filter_map(|(i, _)| s.meta.get(i)).copied().collect();
    let unused: u64 = s
        .meta
        .iter()
        .filter(|(i, m)| m.flags & 4 != 0 && !s.unordered.contains(*i))
        .map(|(_, m)| m.bytes)
        .sum();
    tracing::warn!(
        "drawing watched, per frame: {:.1} passes, {:.0} draws, {:.1} ms on the card; settled {:.1} ms, of it followed from a clear of all targets {:.1} ms; into images nothing has used {:.2} ms; nobody reads {:.2} ms, \
         announced as read but never bound by name {:.2} ms (an upper bound); asked the same as a frame before {:.2} ms (an upper bound); \
         {:.2} ms in passes whose shaders store; images drawn lately {} ({} MB); lives inside one frame need {:.0} MB, {:.0} MB if they shared memory; with shaders that pick by index counted as readers {:.0} MB, {:.0} MB if shared; \
         made for shaders to write and not written so far: {} MB; {} kinds of pass known from earlier runs, {} now",
        n[1] as f64 / f,
        n[2] as f64 / f,
        ms(n[3]),
        ms(n[4]),
        ms(n[9]),
        ms(n[10]),
        ms(n[5]),
        ms(n[6]),
        ms(n[7]),
        ms(n[8]),
        lately.len(),
        lately.iter().map(|m| m.bytes).sum::<u64>() >> 20,
        room[0] as f64 / room[2].max(1) as f64 / 1048576.0,
        room[1] as f64 / room[2].max(1) as f64 / 1048576.0,
        room[3] as f64 / room[2].max(1) as f64 / 1048576.0,
        room[4] as f64 / room[2].max(1) as f64 / 1048576.0,
        unused >> 20,
        s.learned,
        s.facts.len()
    );
    static SAVES: AtomicU64 = AtomicU64::new(0);
    if SAVES.fetch_add(1, Relaxed) % 6 == 5
        && let Some(p) = path()
    {
        let t = text(&s.facts);
        drop(s);
        if let Err(e) = std::fs::write(p, t) {
            tracing::warn!("what was learned about drawing was not saved ({e})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Img = (1, 1);
    const B: Img = (2, 1);

    fn pass(id: u64, colors: &[Img], depth: Option<Img>) -> Ev {
        Ev::Pass(Drawn { id, colors: colors.to_vec(), depth, stores: false, draws: 1, sig: 5, key: 9 })
    }

    #[test]
    fn what_is_cleared_again_unread_was_drawn_for_nobody() {
        let mut s = State::default();
        s.run(vec![Ev::Clear(A), pass(1, &[A], None)]);
        s.timed(1, 700);
        assert_eq!(s.n[4], 0);
        s.run(vec![Ev::Clear(A)]);
        assert_eq!((s.n[4], s.n[5], s.n[6]), (700, 700, 700));
        // Announced as read: only loosely.
        s.run(vec![pass(2, &[A], None), Ev::Used(A), Ev::Clear(A)]);
        s.timed(2, 300);
        assert_eq!((s.n[5], s.n[6]), (700, 1000));
        // Read by name: not at all.
        s.run(vec![pass(3, &[A], None), Ev::Bound(A), Ev::Clear(A)]);
        s.timed(3, 50);
        assert_eq!((s.n[4], s.n[5], s.n[6]), (1050, 700, 1000));
    }

    #[test]
    fn depth_that_two_passes_share_is_used() {
        let mut s = State::default();
        s.run(vec![Ev::Clear(A), Ev::Clear(B), pass(1, &[], Some(B)), pass(2, &[A], Some(B)), Ev::Clear(A), Ev::Clear(B)]);
        s.timed(1, 10);
        s.timed(2, 20);
        assert_eq!((s.n[4], s.n[5]), (30, 0));
    }

    #[test]
    fn an_image_not_cleared_first_is_not_called_unread() {
        let mut s = State::default();
        s.run(vec![pass(1, &[A], None), Ev::Clear(A)]);
        s.timed(1, 10);
        assert_eq!(s.n[5], 0);
    }

    #[test]
    fn a_pass_asked_the_same_is_found_the_next_frame() {
        let mut s = State::default();
        s.run(vec![pass(1, &[A], None)]);
        s.presented();
        s.run(vec![pass(2, &[A], None)]);
        s.timed(1, 10);
        s.timed(2, 20);
        assert_eq!(s.n[7], 20);
    }

    #[test]
    fn facts_come_back() {
        let f = HashMap::from([(255, Fact { n: 1, us: 2, ended: 3, unread: 4, unread_us: 5 })]);
        let back = read(&text(&f));
        assert_eq!((back[&255].n, back[&255].unread_us), (1, 5));
    }
}
