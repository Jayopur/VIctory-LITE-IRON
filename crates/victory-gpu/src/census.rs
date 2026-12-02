//! Where the submitting thread's refreshes copy from (`VICTORY_COPY_CENSUS=1`):
//! the bytes refreshed into host copies, by the region of title memory they
//! come from (each allocation of 128 MiB or more, by size; physical-page
//! views; the rest), logged every 10 s. Decides what a mirror of one region
//! (VIctory-SandBar's pool mirror) would take off this thread before it is
//! built.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// Allocations this big or bigger get a line of their own.
const BIG: usize = 128 << 20;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_COPY_CENSUS").is_some_and(|v| v == "1"))
}

/// (start, bytes, bytes refreshed from it, refreshes) of each big allocation.
static REGIONS: Mutex<Vec<(usize, usize, u64, u64)>> = Mutex::new(Vec::new());
/// Physical-page views, the rest: bytes, refreshes.
static VIEWS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static REST: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static SINCE: AtomicU64 = AtomicU64::new(0);
/// The 185 MiB reservation's parts: bytes and refreshes of each.
static SPLIT: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
static SAID_LIST: AtomicBool = AtomicBool::new(false);

/// The runtime gave the title `[at, at + len)`.
pub(crate) fn allocated(at: usize, len: usize) {
    if !on() || len < BIG {
        return;
    }
    let mut r = REGIONS.lock().unwrap_or_else(|e| e.into_inner());
    if !r.iter().any(|&(s, n, _, _)| s == at && n == len) {
        r.push((at, len, 0, 0));
        tracing::warn!(at = format_args!("{at:#x}"), mib = len >> 20, "copy census: a big allocation of the title's");
    }
}

/// `copied` bytes of a host copy refreshed from title memory at `from`.
pub(crate) fn refreshed(from: usize, copied: u64) {
    if !on() || copied == 0 {
        return;
    }
    {
        let mut r = REGIONS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(region) = r.iter_mut().find(|(s, n, _, _)| (*s..*s + *n).contains(&from)) {
            region.2 += copied;
            region.3 += 1;
            // The 185 MiB reservation by VIctory-SandBar's split of it: the
            // descriptor heap's 38 MiB, the write-combined 47 MiB a card pool
            // would take, the cached 100 MiB behind.
            if region.1 == 185 << 20 {
                let off = from - region.0;
                let part = if off < 38 << 20 { 0 } else if off < 85 << 20 { 1 } else { 2 };
                SPLIT[part * 2].fetch_add(copied, Relaxed);
                SPLIT[part * 2 + 1].fetch_add(1, Relaxed);
            }
            drop(r);
            line();
            return;
        }
    }
    if reserved_refreshed(from, copied) {
        line();
        return;
    }
    let views = crate::inplace::cover(from, 1) != crate::inplace::Cover::None;
    let c = if views { &VIEWS } else { &REST };
    c[0].fetch_add(copied, Relaxed);
    c[1].fetch_add(1, Relaxed);
    line();
}

fn line() {
    let now = crate::host::now_ms();
    let since = SINCE.load(Relaxed);
    if since == 0 {
        let _ = SINCE.compare_exchange(0, now, Relaxed, Relaxed);
        return;
    }
    if now < since + 10_000 || SINCE.compare_exchange(since, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let secs = (now - since) as f64 / 1000.0;
    let mb = |b: u64| b as f64 / 1e6 / secs;
    let mut text = String::new();
    {
        let mut r = REGIONS.lock().unwrap_or_else(|e| e.into_inner());
        r.sort_by_key(|x| std::cmp::Reverse(x.2));
        for region in r.iter_mut().filter(|x| x.2 > 0) {
            text.push_str(&format!("{} MiB at {:#x}: {:.1} MB/s in {:.0}/s; ", region.1 >> 20, region.0, mb(region.2), region.3 as f64 / secs));
            region.2 = 0;
            region.3 = 0;
        }
        if !SAID_LIST.swap(true, Relaxed) {
            let all: Vec<String> = r.iter().map(|x| format!("{} MiB", x.1 >> 20)).collect();
            tracing::warn!(regions = %all.join(", "), "copy census: the title's big allocations so far");
        }
    }
    let sp: Vec<u64> = SPLIT.iter().map(|x| x.swap(0, Relaxed)).collect();
    if sp.iter().any(|&x| x != 0) {
        text.push_str(&format!(
            "(185 MiB by part: heap 38 MiB {:.1} MB/s in {:.0}/s, write-combined 47 MiB {:.1} MB/s in {:.0}/s, cached 100 MiB {:.1} MB/s in {:.0}/s); ",
            mb(sp[0]),
            sp[1] as f64 / secs,
            mb(sp[2]),
            sp[3] as f64 / secs,
            mb(sp[4]),
            sp[5] as f64 / secs
        ));
    }
    text.push_str(&reserved_text(secs));
    let v = [VIEWS[0].swap(0, Relaxed), VIEWS[1].swap(0, Relaxed)];
    let o = [REST[0].swap(0, Relaxed), REST[1].swap(0, Relaxed)];
    tracing::warn!(
        "copy census (VICTORY_COPY_CENSUS), refreshes into host copies by where they read: {text}physical-page views: {:.1} MB/s in {:.0}/s; the rest: {:.1} MB/s in {:.0}/s",
        mb(v[0]),
        v[1] as f64 / secs,
        mb(o[0]),
        o[1] as f64 / secs
    );
}

/// Placeholder reservations of 128 MiB or more (their pages are
/// physical-page views): start, bytes, bytes refreshed, refreshes.
static RESERVED: Mutex<Vec<(usize, usize, u64, u64)>> = Mutex::new(Vec::new());

/// The runtime reserved `[at, at + len)` for physical pages.
pub fn title_memory_reserved(at: usize, len: usize) {
    if !on() || len < BIG {
        return;
    }
    RESERVED.lock().unwrap_or_else(|e| e.into_inner()).push((at, len, 0, 0));
    tracing::warn!(at = format_args!("{at:#x}"), mib = len >> 20, "copy census: a reservation for physical pages");
}

/// A refresh of view memory at `from`: counted by its reservation; false if
/// in none.
fn reserved_refreshed(from: usize, copied: u64) -> bool {
    let mut r = RESERVED.lock().unwrap_or_else(|e| e.into_inner());
    match r.iter_mut().find(|(s, n, _, _)| (*s..*s + *n).contains(&from)) {
        Some(x) => {
            x.2 += copied;
            x.3 += 1;
            true
        }
        None => false,
    }
}

/// The reservations' line part, reset.
fn reserved_text(secs: f64) -> String {
    let mut r = RESERVED.lock().unwrap_or_else(|e| e.into_inner());
    let mut text = String::new();
    for x in r.iter_mut().filter(|x| x.2 > 0) {
        text.push_str(&format!("views in the {} MiB reservation: {:.1} MB/s in {:.0}/s; ", x.1 >> 20, x.2 as f64 / 1e6 / secs, x.3 as f64 / secs));
        x.2 = 0;
        x.3 = 0;
    }
    text
}
