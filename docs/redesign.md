# Redesign: a memory-first engine

Measured on the test laptop (RTX 3050 Ti Laptop 4 GB on PCIe 3.0 x8, Ryzen 7 5800H, 16 GB RAM), 2026-12-01.

## What limits the frame

A frame is ~170-185 ms (about 6 FPS): CPU prep ~63 ms (of it the copy stage ~30-35 ms for 35-40 MB), GPU ~40 ms,
copy-back ~10 ms, and ~60 ms of title code, waits and paging stalls. The stages run one after another.

The common cause under all of them is RAM. The title needs ~7.4 GB (2.9 GB of heaps it commits at start, ~4.5 GB of
physical pages), the layer ~4 GB (2.2 GB of host copies of title memory, upload and staging memory), and Windows
with other programs ~6 GB: more than 16 GB. A fault census found ~44 % of the title pages being copied and ~40 % of
the copies' pages out of memory: the copy stage waits on the disk, not on memcpy.

## What was tried and measured (dead ends, kept so nobody tries them again)

- **Smaller title budgets.** The title picks its heap pools by console type (registry `ConsoleMode`, RVA 0x55deb88;
  pool table at RVA 0x6186250). Series S is already the smallest. Pools 6-8 are never allocated.
- **The card reading title memory in place, above 4 GiB** (`VICTORY_PORT_HIGH=1`): only ~10 % of asks could be
  placed (~320 MB). The title maps its physical pages one 64 KiB page at a time, scattered over a section, and one
  heap cannot span several views (`card_opens_a_heap_over_views_side_by_side`: refused). No frame-rate change.
- **Whole sections as heaps** (`OpenExistingHeapFromFileMapping`): the NVIDIA driver locks every opened page in RAM
  (1 GB opened, 1 GB of working set: `card_probe_costs`). The 6.1 GB page pool cannot be opened.
- **The card gathering scattered pages from pinned title memory** (`card_gather_costs`): it works and the bytes are
  right, both ways. But opening costs 4-5 ms per heap (2 MiB or 256 KiB alike: 1.1 s per 512 MB), and the card
  gathers 62 MB in ~10 ms (PCIe bound) where one CPU thread copies the same resident pages in ~8 ms. It frees the
  CPU, not time, and it pins what it opens. Not worth a rewrite on this hardware.
- **Prefetching** whole ranges (`VICTORY_PREFETCH=1`): halved the frame rate.

## The design that follows from the numbers

1. **Memory diet first (largest compound effect).** Each GB less resident cuts stalls in every stage.
   - Windows sized near what is read: `VICTORY_WINDOW_KB` (4 MiB grid today; an older run found 3.3 GB of windows
     held only 1.6 GB of asked memory). Next in code: windows shrunk to the span actually asked for after a while,
     for root-view asks too, which keep the 4 MiB grid today.
   - Window reuse (`VICTORY_WINDOW_REUSE=1`) so the same memory is not copied twice under two names.
   - The hot set pinned (`VICTORY_PIN_MB`), so what each frame copies is never on disk.
   - Fewer programs open next to the game; 32 GB of RAM removes the limit outright.
2. **Overlapped frames.** The CPU prepares frame N+1 while the card draws frame N. Worth it only once the stages
   no longer stall on paging (the one pipelined run, during paging, was slower).
3. **A VRAM planner.** Render targets (~1.25 GB) and the hottest copies on the card; the rest in the PC's memory
   by choice, not by the driver's eviction.
4. **Frame generation** (FSR 3) once the real rate is ~12-15.

## Test order

| Step | Switches | Measures |
|---|---|---|
| Diet run | `VICTORY_WINDOW_KB=1024 VICTORY_WINDOW_REUSE=1 VICTORY_PIN_MB=384` | the diet's frame rate and RAM |
| Diet, apps closed | same, other programs closed | how much is RAM alone |
| Finer grid | `VICTORY_WINDOW_KB=256` | whether finer grids keep paying |
| Overlap | the best of the above plus `VICTORY_SUBMIT_FRAMES=2` | overlapped frames without paging |

## Results

- **Diet run** (2026-12-01; `VICTORY_WINDOW_KB=1024 VICTORY_WINDOW_REUSE=1 VICTORY_PIN_MB=384`, 17 s measured):
  5.9 FPS median, 169 ms. Prep fell 63 → 52.5 ms and the copy 40 → 22 MB a frame (partly a lighter scene), but the
  copies grew 2.2 → 2.66 GB: on a 1 MiB grid the same memory lies in more windows. The paper estimate (7-8 FPS)
  was wrong on that point. The time not in prep, GPU or copy-back grew to ~75 ms: the largest part of the frame,
  and the one never measured. 1 MiB windows: dropped. Next: profile that part.

## Clean-machine measurements (2026-12-01, after removing a GPU miner that skewed earlier runs)

Unattended runs (`launcher\auto-bench.ps1`, scripted Enter presses into the world, ~60 s in-world each):

| Run | FPS | Frame | GPU | Prep |
|---|---|---|---|---|
| clean baseline (scale 0.6, reuse, pin 384) | 6.4 | 158 ms | 85 ms | 56 ms |
| render scale 0.5 | 6.4 | 155 ms | 79 ms | 54 ms |
| `VICTORY_JOIN_BARRIERS=1` | 6.7 | 153 ms | 77 ms | 52 ms |
| title compute queue not run (measurement only) | 8.7 | 115 ms | 47 ms | 49 ms |

- The card is ~78 % busy; ~30 ms a frame it idles while our submitting thread prepares.
- The title's compute queue is ~38 ms of the card's time, run after the drawing on our one queue
  (decision 0007). The console overlaps them. A host compute queue could take back up to ~35 %.
- Resolution matters little (0.6 → 0.5: −6 ms GPU): the work is mostly compute that does not scale with it.
- Frame replay (capture-6) on the idle card: 50.6 ms; `--merge-barriers` −8 %, no single pipeline over 1.9 ms.
