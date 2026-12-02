# Native Frame Gen Engine

The engine inside VIctory LITE Steel that turns what the game asks for into frames on a PC: where its memory
lives, how its work runs on the card, and how many frames reach the screen. It grows from the design in
`steel-architecture.md`; this file is its build log and plan.

## Layers and state

| # | Layer | Switch | State |
|---|---|---|---|
| 1 | **Frame generation**: a made frame between every two real ones, from the presented image only | `VICTORY_FRAME_GEN=1` | built, being measured |
| 2 | **Gathering**: each window of title addresses gets one section; pages move into their slot when mapped | `VICTORY_GATHER=2` (full), `1` (safe), `VICTORY_GATHER_MB` (64) | built; +40 % FPS in safe mode |
| 3 | **Heat map + placement**: per-page reads and writes on the frame clock; read-mostly copies to VRAM, cold and write-mostly kept off | `VICTORY_HEAT_PLACE=1` | built; limited by full 4 GB VRAM |
| 4 | **Persistence**: scores saved by content hash, reloaded and blended | `VICTORY_HEAT_KEEP=1` | built |
| 5 | **Card meter**: GPU time per list and per pipeline | always on (`VICTORY_CARD_METER_PIPELINES=1` for the table) | built |
| 6 | **Direct card reads** of gathered memory (no copy) | `VICTORY_PORT_HIGH=1` | built, off: no gain yet (see below) |
| 7 | Frame graph, inferred from repeating frames: queue moves, barrier cuts, render-target sharing | | next |
| 8 | Optimizer: one objective (frame time), A/B on live frames, rollback | | planned |
| 9 | Pipeline prewarm: build the pipelines a run used at the next launch (fewer dropped draws) | | planned |
| 10 | Tracing translator: repeated command sequences replayed as bundles | | planned |
| 11 | SSD placement: streamed data placed on arrival by saved class | | planned |

## Layer 1: frame generation

Per real frame, on the card:

1. Copy the scene plane (and on Series S the interface plane) into our textures.
2. Motion: a symmetric block search (16x16 blocks, +-24 px, coarse to fine) for the motion that makes the
   frame before and this one agree halfway.
3. The made frame: each pixel tries its block's and its 8 neighbours' motion, keeps the one whose halves
   agree best and blends them; where nothing agrees it leans on the newest frame
   (`VICTORY_FRAME_GEN_LEAN`, 0.15). The interface plane goes on top unchanged, so text never smears.
4. Show the made frame now and the real one half a real frame later (thread `victory-frame-pacer`).

Cost: two plane copies, ~2,000 motion blocks, one full-screen pass; about half a real frame of extra delay.
It uses only the presented image, nothing of the game's.

Log line every 10 s: `Native Frame Gen Engine: frames shown (made + real)`, with frames shown per second,
real per second, real frames paced on time or shown early, and the delay.

## Layer 2: gathering, full mode

Safe mode (1) moves a page only when no other address shows it and its slot is free. Full mode (2) also:

- moves aliased pages, mapping their other addresses again onto the new place (unmap, copy, map; a fault
  there waits for the mapping call, as for any view `unmap` cuts). A page pulled back and forth by its
  aliases stops after 2 moves and stays put: the alias pool.
- puts a page shown nowhere out of a slot it blocks, into the spare pool.

Never moved in either mode: a page DirectStorage is writing.

Windows are 64 MiB (`VICTORY_GATHER_MB`): with 4 MiB, every buffer crossing a 4 MiB line was two sections,
which the card cannot open as one (10,739 refusals in a run).

## Layer 6: why direct card reads still refuse most ranges

Measured with full gathering (`VICTORY_GATHER=2`, `VICTORY_PORT_HIGH=1`), one run: ~1,150 ranges placed over
a section, ~9,400 refused. The refusal log (`title memory above 4 GiB not one run of a section`) and the
summary line's `of_them_*` / `holes_why` counters give the split:

- **Holes (~62 %):** 512 KiB to 3 MiB ranges with 1 to 30 pages the title has not mapped. A range whose
  mapped pages are all at their own slots of one gathering window is now opened anyway, its empty slots
  committed (`inplace::run_over_holes`); a slot still held by a page shown elsewhere is refused. That
  placed only ~165-240 more, because in most holed ranges something else is wrong too (`holes_why`):
  a page from **another section** (5,694: the spare pool, or an aliased page that hit its move limit),
  or **an alias of another slot** of the same window (2,637), or an empty slot **shown elsewhere** (1,065).
- **Scattered (~29 %):** all pages mapped but from more than one place: the same causes without holes.
- **Private memory not committed whole (~9 %).**

So the next step for direct reads is aliasing itself: the title shows one page at two addresses on purpose,
and a gathered window can only hold it at one of them. Options: open such ranges as tiled (reserved)
resources with per-page mappings (`UpdateTileMappings` over a heap of the section), or keep them on the
copy path and place only alias-free ranges. Until then layer 6 stays off.

### Tried: tile-mapped buffers (blocked by D3D12)

A reserved buffer whose 64 KiB tiles point at the pages of heaps opened over the title's sections would
take aliases, other sections and unmapped pages alike. Probe `inplace::tests::card_maps_tiles_over_opened_heaps`
(`VICTORY_CARD_PROBE_MB=64`, `VICTORY_PROBE_DEBUG=1` for the debug layer), RTX 3050 Ti, tiled resources
tier 3: both heaps open and the reserved buffer is made, but the first `UpdateTileMappings` removes the
device; the debug layer says *"UpdateTileMappings does not work with cross-adapter shared heaps"*, and
every heap from `OpenExistingHeapFromAddress(1)` is one. So on Windows, ranges with aliases cannot be read
in place by the card. What is left:
- **the card copies them instead of the CPU**: plain placed buffers over each alias-free run, and
  `CopyBufferRegion` per page into the range's copy, on a **copy queue** (the DMA engine, beside the
  graphics work): the CPU's ~30 MB a frame of copying and ~11 ms of "card copies" go away;
- **Linux** (VIctory-xmem with its RADV patch) maps title memory into the GPU's address space page by
  page, which is what aliasing needs.

## From VIctory-SandBar (GPL-3.0), measured here

SandBar (https://github.com/SandBar-developer/VIctory-SandBar) moved the title's memory to a console-like
model on an RTX 3080 (+17 % fps there). Ported and measured on the RTX 3050 Ti laptop, 8-minute runs
alternating A and B (`launcher\auto-bench.ps1 -Seconds 480 -Window 240`):

| | baseline | `VICTORY_COMING_AT_SUBMIT=1` + `VICTORY_SUBMIT_FRAMES=2` + `VICTORY_SUBMIT_DEPTH=128` |
|---|---|---|
| fps, last ~74 s in the world | 11.9, 11.9 | 11.4, 11.8 |
| worst 10 % | 6.7, 7.6 | 7.9, 8.3 |

No gain in the median here (this laptop waits on the card and our submitting thread, not on the title's
threads, which is what these remove); slightly better lows, and with frame generation the real frames
arrive evenly (paced on time 98-100 % against 60-80 %). Off in the tiers; worth turning on with
`VICTORY_FRAME_GEN=1`.

`VICTORY_NO_GUARDS=1` does **not** work in this fork: the game never reached the world (18,316 blocks copied
again in 10 s, 142 MB a frame). Something here clears the guards' `clean` marks on unguarded blocks; off.

Their card pools need GPU upload heaps: this card offers them (probe `card_offers_gpu_upload_heaps`), but
the CPU reads that memory at ~1 us a load, so only memory the title never reads back may go there (the
heat map's write-mostly class). Their pool mirror (reserved card buffers over the 1277 MiB pool, tiles
from plain card heaps, which may be tile-mapped) is the way around the aliasing that blocks layer 6.

`VICTORY_WIDE_ADAPT=1` (ours: `wide_each` measures before it spreads) measured no difference (11.1 vs
11.2 fps); off.

## Pool mirror, phase A (`VICTORY_POOL_MIRROR=1277`, off): measured, not ready

`crate::mirror`: the 1277 MiB pool's tiles in default heaps, a reserved buffer per copy over them (its
own states), new tiles filled whole and the CPU's written 4 KiB parts sent once per submission from the
write watch's journal and the writers' notices, ahead of the lists; shader writes copied back by the card
behind them (never triggered: placed copies declare none).

RTX 3050 Ti laptop, Series S, 6-minute runs:
- the CPU side works: pool refreshes 3,000-4,000/s -> 24/s; preparing 62-66 -> 45-47 ms a frame;
  asking 6-8 -> 1.8 ms;
- the picture breaks (a character without skin, then black frames): this fork treats a placed copy as
  "the card reads title memory itself" in ~20 places (`place.is_some()`: CPU-side buffer copies in title
  memory, skipped declarations, ...), which a mirror is not. Mirror copies need a kind of their own.
- the card got slower (67 -> 95 ms a frame): 264 MB more in a 4 GB card already over its budget
  (3.45 vs 3.0 GB); a lower texture budget did not bring it down. Reading the pool over PCIe was not
  what held the card back here.

### Fixed: mirror copies are a kind of their own

`Shadow::in_place()` ("the card reads title memory itself") is now false for copies over the mirror
(`Shadow::mirrored`), so CPU-side buffer copies, card steps and indirect arguments take the copies' GPU
paths; refreshes, snapshots and landings stay off for them; shaders' writes mark them written (copies and
constants from them go on the card) and are declared for the card's copy back unless write-combined.
`Drop` no longer takes them off the in-place count (which they never were on).

Picture right in every screenshot since. 8-minute runs, last ~75 s in the world, RTX 3050 Ti laptop:

| | fps | card ms | CPU preparing ms |
|---|---|---|---|
| baseline | 10.8 (earlier 11.9, 11.9) | 67 | 63 |
| mirror | 11.6, 10.9 | 57, 58 | 47, 51 |
| mirror + `COMING_AT_SUBMIT` + `SUBMIT_FRAMES=2` + `SUBMIT_DEPTH=128` | **12.7, 12.1** | **56** | **44, 48** |

The mirror takes ~10 ms off the card and ~15 off the CPU; with both below the frame, pipelining (which
measured nothing before) turns that into frames. On in every Steel tier (Series X: 2199 MiB, untested).
Copied back: ~170 MB/s of shaders' writes into title memory (not write-combined copies); to shrink next.

## Arena upload (`VICTORY_ARENA_UPLOAD=1`, on in every tier)

The copy census split by reservation (RTX 3050 Ti laptop, mirror on): the 16 GiB arenas of physical
pages 106-168 MB/s in ~1,200 refreshes a second, the 1.6 GB remapped reservation 64-78 MB/s in ~200, the
185 MiB reservation's descriptor heap (its first 38 MiB) 116-130 MB/s; its write-combined part, the one
VIctory-SandBar's card pools take, nothing (so card pools are not built here).

The arenas are taken out of the guards (as VIctory-SandBar does, GPL-3.0: the title's CPU does not write
them): a block is copied on first sight and then only when a writer tells (`watch::forget_clean`).
Arena refreshes 1,200/s -> 126/s (106-168 -> 5 MB/s); 12.6-13.0 fps (unchanged within noise); and a
texture that was stale before (a character's shirt, noisy until now) is right.

## Frame generation, now (`VICTORY_FRAME_GEN=1`, opt-in)

With the mirror, pipelining and arena upload: ~24 frames shown a second from ~12 real (real 11.4 against
12.6-13 without it), real frames paced on time 92-100 %, the HUD sharp, the slowest tenth of real frames
steadier (8.4 fps).

The title's motion vectors: the render-target census (`VICTORY_RT_CENSUS=1`) found one two-channel 16-bit
float target at the scene's size, bound with five others in the geometry pass. Copied at each pass change
through the list's own state tracking and calibrated against the pictures' motion (least squares per
axis, `framegen::calibrate`), it fit 0.05-0.11 with the scale changing sign: not motion vectors. The hunt
is off (`VICTORY_FRAME_GEN_GMV=1` turns it on); the title's motion is likely made in a compute pass, which
a census of unordered-access targets would find next.

## Descriptor heap hooks (`VICTORY_HEAP_HOOKS=1`, on in every tier)

Ported from VIctory-SandBar (GPL-3.0): `victory_loader::heap_sites` patches every store of the title's into
its shader-visible view heap (sites checked by BLAKE3 against the build they were made for: all or none),
and `crate::heap_hooks` hooks its `memcpy`/`memmove`/`memset` and our own record writes; each notes the
32-byte slots it wrote, and the heaps' sync (`descriptor::sync_heaps`) reads those slots and no others.
The heap stays guarded; a write no hook took is traced.

RTX 3050 Ti laptop, 8-minute runs (with mirror, pipelining, arena upload): the heap's refreshes 116-130 ->
72 MB/s; preparing 45-50 -> 35-38 ms; copied 23 -> 17-19 MB a frame; the submitting thread (overlay SUB)
~67-70 -> ~49 ms; 13.0 fps, slowest tenth 8.5 (the best yet). The card (~60 ms) is now the limit.
