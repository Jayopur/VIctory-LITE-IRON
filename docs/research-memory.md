# Memory and VRAM research for 4 GB laptops

Research notes for making VIctory-LITE faster on a 4 GB NVIDIA laptop GPU
(the reference machine: RTX 3050 Ti Laptop 4 GB, Ryzen 7 5800H, 16 GB RAM,
Windows 11, NVMe). Written 2026-11-30. Nothing in the code was changed.

Measured on that machine before this research: about 4 FPS, the 3D engine
about 78 % busy, 3.4 GB of local VRAM plus 4.7 GB of non-local (system RAM)
GPU memory in use, about 11.7 GB of the emulator's own private memory plus
about 7.6 GB of title memory, system commit near its limit, CPU threads mostly
waiting.

Labels used below:

- **Repo:** *yes*, *partial* or *no*, with `file:line` and the switch.
- **Profile:** whether `Play-4GB-VRAM.cmd` turns it on.
- **Effort:** S (hours to a day), M (days), L (weeks).

---

## Executive summary

1. This machine's dGPU link is almost certainly **PCIe 3.0 x8**, about 7.9 GB/s theoretical. The 5800H has no Gen4, and laptop GPUs get 8 lanes. That is half the bus of the GTX 1650 desktop the profile was tuned on. Every byte the card reads from system memory costs about twice as much here.
2. 3.4 GB local plus 4.7 GB non-local means the card is full. Part of the 4.7 GB is likely WDDM **demoting** our VRAM allocations to system memory. Microsoft calls demotion an "extreme last resort" and says over-budget processes get "intermittently frozen". yuzu fixed the same stalls by keeping roughly 2 GB of a 4 GB card free.
3. 11.7 GB private plus 7.6 GB title memory is more than 16 GB of RAM, so **host paging** is probable. That fits threads that "mostly wait".
4. The cheapest wins are config only: (a) stop the texture queue at 85-88 % of budget instead of 94 %, or set a fixed `VICTORY_TEXTURE_BUDGET_MB`. (b) Use the room that frees to move bus-read data into VRAM with `VICTORY_CARD_WINDOWS_MB`. The same idea with `VICTORY_CARD_BUFFERS_MB` gave +28 % on a GTX 1650. (c) Cut host RAM: `VICTORY_LIBRARY_IDLE_MS`, `VICTORY_TEXTURE_STAGE_MB`, a smaller iGPU carve-out, and a big pagefile.
5. Measure before coding. Log demoted bytes (non-local in use minus what we allocated there ourselves), hard faults per second, and PCIe throughput.
6. Code worth doing next: demotion-aware admission, a residency-priority policy, a diagnostic for aliased render targets, dropping duplicate CPU-side copies, and staging without persistent per-texture buffers.
7. Long term: host-side aliasing of render targets the title places in the same memory, sampler-feedback residency in place of the fixed `TEXTURE_MAX_DIM` cap, and narrower render-target formats.
8. Little value here: GPU decompression (GDeflate), BCn recompression (the console's textures are already BCn) and the ReBAR switches (likely unsupported on this laptop; one log line tells).

---

## 1. Where the bytes are and why they hurt here

### 1.1 How the layer splits memory today (from the code)

| Pool | What lives there | Where in the code |
|---|---|---|
| Local VRAM, DEFAULT heaps | Render targets, depth and UAV textures (one committed resource each); textures the title fills (pool blocks of `VICTORY_POOL_BLOCK_MB`, or committed); "card" copies of title buffers of at least `VICTORY_CARD_BUFFERS_MIN_KB`, up to `VICTORY_CARD_BUFFERS_MB` in all | `resource.rs:2821-2880`, `pool.rs:654-675`, `shadow.rs:408-468` (`card_room_for`), `host.rs:9771` (`uav_buffer`) |
| Non-local, CUSTOM write-back L0 heaps (system RAM the GPU reads and writes over PCIe) | Host copies of title buffers not on the card; "windows" of title memory outside buffers (512 KiB grid in the profile); CPU sides of card copies when not using the plain heap | `host.rs:9625-9683` (`shared_buffer`), `shadow.rs:470-548` |
| Non-local, UPLOAD heaps (write-combined system RAM) | Texture staging (per-texture, persistent until idle), list scratch chunks, send buffers | `texture.rs:35-100,471-553`, `host/send.rs:120-150` |
| Plain host heap (private RAM, not GPU-visible) | `CardCpu::Cpu` CPU side of card buffers, snapshots, journals, descriptor mirrors, pipeline library | `shadow.rs:108-115,260-270` |
| Title memory (pagefile-backed sections and private allocations) | The console's unified memory: about 7.6 GB here | `crates/victory-hle/src/modules/xmem.rs:700-800` |

The layer already does what most emulators do:

- Write watching (`MEM_WRITE_WATCH`) plus read-only guards on views, in 64 KiB units with 4 KiB parts (`watch.rs:1-60`, `watch.rs:2651`).
- Hashing on the card for shader writes (`shadow.rs:4430-4450`).
- Idle eviction of texture copies (`resource.rs:2296-2470`) and budget polling (`host.rs:9540-9580`).
- Admission control for textures (`resource.rs:1857-1880`).
- Static top-mip dropping (`resource.rs:1476-1515`, `texture.rs:895-950`).
- Upload-ahead on copy queues (`texture/ahead.rs`).

### 1.2 Why this laptop is worse than the desktop the profile was tuned on

- **Bus.** Cezanne (5800H) has 16 PCIe 3.0 lanes and gives 8 to graphics. Users report x8 3.0 links on such laptops [S1][S2]. PCIe 3.0 x8 is 7.88 GB/s per direction before protocol overhead, about 7.2 GB/s in practice [S3]. The GTX 1650 desktop reference (Ryzen 5 5500, also Gen3) has an x16 link, so twice that. Check the real link in GPU-Z (under load) or HWiNFO.
- **What crosses the bus each frame.**
  - Shader reads of L0 windows and of small buffer copies. The code's own comments: windows were "two thirds of the PC memory the card shares" (`shadow.rs:472-476`), and one skinning dispatch reading from L0 took 1.8 ms. These loads are latency-bound, so a narrower link hurts even more than bandwidth alone suggests (`shadow.rs:147-151`).
  - Demoted VRAM allocations, which the card then reads in place.
  - Uploads: texture staging, dirty ranges of card buffers, scratch.
  - Read-backs: landings, texture read-back.

  AMD notes that shaders reading upload heaps "can run slower" because the reads cross PCIe [S4]. Microsoft warns that "the wrong resource in system-memory can severely impact frame rate" [S5].
- **Budget overrun.** With 3.4 GB local in use, the card is at or past its budget. The process budget on a 4 GB card is usually 3.5-3.8 GB; on an Optimus laptop the desktop compositor runs on the iGPU, so the dGPU budget is near the top of that range. Microsoft: a process over budget "will be intermittently frozen", and demotion to system memory is an "extreme last resort" [S5]. D3D12MA lists demotion among the bad outcomes of over-allocating [S6]. The layer's admission rule lets textures fill up to 94 % of budget plus room kept for targets (`resource.rs:1857-1880`, `Play-4GB-VRAM.cmd`). Render targets and card copies are then made with no room test (`resource.rs:1883-1915` comments). Spikes past 100 % are therefore expected at scene changes.
- **Host RAM.** 11.7 GB private plus 7.6 GB title memory is about 19 GB of commit on a 16 GB machine. Windows also lets the GPU use only up to half of physical RAM as shared memory [S7]. That makes the shared budget 8 GB, and 4.7 GB of it is already used. An AMD iGPU also reserves a UMA carve-out (often 512 MB to 2 GB on "Auto") that the OS never gets back [S8].

### 1.3 What a translation layer cannot change

- **The title's memory map.** It sized its streaming pools, render-target set and LOD for a Series S (8 GB of the 10 GB GDDR6 is for games [S9]). It allocates and streams into that memory whatever the PC has. The layer can only decide which host copies exist, where they live and at what resolution.
- **Its passes.** The pass structure, shadow cascades, volumetrics and resolution logic are the title's. They change only through title-specific patches (`victory-loader/src/hooks.rs`, as the render-scale patch does) or by skipping pipelines (`VICTORY_SKIP_PIPELINES`).
- **Bus-bound designs.** Some costs are structural to emulating unified memory on split memory. What both processors write must be noticed and moved (`docs/findings.md`, "The one idea behind most of it"). A smaller budget can only move that work around.

---

## 2. What other projects do (and how VIctory-LITE compares)

| Project | Technique | Notes | VIctory-LITE |
|---|---|---|---|
| **yuzu** (Switch) | Texture/buffer "Reaper" GC; under pressure keep everything in VRAM and leave headroom instead of spilling to system RAM; on 4 GB cards about 2 GB always free is intentional | Spilling went system RAM, CPU, PCIe, GPU, with "high latency" [S10][S11] | *partial*: idle eviction exists (`resource.rs:2296`, `host.rs:150-207` `vram_keep`), but admission runs to 94 % and spilling is not detected |
| yuzu | ASTC recompressed to BC3 (4x smaller than RGBA8) or BC1 (8x), on the CPU | Only for ASTC, which desktop GPUs lack [S10][S12] | *not applicable*: console textures are already BCn, and BCPack is unpacked to BCn (`victory-formats` bcpack, `dstorage.rs:12-18`) |
| yuzu | Buffer cache with a 4 KiB dirty bitmap per buffer; page-indexed flat lookup | [S13] | *yes*: 64 KiB pages with 4 KiB parts (`watch.rs:38-60`, `VICTORY_PAGE_PARTS`, default on) |
| **shadPS4** (PS4) | Bit-based 4 KiB page tracker; one owner per page; plans to map GPU memory straight into the guest address space (`VK_EXT_map_memory_placed`) to avoid dirty tracking | Placed mapping notes that host-pointer import (`VK_EXT_external_memory_host`) restricts memory types and can be slow [S14][S15] | *partial*: `VICTORY_INPLACE` opens title memory as a D3D12 heap (`OpenExistingHeapFromAddress`, `inplace.rs:1-90`); off by default and in the profile; such heaps are L0 (system RAM) |
| **Xenia** (Xbox 360) | One 512 MB GPU buffer mirroring guest physical memory, page-granular validity, access-violation watches, sparse host allocation in 4 MB chunks, GPU-written pages tracked separately | [S16] | *yes, by other means*: write watch plus guards, per-copy journals |
| **RPCS3** (PS3) | Texture cache notified of CPU writes through read-only or no-access locks; optional colour/depth read-back ("Write Color Buffers") | Read-back costs speed and is per-game [S17] | *yes*: guards (`watch.rs`); read-back of written textures `VICTORY_TEXTURE_BACK=1` (profile on) |
| **Dolphin** (GC/Wii) | Texture identity by sampled hash ("texture cache accuracy": fast hashes about 1 KB per texture); ubershaders plus async compile ("hybrid") | [S18][S19] | *yes*: hashes plus guards (`texture.rs:1369` `VICTORY_TEXTURE_GUARD`); pipeline workers and cache for compile stalls (`VICTORY_PIPELINE_WORKERS`) |
| **Ryujinx** | Least-used texture auto-delete cache | [S20] | *yes*: `let_go_idle` |
| **Vita3K** | Unified memory, "memory mapping" methods that need GPU support | [S21] | *partial*: `VICTORY_INPLACE` |
| **Kyty / KytyPS5**, other PS5 work | Early; no published memory techniques found | [S22] | none |

No public Xbox One or Series X|S emulator with documented memory techniques was
found apart from the VIctory family, and XCL, which the README credits as read
for behaviour only.

Takeaways for this layer:

- **Avoid spilling at almost any cost.** Every project that targeted 4 GB cards ended up keeping headroom.
- **Mirror unified memory as closely as possible.** Xenia's single mirror buffer and shadPS4's placed mapping both cut tracking cost. On a discrete PC GPU, though, the mirror's reads cross the bus. That is a bad trade on PCIe 3.0 x8, and VIctory's "card" copies with change upload are the better fit for this laptop.

---

## 3. Console memory and IO, and what can be emulated with less memory

- **Velocity Architecture** (Series X|S) = NVMe SSD, hardware zlib and BCPack decompression, DirectStorage, and Sampler Feedback Streaming (SFS). Microsoft claims SFS gives "an effective 2.5x multiplier on average" on memory and SSD throughput [S23][S24].
- **SFS on PC.** Sampler feedback (D3D12, `OPTIONS7`, tier 0.9/1.0) writes MinMip or MipRegionUsed maps. Streaming pairs each reserved (tiled) texture with a feedback map and a MinMip clamp map. Microsoft recommends tiled resources tier 2 as a base; maps are a few hundred bytes; about 99 % of feedback writes can be dropped stochastically [S25]. Ampere has tiled tier 3 and sampler feedback 1.0. The layer already has the reserved-texture half: `tiles.rs` (`VICTORY_LEVELS_ON_DEMAND`, off) maps 64 KiB tiles level by level. The feedback half is missing (only replay records `CreateSamplerFeedbackUnorderedAccessView`, `replay/record.rs:997`).
- **Using SFS in the layer.** The title does not drive SFS itself here: its textures are plain BCn in title memory. The layer could add sampler feedback to its own host copies. It would instrument texture samples in translated shaders and keep only the touched mips resident, in place of the global `TEXTURE_MAX_DIM=512`. That is research-grade work (shader rewriting of every sample, per-draw feedback binding). Its benefit is mostly quality at the same VRAM (sharp where looked at), not lower VRAM than the current cap.
- **DirectStorage plus GDeflate** gives GPU decompression on any SM 6.0 GPU [S26][S27]. The title calls the console's DirectStorage (`dstorage.rs`), and the layer inflates zlib and unpacks BCPack on CPU workers into **title memory**, because the title's CPU and GPU both read it there. GPU decompression would add VRAM and bus traffic (decompressed bytes going back to title memory) and the CPU is not the bottleneck. Low value.
- **BCPack, Kraken and Oodle Texture** are distribution formats. Oodle Texture RDO output is plain BCn, decoded at load [S28]. None of them lowers resident memory.
- **Mesh shaders** are already required (README). No memory angle.

---

## 4. PC porting practice, reversed

| PC scalability lever | What it saves | What the layer can do |
|---|---|---|
| Texture quality = drop top mips (UE `r.Streaming.MipBias`, pool size) [S29] | Texture VRAM, about 4x per mip level | Done: `VICTORY_TEXTURE_MAX_DIM=512`, `_AUX=256`, `VICTORY_TEXTURE_PRESSURE_CAP=1` (`resource.rs:1442-1515`) |
| Dynamic or lower resolution | Bandwidth; memory only if targets are allocated smaller. Engines allocate DRS targets at **maximum** size and render to a sub-viewport [S30][S31] | `VICTORY_RENDER_SCALE=0.5` patches the title's DRS scale (`hooks.rs:107-150`): likely **saves GPU time, not target memory**. `VICTORY_DISPLAY_MODE` changes the size the title allocates for (`dxgi.rs:230-250`). Measure `targets_mb` (`VICTORY_VRAM_STATS`) at 1920x1080 and 1600x900 |
| Transient render-target aliasing (frame graphs) | Large: Frostbite's FrameGraph aliases transient targets and "saved tons of GPU memory" [S32] | **No.** Each title texture the host writes gets its own committed resource (`resource.rs:2856-2870`, `hand_out_resource` `resource.rs:3007-3060`), even when the title placed several in the same memory. See C3 |
| Residency priorities, budget events, MakeResident/Evict [S5][S33] | Keeps hot data from being demoted | Budget polling *yes* (`host.rs:9540`); `MakeResident` only to wait for new memory (`host.rs:244-345`); **no** `SetResidencyPriority`, **no** budget-change event |
| Placed resources in heaps, sub-allocation [S6][S34] | Fragmentation, allocation cost | *yes* for small textures (`pool.rs`); NVIDIA prefers committed resources for uncompressed resources [S34] |
| GPU upload heaps (ReBAR) [S4][S35] | Skip staging copies; CPU writes straight to VRAM | Code exists (`host.rs:9686-9760`, `VICTORY_WINDOWS_BAR_MB`, `VICTORY_SEND_BAR`) but needs ReBAR, which RTX 30 laptops support only per model [S36]. Check the log for `card memory the CPU maps supported=` |
| Lower-precision targets (R11G11B10F for RGBA16F) | Target memory up to 2x | **No**; must preserve title semantics |

On what consumes VRAM in a modern open world: in this layer's own
measurements on a 24 GB card (Series X profile), render targets were 2.2-3.1 GB,
host copies of streamed textures 4.3-5.5 GB (2.2-3.0 GB of that in unmapped
levels before `VICTORY_HELD_LEVELS`), and buffer card copies about 0.5-1 GB
(`resource.rs:1883-1900`, `tiles.rs:5-14`, `shadow.rs:375-395`). On the 4 GB
profile, textures are capped hard, so **render targets are probably the largest
single item** and the least compressible. That makes C3 (aliasing) and B4
(display mode) the main structural levers.

---

## 5. NVIDIA 4 GB laptops under WDDM

- The budget comes from `QueryVideoMemoryInfo`. Respond to `RegisterVideoMemoryBudgetChangeNotificationEvent` [S5][S33]. NVIDIA: put the highest residency priority on GPU-written resources (RT, depth, UAV); evictions cost nothing until memory is reused [S33].
- **Default priorities.** Windows already puts RT/DS/UAV heaps in a HIGH bucket and everything else at NORMAL [S5]. VIctory's card buffers are UAV buffers (`host.rs:9771-9790`), so they are already HIGH by default. Explicit priorities are therefore mainly useful for *lowering* cold data (idle texture blocks, staging) and raising a few critical heaps to MAXIMUM. Unreal saw worse performance under pressure when its priority call was a no-op [S37].
- **Shared memory** is at most half of physical RAM: 8 GB here [S7]. Everything in L0 or UPLOAD heaps, plus demoted VRAM, counts against it and against commit.
- **PCIe.** Use GPU-Z for link width and generation under load; Nsight Systems "GPU Metrics" plots PCIe throughput on Turing and later [S38].
- **Hybrid graphics.** Without a MUX, finished frames go through the iGPU. dGPU-only mode (MUX or Advanced Optimus) gains 0-30 % depending on the title; tests disagree [S39]. At 4 FPS the copy is small, so expect little, but it is free if the laptop has it. Also set `victory.exe` to "High performance" in Windows Graphics settings (README troubleshooting).
- **UMA carve-out.** Set the AMD iGPU's frame buffer to its minimum (often 512 MB) if the BIOS offers it; AMD suggests 1-2 GB only for iGPU gaming [S8]. That returns RAM to commit.
- **ReBAR.** RTX 30 laptops support it only where the laptop maker enabled it [S36]. Without it, `D3D12_HEAP_TYPE_GPU_UPLOAD` is unsupported and the layer falls back by itself (`host.rs:9686-9706`).

---

## 6. Ranked candidates for this machine

Impacts are estimates from the reasoning given, not measurements. Confirm each
with the diagnostics in A1.

| # | Technique | In repo? | Expected impact on a 4 GB laptop | Effort | Risk | Implementation sketch |
|---|---|---|---|---|---|---|
| 1 | **Measure demotion, bus and paging** (A1 plus C1) | *partial*: `VICTORY_VRAM_STATS` logs local/shared use and our parts (`resource.rs:2205-2260`, profile on); `VICTORY_MEM_REPORT` (`memreport.rs:48`, off) | Enabling: tells whether 1-5 below are worth it. Zero FPS by itself | S | None | Config now. Code (C1): add `demoted_mb = shared_used - (shadow live L0 + windows + staging + scratch + send + snapshots)` to `log_vram_stats` |
| 2 | **Keep VRAM under budget with headroom** (stop spilling) | *partial*: `VICTORY_TEXTURE_ROOM_PERCENT` (`resource.rs:1944`, profile 94), `VICTORY_TEXTURE_BUDGET_MB` (`resource.rs:1851`, unset), `VICTORY_CARD_ROOM_FOR_TARGETS_MB` (`resource.rs:1905`, profile 1024) | If demotion is happening: **large** (removes system-RAM reads of RT/buffers and over-budget freezes, the yuzu lesson). If not: neutral. Costs some texture sharpness and pop-in | S (config) | Low | Try `VICTORY_TEXTURE_ROOM_PERCENT=85`, or a fixed `VICTORY_TEXTURE_BUDGET_MB` of 800-1200; set `CARD_ROOM_FOR_TARGETS_MB` to the measured `targets_mb` |
| 3 | **Move bus-read windows into VRAM** | *yes, off*: `VICTORY_CARD_WINDOWS_MB` (`shadow.rs:470-488`, profile 0) | **Medium to high FPS** on PCIe 3.0 x8. Same mechanism as card buffers, which gave +28 % on GTX 1650 (profile comment) and 50.5 to 4.5 ms on one list (`shadow.rs:141-145`). Costs that much VRAM, so pair with #2/#4 | S (config) | Low (windows are never shader-written, `shadow.rs:476-480`) | A/B 128, 256, 384 MB. Windows go to the card only while 20 % of budget is free (`shadow.rs:482-485`): if VRAM is full this does nothing, so do #2 first |
| 4 | **Smaller render-target allocation** | *partial*: `VICTORY_DISPLAY_MODE` (`dxgi.rs:238`, profile 1920x1080); `VICTORY_RENDER_SCALE` (`hooks.rs:69`) | If targets scale with the display mode: 1080p to 900p is about -30 % target memory (pixel count) and frees room for #3. Unknown until `targets_mb` is compared | S | Medium (the README warns of a "1280x720 display-mode trap", cause not documented; UI may scale) | Test `1600x900`; keep `RENDER_SCALE` so the 3D scene stays at about the same internal resolution |
| 5 | **Cut host RAM and commit so nothing pages** | *partial*: `VICTORY_LIBRARY_IDLE_MS` (`pipeline/library.rs:385`, profile 120000), `VICTORY_TEXTURE_STAGE_MB` (`draw.rs:2583`, profile 256), `VICTORY_INPLACE` (`inplace.rs:89`, off) | If hard faults are high: **large** (paging stalls every thread). README credits `LIBRARY_IDLE_MS=15000` plus pool trims with 1.0-1.3 GB less shared memory | S | Low to medium | Profile: `LIBRARY_IDLE_MS=20000`, `TEXTURE_STAGE_MB=128`. System: iGPU UMA at minimum, 32 GB pagefile on NVMe, no browser. Experiment: `VICTORY_INPLACE=1` with `VICTORY_INPLACE_MB=1024` |
| 6 | **Demotion-aware admission and eviction** | *no*: `room()` and `vram_keep()` see local use only (`resource.rs:1857-1880`, `host.rs:150-207`) | Medium: stops textures refilling the card while our own targets are demoted; automates #2 | S-M | Low | In `resource::room` and `host::vram_keep`, add C1's `demoted` bytes to `used`; in `residency::refresh` treat `demoted > 64 MB` as pressure (shrink `prefetch_limit`, run `let_go_idle` with a short idle time) |
| 7 | **Residency priority policy plus budget event** | *no* (no `SetResidencyPriority`, no `RegisterVideoMemoryBudgetChangeNotificationEvent`) | Small to medium; only matters when over budget. Defaults already favour RT/UAV [S5] | S | Low | `ID3D12Device1::SetResidencyPriority`: MAXIMUM for RT/DS made in `resource.rs:2864`, card buffers (`host.rs:9771`), card windows; LOW for pool blocks with no recent use (`pool.rs:654`) and upload/staging. Register the budget event on the adapter in `host.rs` and wake the sweep (`residency::refresh`) on it |
| 8 | **Aliased render targets: diagnostic, then host aliasing** | *no* (`TARGETS_AT` keyed by start address, `resource.rs:1561`, `3048`) | Unknown, potentially **hundreds of MB to >1 GB** if the title aliases transient targets, as console engines commonly do [S32] | S (diagnostic), L (aliasing) | Diagnostic none; aliasing high | Diagnostic: per frame, sum of live host-target bytes vs the union of their title ranges. Aliasing: per title memory region holding placed targets, one `ID3D12Heap`; place host targets in it at offsets derived from a host-side allocator keyed by title range; emit `ALIASING` barriers (helper exists, `host/place.rs:167`) when a different resource at an overlapping range is first used in a list; treat first use as discard or clear |
| 9 | **No duplicate CPU side for card copies and windows** | *partial*: CPU side is a plain heap `Box<[u8]>` (`shadow.rs:108-115`, `VICTORY_CARD_CPU_HEAP`), still a full copy | Medium RAM: up to `CARD_BUFFERS_MB` (512 MB) plus windows' CPU sides; less paging and commit | M | Medium (`send_changed`, dword diffs, relies on the old bytes) | Keep a 16-byte hash per 4 KiB part in place of the bytes; on a write-watch hit, hash title memory and send changed parts straight from title memory into the send ring (`host/send.rs`) |
| 10 | **Transient texture staging** | *partial*: staging per texture, kept until idle (`texture.rs:471-553`) | Small to medium in shared memory and RAM; also cuts `pool_stage_mb` | M | Medium (staging hash is used to skip re-uploads) | Keep only the hash of the title bytes per texture; detile into a per-frame upload ring and release after the fence. Later: copy raw tiled bytes and detile in a compute shader on the copy target |
| 11 | **Levels on demand** | *yes, off*: `VICTORY_LEVELS_ON_DEMAND` (`tiles.rs:75-105`), `VICTORY_LEVELS_MIN_KB` | Low at `MAX_DIM=512` (capped textures are mostly under the 1 MB floor); `HELD_LEVELS` (on) already drops unheld levels | S (config) | Medium (tiled mappings add queue work) | Only if `MAX_DIM` is raised; then test `LEVELS_ON_DEMAND=1` |
| 12 | **Sampler-feedback residency for host copies** | *no* | Same VRAM, better sharpness than a static cap; not a VRAM cut below today's cap | L | High | Translator emits `WriteSamplerFeedback` beside sampled loads (`victory-shader`); feedback maps per hot texture; `tiles.rs` maps levels; MinMip clamp via view `MostDetailedMip` or `ResourceMinLODClamp` |
| 13 | **Narrower render-target formats** | *no* | Up to 2x on affected targets | L | High (precision, alpha semantics, UAV formats) | Only for targets proven never to read alpha or need the range, via a per-pipeline census; `target_format` in `resource.rs` |
| 14 | **dGPU-only display, power** | n/a | 0-10 % | S | None | MUX or Advanced Optimus dGPU mode; mains power and the vendor's performance profile |

Not recommended for this machine:

- **GDeflate / GPU decompression.** See section 3.
- **BCn recompression.** Textures are already BCn. Only uncompressed title-filled textures could gain, and those are mostly UI, which the cap skips on purpose.
- **ReBAR switches** `VICTORY_WINDOWS_BAR_MB` and `VICTORY_SEND_BAR`, unless the log says `supported=true`.
- **`VICTORY_MEMORY_CARD_MB` > 0.** It is for ray-tracing structures, which are skipped here.
- **`VICTORY_KEEP_SNAPSHOTS`.** With `CARD_BUFFERS_MIN_KB=64` few copies stay in L0, so it saves little and is unsafe by its own comment (`shadow.rs:2668-2690`).

---

## 7. Quick config-only wins (try in this order, one change per run)

Run each for the same route and compare FPS and the `vram breakdown` line
(`VICTORY_VRAM_STATS=1`, already on). Override in the Launcher's Variables
column or with `set` before running `Play-4GB-VRAM.cmd`. The profile only sets
values that are not already defined.

### A1. Diagnostics (no FPS change)

- Set `VICTORY_MEM_REPORT=1`. It writes where the process's memory goes (`memreport.rs`).
- In the `vram breakdown` line, compare `shared_mb` with `shadow_live_mb + pool_stage_mb + scratch_mb`. A large gap means demotion, or memory the line does not name.
- In Windows Resource Monitor, look at **Hard Faults/sec** for `victory.exe` and at Commit (KB). Sustained hard faults during play mean host paging (#5 first).
- In GPU-Z, check **Bus Interface** (link width and generation, and "Bus Interface Load"). A high bus load with the 3D engine under 100 % points to the bus.
- Optionally, Nsight Systems with GPU Metrics shows PCIe read bytes per frame [S38].
- In the log, read `card buffer limits`, `no card copy for a title buffer` (`shadow.rs:441-458`) and `card memory the CPU maps supported=`.

### A2. Stop spilling

- `VICTORY_TEXTURE_ROOM_PERCENT=85`, from 94. The texture queue stops earlier and leaves room for targets made with no room test. The code clamps it to 50-97 (`resource.rs:1940-1949`).
- Alternative, deterministic: `VICTORY_TEXTURE_BUDGET_MB=1000`. This ignores the percentage and caps the copies' bytes (`resource.rs:1857-1862`). Tune 800-1400 from `filled_tex_mb`.
- `VICTORY_CARD_ROOM_FOR_TARGETS_MB` set to the `targets_mb` seen in the world, if it is above 1024.

Expect blurrier or later textures. The win shows up as smoother frame times and less `shared_mb`.

### A3. Use the room for bus-read data

- `VICTORY_CARD_WINDOWS_MB=256`, then 128 and 384. Watch FPS and `card_buf_mb`.
- If FPS rises and VRAM holds, also try `VICTORY_CARD_BUFFERS_MB=640`. The profile has 512; raise it only with headroom.

### A4. Fewer render-target bytes

- `VICTORY_DISPLAY_MODE=1600x900` with `VICTORY_RENDER_SCALE=0.6`, for about the same internal 3D resolution as 1080p at 0.5. Compare `targets_mb`. Keep it only if UI and menus remain correct.

### A5. Host RAM, commit and system

- `VICTORY_LIBRARY_IDLE_MS=20000`, from 120000, once the shader cache is warm. This trades slower first-world entry for RAM.
- `VICTORY_TEXTURE_STAGE_MB=128`, from 256. Fewer staging bytes per frame, both shared memory and bus. Expect a little more pop-in.
- Experiment: `VICTORY_INPLACE=1` with `VICTORY_INPLACE_MB=1024`. Windows in private title memory are then used in place, with no host copy (`inplace.rs:65-98`). Opened pages are locked in RAM (`inplace.rs:13-17`), so watch Commit and hard faults. Do not combine with `VICTORY_LATE_WAIT` (`inplace.rs:80-85`).
- System:
  - iGPU UMA frame buffer at its minimum in the BIOS, if exposed [S8].
  - Pagefile at least 32 GB on the fastest NVMe (README).
  - Close browsers and launchers.
  - dGPU-only display mode if the laptop has a MUX or Advanced Optimus [S39].
  - Mains power with the vendor's performance mode.

---

## 8. Code changes worth doing next

### C1. Demotion and bus accounting (S)

Where: `resource.rs` `log_vram_stats` and `memory_counters` (`resource.rs:2218-2290`), `host.rs` `MADE` counters (`host.rs:9622`, `9712`).

- Keep live byte totals for every non-local allocation the layer makes: `shared_buffer`, upload chunks, staging, send spares, readback.
- Log `demoted_mb = max(0, shared_used - ours)`.
- Count bytes per frame that shaders may read from L0: windows and copies not on the card that a submission names. `copystat.rs` already gathers per-copy statistics.

This turns "is the bus the wall?" into one number per frame line.

### C2. Demotion-aware admission (S-M)

Where: `resource::room` (`resource.rs:1857`), `host::vram_keep` (`host.rs:150`), `residency::refresh` (`residency.rs:119`).

- Add `demoted` to `used`. When it is above a small threshold, refuse new texture copies, run the idle sweep with `SHORT_MS`, and lower the `TEXTURE_PRESSURE_CAP` cap one step (`resource.rs:1500-1503`).
- Make card copies of title buffers and windows prefer staying in L0 over pushing the card past budget. `card_room_for` already does this at 97 %/80 % (`shadow.rs:437-442`).

### C3. Render-target aliasing: measure first (S), then L

Where:

- Diagnostic in `resource.rs` near `TARGETS_AT` (`resource.rs:1561`): keep `(start, len, host bytes)` for non-fill textures; per sweep log `sum_bytes` and `union_bytes`.
- If the sum is well above the union, implement host heaps per title region. Create placed host targets (`CreatePlacedResource`) at offsets from a small allocator keyed by the title range, so overlapping title ranges share host memory.
- Insert aliasing barriers on first use in a list (`host/place.rs:160-180` has the barrier form; `host/rec.rs:201` already batches them).
- Initialize on first use after a switch. The console title already clears or discards in that case, because aliased console memory has undefined contents.

Risks:

- Host sizes and alignments differ from the console's, so offsets cannot be 1:1.
- Depth "twins" (`resource.rs:515-560`) and alias copies (`resource.rs:1582-1640`) must keep working.
- Flags: NVIDIA wants compressed RTs grouped apart from uncompressed resources [S33].

### C4. Residency priorities and budget notifications (S)

Where:

- After creating targets (`resource.rs:2864-2880`), card buffers (`host.rs:9771-9800`) and pool blocks (`pool.rs:654-670`), call `SetResidencyPriority`:
  - MAXIMUM for RT/DS and card buffers.
  - NORMAL for active pool blocks.
  - LOW for blocks idle more than about 10 s (from the sweep) and for staging.
- Register `IDXGIAdapter3::RegisterVideoMemoryBudgetChangeNotificationEvent` in `host.rs` and have the existing once-a-second sweep wait on it too.

### C5. CPU side without a second copy (M)

Where: `shadow.rs` `Card`/`CardCpu` (`shadow.rs:108-140`), `Host::card_before` (send path), `host.rs` `VICTORY_SEND_CHANGED` code (`host.rs:10300-10330`).

- Replace the stored bytes with per-4-KiB hashes. On a write-watch or guard hit, hash title memory and send changed parts from title memory into the send ring.
- Keep a full CPU copy only for buffers shaders write, where landing needs the "before" bytes. Those are the minority.

### C6. Transient staging (M)

Where: `texture.rs` `Staging` (`texture.rs:35-100`), the upload path (`texture.rs:660-830`) and `pool.rs` staging (`pool.rs:484`).

- Keep the hash of the title bytes per texture; detile into a frame-scoped upload ring and free after the fence.
- Later: a compute detiler from raw title bytes. `victory-formats` already has the swizzle math, and shadPS4 detiles on the GPU by the same idea.

---

## 9. Long-term and research

- **SFS-style residency for host texture copies** (#12). It could replace `TEXTURE_MAX_DIM`/`PRESSURE_CAP` with per-texture, view-dependent mips, using the existing `tiles.rs` mapping machinery [S25]. The main costs are the shader instrumentation and binding a feedback UAV per sampled texture in translated pipelines.
- **Render-target format narrowing** (#13), guided by a census of which channels each target's readers use.
- **Title-side levers through `victory-game` hooks.** Lower the title's own streaming pool or LOD or shadow settings, the way the render-scale patch does (`hooks.rs:107-150`). This is the only way to cut the title's 7.6 GB, and it is title- and build-specific.
- **Unified-memory mapping on the card.** shadPS4's placed mapping [S14] needs Vulkan or a ReBAR-like CPU view of VRAM. On D3D12 without ReBAR it is not possible on this laptop.
- **GPU detiling and GPU change detection everywhere.** These move CPU work to the card. They only pay off once the card has spare time, which it does not at 78 %+ busy.

---

## 10. Uncertainties

- Whether the 4.7 GB non-local includes demoted VRAM is **not measured**. A1 and C1 settle it.
- The x8 Gen3 link is inferred from the platform [S1][S2]. Verify in GPU-Z for the exact laptop.
- Whether the title allocates targets by display mode or by a maximum DRS size is unknown. #4 depends on it.
- Whether the title aliases transient targets in its memory, and how much, is unknown. C3's diagnostic answers it.
- yuzu's "keep headroom" figures are for a different workload; the 85 % starting point is a guess to tune.
- Every FPS impact in the tables is an estimate from mechanisms and from this repo's own measurements on other GPUs (GTX 1650 desktop, RX 7900 XTX), not from this laptop.

---

## Sources

- [S1] Tom's Hardware forum, 5800H laptop GPU at x8 3.0 (lane split quoted from Tom's Hardware): https://forums.tomshardware.com/threads/laptop-integrated-graphics-running-at-x16-3-0-and-rtx-3060-running-at-x8-3-0.3859510
- [S2] ASUS ROG forum, G15 Advantage Edition stuck at PCIe Gen3 x8: https://rog-forum.asus.com/t5/rog-strix-series/rog-g15-advantage-edition-stuck-in-pcie-gen-3-x8/m-p/807281
- [S3] TrueNAS, interconnect maximum effective data rates: https://www.truenas.com/docs/references/performance/interconnectdatarates ; Synopsys, bandwidth considerations for PCIe 3.0: https://www.synopsys.com/designware-ip/technical-bulletin/bandwidth-considerations.html
- [S4] AMD GPUOpen, Effective use of D3D12_HEAP_TYPE_GPU_UPLOAD: https://gpuopen.com/learn/using-d3d12-heap-type-gpu-upload/
- [S5] Microsoft, D3D12 Residency: https://learn.microsoft.com/en-us/windows/win32/direct3d12/residency ; Memory management strategies: https://learn.microsoft.com/en-us/windows/win32/direct3d12/memory-management-strategies
- [S6] D3D12 Memory Allocator, optimal allocation: https://skia.googlesource.com/external/github.com/GPUOpen-LibrariesAndSDKs/D3D12MemoryAllocator/+/HEAD/docs/html/optimal_allocation.html
- [S7] Microsoft DirectX blog, GPUs in the Task Manager (GPU limited to half of physical memory): https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/
- [S8] AMD support article PA-280 (UMA frame buffer): https://www.amd.com/en/resources/support-articles/faqs/PA-280.html
- [S9] Xbox Series S specifications: https://www.xbox.com/en-US/consoles/xbox-series-s
- [S10] yuzu Progress Report May 2023 (memory manager keeps VRAM free, ASTC recompression): https://yuzu-mirror.github.io/entry/yuzu-progress-report-may-2023
- [S11] yuzu Progress Report June 2021 (Reaper GC): https://yuzu-mirror.github.io/entry/yuzu-progress-report-jun-2021
- [S12] yuzu commit, BC1/BC3 compressors and recompression setting: https://git.openpunk.com/OpenPunk/yuzu/commit/415c78b87c008f0d963679ea9bc06c8aa566b506?files=src
- [S13] yuzu Buffer Cache Rewrite: https://yuzu-mirror.github.io/entry/yuzu-bcr
- [S14] shadPS4 developer blog (page tracker, placed mapping plans): https://shadps4.net/index.php/category/developing
- [S15] Khronos, VK_EXT_map_memory_placed proposal: https://docs.vulkan.org/features/latest/features/proposals/VK_EXT_map_memory_placed.html
- [S16] Xenia shared_memory.h: https://github.com/xenia-project/xenia/blob/master/src/xenia/gpu/shared_memory.h
- [S17] RPCS3 Progress Report September 2018 (texture cache, memory locks): https://rpcs3.net/blog/?p=1495
- [S18] Dolphin issue tracker, texture cache accuracy: https://bugs.dolphin-emu.org/issues/9334 ; forum thread on texture cache samples: https://forums.dolphin-emu.org/Thread-question-about-texture-cache-color-samples
- [S19] Dolphin blog, Ubershaders: https://dolphin-emu.org/blog/2017/07/30/ubershaders/
- [S20] Ryujinx AutoDeleteCache source (mirror): https://git.dawidpotocki.com/mirror/ryujinx/plain/Ryujinx.Graphics.Gpu/Image/AutoDeleteCache.cs?h=1.1.726
- [S21] Vita3K 3 years progress report: https://vita3k.org/2024/07/31/3-years-Progress-Report.html ; libretro Vita3K docs: https://docs.libretro.com/library/vita3k/
- [S22] Tom's Hardware, PS5 emulation milestone (Kyty): https://www.tomshardware.com/video-games/playstation/ps5-emulation-hits-new-milestone-in-record-time-multiple-3d-games-now-playable-in-kyty-performance-and-support-steadily-improving-with-30-fps-gameplay-possible-today
- [S23] Xbox Wire, A closer look at Xbox Velocity Architecture: https://news.xbox.com/en-us/2020/07/14/a-closer-look-at-xbox-velocity-architecture/
- [S24] Xbox Series X|S technology glossary: https://news.xbox.com/news/xbox-series-x-glossary
- [S25] DirectX Specs, Sampler Feedback: https://microsoft.github.io/DirectX-Specs/d3d/SamplerFeedback.html
- [S26] DirectX blog, DirectStorage 1.1 now available: https://devblogs.microsoft.com/directx/directstorage-1-1-now-available/
- [S27] NVIDIA, GDeflate for DirectStorage: https://developer.nvidia.com/blog/accelerating-load-times-for-directx-games-and-apps-with-gdeflate-for-directstorage
- [S28] RAD Game Tools, Oodle Texture: https://radgametools.com/oodletexture.htm
- [S29] Epic, Texture streaming configuration: https://dev.epicgames.com/documentation/en-us/unreal-engine/texture-streaming-configuration-in-unreal-engine
- [S30] Intel, Dynamic Resolution Rendering: https://www.intel.com/content/dam/develop/external/us/en/documents/dynamicresolutionrendering-183334.pdf
- [S31] Unity HDRP, Dynamic Resolution: https://docs.unity3d.com/Packages/com.unity.render-pipelines.high-definition@14.0/manual/Dynamic-Resolution
- [S32] DICE, FrameGraph: Extensible Rendering Architecture in Frostbite (GDC 2017): https://www.gdcvault.com/play/1024612 ; slides: https://www.slideshare.net/DICEStudio/framegraph-extensible-rendering-architecture-in-frostbite
- [S33] NVIDIA, Advanced API Performance: Memory and Resources: https://developer.nvidia.com/blog/advanced-api-performance-memory-and-resources
- [S34] As [S33] (committed vs placed, compressed vs uncompressed grouping)
- [S35] DirectX blog, Agility SDK 1.710 preview (GPU upload heaps): https://devblogs.microsoft.com/directx/preview-agility-sdk-1-710-0/ ; spec: https://microsoft.github.io/DirectX-Specs/d3d/D3D12GPUUploadHeaps.html
- [S36] NVIDIA, RTX 30 Resizable BAR support (laptops per maker): https://www.nvidia.com/en-gb/geforce/news/geforce-rtx-30-series-resizable-bar-support ; ASUS laptop ReBAR FAQ: https://www.asus.com/support/FAQ/1049974/
- [S37] Unreal Engine forum, DX12 residency priorities can be improved: https://forums.unrealengine.com/t/dx12-residency-priorities-can-be-improved/2652509 ; UE-305620: https://issues.unrealengine.com/issue/UE-305620 ; SetResidencyPriority: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device1-setresidencypriority
- [S38] NVIDIA Nsight Systems (GPU Metrics, PCIe throughput): https://developer.nvidia.com/nsight-systems ; forum on GPU metrics support: https://forums.developer.nvidia.com/t/unable-to-get-gpu-metrics-on-quadro-gv100/277747
- [S39] ASUS ROG, MUX switch: https://rog.asus.com/articles/rog-gaming-laptops/maximize-your-rog-laptops-performance-with-a-mux-switch/ ; LaptopMag, The MUX switch is overhyped: https://www.laptopmag.com/features/the-mux-switch-is-overhyped-heres-why
