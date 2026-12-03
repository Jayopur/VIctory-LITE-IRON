//! The tag file (`VICTORY_TAGS=1`) and the router (`VICTORY_ROUTER=1`, the
//! tags come on with it); both off by default, both turn the heat map on.
//!
//! The heat map ([`crate::heat`]) knows what a piece of title memory is only
//! after it was used for a while; where a copy goes is decided before. So what
//! each copy turned out to be is kept in a file, and the next run's copy of
//! the same piece is told it when it is made.
//!
//! "The same piece" is found by two keys:
//! - **place:** the size of the title's allocation it lies in and which of
//!   that size it is, the offset in it, and the bytes. Addresses differ from
//!   run to run, the title's order of big allocations need not.
//! - **size:** bytes alone, buffer or window. Weaker, for what moves about.
//!
//! The listener (tags alone) changes nothing: every copy is told its class by
//! the file, and once it lived [`SETTLED_MS`] that is compared with what the
//! heat map says. The line says how often a key was known and right, so
//! whether the router may be trusted is measured before it steers.
//!
//! The router answers placement ([`routed`]) for memory this session has not
//! seen yet, only from a key seen [`TRUST`] times with the same class
//! [`SURE`] of the time. A hint: the heat map overrules it once it knows.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::heat::Class;
use crate::shadow::Shadow;

/// Allocations this big or bigger are places.
const REGION: usize = 16 << 20;
/// A copy is judged once it is this old.
const SETTLED_MS: u64 = 20_000;
/// A key answers once it was judged this often, and agreed with itself this much.
const TRUST: u32 = 2;
const SURE: f32 = 0.75;
/// Copies smaller than this are not worth a tag.
const SMALL: u64 = 64 << 10;

const CLASSES: usize = 5;
const MAGIC: u64 = 0x3130_5347_4154_4356; // "VCTAGS01"

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| routing() || crate::engine::on() || std::env::var_os("VICTORY_TAGS").is_some_and(|v| v == "1"))
}

pub(crate) fn routing() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_ROUTER").is_some_and(|v| v == "1"))
}

/// The title's big allocations: start, bytes, which of that size.
static REGIONS: Mutex<Vec<(usize, usize, u32)>> = Mutex::new(Vec::new());

/// The runtime gave the title `[at, at + len)` (or reserved it).
pub(crate) fn allocated(at: usize, len: usize) {
    if len < REGION || !on() {
        return;
    }
    let mut r = REGIONS.lock().unwrap_or_else(|e| e.into_inner());
    // A commit inside a known one is part of it.
    if r.iter().any(|&(s, n, _)| s <= at && at + len <= s + n) {
        return;
    }
    let nth = r.iter().filter(|x| x.1 == len).count() as u32;
    r.push((at, len, nth));
}

fn mix(words: &[u64]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for w in words {
        h = (h ^ w).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^= h >> 29;
    }
    h.max(1)
}

/// The keys of a copy of `[start, start + len)`: by place (0: in no big
/// allocation), by size.
pub(crate) fn keys(start: u64, len: u64) -> [u64; 2] {
    let r = REGIONS.lock().unwrap_or_else(|e| e.into_inner());
    let place = r
        .iter()
        .find(|&&(s, n, _)| (s as u64..(s + n) as u64).contains(&start))
        .map_or(0, |&(s, n, nth)| mix(&[1, n as u64, u64::from(nth), start - s as u64, len]));
    [place, mix(&[2, len])]
}

/// How often each key was judged each class.
type Book = HashMap<u64, [u32; CLASSES]>;

struct State {
    book: Book,
    /// Copies not judged yet: copy, made at, what the file said by each key.
    waiting: Vec<(Weak<Shadow>, u64, [Option<Class>; 2])>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// By key: judged and known to the file, of those right, and their bytes;
/// judged in all and their bytes.
static SCORE: [[AtomicU64; 4]; 2] = [const { [const { AtomicU64::new(0) }; 4] }; 2];
static JUDGED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Placements the router answered, not known to it.
static ROUTED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn path() -> Option<std::path::PathBuf> {
    Some(crate::heat::store_path()?.with_extension("tags"))
}

fn class_at(i: usize) -> Class {
    [Class::WriteMostly, Class::ReadMostly, Class::Mixed, Class::Cold, Class::CardWritten][i]
}

/// What a key's counts say, if they are enough and agree.
fn says(counts: &[u32; CLASSES]) -> Option<Class> {
    let all: u32 = counts.iter().sum();
    let (i, most) = counts.iter().enumerate().max_by_key(|x| *x.1)?;
    (all >= TRUST && *most as f32 >= SURE * all as f32).then(|| class_at(i))
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(|| {
        let book = path().and_then(|p| std::fs::read(p).ok()).map(|d| read(&d)).unwrap_or_default();
        tracing::warn!(keys = book.len(), routing = routing(), "tags (VICTORY_TAGS / VICTORY_ROUTER): what earlier runs learned of title memory");
        State { book, waiting: Vec::new() }
    }))
}

fn read(data: &[u8]) -> Book {
    let word = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap_or_default());
    if data.len() < 8 || word(&data[..8]) != MAGIC {
        return Book::new();
    }
    data[8..]
        .chunks_exact(8 + CLASSES * 4)
        .map(|rec| {
            let mut counts = [0u32; CLASSES];
            for (i, c) in rec[8..].chunks_exact(4).enumerate() {
                counts[i] = u32::from_le_bytes(c.try_into().unwrap_or_default());
            }
            (word(&rec[..8]), counts)
        })
        .collect()
}

fn write(book: &Book) -> Vec<u8> {
    let mut out = MAGIC.to_le_bytes().to_vec();
    for (key, counts) in book {
        out.extend_from_slice(&key.to_le_bytes());
        for c in counts {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    out
}

/// A copy was made.
pub(crate) fn born(shadow: &Arc<Shadow>) {
    let (start, len, ..) = shadow.usage_kind();
    if !on() || len < SMALL {
        return;
    }
    let k = keys(start, len);
    with(|s| {
        let told = k.map(|key| s.book.get(&key).and_then(says));
        s.waiting.push((Arc::downgrade(shadow), crate::host::now_ms(), told));
    });
}

/// The class the file gives a copy to be made: by place, else by size.
pub(crate) fn routed(start: u64, len: u64) -> Option<Class> {
    if !routing() || len < SMALL {
        return None;
    }
    let k = keys(start, len);
    let class = with(|s| k.iter().find_map(|key| s.book.get(key).and_then(says)));
    ROUTED[usize::from(class.is_none())].fetch_add(1, Relaxed);
    class
}

/// Every 10 s (the heat map's line): copies old enough are judged, on a
/// thread of its own (their pages are looked at one by one).
pub(crate) fn pass() {
    if !on() {
        return;
    }
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if BUSY.swap(true, Relaxed) {
        return;
    }
    let spawned = std::thread::Builder::new().name("victory-tags".into()).spawn(|| {
        judge();
        static SAVED: AtomicU64 = AtomicU64::new(0);
        let now = crate::host::now_ms();
        if now >= SAVED.load(Relaxed) + 60_000 {
            SAVED.store(now, Relaxed);
            save();
        }
        line();
        BUSY.store(false, Relaxed);
    });
    if spawned.is_err() {
        BUSY.store(false, Relaxed);
    }
}

fn judge() {
    let now = crate::host::now_ms();
    let due: Vec<(Arc<Shadow>, [Option<Class>; 2])> = with(|s| {
        let mut due = Vec::new();
        s.waiting.retain(|(w, at, told)| {
            // (Young ones are not held: the last holder of a copy drops it, and
            // that must not happen under this lock.)
            if w.strong_count() == 0 {
                return false;
            }
            if now < at + SETTLED_MS {
                return true;
            }
            due.extend(w.upgrade().map(|shadow| (shadow, *told)));
            false
        });
        due
    });
    for (shadow, told) in due {
        let (start, len, ..) = shadow.usage_kind();
        // Never used since: cold.
        let class = crate::heat::class_of(start, len).map_or(Class::Cold, |k| k.2);
        let k = keys(start, len);
        with(|s| {
            for key in k.into_iter().filter(|&key| key != 0) {
                let counts = s.book.entry(key).or_default();
                counts[class as usize] += 1;
                // Old runs fade: the title's data changes with its version.
                if counts.iter().sum::<u32>() > 64 {
                    counts.iter_mut().for_each(|c| *c /= 2);
                }
            }
        });
        JUDGED[0].fetch_add(1, Relaxed);
        JUDGED[1].fetch_add(len, Relaxed);
        for (score, told) in SCORE.iter().zip(told) {
            let Some(told) = told else { continue };
            score[0].fetch_add(1, Relaxed);
            score[1].fetch_add(len, Relaxed);
            if told == class {
                score[2].fetch_add(1, Relaxed);
                score[3].fetch_add(len, Relaxed);
            }
        }
    }
}

/// Writes the file (also at the end of a run, `crate::heat::save_at_exit`).
pub(crate) fn save() {
    if !on() {
        return;
    }
    let Some(path) = path() else { return };
    let out = with(|s| write(&s.book));
    let tmp = path.with_extension("tags.tmp");
    if std::fs::write(&tmp, &out).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn line() {
    let n = |a: &AtomicU64| a.load(Relaxed);
    let keys = with(|s| s.book.len());
    tracing::warn!(
        keys,
        judged = n(&JUDGED[0]),
        judged_mb = n(&JUDGED[1]) >> 20,
        place_known = n(&SCORE[0][0]),
        place_known_mb = n(&SCORE[0][1]) >> 20,
        place_right = n(&SCORE[0][2]),
        place_right_mb = n(&SCORE[0][3]) >> 20,
        size_known = n(&SCORE[1][0]),
        size_known_mb = n(&SCORE[1][1]) >> 20,
        size_right = n(&SCORE[1][2]),
        size_right_mb = n(&SCORE[1][3]) >> 20,
        routed = n(&ROUTED[0]),
        not_known_to_router = n(&ROUTED[1]),
        "tags: copies judged, and how often the file had told their class rightly"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_answers_only_when_seen_enough_and_sure() {
        assert_eq!(says(&[0, 1, 0, 0, 0]), None);
        assert_eq!(says(&[0, 2, 0, 0, 0]), Some(Class::ReadMostly));
        assert_eq!(says(&[0, 2, 0, 2, 0]), None);
        assert_eq!(says(&[0, 0, 0, 0, 9]), Some(Class::CardWritten));
    }

    #[test]
    fn classes_keep_their_numbers() {
        for i in 0..CLASSES {
            assert_eq!(class_at(i) as usize, i);
        }
    }

    #[test]
    fn the_file_comes_back_as_written() {
        let mut book = Book::new();
        book.insert(7, [1, 2, 3, 4, 5]);
        book.insert(9, [0, 0, 8, 0, 0]);
        assert_eq!(read(&write(&book)), book);
        assert!(read(b"not a tag file at all").is_empty());
    }
}
