//! A small copy of the right texture in place of a blank one
//! (`VICTORY_TINY`: 0 off; 1: where a slot would read as zeros or as the gray
//! stand-in; 2, the default: also where it would go on showing some other
//! texture). `VICTORY_TINY_MS`: the CPU time they may take of a frame (6).
//!
//! A texture a slot is written with is shown when its upload has run. Until
//! then the slot read as nothing or as gray for a frame or two, which shows as
//! flicker: lights that change colour for one frame, black patches. After
//! Darner (GPL-3.0-or-later, `descriptor/noneutral.rs`, "tiny copies"): the
//! texture's smallest level of at most 16 texels a side is detiled on the CPU
//! into a texture the CPU writes directly, whole before the slot is written,
//! so every list that reads the slot reads the right texture, only blurred.
//!
//! Ours beyond it: a frame has a limit of time for them, and the copies made
//! are read again only from the next frame on and by a quick digest, so a burst
//! of new textures (a cut, a fast drive) is not paid for in the frame it is
//! in; and where the slot showed a texture of the same kind (moved, or the
//! same with more levels), that one stays, as it is sharper than the copy.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::View;

/// `VICTORY_TINY`.
pub(crate) fn mode() -> u8 {
    #[cfg(feature = "diagnostics")]
    if let Some(on) = crate::ab::pick("VICTORY_TINY") {
        return if on { 2 } else { 0 };
    }
    static MODE: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| std::env::var("VICTORY_TINY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(2))
}

/// Shown, of them out of the cache, not possible, over the frame's time, ns.
static DID: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

pub(crate) fn line() {
    let [shown, cached, not, over, ns] = DID.each_ref().map(|n| n.swap(0, Relaxed));
    if shown + not + over > 0 {
        tracing::info!(
            "small stand-ins of the right texture (VICTORY_TINY): {shown} shown ({cached} made before), {not} not possible, \
             {over} past the frame's time; {:.1} ms",
            ns as f64 / 1e6
        );
    }
}

/// Nanoseconds a frame may spend.
fn limit() -> u64 {
    static MOST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| std::env::var("VICTORY_TINY_MS").ok().and_then(|v| v.trim().parse::<f64>().ok()).map_or(6_000_000, |ms| (ms * 1e6) as u64))
}

/// The frame time was last spent in, and how much of it.
static SPENT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn room_left() -> bool {
    let frame = crate::frame::current();
    if SPENT[0].swap(frame, Relaxed) != frame {
        SPENT[1].store(0, Relaxed);
    }
    SPENT[1].load(Relaxed) < limit()
}

/// The largest side of a copy, in texels.
const TEXELS: u32 = 16;
const MOST_SLICES: u32 = 64;
/// The most title memory read for one.
const MOST_READ: u64 = 1 << 20;

const TEXTURE2D: u32 = 4;
const TEXTURE2D_ARRAY: u32 = 5;
const TEXTURECUBE: u32 = 9;
const TEXTURECUBE_ARRAY: u32 = 10;

fn level_of(width: u32, height: u32, mips: u32) -> u32 {
    let last = mips.max(1) - 1;
    (0..=last).find(|&l| (width >> l).max(1) <= TEXELS && (height >> l).max(1) <= TEXELS).unwrap_or(last)
}

/// The first slice and the slices a view reads of a texture of `slices`.
fn slices_of(dimension: u32, first: u32, count: u32, slices: u32) -> Option<(u32, u32)> {
    let left = slices.checked_sub(first);
    let (first, count) = match dimension {
        TEXTURE2D => (0, 1),
        TEXTURE2D_ARRAY => (first, count.min(left?)),
        TEXTURECUBE => (0, 6),
        TEXTURECUBE_ARRAY => (first, count.saturating_mul(6).min(left?)),
        _ => return None,
    };
    let cubes = dimension != TEXTURECUBE_ARRAY || count % 6 == 0;
    (count > 0 && count <= MOST_SLICES && cubes && first + count <= slices).then_some((first, count))
}

/// The texture a view is of, and the view's words.
fn view_words(view: &View) -> Option<(crate::object::This, [u32; 10])> {
    match view {
        View::Shader(r, Some(words)) if *r != 0 => Some((*r as crate::object::This, *words)),
        View::Placed(false, resource, desc) if resource[0] != 1 => {
            let address = u64::from(desc[10]) | u64::from(desc[11]) << 32;
            Some((crate::resource::texture_at_made(address, resource)?, desc[..10].try_into().ok()?))
        }
        _ => None,
    }
}

/// Title memory and its description, the view's format and slices.
type Key = (u64, [u32; 4], u32, u32, u32);

struct Made {
    texture: ID3D12Resource,
    digest: u64,
    /// The frame its bytes were last looked at in.
    frame: u64,
}

#[derive(Default)]
struct Cache {
    made: HashMap<Key, Made>,
    order: VecDeque<Key>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
const CACHE_MOST: usize = 1024;

/// Shows at `at` a small copy of the texture `view` is of; what the slot then
/// holds. `None`: nothing was written.
pub(crate) fn show(view: &View, at: D3D12_CPU_DESCRIPTOR_HANDLE) -> Option<ID3D12Resource> {
    if mode() == 0 {
        return None;
    }
    if !room_left() {
        DID[3].fetch_add(1, Relaxed);
        return None;
    }
    let began = std::time::Instant::now();
    let made = make(view, at);
    let ns = began.elapsed().as_nanos() as u64;
    SPENT[1].fetch_add(ns, Relaxed);
    DID[4].fetch_add(ns, Relaxed);
    DID[if made.is_some() { 0 } else { 2 }].fetch_add(1, Relaxed);
    made
}

fn make(view: &View, at: D3D12_CPU_DESCRIPTOR_HANDLE) -> Option<ID3D12Resource> {
    use victory_formats::texture::Dimension;
    let (this, words) = view_words(view)?;
    let dimension = words[1];
    if !matches!(dimension, TEXTURE2D | TEXTURE2D_ARRAY | TEXTURECUBE | TEXTURECUBE_ARRAY) {
        return None;
    }
    if crate::resource::buffer_bytes(this).is_some() {
        return None;
    }
    let (layout, memory, _) = crate::resource::title_texture(this)?;
    if layout.desc.samples != 1 || layout.desc.dimension != Dimension::Tex2d || layout.thick || !layout.addressable() || layout.desc.swizzle.xor() {
        return None;
    }
    let format = crate::resource::pc_format(words[0]);
    let element = (u64::from(layout.desc.element_bytes), u64::from(layout.desc.block));
    if !format_ok(format) || crate::resource::element(format) != Some(element) {
        return None;
    }
    let level = level_of(layout.desc.width, layout.desc.height, layout.desc.mips);
    let m = *layout.mips.get(level as usize)?;
    if m.width * layout.desc.block > 4 * TEXELS || m.height * layout.desc.block > 4 * TEXELS {
        return None;
    }
    let (first, count) = slices_of(dimension, words[6], words[7], layout.slices)?;
    let key: Key = (memory as u64, [layout.desc.width, layout.desc.height, layout.desc.mips, layout.slices], format, first, count);
    let host = crate::host::host()?;
    let frame = crate::frame::current();
    let look = |digest: Option<u64>| {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let made = cache.as_mut()?.made.get_mut(&key)?;
        match digest {
            None if made.frame != frame => return None,
            Some(d) if made.digest != d => return None,
            _ => made.frame = frame,
        }
        DID[1].fetch_add(1, Relaxed);
        Some(made.texture.clone())
    };
    let finish = |texture: ID3D12Resource| view_of(&host.device, &texture, dimension, format, words[2], at).then_some(texture);
    if let Some(texture) = look(None) {
        return finish(texture);
    }
    let eb = layout.desc.element_bytes as usize;
    let row = m.width as usize * eb;
    let plane = row * m.height as usize;
    let whole = if layout.slices == 1 { layout.bytes_from(level) } else { layout.size };
    if whole > MOST_READ || crate::texture::mapped_bytes(memory as *const u8, whole as usize) < whole {
        return None;
    }
    let mut tiled = vec![0u8; whole as usize];
    if !crate::host::read_into(memory as *const u8, &mut tiled) {
        return None;
    }
    let mut linear = vec![0u8; plane * count as usize];
    for s in 0..count {
        let out = &mut linear[s as usize * plane..(s as usize + 1) * plane];
        layout.detile(&tiled, level, first + s, out, row, plane).ok()?;
    }
    // Not there yet: what the slot shows otherwise is no worse than black.
    if linear.iter().all(|&b| b == 0) {
        return None;
    }
    let digest = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        linear.hash(&mut h);
        h.finish()
    };
    if let Some(texture) = look(Some(digest)) {
        return finish(texture);
    }
    let texture = cpu_texture(&host.device, m.width * layout.desc.block, m.height * layout.desc.block, count, format, &linear, row, plane)?;
    let mut held = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = held.get_or_insert_with(Cache::default);
    if cache.made.insert(key, Made { texture: texture.clone(), digest, frame }).is_none() {
        cache.order.push_back(key);
        // (Slots that show one keep it alive.)
        while cache.order.len() > CACHE_MOST {
            if let Some(old) = cache.order.pop_front() {
                cache.made.remove(&old);
            }
        }
    }
    drop(held);
    finish(texture)
}

/// A format a copy can be made in: typed, no depth format and none of two
/// planes, no 96-bit one, none of the title's own.
fn format_ok(format: u32) -> bool {
    format != 0
        && format <= 99
        && crate::resource::element(format).is_some()
        && !crate::resource::DEPTH_FORMATS.iter().any(|&(typed, _)| typed == format)
        && !matches!(format, 5..=8 | 19..=22 | 44..=47 | 68 | 69)
}

/// `CheckFeatureSupport` of the format, once for each.
fn support(device: &ID3D12Device, format: u32) -> u32 {
    static KNOWN: [AtomicU64; 128] = [const { AtomicU64::new(u64::MAX) }; 128];
    let Some(slot) = KNOWN.get(format as usize) else { return 0 };
    let known = slot.load(Relaxed);
    if known != u64::MAX {
        return known as u32;
    }
    let mut data = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: DXGI_FORMAT(format as i32), ..Default::default() };
    // SAFETY: a plain query into a structure of its size.
    let asked = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, std::ptr::from_mut(&mut data).cast(), size_of::<D3D12_FEATURE_DATA_FORMAT_SUPPORT>() as u32)
    };
    let found = if asked.is_ok() { data.Support1.0 as u32 } else { 0 };
    slot.store(u64::from(found), Relaxed);
    found
}

/// Writes the view; false, and nothing written, where D3D12 would refuse it
/// (a refused view removes the device).
fn view_of(device: &ID3D12Device, texture: &ID3D12Resource, dimension: u32, format: u32, mapping: u32, at: D3D12_CPU_DESCRIPTOR_HANDLE) -> bool {
    const LOADS: u32 = 0x100;
    let wants = if matches!(dimension, TEXTURECUBE | TEXTURECUBE_ARRAY) { 0x80 } else { 0x20 } | LOADS;
    // SAFETY: a plain query.
    let desc = unsafe { texture.GetDesc() };
    let count = u32::from(desc.DepthOrArraySize);
    if support(device, format) & wants != wants
        || (wants & 0x80 != 0 && (desc.Width != u64::from(desc.Height) || count < 6 || count % 6 != 0))
    {
        return false;
    }
    let (view, anonymous) = match dimension {
        TEXTURE2D => (
            D3D12_SRV_DIMENSION_TEXTURE2D,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
        ),
        TEXTURE2D_ARRAY => (
            D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2DArray: D3D12_TEX2D_ARRAY_SRV { MipLevels: 1, ArraySize: count, ..Default::default() } },
        ),
        TEXTURECUBE => (
            D3D12_SRV_DIMENSION_TEXTURECUBE,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 { TextureCube: D3D12_TEXCUBE_SRV { MipLevels: 1, ..Default::default() } },
        ),
        _ => (
            D3D12_SRV_DIMENSION_TEXTURECUBEARRAY,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 { TextureCubeArray: D3D12_TEXCUBE_ARRAY_SRV { MipLevels: 1, NumCubes: count / 6, ..Default::default() } },
        ),
    };
    let mapping_ok = mapping >> 12 == 1 && (0..4).all(|c| (mapping >> (3 * c)) & 7 <= 5);
    let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT(format as i32),
        ViewDimension: view,
        Shader4ComponentMapping: if mapping_ok { mapping } else { D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING },
        Anonymous: anonymous,
    };
    // SAFETY: a slot of our heap, a live texture the view was checked against.
    unsafe { device.CreateShaderResourceView(texture, Some(&srv), at) };
    true
}

/// A one-level texture in memory the CPU writes, filled before it returns.
#[allow(clippy::too_many_arguments)]
fn cpu_texture(device: &ID3D12Device, width: u32, height: u32, count: u32, format: u32, linear: &[u8], row: usize, plane: usize) -> Option<ID3D12Resource> {
    let (_, block) = crate::resource::element(format)?;
    if support(device, format) & 0x20 == 0 || !width.is_multiple_of(block as u32) || !height.is_multiple_of(block as u32) {
        return None;
    }
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_CUSTOM,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE,
        MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(width.max(1)),
        Height: height.max(1),
        DepthOrArraySize: u16::try_from(count).ok()?,
        MipLevels: 1,
        Format: DXGI_FORMAT(format as i32),
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        ..Default::default()
    };
    let made = placed(device, &heap, &desc).or_else(|| {
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation.
        unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made).ok()? };
        made
    })?;
    let none = D3D12_RANGE { Begin: 0, End: 0 };
    for s in 0..count {
        let bytes = linear.get(s as usize * plane..(s as usize + 1) * plane)?;
        // SAFETY: the texture is ours alone until it is returned, and `bytes`
        // holds the subresource's rows.
        unsafe {
            made.Map(s, Some(&none), None).ok()?;
            let written = made.WriteToSubresource(s, None, bytes.as_ptr().cast(), row as u32, plane as u32);
            made.Unmap(s, None);
            written.ok()?;
        }
    }
    Some(made)
}

const HEAP_BYTES: u64 = 4 << 20;

/// The heap copies are placed in now, the bytes taken, and its device.
static HEAP: Mutex<Option<(ID3D12Heap, u64, usize)>> = Mutex::new(None);

/// Placed at 4 KiB in a heap the CPU writes (a committed texture takes 64 KiB
/// and long to make). Memory is never placed twice: a full heap is let go and
/// goes with the last texture in it.
fn placed(device: &ID3D12Device, heap: &D3D12_HEAP_PROPERTIES, desc: &D3D12_RESOURCE_DESC) -> Option<ID3D12Resource> {
    let small = u64::from(D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT);
    let desc = D3D12_RESOURCE_DESC { Alignment: small, ..*desc };
    // SAFETY: plain queries and creation.
    unsafe {
        let info = device.GetResourceAllocationInfo(0, &[desc]);
        if info.Alignment != small || info.SizeInBytes > 64 << 10 {
            return None;
        }
        let size = info.SizeInBytes.next_multiple_of(small);
        let on = device.as_raw() as usize;
        let mut held = HEAP.lock().unwrap_or_else(|e| e.into_inner());
        if held.as_ref().is_none_or(|&(_, used, of)| of != on || used + size > HEAP_BYTES) {
            let mut made: Option<ID3D12Heap> = None;
            let wanted = D3D12_HEAP_DESC {
                SizeInBytes: HEAP_BYTES,
                Properties: *heap,
                Alignment: 0,
                Flags: D3D12_HEAP_FLAG_DENY_BUFFERS | D3D12_HEAP_FLAG_DENY_RT_DS_TEXTURES,
            };
            device.CreateHeap(&wanted, &mut made).ok()?;
            *held = Some((made?, 0, on));
        }
        let (heap, used, _) = held.as_mut()?;
        let mut made: Option<ID3D12Resource> = None;
        device.CreatePlacedResource(&*heap, *used, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made).ok()?;
        *used += size;
        made
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_is_the_largest_that_is_small() {
        assert_eq!(level_of(2048, 1024, 12), 7);
        assert_eq!(level_of(16, 16, 5), 0);
        // Few levels: the last, whatever its size (too big is refused later).
        assert_eq!(level_of(2048, 2048, 1), 0);
        assert_eq!(level_of(1024, 4, 11), 6);
    }

    #[test]
    fn slices_stay_inside_the_texture() {
        assert_eq!(slices_of(TEXTURE2D, 3, 9, 4), Some((0, 1)));
        assert_eq!(slices_of(TEXTURE2D_ARRAY, 2, u32::MAX, 5), Some((2, 3)));
        assert_eq!(slices_of(TEXTURE2D_ARRAY, 6, 1, 5), None);
        assert_eq!(slices_of(TEXTURECUBE, 0, 0, 6), Some((0, 6)));
        assert_eq!(slices_of(TEXTURECUBE, 0, 0, 5), None);
        assert_eq!(slices_of(TEXTURECUBE_ARRAY, 0, 2, 12), Some((0, 12)));
        assert_eq!(slices_of(8, 0, 1, 1), None);
    }

    #[test]
    fn formats_that_remove_the_device_are_left_out() {
        for format in [0, 6, 19, 20, 40, 44, 45, 55, 69, 118] {
            assert!(!format_ok(format), "{format}");
        }
        assert!(format_ok(28) && format_ok(71) && format_ok(98));
    }
}
