//! The usage census (`VICTORY_USAGE_CENSUS=1`): how each host copy of title
//! memory (`crate::shadow`) is actually used, to tell how much an
//! allocation-time router could save before building one.
//!
//! Every copy counts the asks of submissions that looked for something new
//! in it, the refreshes that copied bytes and those bytes, and the bytes
//! shaders were declared to write (`Shadow::usage`). Every 30 s a thread of
//! its own writes two files to `%LOCALAPPDATA%\VIctory\census` (or
//! `VICTORY_USAGE_CENSUS_DIR`), named by the run's start:
//! - `usage-<start>.csv`: one row per copy alive or let go;
//! - `usage-<start>-summary.txt`: the copies by class, with their bytes and
//!   the bytes refreshed per second:
//!   - **gpu-only**: asked, never refreshed with bytes, never written by
//!     shaders: could go up once and stop being watched;
//!   - **cpu-streamed**: refreshed with bytes, never written by shaders: the
//!     CPU writes, the card reads (a candidate for card memory the CPU maps);
//!   - **shared**: written by shaders (copied back): both sides need it;
//!   - **unused**: made, never asked.
//!
//! The counting is a few atomic adds a copy per submission; with the census
//! off nothing is registered and no file is written.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, Weak};

use crate::shadow::Shadow;

/// Whether the census is on.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_USAGE_CENSUS").is_some_and(|v| v != "0"))
}

/// One copy's numbers, as last seen.
#[derive(Clone, Copy, Default)]
struct Row {
    start: u64,
    len: u64,
    window: bool,
    card: bool,
    wc: bool,
    mapped: bool,
    inplace: bool,
    asks: u64,
    refreshes: u64,
    refreshed: u64,
    gpu_written: u64,
    born: u64,
    gone: bool,
}

struct Census {
    live: Vec<(u64, Weak<Shadow>)>,
    rows: BTreeMap<u64, Row>,
}

static CENSUS: Mutex<Census> = Mutex::new(Census { live: Vec::new(), rows: BTreeMap::new() });

fn census() -> std::sync::MutexGuard<'static, Census> {
    CENSUS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Registers a copy just made (with the census on), and hands it back.
pub(crate) fn registered(shadow: Arc<Shadow>) -> Arc<Shadow> {
    crate::heat::track(&shadow);
    crate::shadow::zeros::born(&shadow);
    if on() {
        start();
        census().live.push((shadow.id(), Arc::downgrade(&shadow)));
    }
    shadow
}

fn row_of(shadow: &Shadow) -> Row {
    let (start, len, window, card, wc, mapped, inplace) = shadow.usage_kind();
    let u = |i: usize| shadow.usage[i].load(Relaxed);
    Row {
        start,
        len,
        window,
        card,
        wc,
        mapped,
        inplace,
        asks: u(0),
        refreshes: u(1),
        refreshed: u(2),
        gpu_written: u(3),
        born: u(4),
        gone: false,
    }
}

fn class(r: &Row) -> &'static str {
    if r.gpu_written > 0 {
        "shared"
    } else if r.refreshed > 0 {
        "cpu-streamed"
    } else if r.asks > 0 {
        "gpu-only"
    } else {
        "unused"
    }
}

fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("usage census".into()).spawn(run);
    });
}

fn run() {
    let started = std::time::Instant::now();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let dir = std::env::var_os("VICTORY_USAGE_CENSUS_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("VIctory").join("census")))
        .unwrap_or_else(|| std::path::PathBuf::from("census"));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!(%e, "usage census: no folder");
        return;
    }
    let csv = dir.join(format!("usage-{stamp}.csv"));
    let summary = dir.join(format!("usage-{stamp}-summary.txt"));
    tracing::warn!(path = %csv.display(), "usage census (VICTORY_USAGE_CENSUS=1)");
    loop {
        std::thread::sleep(std::time::Duration::from_secs(30));
        let seconds = started.elapsed().as_secs_f64().max(1.0);
        // Take the live copies' numbers; those let go keep their last ones.
        let rows: Vec<(u64, Row)> = {
            let mut c = census();
            let mut live = std::mem::take(&mut c.live);
            live.retain(|(id, weak)| match weak.upgrade() {
                Some(shadow) => {
                    c.rows.insert(*id, row_of(&shadow));
                    true
                }
                None => {
                    if let Some(r) = c.rows.get_mut(id) {
                        r.gone = true;
                    }
                    false
                }
            });
            c.live = live;
            c.rows.iter().map(|(id, r)| (*id, *r)).collect()
        };
        let mut text = String::from(
            "id,class,start,bytes,window,card,write_combined,cpu_mapped,in_place,asks,refreshes,refreshed_bytes,gpu_written_bytes,born_moment,gone\n",
        );
        // class -> copies, bytes, refreshed bytes, asks
        let mut by_class: BTreeMap<&str, (u64, u64, u64, u64)> = BTreeMap::new();
        for (id, r) in &rows {
            let k = class(r);
            let _ = writeln!(
                text,
                "{id},{k},{:#x},{},{},{},{},{},{},{},{},{},{},{},{}",
                r.start,
                r.len,
                u8::from(r.window),
                u8::from(r.card),
                u8::from(r.wc),
                u8::from(r.mapped),
                u8::from(r.inplace),
                r.asks,
                r.refreshes,
                r.refreshed,
                r.gpu_written,
                r.born,
                u8::from(r.gone)
            );
            let e = by_class.entry(k).or_default();
            e.0 += 1;
            if !r.gone {
                e.1 += r.len;
            }
            e.2 += r.refreshed;
            e.3 += r.asks;
        }
        let _ = std::fs::write(&csv, text);
        let mb = |b: u64| b as f64 / (1u64 << 20) as f64;
        let all_refreshed: u64 = by_class.values().map(|v| v.2).sum::<u64>().max(1);
        let mut s = format!(
            "usage census after {seconds:.0} s: {} copies ({} alive)\nclass          copies   alive MB   refreshed MB/s   share of copying   asks/s\n",
            rows.len(),
            rows.iter().filter(|(_, r)| !r.gone).count()
        );
        for (k, (n, bytes, refreshed, asks)) in &by_class {
            let _ = writeln!(
                s,
                "{k:<14} {n:>6}   {:>8.0}   {:>14.1}   {:>15.0}%   {:>6.0}",
                mb(*bytes),
                mb(*refreshed) / seconds,
                100.0 * *refreshed as f64 / all_refreshed as f64,
                *asks as f64 / seconds
            );
        }
        let _ = writeln!(
            s,
            "\ngpu-only: could go up once and stop being watched. cpu-streamed: the CPU writes, the card reads (card memory the CPU maps).\nshared: shaders write them too (copied back). unused: made, never asked."
        );
        let _ = std::fs::write(&summary, s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_are_classed_by_how_they_were_used() {
        let r = |asks, refreshed, gpu_written| Row { asks, refreshed, gpu_written, ..Row::default() };
        assert_eq!(class(&r(0, 0, 0)), "unused");
        assert_eq!(class(&r(5, 0, 0)), "gpu-only");
        assert_eq!(class(&r(5, 4096, 0)), "cpu-streamed");
        assert_eq!(class(&r(5, 4096, 64)), "shared");
        assert_eq!(class(&r(0, 0, 64)), "shared");
    }
}
