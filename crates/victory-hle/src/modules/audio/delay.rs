//! `VICTORY_AUDIO_DELAY_MS=<ms>` or `auto` (off by default): the title's
//! sound is held back, so that it meets a picture that comes late when
//! frames take longer than the console's. The sound goes straight to the
//! host's WASAPI; its render clients' `GetBuffer` and `ReleaseBuffer` are
//! replaced, and what is written goes through a delay line.
//!
//! `auto`: three frames (the title's own pipeline: simulated, drawn, shown)
//! of what a frame takes over a console's 33 ms, at most 400 ms. An estimate:
//! it does not see a title whose own clock runs slow.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, IAudioClient, IAudioClient2, IAudioClient3, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
    eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::core::{GUID, Interface};

type This = *mut c_void;
type Hr = i32;

#[derive(Clone, Copy)]
struct Format {
    float: bool,
    channels: usize,
    rate: usize,
}

/// A render client's delay line, whole frames of `channels` samples.
struct Line {
    format: Format,
    buffer: usize,
    held: VecDeque<f32>,
    /// Where the next frame is read, in frames past the oldest held.
    at: f64,
    primed: bool,
}

impl Line {
    /// Holds `samples` back and puts what is due in their place.
    fn run(&mut self, samples: &mut [f32], target: usize) {
        let ch = self.format.channels;
        self.held.extend(samples.iter().copied());
        let frames = samples.len() / ch;
        for (n, out) in samples.chunks_exact_mut(ch).enumerate() {
            let have = self.held.len() / ch;
            // What comes later in this buffer is already held.
            let behind = have as f64 - self.at - (frames - n) as f64;
            if !self.primed && behind < target as f64 {
                out.fill(0.0);
                continue;
            }
            self.primed = true;
            // A changed delay is reached by playing up to 2% faster or slower.
            let step = 1.0 + ((behind - target as f64) / self.format.rate as f64).clamp(-0.02, 0.02);
            let (i, part) = (self.at as usize, self.at.fract() as f32);
            if i + 1 >= have {
                out.fill(0.0);
                continue;
            }
            for (c, o) in out.iter_mut().enumerate() {
                let (a, b) = (self.held[i * ch + c], self.held[(i + 1) * ch + c]);
                *o = a + (b - a) * part;
            }
            self.at += step;
            let spent = self.at as usize;
            if spent > 0 {
                self.held.drain(..spent * ch);
                self.at -= spent as f64;
            }
        }
    }
}

/// The methods replaced, by kind and the table's address (the interfaces
/// of one object may have a table each): up to four tables a kind.
static REAL: [[[AtomicUsize; 2]; 4]; 5] = [const { [const { [const { AtomicUsize::new(0) }; 2] }; 4] }; 5];

/// The method of `kind` replaced in `this`'s table.
fn real(kind: usize, this: This) -> usize {
    // SAFETY: a COM object's first word is its table.
    let table = unsafe { this.cast::<usize>().read() };
    let found = REAL[kind].iter().find(|r| r[0].load(Ordering::Acquire) == table);
    found.unwrap_or(&REAL[kind][0])[1].load(Ordering::Acquire)
}
const INITIALIZE: usize = 0;
const GET_SERVICE: usize = 1;
const GET_BUFFER: usize = 2;
const RELEASE_BUFFER: usize = 3;
const INITIALIZE_SHARED: usize = 4;

#[derive(Default)]
struct State {
    clients: HashMap<usize, Format>,
    lines: HashMap<usize, Line>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn format_of(f: *const WAVEFORMATEX) -> Option<Format> {
    if f.is_null() {
        return None;
    }
    // SAFETY: a WAVEFORMATEX, with the 22 further bytes of the extensible
    // form when its tag says so; packed, so read unaligned.
    let (tag, channels, rate, bits, sub) = unsafe {
        let w = f.read_unaligned();
        let sub = if w.wFormatTag == 0xfffe { f.cast::<u8>().add(24).cast::<u32>().read_unaligned() } else { 0 };
        (w.wFormatTag, w.nChannels, w.nSamplesPerSec, w.wBitsPerSample, sub)
    };
    let kind = if tag == 0xfffe { sub } else { u32::from(tag) };
    let float = match (kind, bits) {
        (3, 32) => true,
        (1, 16) => false,
        _ => {
            tracing::warn!(kind, bits, "sound delay: a sample format it does not know, not held back");
            return None;
        }
    };
    (channels > 0 && rate > 0).then_some(Format { float, channels: channels.into(), rate: rate as usize })
}

extern "system" fn initialize(this: This, mode: i32, flags: u32, length: i64, period: i64, f: *const WAVEFORMATEX, session: *const GUID) -> Hr {
    // SAFETY: the method replaced, called as the title called ours.
    let real: extern "system" fn(This, i32, u32, i64, i64, *const WAVEFORMATEX, *const GUID) -> Hr =
        unsafe { std::mem::transmute(real(INITIALIZE, this)) };
    let hr = real(this, mode, flags, length, period, f, session);
    tracing::warn!(mode, flags, hr, "sound delay: the title starts a sound stream");
    if hr >= 0 {
        let format = format_of(f);
        let mut s = state();
        match format {
            Some(format) => s.clients.insert(this as usize, format),
            None => s.clients.remove(&(this as usize)),
        };
    }
    hr
}

extern "system" fn initialize_shared(this: This, flags: u32, period: u32, f: *const WAVEFORMATEX, session: *const GUID) -> Hr {
    // SAFETY: as in `initialize`.
    let real: extern "system" fn(This, u32, u32, *const WAVEFORMATEX, *const GUID) -> Hr =
        unsafe { std::mem::transmute(real(INITIALIZE_SHARED, this)) };
    let hr = real(this, flags, period, f, session);
    tracing::warn!(flags, hr, "sound delay: the title starts a shared sound stream");
    if hr >= 0
        && let Some(format) = format_of(f)
    {
        state().clients.insert(this as usize, format);
    }
    hr
}

extern "system" fn get_service(this: This, iid: *const GUID, out: *mut This) -> Hr {
    // SAFETY: as in `initialize`.
    let real: extern "system" fn(This, *const GUID, *mut This) -> Hr =
        unsafe { std::mem::transmute(real(GET_SERVICE, this)) };
    let hr = real(this, iid, out);
    // SAFETY: the title's interface id and out pointer, valid on success.
    if hr >= 0 && !iid.is_null() && !out.is_null() && unsafe { *iid } == IAudioRenderClient::IID {
        let render = unsafe { *out } as usize;
        let mut s = state();
        if let Some(&format) = s.clients.get(&(this as usize)) {
            tracing::warn!(
                channels = format.channels,
                rate = format.rate,
                "the title's sound is held back to meet the picture (VICTORY_AUDIO_DELAY_MS)"
            );
            s.lines.insert(render, Line { format, buffer: 0, held: VecDeque::new(), at: 0.0, primed: false });
        }
    }
    hr
}

extern "system" fn get_buffer(this: This, frames: u32, out: *mut *mut u8) -> Hr {
    // SAFETY: as in `initialize`.
    let real: extern "system" fn(This, u32, *mut *mut u8) -> Hr =
        unsafe { std::mem::transmute(real(GET_BUFFER, this)) };
    let hr = real(this, frames, out);
    if hr >= 0
        && !out.is_null()
        && let Some(line) = state().lines.get_mut(&(this as usize))
    {
        // SAFETY: written by the call on success.
        line.buffer = unsafe { *out } as usize;
    }
    hr
}

extern "system" fn release_buffer(this: This, frames: u32, mut flags: u32) -> Hr {
    // SAFETY: as in `initialize`.
    let real: extern "system" fn(This, u32, u32) -> Hr = unsafe { std::mem::transmute(real(RELEASE_BUFFER, this)) };
    if frames > 0
        && let Some(line) = state().lines.get_mut(&(this as usize))
        && line.buffer != 0
    {
        let n = frames as usize * line.format.channels;
        let target = (delay_ms() * line.format.rate as f64 / 1e3) as usize;
        // AUDCLNT_BUFFERFLAGS_SILENT: the buffer's bytes mean nothing.
        let silent = flags & 2 != 0;
        // SAFETY: the buffer handed out by `get_buffer` for at least this
        // many frames, the title's until this call.
        unsafe {
            if line.format.float {
                let samples = std::slice::from_raw_parts_mut(line.buffer as *mut f32, n);
                if silent {
                    samples.fill(0.0);
                }
                line.run(samples, target);
            } else {
                let samples = std::slice::from_raw_parts_mut(line.buffer as *mut i16, n);
                let mut wide: Vec<f32> = samples.iter().map(|&s| if silent { 0.0 } else { f32::from(s) }).collect();
                line.run(&mut wide, target);
                for (s, w) in samples.iter_mut().zip(wide) {
                    *s = w as i16;
                }
            }
        }
        flags &= !2;
        line.buffer = 0;
    }
    real(this, frames, flags)
}

/// The delay asked for, or by the title's frames of the last seconds.
fn delay_ms() -> f64 {
    struct Pace {
        at: Instant,
        frame: u64,
        ms: f64,
    }
    static FIXED: OnceLock<Option<f64>> = OnceLock::new();
    static PACE: Mutex<Option<Pace>> = Mutex::new(None);
    let fixed = FIXED.get_or_init(|| std::env::var("VICTORY_AUDIO_DELAY_MS").ok()?.trim().parse().ok());
    if let Some(ms) = *fixed {
        return ms.clamp(0.0, 1000.0);
    }
    let frame = victory_gpu::frames_begun();
    let mut pace = PACE.lock().unwrap_or_else(|e| e.into_inner());
    let p = pace.get_or_insert_with(|| Pace { at: Instant::now(), frame, ms: 33.3 });
    let passed = p.at.elapsed().as_secs_f64() * 1e3;
    if passed >= 2000.0 {
        let each = (passed / (frame - p.frame).max(1) as f64).min(150.0);
        *p = Pace { at: Instant::now(), frame, ms: p.ms * 0.5 + each * 0.5 };
    }
    ((p.ms - 33.4).max(0.0) * 3.0).min(400.0)
}

/// Puts the hooks in, before the title runs.
pub fn install() {
    let Ok(asked) = std::env::var("VICTORY_AUDIO_DELAY_MS") else { return };
    let asked = asked.trim().to_owned();
    if asked.is_empty() || asked == "0" {
        return;
    }
    // A thread of its own: COM's mode for it is not the title's.
    let done = std::thread::spawn(|| unsafe { hook() }).join();
    match done {
        Ok(Ok(())) => tracing::warn!(asked, "sound delay: ready (VICTORY_AUDIO_DELAY_MS)"),
        Ok(Err(error)) => tracing::warn!(%error, "sound delay: no audio device to find the methods on"),
        Err(_) => tracing::warn!("sound delay: stopped while looking for the audio methods"),
    }
}

/// # Safety
/// The host's audio classes are in-process objects whose method tables
/// stay where they are.
unsafe fn hook() -> windows::core::Result<()> {
    // SAFETY: plain COM calls; each pointer is checked by the bindings.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = all.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let mix = client.GetMixFormat()?;
        let made = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, mix, None);
        CoTaskMemFree(Some(mix.cast()));
        made?;
        let render: IAudioRenderClient = client.GetService()?;
        // The render client first: a title's client is followed only once
        // all four are in.
        patch(render.as_raw(), 3, GET_BUFFER, get_buffer as *const () as usize);
        patch(render.as_raw(), 4, RELEASE_BUFFER, release_buffer as *const () as usize);
        if let Ok(three) = device.Activate::<IAudioClient3>(CLSCTX_ALL, None) {
            patch(three.as_raw(), 3, INITIALIZE, initialize as *const () as usize);
            patch(three.as_raw(), 14, GET_SERVICE, get_service as *const () as usize);
            patch(three.as_raw(), 20, INITIALIZE_SHARED, initialize_shared as *const () as usize);
        }
        if let Ok(two) = device.Activate::<IAudioClient2>(CLSCTX_ALL, None) {
            patch(two.as_raw(), 3, INITIALIZE, initialize as *const () as usize);
            patch(two.as_raw(), 14, GET_SERVICE, get_service as *const () as usize);
        }
        patch(client.as_raw(), 3, INITIALIZE, initialize as *const () as usize);
        patch(client.as_raw(), 14, GET_SERVICE, get_service as *const () as usize);
        Ok(())
    }
}

/// Puts `ours` in method `slot` of `object`'s table and keeps what was there.
///
/// # Safety
/// `object` is a COM object with more than `slot` methods.
unsafe fn patch(object: *mut c_void, slot: usize, keep: usize, ours: usize) {
    use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
    // SAFETY: the object's first word is its method table.
    unsafe {
        let table = *object.cast::<*mut usize>();
        let at = table.add(slot);
        if at.read() == ours {
            return;
        }
        let Some(free) = REAL[keep].iter().find(|r| r[0].load(Ordering::Acquire) == 0) else { return };
        free[1].store(at.read(), Ordering::Release);
        free[0].store(table as usize, Ordering::Release);
        let mut before = 0;
        if VirtualProtect(at.cast(), 8, PAGE_READWRITE, &mut before) != 0 {
            at.write(ours);
            VirtualProtect(at.cast(), 8, before, &mut before);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_comes_out_late_by_the_target() {
        let mut line =
            Line { format: Format { float: true, channels: 2, rate: 48_000 }, buffer: 0, held: VecDeque::new(), at: 0.0, primed: false };
        let mut out = Vec::new();
        for block in 0..20 {
            let mut b: Vec<f32> = (0..480).flat_map(|i| [(block * 480 + i + 1) as f32; 2]).collect();
            line.run(&mut b, 960);
            out.extend(b);
        }
        // 960 frames of silence, then the first frame, in both channels.
        assert!(out[..960 * 2].iter().all(|&s| s == 0.0));
        assert_eq!(&out[960 * 2..960 * 2 + 2], &[1.0, 1.0]);
        assert_eq!(&out[2000 * 2..2000 * 2 + 2], &[1041.0, 1041.0]);
    }

    #[test]
    fn a_shorter_target_is_reached_without_a_jump() {
        let mut line =
            Line { format: Format { float: true, channels: 1, rate: 48_000 }, buffer: 0, held: VecDeque::new(), at: 0.0, primed: false };
        let mut last = 0.0f32;
        for block in 0..4000 {
            let mut b: Vec<f32> = (0..480).map(|i| (block * 480 + i + 1) as f32).collect();
            line.run(&mut b, if block < 20 { 9600 } else { 960 });
            for s in b {
                assert!(s == 0.0 || s - last < 1.1, "{last} then {s}");
                last = s.max(last);
            }
        }
        // f32 steps at this size are small enough for the count.
        assert!((4000.0 * 480.0 - last - 960.0).abs() < 100.0, "{last}");
    }
}
