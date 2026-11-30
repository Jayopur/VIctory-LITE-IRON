//! `VICTORY_MEM_REPORT=1`: where the process's memory goes, written to a
//! file every `VICTORY_MEM_REPORT_SECS` seconds (15 by default) while the
//! title runs.
//!
//! Two files in `VICTORY_MEM_REPORT_DIR` (else `%LOCALAPPDATA%\VIctory\memory`),
//! named by the run's start time in seconds since 1970:
//! - `memory-<start>.csv`: one row per sample, sizes in MiB. The process
//!   (private commit, working set), the system (commit and its limit, free
//!   RAM), the title's memory (its reservations' committed pages, the views
//!   of its physical pages, its physical-page sections), ours (committed
//!   private memory outside the title's reservations, mapped memory, DLL
//!   images) and the GPU side's own counters
//!   (`victory_gpu::resource::memory_counters`).
//! - `memory-<start>-regions.txt`: per sample, our largest allocations of
//!   committed private memory (allocation base, committed MiB, regions), to
//!   find what makes them.
//!
//! The address-space walk takes the process's address-space lock as a
//! reader once per region: tens of milliseconds to a few hundred with the
//! title's many views, on a thread of its own. Off unless asked for.

use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_IMAGE, MEM_MAPPED, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, VirtualQuery,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetPerformanceInfo, K32GetProcessMemoryInfo, PERFORMANCE_INFORMATION,
    PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::modules::xmem;

const MIB: f64 = (1u64 << 20) as f64;

/// Our largest allocations listed per sample.
const TOP: usize = 20;

/// Starts the report's thread if `VICTORY_MEM_REPORT=1`; once.
pub fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    if std::env::var_os("VICTORY_MEM_REPORT").is_none_or(|v| v == "0") {
        return;
    }
    STARTED.call_once(|| {
        let every = std::env::var("VICTORY_MEM_REPORT_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&s| s > 0)
            .unwrap_or(15);
        let dir = std::env::var_os("VICTORY_MEM_REPORT_DIR")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("VIctory").join("memory")))
            .unwrap_or_else(|| PathBuf::from("memory"));
        let spawned = std::thread::Builder::new()
            .name("memory report".into())
            .spawn(move || run(dir, Duration::from_secs(every)));
        if let Err(e) = spawned {
            tracing::warn!(%e, "memory report: no thread");
        }
    });
}

fn run(dir: PathBuf, every: Duration) {
    let start = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!(%e, dir = %dir.display(), "memory report: no folder");
        return;
    }
    let csv_path = dir.join(format!("memory-{start}.csv"));
    let regions_path = dir.join(format!("memory-{start}-regions.txt"));
    let open = |p: &PathBuf| std::fs::OpenOptions::new().create(true).append(true).open(p);
    let (Ok(mut csv), Ok(mut regions)) = (open(&csv_path), open(&regions_path)) else {
        tracing::warn!(path = %csv_path.display(), "memory report: cannot write");
        return;
    };
    tracing::warn!(path = %csv_path.display(), secs = every.as_secs(), "memory report (VICTORY_MEM_REPORT=1)");
    let began = Instant::now();
    let mut header = true;
    loop {
        let s = sample();
        let t = began.elapsed().as_secs();
        if header {
            let mut h = String::from(
                "t_s,private,working_set,sys_commit,sys_commit_limit,sys_free_ram,\
                 title_private,title_mapped,title_sections,title_sections_committed,\
                 ours_private,ours_wc,ours_nocache,ours_mapped,images,regions,walk_ms",
            );
            for (name, _) in &s.gpu {
                let _ = write!(h, ",{name}");
            }
            let _ = writeln!(csv, "{h}");
            header = false;
        }
        let mb = |b: u64| b as f64 / MIB;
        let mut row = format!(
            "{t},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{},{}",
            mb(s.private),
            mb(s.working_set),
            mb(s.sys_commit),
            mb(s.sys_limit),
            mb(s.sys_free),
            mb(s.title_private),
            mb(s.title_mapped),
            mb(s.title.sections),
            mb(s.title.sections_committed),
            mb(s.ours_private),
            mb(s.ours_wc),
            mb(s.ours_nocache),
            mb(s.ours_mapped),
            mb(s.images),
            s.regions,
            s.walk_ms,
        );
        for (_, v) in &s.gpu {
            let _ = write!(row, ",{:.0}", mb(*v));
        }
        let _ = writeln!(csv, "{row}");
        let _ = csv.flush();

        let mut text = format!(
            "t={t}s  ours private {:.0} MiB in {} allocations ({:.0} MiB write-combined, {:.0} MiB uncached: the driver's \
             mappings for the card; the rest plain); by size: <1 MiB {} = {:.0} MiB, 1-16 MiB {} = {:.0} MiB, 16-64 MiB {} = {:.0} MiB, \
             >=64 MiB {} = {:.0} MiB; largest:\n",
            mb(s.ours_private),
            s.ours_allocations,
            mb(s.ours_wc),
            mb(s.ours_nocache),
            s.sizes[0].0,
            mb(s.sizes[0].1),
            s.sizes[1].0,
            mb(s.sizes[1].1),
            s.sizes[2].0,
            mb(s.sizes[2].1),
            s.sizes[3].0,
            mb(s.sizes[3].1),
        );
        for (base, bytes, n) in &s.top {
            let _ = writeln!(text, "  {base:#014x}  {:>8.1} MiB  {n:>5} regions", mb(*bytes));
        }
        let _ = writeln!(regions, "{text}");
        let _ = regions.flush();
        std::thread::sleep(every);
    }
}

struct Sample {
    private: u64,
    working_set: u64,
    sys_commit: u64,
    sys_limit: u64,
    sys_free: u64,
    title: xmem::TitleMemory,
    title_private: u64,
    title_mapped: u64,
    ours_private: u64,
    ours_mapped: u64,
    images: u64,
    regions: u64,
    walk_ms: u128,
    ours_allocations: usize,
    /// Of `ours_private`: write-combined and uncached (the driver's mappings).
    ours_wc: u64,
    ours_nocache: u64,
    /// Our allocations by size class (<1, <16, <64, >=64 MiB): count, bytes.
    sizes: [(u32, u64); 4],
    /// Our largest private allocations: base, committed bytes, regions.
    top: Vec<(usize, u64, u32)>,
    gpu: Vec<(&'static str, u64)>,
}

fn sample() -> Sample {
    // SAFETY: plain sized queries of this process and the system.
    let (private, working_set) = unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast(), c.cb) != 0 {
            (c.PrivateUsage as u64, c.WorkingSetSize as u64)
        } else {
            (0, 0)
        }
    };
    let (sys_commit, sys_limit, sys_free) = unsafe {
        let mut p: PERFORMANCE_INFORMATION = std::mem::zeroed();
        p.cb = size_of::<PERFORMANCE_INFORMATION>() as u32;
        if K32GetPerformanceInfo(&mut p, p.cb) != 0 {
            let page = p.PageSize as u64;
            (p.CommitTotal as u64 * page, p.CommitLimit as u64 * page, p.PhysicalAvailable as u64 * page)
        } else {
            (0, 0, 0)
        }
    };
    let title = xmem::title_memory();
    // The title's reservations, sorted by address: whether `at` is in one.
    let in_title = |at: usize| {
        let i = title.reservations.partition_point(|&(base, _)| base <= at);
        i > 0 && {
            let (base, size) = title.reservations[i - 1];
            at < base + size
        }
    };
    let walk = Instant::now();
    let (mut title_private, mut title_mapped, mut ours_private, mut ours_mapped, mut images, mut regions) =
        (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    let mut by_base: HashMap<usize, (u64, u32)> = HashMap::new();
    let (mut ours_wc, mut ours_nocache) = (0u64, 0u64);
    let mut at = 0usize;
    loop {
        // SAFETY: a query of our own address space into a sized struct.
        let mut m: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let got = unsafe { VirtualQuery(at as *const c_void, &mut m, size_of::<MEMORY_BASIC_INFORMATION>()) };
        if got == 0 || m.RegionSize == 0 {
            break;
        }
        let base = m.BaseAddress as usize;
        let size = m.RegionSize as u64;
        regions += 1;
        if m.State == MEM_COMMIT {
            match m.Type {
                MEM_IMAGE => images += size,
                MEM_PRIVATE if in_title(base) => title_private += size,
                MEM_MAPPED if in_title(base) => title_mapped += size,
                MEM_PRIVATE => {
                    ours_private += size;
                    let e = by_base.entry(m.AllocationBase as usize).or_default();
                    e.0 += size;
                    e.1 += 1;
                    // Write-combined or uncached: memory the graphics driver maps
                    // for the card to read (upload heaps, the system-memory
                    // side of resources); plain read-write: our heap and buffers.
                    const PAGE_NOCACHE: u32 = 0x200;
                    const PAGE_WRITECOMBINE: u32 = 0x400;
                    if m.Protect & PAGE_WRITECOMBINE != 0 {
                        ours_wc += size;
                    } else if m.Protect & PAGE_NOCACHE != 0 {
                        ours_nocache += size;
                    }
                }
                MEM_MAPPED => ours_mapped += size,
                _ => {}
            }
        }
        let Some(next) = base.checked_add(m.RegionSize) else { break };
        if next <= at {
            break;
        }
        at = next;
    }
    let walk_ms = walk.elapsed().as_millis();
    let ours_allocations = by_base.len();
    // Our allocations by size: under 1 MiB, to 16, to 64, 64 and over.
    let mut sizes = [(0u32, 0u64); 4];
    for &(bytes, _) in by_base.values() {
        let i = match bytes {
            b if b < 1 << 20 => 0,
            b if b < 16 << 20 => 1,
            b if b < 64 << 20 => 2,
            _ => 3,
        };
        sizes[i].0 += 1;
        sizes[i].1 += bytes;
    }
    let mut top: Vec<(usize, u64, u32)> = by_base.into_iter().map(|(b, (n, r))| (b, n, r)).collect();
    top.sort_unstable_by(|a, b| b.1.cmp(&a.1));
    top.truncate(TOP);
    Sample {
        private,
        working_set,
        sys_commit,
        sys_limit,
        sys_free,
        title,
        title_private,
        title_mapped,
        ours_private,
        ours_mapped,
        images,
        regions,
        walk_ms,
        ours_allocations,
        ours_wc,
        ours_nocache,
        sizes,
        top,
        gpu: victory_gpu::resource::memory_counters(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_sees_this_process() {
        // 64 MiB of our own, committed and touched: the walk must find it.
        let block = vec![1u8; 64 << 20];
        let s = sample();
        assert!(s.private > 0 && s.working_set > 0, "process counters");
        assert!(s.sys_limit >= s.sys_commit && s.sys_commit > 0, "system counters");
        assert!(s.regions > 10, "the walk ran: {} regions", s.regions);
        assert!(s.ours_private >= 64 << 20, "our private memory: {}", s.ours_private);
        assert!(s.top.first().is_some_and(|t| t.1 >= 64 << 20), "largest allocation listed");
        assert_eq!(s.title_private + s.title_mapped, 0, "no title here");
        assert_eq!(s.gpu.len(), victory_gpu::resource::memory_counters().len());
        drop(block);
    }
}
