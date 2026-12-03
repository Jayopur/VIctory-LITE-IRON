//! The smart server's look at the commands (`VICTORY_SERVER=watch`): what
//! the submitting thread's 'lists' steps' are, how many of them changed
//! nothing, and how many lists ask for just what a list of the last frames
//! asked for (what could be kept ready). It acts on nothing.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum What {
    Copy,
    Fill,
    Placed,
    Work,
    Wrote,
    Texture,
    Plane,
    Refresh,
    LastFills,
    LastRefreshes,
    Ahead,
}

const NAMES: [&str; 11] = [
    "copies into title memory",
    "fills noted",
    "copies done on the card",
    "work of ours",
    "ranges shaders write",
    "textures",
    "movie planes",
    "refreshes noted",
    "the fills at the end",
    "the refreshes at the end",
    "refreshes ahead of writes",
];

static SPENT: [[AtomicU64; 2]; NAMES.len()] = [const { [const { AtomicU64::new(0) }; 2] }; NAMES.len()];
/// Of copies' refreshes that were looked into: copied something, nothing,
/// and the microseconds of each (all threads).
static REFRESHED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Lists, of them asking as one of the last frames did; steps, theirs.
static LISTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static KNOWN: Mutex<Option<HashMap<u64, u64>>> = Mutex::new(None);
static FRAMES: AtomicU64 = AtomicU64::new(0);

/// Adds what passed since `from` to `what`, and starts anew.
#[inline]
pub(crate) fn spent(what: What, from: &mut Option<Instant>) {
    if let Some(at) = from {
        let now = Instant::now();
        SPENT[what as usize][0].fetch_add((now - *at).as_nanos() as u64, Relaxed);
        SPENT[what as usize][1].fetch_add(1, Relaxed);
        *at = now;
    }
}

#[inline]
pub(crate) fn begin() -> Option<Instant> {
    super::on().then(Instant::now)
}

pub(crate) fn refreshed(copied: usize, us: u64) {
    if super::on() {
        let i = usize::from(copied == 0);
        REFRESHED[i].fetch_add(1, Relaxed);
        REFRESHED[2 + i].fetch_add(us, Relaxed);
    }
}

#[inline]
pub(crate) fn mix(h: &mut u64, word: usize) {
    *h = (*h ^ word as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29);
}

/// A list's steps, in order, hashed (kind, address, bytes; not the contents).
pub(crate) fn list(hash: u64, steps: u64) {
    if steps == 0 {
        return;
    }
    let frame = FRAMES.load(Relaxed);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let last = known.get_or_insert_default().insert(hash, frame);
    LISTS[0].fetch_add(1, Relaxed);
    LISTS[2].fetch_add(steps, Relaxed);
    if last.is_some_and(|f| f < frame && f + 3 >= frame) {
        LISTS[1].fetch_add(1, Relaxed);
        LISTS[3].fetch_add(steps, Relaxed);
    }
}

pub(crate) fn presented() {
    let frame = FRAMES.fetch_add(1, Relaxed);
    if frame % 64 == 0
        && let Some(k) = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
    {
        k.retain(|_, f| *f + 4 >= frame);
    }
}

/// Since the last one.
pub(super) fn report(frames: f64) {
    let frames = frames.max(1.0);
    let mut parts: Vec<(f64, String)> = (0..NAMES.len())
        .map(|i| {
            let ms = SPENT[i][0].swap(0, Relaxed) as f64 / 1e6 / frames;
            let n = SPENT[i][1].swap(0, Relaxed) as f64 / frames;
            (ms, format!("{} {ms:.2} ms ({n:.0})", NAMES[i]))
        })
        .collect();
    parts.sort_by(|a, b| b.0.total_cmp(&a.0));
    let text: Vec<String> = parts.into_iter().map(|p| p.1).collect();
    let r: Vec<f64> = REFRESHED.iter().map(|n| n.swap(0, Relaxed) as f64 / frames).collect();
    let l: Vec<f64> = LISTS.iter().map(|n| n.swap(0, Relaxed) as f64 / frames).collect();
    tracing::warn!(
        "smart server (watch only), the lists' steps per frame: {}; copies' refreshes looked into, all threads: {:.0} copied something \
         ({:.2} ms), {:.0} nothing ({:.2} ms); lists with steps {:.0}, {:.0} of them asking as in the last 3 frames; steps {:.0}, {:.0} theirs",
        text.join(", "),
        r[0],
        r[2] / 1e3,
        r[1],
        r[3] / 1e3,
        l[0],
        l[1],
        l[2],
        l[3]
    );
}
