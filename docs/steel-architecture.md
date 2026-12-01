# VIctory LITE Steel: the whole system, in tandem

Everything proposed in the 2026-12-01 sessions, as one design: what each part is, what it needs from the
others, and the order to build it. Measured state: about 7.5 FPS. The CPU's waits for the GPU are gone
(`VICTORY_ROOT_CBV_GPU=1`), so **the GPU (~133 ms a frame) is the limit**, then the CPU (~50 ms of
preparation) once the GPU improves.

## The layers

```
            +----------------------------------------------------------+
  learn     | Optimizer: one objective (frame time), safe A/B, rollback |  <- 8
            +----------------------------------------------------------+
  plan      | Frame graph (passes, reads, writes, lifetimes, queues)    |  <- 7
            +----------------------------------------------------------+
  measure   | GPU timer (per list/pass)  |  heat map (per page, frames)|  <- 1, 3
            +----------------------------------------------------------+
  place     | VRAM copies | CPU-writable VRAM | gathered RAM | alias   |  <- 4, 5
            |   (read-mostly) (live data)       (in place)   pool     |
            +----------------------------------------------------------+
  memory    | Allocator: mapping log, ref counts, gathering, nursery,  |  <- 2, 6
            | generations, compaction, AWE for hot remaps               |
            +----------------------------------------------------------+
  stream    | SSD pipeline: DirectStorage, content-hash keyed placement |  <- 9
            +----------------------------------------------------------+
  persist   | Saved scores (allocation site + content hash), blended    |  <- 10
            +----------------------------------------------------------+
```

## The parts and how they feed each other

1. **GPU timer** (port of VIctory-NVIDIA's `cardmeter.rs`, GPL-3.0, with credit). Two timestamps per
   list, read back late, totalled by kind and by pipeline. Feeds the optimizer, the placement and the
   frame graph. *Nothing smart can be measured without it.*
2. **Allocator profiling and the mapping log.** Done: `VICTORY_DSTORAGE_LOG` (allocator costs) and
   `VICTORY_MAP_LOG` (every mapping call: time, address, page tokens), plus `VICTORY_GATHER_CENSUS`.
   Found: ~150,000 mapping calls and ~750,000 Windows map/unmap calls in 6 minutes, half a CPU core of
   game threads in mapping calls during play, and heavy all-core TLB shootdowns.
3. **Heat map per 64 KiB page, on the game's frame clock.** GPU reads (the asks), CPU writes (write
   tracking), counted per frame, decayed in frames. Classes: write-mostly, read-mostly, GPU-written,
   aliased, cold. Pages read every frame at the same point are marked always-hot. Moves happen in the
   frame's idle gaps, never during hitches; nothing is promoted while loading.
4. **Placement by class** (the main GPU-side gain):
   - read-mostly hot buffers get a **VRAM copy** (uploaded once, refreshed on the rare write);
   - write-mostly live data goes to **CPU-writable VRAM** (`GPU_UPLOAD`, Resizable BAR), so it crosses
     PCIe once per frame instead of once per GPU read (`VICTORY_WINDOWS_BAR_MB` exists);
   - GPU-written data stays where the GPU writes it (no copy-back);
   - aliased pages go to the **alias pool**, non-contiguous, on today's copy path;
   - cold pages are left alone, free to page out.
   VRAM is one budget shared with textures and render targets. It's ranked by **measured milliseconds
   saved per MB** (timer x bindings), with hysteresis; the coldest go first when it fills.
5. **Gathering ("defragment on allocation").** Each title address range gets its own reserved,
   continuous backing; a page with **reference count 0** moves into its address's slot when mapped,
   copying 64 KiB only if it holds data. Continuous runs then go in place (the GPU reads the title's
   own pages: no copy, no copy-back, no wait), through the existing renderer-port path. Aliased pages
   (count > 0, ~45 % of mapped pages) stay put. Needs part 6 first.
6. **A cheaper allocator.** Today each mapping call is unmap plus remap of Windows views under a lock.
   - Skip remaps that change nothing.
   - Batch the GPU's tiled-heap remaps.
   - For the hottest remapped region, try **AWE** (`MapUserPhysicalPagesScatter`), which the console's
     API resembles. It needs "Lock pages in memory", and its pages are locked, so on 16 GB only for
     that region.
   - **Generations:** the nursery takes new pages as mapped; survivors are promoted into gathered runs
     once; slow compaction in the frame's gaps keeps runs long.
7. **Frame graph, inferred at runtime.** Frames repeat. From each pass's bindings and declared writes,
   build the game's frame graph, then:
   - move independent passes between the graphics and compute queues by real dependencies (what the
     second queue needs to pay off);
   - drop barriers the graph proves unneeded;
   - let render targets with disjoint lifetimes share memory (frees VRAM for part 4);
   - plan placement before the frame starts.
8. **Optimizer.** One objective (timer frame time). It tries small changes on live frames (placement,
   queue moves, shader variants, render scale), keeps what measures faster, rolls back the rest, and
   learns per kind of scene. Every change is reversible within a frame or two.
9. **SSD pipeline.** The emulator runs the game's DirectStorage requests on its own workers, so it sees
   file, offset and destination first. Streamed data is placed **on arrival** by its saved class
   (read-mostly straight into its VRAM copy), the queue is prioritized by saved heat, and data that
   always follows other data is prefetched in a small budget. This helps streaming smoothness more
   than average FPS: written-once data is ~6 % of copy traffic.
10. **Persistence.** Scores, classes and measured costs are saved at shutdown, keyed by **allocation
    site** (the game's calling code) and **content hash** (hashed once a page is stable, at promotion),
    then reloaded at launch and blended with fresh data (the saved weight fades). Ignored when the game
    executable changes.

Alongside:
- **Per-resource sync.** Already per range in the copy-back thread (`relay_exact`); the remaining
  same-list dependency is solved by GPU-side constants.
- **Pipeline prewarm.** Record the pipelines each run uses, and build them at launch (VIctory-NVIDIA's
  `warm`). That removes the 130-170 draws a frame dropped for missing pipelines.
- **Tracing translator.** Repeated command sequences replayed as D3D12 bundles, patching changed
  constants (attacks the ~25 ms of CPU list building once the GPU is faster).
- **Power steering.** The GPU-bound game wants the shared laptop power budget on the GPU: keep the CPU
  light (no spinning helpers, right-sized thread pools). Being measured.
- **Frame generation.** FSR 3 frame generation (any card) with the game's own motion vectors, about 2x
  the frames shown.

## Build order

| Phase | Builds | Unlocks | Expected |
|---|---|---|---|
| 0 | Power check; turn `VICTORY_ROOT_CBV_GPU` on after a visual check | | stutter down (done), maybe GPU clocks up |
| 1 | GPU timer port | everything below | knowing where the 133 ms goes |
| 2 | Heat map + placement (4) with CPU-writable VRAM, VRAM budget raised, render-target reserve cut | | largest real-frame gain if PCIe-bound: ~9-11 FPS |
| 3 | Allocator fixes (6): skip no-op remaps, batch, AWE trial | gathering | CPU and stalls down |
| 4 | Gathering + alias pool + generations (5) | in-place GPU access | copies, copy-backs gone for gathered memory |
| 5 | Frame graph (7) | real queue overlap, aliasing | GPU time down |
| 6 | Optimizer (8), persistence (10), SSD placement (9) | self-tuning | smoothness, first-minute performance |
| any | Pipeline prewarm, frame generation | | fewer pop-ins; ~2x frames shown |

Each phase is A/B measured with `launcher\auto-bench.ps1` (Steel's Benchmarks page) against the one
before it, and kept only if it measures better.
