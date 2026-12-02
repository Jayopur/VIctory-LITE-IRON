//! Render-target census (`VICTORY_RT_CENSUS=1`): every render target the
//! title binds, by host texture, with its format, size, the slot it is bound
//! at and how many targets are bound with it, logged every 10 s. Finds the
//! title's motion vectors for frame generation (`crate::framegen`): a
//! two-channel 16-bit target at the scene's size, written every frame.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_RT_CENSUS").is_some_and(|v| v == "1"))
}

/// By texture: (format, width, height, binds, slot mask, most targets bound with it).
static SEEN: Mutex<Option<HashMap<usize, (u32, u64, u32, u64, u32, usize)>>> = Mutex::new(None);
static LAST: AtomicU64 = AtomicU64::new(0);

/// `texture` is bound as render target `slot` of `count`.
pub(crate) fn note(texture: &ID3D12Resource, slot: usize, count: usize) {
    if !on() {
        return;
    }
    let key = texture.as_raw() as usize;
    {
        let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        let map = g.get_or_insert_with(HashMap::new);
        let e = map.entry(key).or_insert_with(|| {
            // SAFETY: a live resource.
            let d = unsafe { texture.GetDesc() };
            (d.Format.0 as u32, d.Width, d.Height, 0, 0, 0)
        });
        e.3 += 1;
        e.4 |= 1 << slot.min(7);
        e.5 = e.5.max(count);
    }
    let now = crate::host::now_ms();
    let last = LAST.load(Relaxed);
    if now < last + 10_000 || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let Some(map) = g.as_mut() else { return };
    let mut all: Vec<(usize, (u32, u64, u32, u64, u32, usize))> = map.iter().map(|(k, v)| (*k, *v)).collect();
    all.sort_by_key(|x| std::cmp::Reverse(x.1.3));
    // Two-channel formats first: R32G32 float 16; R16G16 typeless..sint 33-38; R16G16 float 34.
    let two = |f: u32| matches!(f, 16 | 33..=38);
    let mut text = String::new();
    for (k, (f, w, h, n, slots, with)) in all.iter().filter(|x| two(x.1.0)).take(12) {
        text.push_str(&format!("[{k:#x} fmt {f} {w}x{h} binds {n} slots {slots:#b} with {with}] "));
    }
    let mut others = String::new();
    for (k, (f, w, h, n, slots, with)) in all.iter().filter(|x| !two(x.1.0)).take(16) {
        others.push_str(&format!("[{k:#x} fmt {f} {w}x{h} binds {n} slots {slots:#b} with {with}] "));
    }
    tracing::warn!("render-target census (VICTORY_RT_CENSUS), two-channel targets by binds since the last line: {text}");
    tracing::warn!("render-target census, other targets: {others}");
    for v in map.values_mut() {
        v.3 = 0;
    }
}
