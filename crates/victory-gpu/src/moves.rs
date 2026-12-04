//! The movement recorder (`VICTORY_MOVES=<file>`; off by default): what data
//! really moved and what work ran, frame by frame, for the replay
//! (`scripts/moves.mjs`) that says the most a predictor could save.
//!
//! Recorded from `VICTORY_MOVES_FROM` seconds (180) for `VICTORY_MOVES_FOR`
//! seconds (60), at most [`MOST`] bytes. Sixteen bytes a record, two words:
//! kind (8 bits), our own frame number (24), a 32-bit argument; then a value.
//! Records of other threads interleave: only the frame number orders them,
//! but one dispatch's records stay together. `<file>.names`: a pipeline's
//! hash and its name, a line each.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use victory_shader::ResourceType;

use crate::descriptor::View;

#[derive(Clone, Copy)]
#[repr(u8)]
pub(crate) enum Kind {
    /// A frame was presented (value: microseconds since the start).
    Frame = 1,
    /// First use of a 64 KiB page in a frame: read, rewritten by the CPU,
    /// declared to be written by the card (value: the page).
    Read = 2,
    CpuWrite = 3,
    CardWrite = 4,
    /// A file read or a landing told us it wrote (address; KiB).
    Told = 5,
    /// A copy brought up to date (address; bytes), the mirror sent (bytes).
    Copied = 6,
    Mirror = 7,
    /// The card was waited for (microseconds).
    Wait = 8,
    /// A dispatch: the pipeline's hash (argument: 1 indirect, 2 reads what
    /// nothing names), then its signature, inputs and outputs.
    Job = 9,
    Signature = 10,
    In = 11,
    Out = 12,
    /// A texture was made a target or a copy's destination.
    Dirty = 13,
    /// A page the heap pass made ready for shaders that pick by index.
    Possible = 14,
}

const PAGE: u64 = 64 << 10;
const MOST: u64 = 1 << 30;
const SHARDS: usize = 16;
/// A buffer's page among the resource numbers.
const BUFFER: u64 = 1 << 63;

static FRAME: AtomicU32 = AtomicU32::new(0);
static RECORDING: AtomicBool = AtomicBool::new(false);
static WAITING: [Mutex<Vec<[u64; 2]>>; SHARDS] = [const { Mutex::new(Vec::new()) }; SHARDS];
static WRITTEN: AtomicU64 = AtomicU64::new(0);
/// The last frame each (page, kind) was recorded in, by hash.
static SEEN: [AtomicU64; 1 << 16] = [const { AtomicU64::new(0) }; 1 << 16];

fn path() -> Option<&'static std::path::Path> {
    static PATH: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| std::env::var_os("VICTORY_MOVES").filter(|v| !v.is_empty()).map(Into::into)).as_deref()
}

#[inline]
pub(crate) fn on() -> bool {
    RECORDING.load(Relaxed)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn word(kind: Kind, arg: u32) -> u64 {
    (kind as u64) << 56 | u64::from(FRAME.load(Relaxed) & 0xff_ffff) << 32 | u64::from(arg)
}

fn shard() -> &'static Mutex<Vec<[u64; 2]>> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    thread_local!(static MINE: usize = NEXT.fetch_add(1, Relaxed) as usize % SHARDS);
    &WAITING[MINE.with(|m| *m)]
}

/// One record.
#[inline]
pub(crate) fn note(kind: Kind, arg: u32, value: u64) {
    if on() {
        lock(shard()).push([word(kind, arg), value]);
    }
}

/// The pages of `[at, at + len)`, each once a frame.
#[inline]
pub(crate) fn pages(kind: Kind, at: u64, len: u64) {
    if !on() || len == 0 {
        return;
    }
    let frame = u64::from(FRAME.load(Relaxed) & 0xff_ffff);
    // Whether it was not there already this frame.
    let first = |what: u64| {
        let key = (what << 4 | kind as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mark = key & !0xff_ffff | frame;
        SEEN[(key >> 48) as usize].swap(mark, Relaxed) != mark
    };
    // (The same range is bound thousands of times a frame.)
    if len > PAGE && !first(at ^ len.rotate_left(40) ^ 1 << 59) {
        return;
    }
    for page in at / PAGE..=(at + len - 1) / PAGE {
        if first(page) {
            note(kind, 0, page);
        }
    }
}

/// A frame was presented: counts it, and starts and ends the recording.
pub(crate) fn presented() {
    let Some(path) = path() else { return };
    FRAME.fetch_add(1, Relaxed);
    static STARTED: OnceLock<std::time::Instant> = OnceLock::new();
    let up = STARTED.get_or_init(std::time::Instant::now).elapsed();
    let seconds = |name: &str, usual: u64| std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(usual);
    static SPAN: OnceLock<(u64, u64)> = OnceLock::new();
    let &(from, long) = SPAN.get_or_init(|| (seconds("VICTORY_MOVES_FROM", 180), seconds("VICTORY_MOVES_FOR", 60)));
    let now = (from..from + long).contains(&up.as_secs()) && WRITTEN.load(Relaxed) < MOST;
    if now && !RECORDING.swap(true, Relaxed) {
        static BEGUN: OnceLock<()> = OnceLock::new();
        BEGUN.get_or_init(|| {
            tracing::warn!(file = %path.display(), "movement recorder (VICTORY_MOVES): recording");
            let _ = std::thread::Builder::new().name("victory-moves".into()).spawn(|| write(path));
        });
    } else if !now && RECORDING.swap(false, Relaxed) {
        tracing::warn!(mb = WRITTEN.load(Relaxed) >> 20, "movement recorder: done");
    }
    note(Kind::Frame, 0, up.as_micros() as u64);
}

/// The writing thread: what is waiting, five times a second, until the
/// recording has ended.
fn write(path: &std::path::Path) {
    use std::io::Write;
    let Ok(mut file) = std::fs::File::create(path) else {
        RECORDING.store(false, Relaxed);
        return;
    };
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let going = on();
        for shard in &WAITING {
            let taken = std::mem::take(&mut *lock(shard));
            let bytes: Vec<u8> = taken.iter().flatten().flat_map(|w| w.to_le_bytes()).collect();
            WRITTEN.fetch_add(bytes.len() as u64, Relaxed);
            if file.write_all(&bytes).is_err() {
                RECORDING.store(false, Relaxed);
                return;
            }
        }
        if !going {
            break;
        }
    }
}

fn mix(hash: &mut u64, word: u64) {
    let p = u128::from(*hash ^ word ^ 0x2d35_8dcc_aa6c_78a5) * u128::from(0x8bb8_4b93_962e_acc9u64);
    *hash = (p as u64 ^ (p >> 64) as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
}

pub(crate) fn mixed(hash: u64, word: u64) -> u64 {
    let mut h = hash;
    mix(&mut h, word);
    h
}

fn mix_words(hash: &mut u64, words: &[u32]) {
    words.iter().for_each(|&w| mix(hash, u64::from(w)));
}

/// Title memory's bytes (constants): as they are while the list is recorded.
pub(crate) fn mix_memory(hash: &mut u64, at: u64, len: usize) {
    let mut bytes = [0u8; 4096];
    let len = len.min(bytes.len());
    // SAFETY: title memory; a fault leaves through the copy's failing exit.
    let read = crate::safecopy::on() && unsafe { crate::safecopy::copy(bytes.as_mut_ptr(), at as *const u8, len) };
    if !read {
        mix(hash, at);
        return;
    }
    for w in bytes[..len].chunks(8) {
        let mut b = [0u8; 8];
        b[..w.len()].copy_from_slice(w);
        mix(hash, u64::from_le_bytes(b));
    }
}

/// The records of a dispatch, put together and noted at once.
pub(crate) struct Job {
    records: Vec<[u64; 2]>,
    hash: u64,
}

impl Job {
    /// `flags`: 1 indirect, 2 reads what nothing names.
    pub(crate) fn new(name: &str, flags: u32, words: &[u32]) -> Job {
        let mut id = 0;
        name.bytes().for_each(|b| mix(&mut id, u64::from(b)));
        named(id, name);
        let mut hash = id;
        mix_words(&mut hash, words);
        Job { records: vec![[word(Kind::Job, flags), id]], hash }
    }
    pub(crate) fn constants(&mut self, words: &[u32]) {
        mix_words(&mut self.hash, words);
    }
    /// Constants in title memory (only the first 256 bytes of a root
    /// view's, whose size nothing says).
    pub(crate) fn memory(&mut self, at: u64, len: usize) {
        mix_memory(&mut self.hash, at, len);
    }
    fn range(&mut self, kind: Kind, at: u64, len: u64) {
        if len != 0 {
            let first = at / PAGE;
            let count = (at + len - 1) / PAGE - first + 1;
            self.records.push([word(kind, count.min(u64::from(u32::MAX)) as u32), BUFFER | first]);
        }
    }
    /// A root view of a buffer.
    pub(crate) fn root(&mut self, at: u64, writes: bool) {
        mix(&mut self.hash, at);
        let left = crate::shadow::find(at, 1).map_or(256, |s| s.left(at));
        self.range(Kind::In, at, left);
        if writes {
            self.range(Kind::Out, at, left);
        }
    }
    /// A table's entry.
    pub(crate) fn view(&mut self, kind: ResourceType, view: &View) {
        let h = &mut self.hash;
        let mut described = |tag: u64, resource: usize, desc: &[u32]| {
            mix(h, tag);
            mix(h, resource as u64);
            mix_words(h, desc);
        };
        match view {
            View::Constant(at, len) => return self.memory(*at, *len as usize),
            View::Shader(r, d) => described(1, *r, d.as_ref().map_or(&[], |d| &d[..])),
            View::Unordered(r, c, d) => {
                described(2, *c, &[]);
                described(2, *r, d.as_ref().map_or(&[], |d| &d[..]));
            }
            View::Sampler(d) => return described(3, 0, d),
            View::ConsoleSampler(d) => return described(4, 0, d),
            View::Placed(w, a, b) => {
                described(5, usize::from(*w), a);
                described(5, 0, b);
            }
        }
        let writes = kind == ResourceType::Uav;
        if let Some((_, at, len)) = crate::descriptor::host::buffer_copy(view) {
            self.range(Kind::In, at, len);
            if writes {
                self.range(Kind::Out, at, len);
            }
            return;
        }
        let placed = crate::descriptor::host::placed_texture(view);
        let resource = match placed.as_ref().unwrap_or(view) {
            View::Shader(r, _) | View::Unordered(r, ..) => *r as u64,
            // Not known by a resource: never counted as unchanged.
            _ => 0,
        };
        self.records.push([word(Kind::In, 0), resource]);
        if writes {
            self.records.push([word(Kind::Out, 0), resource]);
        }
    }
    pub(crate) fn done(mut self) {
        self.records.insert(1, [word(Kind::Signature, 0), self.hash]);
        lock(shard()).extend(self.records);
    }
}

fn named(id: u64, name: &str) {
    static KNOWN: OnceLock<Mutex<std::collections::HashSet<u64>>> = OnceLock::new();
    // (Held to the end: a line at a time.)
    let mut known = lock(KNOWN.get_or_init(Default::default));
    if !known.insert(id) {
        return;
    }
    let Some(path) = path() else { return };
    use std::io::Write;
    let path = path.with_extension("names");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let line = format!("{id:x}\t{}\n", name.replace(['\n', '\t'], " "));
        let _ = file.write_all(line.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_follows_the_constants_and_not_where_they_lie() {
        let of = |bytes: &[u64; 4]| {
            let mut h = 1;
            mix_memory(&mut h, bytes.as_ptr() as u64, 32);
            h
        };
        let (a, b, c) = (Box::new([1, 2, 3, 4]), Box::new([1, 2, 3, 4]), Box::new([1, 2, 3, 5]));
        assert_eq!(of(&a), of(&b));
        assert_ne!(of(&a), of(&c));
    }

    #[test]
    fn nothing_is_noted_while_not_recording() {
        pages(Kind::Read, 1 << 20, 1 << 20);
        note(Kind::Wait, 0, 1);
        assert!(WAITING.iter().all(|w| lock(w).is_empty()));
    }
}
