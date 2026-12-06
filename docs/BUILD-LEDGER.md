# Build ledger: everything built, being built, still to build, and ruled out

The one list of the Native Frame Gen Engine's work. **Update it in the same commit as the work**: an item
moves to Done (with its switch, commit and measured result), to Ruled out (with why), or is added to
To build when it comes up. Nothing planned is dropped silently.

Measured machine unless said otherwise: RTX 3050 Ti Laptop 4 GB (PCIe 3.0 x8, resizable BAR), Ryzen 7 5800H,
16 GB RAM, Windows 11 (build 26300), Series S profile, LOW tier. Benchmarks: `launcher\auto-bench.ps1`,
8-minute runs (`-Seconds 480 -Window 240`), alternating A and B, median fps of the last ~75 s in the world.

## How each item is built (the process)

1. **Measure first** (census, profile, card meter) to know it is worth building.
2. **Build behind a switch** (`VICTORY_*`), off by default.
3. **Check the picture**: screenshots at two moments (`capgame.ps1`), no errors, no device removal.
4. **A/B**: alternating 8-minute runs; keep only what measures better (or fixes the picture).
5. **On in every Steel tier** if kept (`$Relief` in `launcher/Steel.ps1`, raise `$TierVersion`).
6. **Write it down**: `docs/native-frame-gen-engine.md` (details) and this ledger (status), same commit.
7. Nothing heavy runs on the PC during a benchmark (a compile beside one hung the game).

## Where things stand (2026-12-02)

~12-13 real fps (from ~7.5 at the start of Steel, ~11-11.9 before the mirror). The **graphics card is the
limit** (~59 ms a frame of the title's own work, ~95% busy; 3.6 GB used against a 3.37 GB budget, but
2026-12-02: lowering priorities gave no gain, but use never fell under the budget, so whether the spill slows it is still open); the **submitting thread** is next (~38-49 ms).
Benchmark caveat: an 8-minute run gives only ~45 s in the world, so differences under ~1 FPS are noise.
Released: **steel-v4** (2026-12-05), the only release up; steel-v3 taken down 2026-12-06 (tags kept). Packed by `scripts/pack.ps1`: engine built with the C++ runtime inside (`crt-static`, no Visual C++ install needed), `get-d3d12.ps1` included (missing from the steel-v3 zip), `START HERE.txt`, and every zip unzipped into a fresh folder and started there with empty settings before it goes up. v4 was also played 4 minutes from the unzipped folder (v4-fresh): reached the world, no errors. Pack
layout: `Steel.cmd`, README, LICENSE at the top, everything else in `engine\`. The old `Launcher.cmd` is gone.

## Done

| Item | Switch | Commit | Result |
|---|---|---|---|
| Steel launcher, machine tiers, GPU timer (card meter), compute queue | Steel.cmd | 06c4622 | tiers prefill everything |
| Heat map, heat placement, scores kept by content hash | `VICTORY_HEAT_PLACE`, `VICTORY_HEAT_KEEP` | 64bd834 | on in tiers; limited by full 4 GB card |
| Gathering, safe and full (64 MiB windows, aliases moved, spare pool) | `VICTORY_GATHER=2` | 6148043 | 8.3 -> 12.5 fps, card 99 -> 67 ms |
| Native frame generation (HUD unwarped, paced real frames) | `VICTORY_FRAME_GEN=1` (opt-in) | 6148043, 4694cdb | ~24 shown from ~12 real; costs ~1 real fps |
| GPU-side constants (no CPU waits for the GPU) | `VICTORY_ROOT_CBV_GPU` | 06c4622 | on in tiers |
| HIGH tier launch fix (victory.exe beside the script) | Play-VIctory.cmd | 94343f7 | HIGH starts from the release |
| Every load-saving feature on in all tiers; tiers explain themselves | Steel | 719627b | — |
| Launcher uses its own folder's victory.exe | Launcher.ps1 | 8dad53b | — |
| Copy census (refreshes by region; by reservation) | `VICTORY_COPY_CENSUS=1` | a535cfd, 7b73b9d | finds what to fix |
| Pool mirror (1277 MiB pool in card memory; mirror copies their own kind) | `VICTORY_POOL_MIRROR=1277` (2199 HIGH) | f3371ed, b5ae4e8 | card 67 -> 56 ms, CPU 63 -> 46 ms |
| Frame pipelining (game a frame ahead, heap pass at submit) | `VICTORY_SUBMIT_FRAMES=2`, `_DEPTH=128`, `VICTORY_COMING_AT_SUBMIT=1` | a2cf3f5, b5ae4e8 | with the mirror: 10.8-11.9 -> 12.1-12.7 fps |
| Upstream shader translator (wave64 fold etc.) | — | 903ca18 | refused shaders 6 -> 0, dropped draws 113-175 -> ~90 |
| Mirror sweep only over tiles read | — | 2bfe110 | 12.6, 13.1 fps (sweep was 23% of the submitting thread) |
| Mirror: 64 list slots | — | 8ed67f3 | a stall gone |
| Arena upload (16 GiB arenas refreshed from notices) | `VICTORY_ARENA_UPLOAD=1` | 7b73b9d | arena refreshes 1,200/s -> 126/s; a stale texture fixed |
| Descriptor heap hooks (only written slots read) | `VICTORY_HEAP_HOOKS=1` | 58ab1ee | submitting thread ~68 -> ~49 ms; prep 35 ms; 13.0 fps, lows 8.5 |
| Render-target census | `VICTORY_RT_CENSUS=1` | 4694cdb | tool |
| 7 ms compute shader | — | (gathering) | 7.05 -> <0.24 ms |
| Heat map switch fix: any heat switch turns the map on (it was off in every tier) | — | (this commit) | the map, placement and learned scores now run |
| Heat scores saved when the game closes (and every minute) | `VICTORY_HEAT_KEEP` | (this commit) | file written at exit; next session matched ~300 pages by content (~20%) |
| Lock-free heat counting (a page counted once a frame without a lock) | — | (this commit) | fewer locks by design; the saving is inside run-to-run noise (46 -> 41 ms preparing, one and two runs; heat off 38) |
| Card fit by heat: residency priority by heat for card copies, mirror tiles high, idle render targets low, cold copies off the card when over budget | `VICTORY_CARD_FIT=1` (off) | (this commit) | works (400 MB of idle targets lowered); **no FPS gain**: heat off 11.9/11.9, heat+fit 11.0/11.5. The card is ~95% busy on the title's own work, not short of memory |
| Render-target map: targets by time since last use, the largest named | `VICTORY_VRAM_STATS=1` | (this commit) | 1.28 GB of targets: 880 MB used every 2 s, ~400 MB idle 30 s+; three 3840x2160 targets used every frame (see To build #38) |
| Card meter marks: lists drawing into 4K-wide targets or depth summed (`!target` / `!depth`) | — | (this commit) | tool; settled #38 |
| AMD tester fixes: launcher opens without nvidia-smi; benchmark runs without it; MID no longer crashes at start | — | f1586ed, (this commit) | CORRECTED: the MID crash here was a different one (seen in amdxc64.dll, the integrated card's driver) and was not shown to be the testers' (RVA 0xb5a5f8). The 0.7 limit did not help the tester. Their log shows root signature flags c00 refused (Windows 10's old Direct3D); the launcher now offers Microsoft's runtime there. Not yet confirmed by a tester |
| Linux handoff pack | C:\Games\linux-handoff | — | — |

## To build (in order)

**Graphics card (the limit now)**
1. Card measurement split: the title's work against ours (uploads, copy-back, frame generation); how much of our memory Windows moved out of graphics memory.
2. Residency priorities (`SetResidencyPriority`): hot data stays in graphics memory, cold goes first.
3. Cold-data eviction from the heat map (mirror tiles included): get under the 2.9 GB budget on purpose.
4. Copy engine: uploads and copy-back on the GPU's copy queue, beside drawing.
5. Frame graph: render targets with disjoint lifetimes share memory (1.27 GB today); barrier pruning; queue overlap.
6. Smarter copy-back: learn which ranges the CPU reads (first-read guard), stop copying back the rest (~160 MB/s today).
7. Resolution governor: render scale down a step when the card is the limit, up when it has slack.
8. Power steering: keep our threads light so the laptop's shared power goes to the GPU.

**Submitting thread (next)**
9. Write capture beyond the heap: hook the title's memory copies into the 1.6 GB remapped area, the 1162 MiB region, the pool.
10. Prepare ahead: pre-copy the next submission's data on idle cores; the submitting thread only checks.
11. Parallel preparation of independent lists across cores.
12. Fewer driver calls: the mirror's upload and copy-back in the submission's own send; group submissions.
13. Tracing translator: replay lists that repeat; merge near-identical draws into indirect calls (pattern capture).
14. No-guards fix (SandBar's biggest gain; hangs here) — may be made unnecessary by 9-10.

**Memory**
15. Cheaper mapping: skip no-op remaps, batch tile remaps, AWE trial for the hottest region (~120 mapping calls/s in play).
16. Generational compaction and the alias pool (nursery, promotion in idle gaps).
17. Store identical data once (content hash).
18. Gathering's leftover commit charge (old copies of moved pages).
19. Series X pool mirror (2199 MiB) — set for HIGH, untested.
20. Streamed-data placement (DirectStorage data placed by saved class).

**Frame generation**
21. The title's real motion vectors (compute-pass census, or reprojection from depth + camera).
22. Frame generation on the second queue; switched on by the governor when the real rate allows.
23. FSR 3 / DLSS frame generation as an alternative (needs 21).

**Governor**
24. One controller: balances card and CPU each frame, turns off what does not pay, remembers per scene.

**Shaders and correctness**
25. The ~90 draws still dropped a frame: count by reason (diagnostics build); ray-tracing builder as an option for strong cards.
26. Shader correctness check against the upstream reference (oracle) on captured inputs.
27. Predictive pipeline prewarm (scenes' pipelines built ahead, against hitches).
28. Shader census of the 6,646 saved shaders / per-shader variants (low priority: rewrites gained nothing).

**Release and testing**
29. ~~Publish steel-v3~~ Done 2026-12-02 (release steel-v3, commit da8eb5e; older releases taken down, tags kept).
30. Benchmarks from an open-world save (only ~74 s of 8 minutes is the world today).
31. Tester runs on MID and HIGH PCs.

## Your memory-engine spec (Dec 1), item by item

What you asked for on 2026-12-01, in your order, and where each stands.

| You asked | Status |
|---|---|
| Hijack the memory allocation path, defragment on allocation | Done: gathering (`VICTORY_GATHER=2`) |
| Keep alias pages in a separate, non-contiguous pool | Partly: aliases stop after 2 moves and stay put (spare pool). The real alias pool is To build #16 |
| Page heat map: a score for how often each page is read and written | Built (`heat.rs`), but **off in every tier until 2026-12-02**: the master switch `VICTORY_HEAT=1` was never set. Fixed: any heat switch now turns it on |
| Write-through classes: read-mostly vs write-mostly, write-mostly stays in system RAM | Built (classes; new write-mostly copies stay off the card). Same switch bug, fixed |
| Generational compaction on top | To build #16 |
| Fuse the heat map with the game's own frame timing | Done: scores count on the title's frame clock |
| Score pages against each other; when VRAM fills, eject the coldest first | Built two ways: placement moves cold copies off to make room (`VICTORY_HEAT_PLACE`); **card fit** (`VICTORY_CARD_FIT=1`, 2026-12-02) sets residency priority by heat and moves the coldest off whenever the card is over budget. Both work; measured no gain on the 4 GB laptop (card busy, not short of memory), so off in tiers |
| Learn across sessions: save scores at shutdown, reload at launch, blend with fresh data | Built (matched by content hash, loaded at half weight, saved every minute). **Now also saved when the game closes** (2026-12-02). Same switch bug, fixed |
| Tie it to the SSD pipeline | To build #20 (place streamed data by its saved class) |
| Profile the allocator itself | To build #32 |
| Move the hottest hooks off the CPU entirely | Partly: card steps (`VICTORY_CARD_STEPS=2`), descriptor heap hooks. More: To build #33 |
| Decouple the two waits with frame pipelining | Done (`VICTORY_SUBMIT_FRAMES=2`) |
| Find out exactly why the CPU can't read game memory | Done: answered (aliasing; D3D12 refuses tiles over opened heaps). See Ruled out |
| Per-resource sync (one event per buffer and texture) | Ruled out (see below) |
| Mapping log: every map call, address range, page tokens, timestamp | Done: `VICTORY_MAP_LOG=<file>` (`xmem.rs`) |
| Small model reads the heat map and recent draws, predicts the next sequence, prewarms the GPU programs | To build #27. Note: 0 pipelines are being built during play now, so prewarming only helps scene-change hitches |
| Pattern capture: draw state signatures merged into multi-draw indirect calls | To build #13 |
| A network that learns the mapping and gets better each run; compress what is fed in | Partly: the learned scores between sessions are the "remembering" part. Learned placement: To build #24 (governor). Compression: To build #34 |
| Lower detail where you are not looking (like foveated rendering) | To build #35 |
| Count geometry, textures and render targets so they fit the 4 GB card exactly | To build #36 (a VRAM fit planner; the card fit pass is its first half) |
| Losslessly compress translated textures and shaders on the SSD, loaded straight to the GPU; prepare scenes ahead | To build #34 and #27 |
| Fix the lighting | Open. Ray-traced bounce light is off on 4 GB (saves ~40 ms); a screen-based stand-in (`ambient.rs`) fills in, so light is flat and shifts as you turn. Proposed Dec 1, none built yet (waiting on which symptom you see): To build #37 |
| Homebrew or custom NVIDIA driver (from the AMD one) | Ruled out: Windows needs signed kernel drivers; not doable on this PC |

## Finish plan (2026-12-02): no new features until stage 1 and 2 are done

Which unfinished part each finished part depends on. Done when: a tester's PC confirms it, not only the laptop.

| Stage | Build | Finished parts that need it |
|---|---|---|
| 1. Starts everywhere | #42 the Windows 10 crash; #43 shared-RAM chips; #31 tester runs | everything |
| 2. Can be measured | #30 benchmark from a save (45 s in the world today, so under ~1 FPS is noise); #36 memory planner | every on/off decision; tiers |
| 3. Controls itself | #24 governor (turns off what does not pay on this PC); #7 resolution governor; #3 eviction that really gets under budget | heat map, card fit, frame generation, tiers |
| 4. Completes what is built | #16 alias pool, #18 leftover commit (gathering); #6 smarter copy-back, #19 Series X mirror (pool mirror); #9 write capture (arena upload, heap hooks); #20 streamed data placed by score (heat map); #21 real motion vectors (frame generation) | the part in brackets |
| 5. New speed | #4, #5, #10-13, #15, #17, #23, #27, #28, #32-35, #8, #14 | none |
| 6. Picture | #25 dropped draws, #26 shader check, #37 lighting | none |

## Recovered from the whole chat (2026-12-02): agreed plans that were not finished or not listed

- **The "crushes the goal" plan (2026-12-02 11:37, user said Yes).** 1 write hooks for every region: only the descriptor heap is built (#9 is the rest). 2 prepare ahead (#10), 3 parallel preparation (#11), 4 fewer driver calls and replay (#12, #13), 5 room on the card (#5, #3, #6): none built. Its estimates (17-18 FPS after 1-4, 20-24 after 5) are guesses, and 5 assumed memory room is what the card lacks.
- **The "SSD" plan (2026-12-01 16:02, the user's own):** map the resource manager fully, translate all textures and shaders ahead, compress losslessly, load from the SSD to the card, prepare scenes ahead (#34, #27, #20).
- 44. **Skip compute whose inputs did not change** (2026-12-01 02:14, user liked it; was not in this list). Fingerprint a pass's inputs; same as last frame: keep its output. Cuts card work itself.
- 45. REJECTED BY THE USER. ~~Slow passes run every 2nd-4th frame~~ (plan-30fps S7; was not listed). Cuts card work itself.
- 46. **DLSS upscaling in place of the game's** (plan-30fps S8; was not listed; user must supply the SDK files).
- 47. **The game's own quality settings, found by reverse engineering** (plan-30fps S10; user asked 2026-11-30 20:58; was not listed).
- 48. Memory market that prices every MB on the card (2026-12-01 02:14; part of #36).
## The user's memory system (2026-11-30 20:11 to 2026-12-01 16:31): one design, its parts belong together

Tag all data, decide where each piece lives when it is allocated, remember it for the next run, get better each run.

| Part (as agreed) | State |
|---|---|
| Census of how each copy is used | Built. Of copy traffic, 90% is data the CPU writes and the card reads |
| Allocation-time router with a tag file kept between runs | Built 2026-12-03, off; hints right 41-62% where known, most pieces not known; router not run in the game |
| Gathering; aliases in their own pool | Gathering built; real alias pool not (#16) |
| Heat map on the game's frame clock, saved between runs | Built, off |
| Read-mostly data on the card | **Not working:** run fit-c1 moved 0 copies to the card; copies classed read-mostly: 114 MB on the card, 1,262 MB in RAM |
| Write-mostly data in RAM, read there with no copy | **Opposite today:** 414 MB on the card, 39 MB in RAM (by copy, hottest page decides, so an overcount). Reading in place is blocked on Windows for aliased pages |
| Evict the coldest when the card is full | Built, but freed only 12 MB in fit-c1 |
| Young/old pages, compaction | Not built (#16) |
| Tie to SSD streaming | Not built (#20) |
| Small model that predicts what comes next | Not built (#27) |

49. **Next: make placement follow the design.** Move write-mostly copies off the card, use that room for the hottest read-mostly copies, then the router and tag file. Measure with STEADY. Gain not known.
**Order set by the user 2026-12-02: stage 4, then 5, then 6, then other PCs (stages 1-3 as testers answer). Goal: 30 real FPS, without made frames, on the test laptop.** Needs at most 33 ms a frame on the card (~60 now) and on the submitting thread (~38-49 now); whether that is reachable is not known. First: the card's floor at 40% and 20% scale (floor-40, floor-20).

**Scoring corrected 2026-12-02 (stage 2).** The old "~45 s in the world" was 45 log lines, one about every 5 s, and that window began in the opening scenes. New score: last 90 s by time (`STEADY`). Rescored: normal runs (fit-a1/a2/a3, wide-1, cq0-b, room-off) 12.9-13.2; heat + card fit (c1/c2/c3) 13.3/12.8/13.1 = no difference (the earlier "costs ~0.5 FPS" was wrong); heat only 12.6 (one run); compute queue 13.0/12.8 = no difference; less graphics memory (room-a/b) 12.2/12.0 = about 0.9 slower, so the cap or the smaller mirror costs speed. hooks-a/b are 13.1/13.4. Same place and same length only; a run from a save (#30) is still wanted.

**Resolution floor (2026-12-02):** scale 0.6 = 13.0 FPS, card ~62 ms (room-off); 0.4 = 14.9 FPS, ~51 ms (one run; also ~300 MB less graphics memory). 0.2 ended before the world, not scored, cause not known. A straight line through the two points leaves ~42 ms at zero pixels: rough, but resolution alone does not look like 33 ms.

**Placement (#49), 2026-12-02.** By page (why-1): read-mostly 943 MB in RAM; on the card ~438 MB cold, of it 327 MB in copies shaders write; write-mostly ~8 MB (so the table's "opposite" row above was wrong). Placement had 0 MB of room. With 384 MB set aside (`VICTORY_HEAT_WINDOWS_MB`): 11.7 (with 256 MB of card buffers) and 11.4 FPS against 13.4; ~2.3 GB moved, so data went back and forth. Off. Next: copies settle 5 minutes after a move (settle-128, settle-0, settle-128b).

**Card buffers matter (2026-12-02).** `VICTORY_CARD_BUFFERS_MB=256` alone (settle-0; 512 is the default): 11.5 FPS, card ~74 ms, against 13.4 and ~59. Adding 128 MB set aside with settling: 11.6, 11.6 (settling stopped the churn, 2.3 GB -> 0.46 GB, no gain). So the copies the heat map called cold are not: it does not see what shaders write or read there well. Next: more card buffers (buf-768, buf-1024).

**More card buffers (2026-12-02): no gain.** buf-off 13.4, buf-1024 13.4; card buffers stayed at 585 MB in every run, so a higher limit adds nothing. buf-768 ran at 1.3 FPS (one run, also at 585 MB; cause not known, not repeated). With the card full, 384 MB of windows on top was slower (aside-b 11.4 at 3,997 MB). Likely first need: free room, e.g. from 1.27 GB of render targets (#5). Gain not known.

**Sharing render-target memory (#5), measured 2026-12-02 (share-1):** 739 targets, 1,222 MB; the title's own addresses overlap by only 69 MB (by our sizes, a guide). So sharing the way the title does frees at most about 69 MB; sharing beyond that needs proof that old contents are not needed. 394 MB of targets went unused 30 s or more. `host.placed` is never set true, so `VICTORY_TARGET_SWEEP` could never reclaim anything: the earlier ruling-out of it did not test it.

**Parking idle targets (`VICTORY_TARGET_PARK=1`, off), 2026-12-02 (park-1):** nothing could be parked: 41 idle targets (283 MB, 1 MB or larger) are still referred to by something of ours (slots or lists), 34 MB more have a depth twin. 13.3 FPS, unchanged. Parking them anyway could lose the device if a shader reads one through a slot. Not tested: which holder it is, and whether a freed card is faster.

**Compute every second frame (#45, `VICTORY_EVERY_OTHER`, off), 2026-12-02 (half-15):** 15 costly compute shaders together: 13.7 FPS, card ~55 ms, against 13.2-13.4 and ~60 (one run). Picture NOT checked (the screenshot was missed). Those 15 add up to ~14 ms, so half of them could save ~7 at most. Frame parity is read while recording, so a frame's lists may disagree.

**Step 1 of the five-step plan, 2026-12-02.** Copying left with the heap hooks off-loaded: the 1,647 MiB area 88 MB/s (246 refreshes/s, about 7 MB a frame), 1,162 MiB area 4, pool 0.1. The title's memcpy/memmove/memset and single stores caught by the existing switches (`VICTORY_COPY_BESIDE=1` + `VICTORY_STORE_BESIDE=1`): 13.1 FPS (13.2-13.4 without), same 88 MB/s: no gain, off. The submitting thread's listed stages add up to about 32 ms here, the card ~60, the frame ~73-75: the card and the gap between the two come first. Next: parts together (both-1: 40% scale + every second frame).

**Parts together (both-1, 2026-12-02):** 40% scale + 15 compute shaders every second frame: 15.8 FPS, card ~46 ms (13.2-13.4 and ~60 normally; 14.9 scale alone; 13.7 half rate alone; one run each): the gains add. Picture: blocky silhouettes, specks along the far shore; cause not separated yet, so not kept. Next: pictures of normal, scale only, half rate only (pic-normal, pic-scale, pic-half).

**REJECTED BY THE USER 2026-12-02: lower resolution (40% scale) and half-rate effects.** Never part of the plan; not to be proposed or used as speed gains. `VICTORY_EVERY_OTHER` removed. #45 is closed for the same reason. The figures above stay only as a record. LOW stays at 60%.

**Where the frame goes at normal quality (meter-1, 2026-12-02), 13.1 FPS, ~75 ms:** card busy ~97% (idle 1-3 ms, so preparing ahead alone can win back about that); title's lists ~61 ms; the pool mirror's own lists, now timed: sends ~0.9 ms, copy-back ~3.0 ms (~18 MB a frame, 242 MB/s). About 8-10 ms of busy card time is still not timed (between lists, or Windows moving memory: not known). Next: smarter copy-back (#6, at most ~3 ms), then the untimed part.

**Card gaps (gaps-1, 2026-12-02):** ~10 ms a frame between timed lists: about 5 gaps over 0.5 ms make up ~6.5 ms, most of them before the mirror's sends; ~120 short ones ~2.3 ms. **Mirror lists folded into the submission's send (`VICTORY_MIRROR_FOLD=1`, off):** 13.1 FPS (13.1-13.4 without), gaps 10.3 -> 9.5 ms, picture clean at one moment, no errors: no gain. So the separate sends were not the cause of the long gaps. Not known yet: whether the card waits there for the submitting thread, for mappings, or for Windows moving memory.

**Memory system: card writes counted, tag file, router (2026-12-03).** Heat map counts what shaders write. Tag file `VICTORY_TAGS=1` (listens only) and router `VICTORY_ROUTER=1` (tags steer placement; needs `VICTORY_HEAT_PLACE=1`) built, both off. STEADY: tags-1 13.4, tags-2 13.1, tags-off 13.1: no cost seen, no gain. **Tags do not predict yet:** in tags-2, of 4,981 copies judged the file knew 164 by place (101 right, 62%) and 767 by size (316 right, 41%). One earlier run was learned and a key needs two sightings, so "known" is low partly for that; but 3,272 new keys were added to 4,277, so most places do not come back. Router NOT run in the game: the hints are not good enough. Other agreed keys (file + offset streamed from, shaders that read it, content) not tried here.

**What sits where, by page (tags-2):** RAM, not shader-written: 1,098 MB read-mostly, 556 cold. On the card in copies shaders write: 281 MB cold, 116 card-written, 23 read-mostly; on the card, other copies: 103 MB cold. So 384 MB of card pages look unused, inside copies that can only move whole. Cold = no counted use: copies, some reads picked by index and ranges past 4 MB are not all counted, so it is a guide. No room for buffers or windows (0 MB).

**Tiles of one buffer in both memories: works (RTX 3050 Ti, test `one_buffer_with_tiles_in_both_memories`, run by hand).** A reserved buffer with one 64 KiB tile in the card's memory and one in the PC's (custom heap, all three CPU page kinds), read and written right; a tile moved to the card with the buffer staying; a shader read and wrote it right. So placement BY PAGE is possible on Windows. Not built in the game; AMD, Intel and cost of moving not tested. **#50 Next: placement by page: cold tiles of card copies to the PC's memory, hottest read-mostly pages into the room.** Gain not known.

**Pool mirror for the 1,647 MiB area:** not extended. It is a reservation of physical-page views (remapped, aliased, not openable whole), which `mirror::placed` refuses; refreshes there are ~7 MB a frame, and the card is the limit. #50 comes first.

**Deep dive, 2026-12-03 (300 s runs, opening cutscene; deep-1 10.0, deep-2 with the pipeline meter 8.8, deep-3 10.5 and 10.2 STEADY).**
- Card power: the limit the driver enforces was 35 W in all 153 samples (default 60, max 95), plugged in, Windows plan Turbo; in the steady part 41 of 44 samples said "power cap", clock 1,792 MHz mean of 2,100, 62 C. Clock alone is at most ~17%. Why it is 35 W is not known (a laptop firmware / Armoury Crate setting is the guess). Every benchmark in this ledger may have been run like this.
- Card, PCIe: 2,457 MB/s received on average (44 samples) ~ 245 MB a frame, against ~20-35 MB a frame our copies send; 4.0 GB/s the most; Gen3 x8. Memory controller 11% busy. Fits the card reading the PC's memory; NOT proven to be what it waits for.
- Card time (deep-2): 68.2 ms in 1,151 pipelines; compute 37, mesh 18, vertex 7 of the 62.5 named; the dearest 2.1 ms, the top 10 12.1, the top 50 30.7.
- Card idle 4-12 ms a frame, nearly all while our submitting thread worked.
- Submitting thread ~38-42 ms a frame: lists' steps ~16-23, card copies ~9-11, writes put under flights ~3.4, asking ~2.4, snapshots ~1.5. Workers stand waiting (wide 95%, list 62% of samples): one thread in a row is the limit, not the cores (71% busy). It waits 45-53 ms for the card, so the card is first.
- RAM: 0.65 GB free of 15.4, commit 42.6 GB, game private 17.9 GB with 6.9 GB resident; hard faults 11,449 pages/s = ~47 MB/s from the SSD in steady play (other programs included). Whose pages they are is not known.
- Re-test ram-1 with Discord and Chrome's window closed (power still 35 W; Armoury Crate not switched, needs the user at the laptop; Windows plan Turbo, Armoury's saved AC mode 3, meaning not known): STEADY 10.5 FPS (300 s; 10.0, 10.5, 10.2 before: no difference beyond noise unless listed otherwise).
- qBittorrent had used 11,476 s of CPU and was running in deep-1.

**Commands and card, measured 2026-12-03 (steps-1, 480 s, 13.4 FPS, in game; replay of capture-6 of Nov 30, ~45 ms against ~61 in game, card memory over budget).** `server/steps.rs`, with `VICTORY_SERVER=watch`.
- Lists' steps, ~17-21 ms a frame on the submitting thread: 10.4-11.3 ms "refreshes ahead of writes" (textures and copies brought up to date together), 1.4-1.9 copies done on the card, 1.4-1.6 noting ~21,000 refreshes, ~1 refreshes at the end, the rest under 0.6 each. Within the first, thread sums: copies 7.6-8.2 ms (79 of ~190 copied something), textures ~17.6 ms (6.1 asking the write watch). How many textures really changed: not measured.
- Replaying whole lists (#13): 6 of ~102 lists (about 20 of 25,000 steps) ask as in the last 3 frames, by address: no gain that way.
- Replay, data place: buffers all in PC memory 165 ms (against 50.3 the same way); all on the card 51 (over budget); 24 cached buffers over 4 MB (260 MB) on the card 41.8-42.3 in 3 runs against 44.5-45.6; all 1 MB+ (958 MB) no gain. Best submission of many runs, summed: 42.8 -> 35.1, optimistic.
- Replay, shaders: two identical sets differ by ~1.5 ms by order in --compare. OPT=127 no gain. LDS_BOUNDS, WAVE_WIDE, UNIFORM_LOADS change no shader of this capture. RDNA_FLOAT=0 did not finish in 150 s.
- Replay, waits: no unordered-access barriers 43.8-43.9 against 45.2-45.4 (b1 49.5 drifted); one send 43.1; no clamps 43.9; no hash passes 45.0; merged barriers 45.3. At most ~1.5-2 ms: small, near the noise.

51. **Placement learner (user, 2026-12-03): the smart server also learns where each heavy piece of data belongs (card, CPU-side, RAM) and which processor each job runs best on, by measured benefit, remembers it between runs, starts data there and keeps it there.** Keys must survive restarts (shader + slot, size, streamed file + offset), not addresses. With #49, the router and tag file. Not built.

53. **Operative Engine for drawing images (2026-12-03, not built).** Facts per image and pass, keyed by size, format, shader and order, kept between runs: first and last use, whether the first use replaces it all, whether any pass reads it before it is replaced, parts touched, inputs changed or not, whether shaders ever write it. Then: (1) passes whose output nothing reads are skipped; (2) an image whose inputs did not change keeps last frame's result; (3) images of the frame share memory; (4) images that never need shader writes are made without that flag (some cards keep them compressed; not measured here, memory controller 1-13% busy); (5) idle images saved and restored ahead by the predictor. First: watch only, count the card ms of (1) and (2). The copies ideas in #52 are the user's own design (tags, heat map, remember, predict); the missing piece is the exact read map.

**#53 first step built and measured: drawing watcher (`VICTORY_IMAGES=watch`, also on with the Operative Engine), 2026-12-03 (img-watch-1, img-watch-2; img-off-1; boat scene, 480 s, 95 W limit).** `images.rs`; remembers kinds of pass between runs (`.images`). Drawing passes: ~234 a frame, 23.5 of ~57 ms on the card. 17.5 ms followed from a clear of all targets: nobody reads 0.02 ms, read only by announcement 0.02 ms. Into images nothing has used: 0.01 ms. Asked the same as a frame before: at most 0.28 ms. So skipping or reusing drawing gains nothing in this scene: steps (1) and (2) not built. Not followed: ~6 ms of passes without a clear of all targets (checked only by 'nothing has used'). Memory: images drawn lately 103 (321 MB); lives inside one frame 222 MB, 64 MB if shared, so ~158 MB; made for shader writes and not written so far: 177 MB (not proven unneeded). STEADY 13.4, 13.9 watching; 14.1 not. First run counted passes that were not followed as known (fixed in the second).

**Sharing image memory (#53 part 3): measured, not built, 2026-12-03 (img-share-1, 480 s).** The 158 MB above counted only reads by name. With shaders that pick views by an index counted as readers of every readable image, lives inside one frame are ~111 MB, ~64 MB if shared: ~47 MB (range 44-57 in the world). The sign for such shaders (SLOT_STRIDES, root indexed views) may miss some, so even 47 is not proven safe. Use was ~3,600 MB of a 3,000 MB limit in the earlier runs: 47 MB cannot get under it, and the sharing needs waits (aliasing barriers) and reserved images with a guard. STEADY 11.8 (one run, watching, last part not compared).

52. **Smaller targets and card copies without quality loss (ideas, 2026-12-03; none built, gain not known).** Targets: (a) lifetimes proven by the recorder, then shared memory (#5); (b) tiled targets backed only where drawn; (c) 3840x2160 format 19 (depth + stencil, 63 MB) as depth only if stencil is never used; (d) are the 46 depth twins needed; (e) idle targets (391 MB): find what still holds them (park-1 parked none), save to RAM, restore on use. Copies: (f) one tile for pages with equal bytes; (g) does the pool mirror (265 MB) hold the same bytes as the card copies (585 MB); (h) exact read map by shaders in a learning run, as the heat map misses reads (parts-3 slower); (i) compressed cold copies (#34). First: count (c), (d), (f), (g) in one run. Earlier runs did not show that freeing card memory raises FPS (card fit, buf-1024).

**Operative Engine (`VICTORY_OPERATIVE=watch|act`, off; `VICTORY_OPERATIVE_PARTS` 1 placement, 2 textures; `VICTORY_OPERATIVE_MB`), 2026-12-03.** `engine.rs`: joins the tags, heat map, fact cards, predictor, gatherer and card meter. Picks heavy data, tries it on the card (off/on/off/on, by the card's own clock), remembers the result between runs (`.operative2`), and asks less often about textures that do not change.
- 480 s runs: on 13.5, 13.5; off 13.1. 600 s runs (later version): on 13.3, 13.4; off 13.3. No proven gain in FPS.
- The data does reach the card (24-59 MB in the last version's trials, logged each time). op-act-3: three trials good (0.75 to 1.6 ms of ~60), two bad, two unclear; op-act-4: none good, two bad, five unclear. Near the noise.
- With frame generation (600 s each): engine on 12.0 real, 23.9-24.6 shown; engine off 12.3 real, 24.4-24.8 shown. Delay 36-45 ms. Together no gain.
- Still only watching: pool copy-back, the command watcher. The gatherer is not steered, the drawing watcher is basic. Not complete.

**User's own run, 2026-12-03 17:28-17:48 (bench-profile, Steel LOW tier, free play, Operative Engine and frame generation off).** 11-12 FPS in minutes 4-11, 8.6 by minute 14, then 0.5-6.6 in the last 5 minutes; draws ~3500 -> ~8000, CPU preparing ~50 -> ~83 ms, card ~60 -> ~80 ms, dropped draws up to 2807. Single frames of 0.6-3.2 s at the end; cause not proven. Card power limit read 95 W after the run (35 W in the tests before); power cable off and on 17:26; not known what it drew in the run. Not the test scene: not comparable.

**Card at a 95 W limit (Turbo, charger), 2026-12-03 (w95-off-1, w95-act-1, w95-fg-1).** The card drew ~50 W at 2025 MHz, 94-100% busy, 67 C, no limit reported. Card time in the matching minutes (~3500-3650 draws): 57-59 ms against 60-61 at 35 W; 13.0-13.6 FPS against 13.3. No large gain. The ends of the runs differ from the 35 W ones (boat under way, 4000-4800 draws), so STEADY (11.4 and 9.8) is not comparable. w95-fg-1 ended after 172 s; the cause is not proven (the user said there was no point in finishing it), not counted.

**Smart server, first step: watch only (`VICTORY_SERVER=watch`, off; facts of each shader in `VICTORY_SERVER_FACTS=<file>`), 2026-12-03 (server-1, 480 s).** `server.rs`. Sees whether the CPU used a copied-back pool page by taking it out of the working set and asking later (no faults, no guards).
- Of 6.5 million page samples 95.3% were not used by the CPU before the next copy back. A page rule (not used 3 times) would leave out 93.7% and be wrong in 0.17% of all; the rule by shader 70.1% and 0.46%. 406 jobs, 67 never used. Own thread 1.6 ms a frame. 13.3 FPS, picture normal in one screenshot.
- Not seen: uses through another address of the same memory, uses by the card from title memory, memory outside the pool. Only a use before the next copy is counted.
- FPS gain of leaving copies out: not known. The old no-copy-back runs noback-a/b (POOL_MIRROR_BACK=0, picture broken, 0 copied back) showed no gain; see bench-history.csv.
- Acting needs care: a CPU write to a page whose copy was left out would send old bytes over the card's, and a wrong guess hands the title old data.
- Recorder's relay waits now noted (code; not re-recorded).

**Movement recorder and perfect-future test (#27, first two steps; `VICTORY_MOVES=<file>`, off), 2026-12-03.** `moves.rs`, `scripts/moves.mjs` (node). Records pages read / rewritten / written by the card, copies, file writes, card waits, and every dispatch with its constants, inputs and outputs. One minute (run moves-1, 453 frames, the opening boat cutscene, not free play):
- Pages read a frame 20,203: "as last frame" misses 2,468; "as any of the last 3 frames" misses 210 (1.0%), 2,932 uncalled for. CPU rewrites are hard: 393 a frame, the last-3 guess misses 149.
- Repeated compute (#44): 21.7% of dispatches are asked the same as a frame before, but by card time only 1.29 of the 20.6 ms the log names (the dearest, 3.84 ms, never); loose test 0.60, strict 0.00. Limits: one scene; about a quarter of the card's 75 ms is covered; signatures hold addresses and all constants, so equal outcomes can be missed; draws' unordered writes and clears not seen. Verdict: skipping unchanged compute is worth at most ~1-2 ms of these; #44 goes down the list.
- Still to build of #27: learn, score against the last-3 guess, act.
- Not tested: whether moving data early saves card time (the replay has no model of the card's time).

**Heat map blind spot found and fixed 2026-12-03:** the heap pass on its own thread (what shaders pick by index) never counted as reads, and those are possible reads of everything in the heap. Counted now (`heat::possible_read`). Result: cold on card 0 MB (was 384 / 311 moved), so nothing is moved off and parts 3 no longer slows the game: heatfix-3 10.6 against moves-off 9.7 in the same hour (control parts-4 10.4 earlier; runs vary this much, not a gain). It also means no free card room was found in buffers; a superset cannot tell which of them are really read. Placement by page stays off.

**Placement by page (#50, `VICTORY_PAGES=1`, off), 2026-12-03: built, does not work yet, slower.** `pages.rs`; parts by `VICTORY_PAGES_PARTS` (1 card copies made of tiles, 2 cold tiles moved off, 4 busy windows). 300 s runs, STEADY (compare only with each other): control (parts-4, nothing had room to move) 10.4; tiles alone (parts-1) 10.4, picture clean; cold tiles moved off (parts-3, 311 MB) 8.0, GPU 40 ms vs 7 of waiting, picture clean at one moment. **So the pages the heat map calls cold are used by the card; the "384 MB unused" guide above was wrong.** Likely why 256 MB of card buffers was slow too. Windows part (extra-192, pages-3, pages-2): the game freezes as the world loads; device lost in pages-3 (hung). Cause NOT found: suspects are retiring windows from another thread and the two-sided windows' writes. pages-1 ran out of shared memory (idle sweep blocked; fixed), pages-2 6.7 FPS and black. **Before more placement: the heat map must see every read (which path misses them is not known).** Not worth fixing the windows part first: on this card there is no room to move anything into.

Waiting on testers (steel-v3 zip of 2026-12-02 18:08 UTC, SAFE button): does SAFE reach the menu and the world on the Windows 10 PC (#42) and on the Radeon 8060S Linux PC (#43)? Whole logs asked for. Stage 2 goes on meanwhile.

Built 2026-12-02: SAFE tier; shared-RAM chips detected (`VICTORY_UNIFIED`: no pool mirror or card copies for title buffers); start report in the log. All five settings started for 100 s on the laptop. Not confirmed on a shared-RAM chip or Windows 10.
Memory runs (room-a/off/b, mirror 64 MB + 2500 MB cap): 10.6 / 11.3 / 10.4 FPS at 3238 / 3573 / 3218 MB: less memory used, not faster; two things were changed at once and the cap was not reached, so it does not settle whether spill slows the card.
## More to build (added 2026-12-02 from your spec)

32. Profile the allocator itself: time per allocation, mapping and gathering call; where commit charge goes.
33. Move more per-draw hooks to the GPU: compute passes that do what the submitting thread checks today.
34. Lossless compression of what is fed to the card (GPU decompression via DirectStorage; compressed copies of cold data).
35. Lower detail off-centre / far away (variable-rate shading where the card supports it; LOD bias by screen region).
36. VRAM fit planner: add up render targets, textures, copies and mirror tiles each scene, and choose texture cap and render scale so it all fits under the budget.
38. ~~The 4K targets~~ Measured 2026-12-02, ruled out: lists drawing into the 3840x2160 targets take ~0.45 ms a frame of ~61 ms (card meter marks, run wide-1). See Ruled out.
39. ~~The game's compute queue beside drawing~~ Re-tested 2026-12-02 with frame pipelining, ruled out: 11.8 / 12.4 / 11.8 FPS (on / off / on). See Ruled out.
40. Measured 2026-12-02 (pipes-1): time by pipeline is flat. Of 64.5 ms: the top 3 take 7.2 ms, the top 10 14.2, the top 48 32.8, over ~1,040 pipelines; the costliest (compute 8bbcbda6008eaa37) 3.3 ms. Fixing one shader cannot bring a big gain. Still open: bytes read per pipeline, and a run really under the memory budget. Was: **find what the card waits on.** Card time is spread over ~115 kinds of lists, no hot spot, and overlap did not help. Per-pipeline card time (`VICTORY_CARD_METER_PIPELINES=1`) for the costliest pipelines, then compare their bytes read with the card's bandwidth, to find translated shaders reading far more than they should.
42. Start-up crash +0xb5a5f8 (Windows 10 tester, every tier; D3D12Core.dll by hand did not help): cause unknown. Waiting for their run with heap hooks, arena upload, pool mirror and gathering off.
43. Graphics chips that share the PC's RAM (tester: Radeon 8060S, 27 GB, Linux/Proton, LOW): shared memory 9,448 MB of a 5,978 MB budget, texture uploads wait, exits. No such chip is detected in victory-gpu (no UMA check found), and the tiers pick by graphics memory only. To build: detect it, turn off copies that only move data between RAM and card memory (pool mirror first), count both budgets as one.
41. Re-test HIGH on a real 10 GB+ card: on the 4 GB laptop it runs out of graphics memory in the world (expected); the AMD tester also saw an early crash on HIGH, cause unknown until their log arrives.
37. Lighting: (a) a world-space light cache, so light is remembered per area of the world, not guessed from the screen; (b) depth-based ambient occlusion for corners and contact shadows; (c) the game's own ray tracing, rebuilt every N frames at low resolution (risky on 4 GB). First step: you name the symptom (dark indoors, flat, shifts when turning, night), plus a screenshot.

## Flicker, stutter and the two forks (2026-12-03)

Your asks: world and skin flicker, black skin, stutter, memory, and a deep look at longroad and Darner, with each good find made better than theirs. Flicker is counted by the pop watch (`VICTORY_POP_WATCH`, diag build): a "blip" is a 16x16 block that changes for one frame only.

| Item | Switch | Result |
|---|---|---|
| Stutter: 4 MiB spare upload buffers filled the spare store, so small uploads made new memory (131k a run, 218 s of waits) | small spares get their own store | 11,390 made, 30 s of waits; 11.8 -> 13.0 FPS (one run each) |
| Black skin: our threads translate lists out of order; uploads and heap refreshes now go in submission order (after Darner 623f176) | `VICTORY_THIN_UPLOAD_ORDER`, `VICTORY_THIN_HEAP_ORDER` (on) | skin right in the pictures; ~57 of 72 passes per 5 s had to be waited for (<=20 ms each) |
| Texture uploads first in each submission | `VICTORY_PRELUDE_UPLOADS=1` (now in Play-4GB and every tier) | with KEEP_SHOWN=2 and the orders: blip blocks per frame 2.42 -> 1.45 (popA vs popB) |
| A slot keeps its old texture until the new one is ready | `VICTORY_KEEP_SHOWN=2` (now in Play-4GB and every tier) | part of the line above |
| Small copy of the right texture instead of a blank or gray one (after Darner's "no neutral" tiny copies). Ours: a time limit per frame (6 ms), a cache by content, and the sharper old texture kept where it is the same kind | `VICTORY_TINY=2` (on), `VICTORY_TINY_MS` | same-run A/B: blip blocks -29%; slightly more small blur-to-sharp steps; frame time the same (ratio 0.996-1.004) |
| Buffer lookup by an index, not a walk (after Darner 1f84fae). Ours: asks outside every buffer need no lock (about 265,000 a second) | `VICTORY_FIND_INDEX` (on) | correct; the old walk never missed in our game, so it was not a flicker cause; FPS change not measurable (within ±3%) |
| Only the changed 4 KiB of a page go up (after Darner 8f9a6c0). Ours: each copy tracks whether looking saves anything and stops looking where it does not | `VICTORY_TAKE_BLOCKS` (on) | FPS change not measurable (within ±3%) |
| Fixes in the upload worker (newer refreshes kept, failed copies retried) and REPLACED waits (after Darner cc3a00d, 3b2560f) | — | no crashes since |
| Crash fixed: aliasing barrier on a texture that is not placed | — | 0x80070057 gone |
| Skip a GPU wait when nothing was recorded since the last one (after Darner QUIET_WAITS/WAIT_SHARE). Ours: decided at the list itself, so no work can be missed | `VICTORY_QUIET_WAITS` (on) | 30-100 of ~700 waits a frame skipped; same-run A/B frame time 0.991 vs 1.009 (about -1.5%, ~1 ms) |
| Upload buffers made ahead on a helper thread (after Darner `reserve`). Ours: woken when the stock runs low, stops near the memory limit | `VICTORY_CHUNKS_AHEAD_MB=64` (on) | list threads made 4 MiB buffers 858 times (2.6 s of waits) instead of 8,482 (23 s) in 400 s |
| Pop watch counted nothing in the world (it skipped composited frames and 10-bit pictures) | — | fixed; all counts above are after the fix |

Measured, not adopted:
- Cutting lighting, effects or texture size: no FPS gain (half-rate lighting was worse). Ray tracing is off.
- Delaying the sound (`VICTORY_AUDIO_DELAY_MS`): has no effect; the game does not play through the path we hook. Darner has no fix either. Most likely cause: the low frame rate.

- Small savings stacked (2026-12-04): MIRROR_FOLD=1 + TITLE_PRIORITY_MAX=0 + NONCOHERENT_NO_BACK=1 + CARD_AWAKE=0 on top of the defaults: 12.7 and 12.0 FPS against 11.9 and 12.7 without (400 s each, alternated). No gain together; not adopted.
- Pre-warming shaders: already done. 0 programs are built during play (disk cache); the slow start is the world streaming in (up to 58 MB of copies a frame while loading).

**Memory saver (2026-12-04), after Darner's page buffers (`PAGE_BUFFERS=3`).** `sparse.rs`, `VICTORY_SPARSE_WINDOWS=1` (off by default).
- First measured what it could free (`VICTORY_ZERO_CENSUS=1`, empty-page count every 30 s). Run zeros-2 and sparse-off-1: windows the card reads from PC memory 1.3-3.1 GB, about half of it pages of zeros (0.6-1.5 GB). PC-side mirrors of card copies: 578 MB, 465-500 MB of it zeros (not touched by this port yet).
- How it works: a big window (1 MB+) that would be one buffer in PC memory becomes a reserved buffer. A 64 KB piece gets memory only when non-zero bytes are written into it. Refreshes write straight into that memory, with no CPU-side copy. The first time shaders write the window, it becomes an ordinary full copy for good.
- Ours differs from Darner's in two ways. (1) A piece that gets memory is filled only with the bytes asked for, not the whole piece from game memory. (2) Each window owns its memory blocks (256 KB each) and they go when the window goes. Shared 64 MB or 4 MB blocks were tried first: leftover pieces kept them half empty, so 600 MB was wasted and nothing was saved (runs sparse-3, sparse-4).
- Bugs found on the way: windows were never let go (the saver held one more link to the buffer, and the let-go check counted links). Fixed.
- Result (240 s runs): shared memory 4.21 GB with it on (sparse-6), 4.56 and 4.76 GB off (sparse-off-2, sparse-off-1): **0.35-0.55 GB less**. STEADY 10.2 FPS on, 10.5 and 11.0 off: inside the noise. About 28,000 tile-mapping calls in 4 minutes, ~1 ms a frame of the submitting thread.
- Not proven safe: one of six runs (sparse-5) ended after 2.5 minutes with no error in the log and no crash record. Not seen again. Needs a long run before it goes on by default.
- Smaller than Darner's 2.3-2.9 GB because this scene has 1.3-3 GB of such windows, not their 7.6 GB.

**Card time by kind of shader (run deep-2, 68 ms of card time listed per frame):** compute 37.2 ms (230 programs), mesh+pixel 16.1 ms (103), vertex+pixel 7.0 ms (46), depth-only mesh 2.3 ms (21). The game names no program as lighting, culling, animation or effects; they show only as code numbers. Most of that work is compute. Re-using or skipping it was measured before: drawing passes at most 0.3 ms (#53), compute at most 1-2 ms (#44). Shader compile options: none gave a real gain (the "with" half of each test is ~1.4 ms faster even when 0 shaders change, so the measured gains are the order of the test).

**NVIDIA tuning in the launcher (2026-12-04).** Each tier was made for the 4 GB laptop. Now `launcher/Steel.ps1` asks `nvidia-smi` for the card's name, memory, generation (compute capability) and power limit (current and highest), and adjusts the tier to fit (tier version 10, so saved tiers are applied again).
- **6 GB or more:** the whole pool mirror goes on the card, when it fits in a quarter of the card's memory.
- **5 GB or more:** LOW's 3,000 MB memory cap is dropped.
- **8 GB or more:** heat placement is on.
- **Warnings:** no mesh shaders (generation below 7.5), no ray tracing on GTX cards, and a power limit under 60% of the card's highest. The laptop shows "35 W of its 95 W".
- **Your laptop:** settings unchanged, only the power warning is new.
- **Tested:** detection and these rules, on this laptop and on four pretend cards (RTX 4070 12 GB, RTX 3060 Laptop 6 GB, GTX 1660 Super, GTX 1070). No game run on a bigger card yet.
- **Also fixed:** the detected card's name came from Windows' list, which caps card memory at 4 GB. Now it comes from the NVIDIA driver.

Still open, in order:
1. Memory saver: a long run to settle the one early stop; then the PC-side mirrors of card copies (465-500 MB of zeros); then on by default.
2. Startup: black screen and slow first minute (preload shaders and textures).
3. (Measured 2026-12-04, see above.)
4. Profile-guided build (Darner 88884ee): needs the llvm-tools download.
5. A long run (17+ min) to check memory growth.

## Ruled out (measured) or blocked

| Item | Why |
|---|---|
| Card pools (BAR) for the 185 MiB reservation | its copying is all the descriptor heap (hooks took it); the write-combined part copies nothing |
| Pipeline prewarm for dropped draws | wrong diagnosis: 0 pipelines being made; drops are the ray-tracing builder and binds |
| Per-resource sync | not needed in this design |
| `VICTORY_POOL_MIRROR_BACK=0` (no copy-back) | breaks exposure (black, then washed-out frames) |
| No guards (`VICTORY_NO_GUARDS=1`) as ported | the game never reached the world |
| Four optional shader rewrites (`SHADER_OPT=127`, uniform loads, LDS batch, legacy mul) | no gain (card 59-60 vs 57 ms) |
| Measured spreading (`VICTORY_WIDE_ADAPT=1`) | no difference |
| Mirror sweep inside the submission's one asking | no gain (cost moved) |
| Title motion vectors from the render-target census | the target found is not motion (fit 0.05-0.11) |
| Direct card reads of aliased memory (`VICTORY_PORT_HIGH`) | D3D12 refuses tile mappings into heaps over our memory; Linux only (VIctory-xmem) |
| Card pools / copy-back-free mode as SandBar ships them | different bottleneck and fork; see above |
| Heat map + card fit in the LOW tier | cost ~0.5 FPS, no gain on a 4 GB card (fit-a2/a3 vs fit-c2/c3, Dec 2). Off in tiers, switches kept; test on a card with room |
| 8 MB texture blocks (`VICTORY_POOL_BLOCK_MB=8`) | free space in blocks went up (218 -> 245 MB), not down (fit-d2) |
| Dead render-target reclaim (`VICTORY_TARGET_SWEEP=1`) | reclaimed 0 (fit-d2) |
| Resolution as the card lever | 0.6 -> 0.5 render scale saved only ~6 ms of card time earlier; most card time is fixed compute |
| Shrinking the 3840x2160 targets (ledger #38) | their lists cost ~0.45 ms a frame of ~61 (card meter marks `!target` / `!depth`, run wide-1); the memory (125 MB) does not limit the card either |
| Compute queue beside drawing (`VICTORY_COMPUTE_QUEUE=3`), re-test with pipelining | 11.8 / 12.4 / 11.8 FPS (cq3-a / cq0-b / cq3-c, Dec 2); lists stretch (card sum 60 -> 66-69 ms), frame unchanged. Why is not measured (bandwidth is a guess) |
| Pinning render scale above 0.7 | 0.74 and 0.75 ended early on the laptop, cause not known; no longer pinned, as a precaution |
