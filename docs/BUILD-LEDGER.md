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

~13 real fps (from ~7.5 at the start of Steel, ~11-11.9 before the mirror). The **graphics card is the
limit** (~56-60 ms a frame, 3.5 GB used against a 2.9 GB budget); the **submitting thread** is next (~49 ms,
overlay "SUB"). Released: steel-v2 (`gh release steel-v2`). **Not yet released:** everything from
`f3371ed` on (local commits; publish as steel-v3).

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
29. Publish steel-v3 (everything since f3371ed).
30. Benchmarks from an open-world save (only ~74 s of 8 minutes is the world today).
31. Tester runs on MID and HIGH PCs.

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
