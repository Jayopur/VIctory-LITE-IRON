# Other forks and layers: what VIctory-LITE could take for a 4 GB laptop

Research notes, written 2026-11-30. No code in this repository was changed, nothing was built or run.
This note does not repeat [research-memory.md](research-memory.md), [research-foxhound.md](research-foxhound.md)
or [plan-30fps.md](plan-30fps.md); it refers to their item numbers where they overlap.

The target is the reference machine of those notes: RTX 3050 Ti Laptop 4 GB on PCIe 3.0 x8 with Resizable BAR,
Ryzen 7 5800H, 16 GB RAM. Measured there: about 7 FPS median outdoors, GPU about 76 ms a frame, the submitting
thread about 47 ms of preparation (about 29 MB a frame of changed title memory copied, slowed by paging), VRAM at
3.2-3.9 GB of a 3.37 GB budget with about 4 GB spilled to system RAM, render targets 1.7 GB, 12.5 GB of the
layer's own private RAM and under 1 GB free. A replay put the render cost at about 43 ms once memory stops moving.

Labels:

- **Ours:** *yes*, *partial* or *no*, with `file:line` in this working tree (VIctory-LITE `f702b80` plus the
  uncommitted changes present on 2026-11-30) and the switch. *Profile* means `Play-4GB-VRAM.cmd`.
- **Effort:** S hours to a day, M days, L weeks. **Risk:** to picture or stability.
- Link prefixes (each pinned to the commit read):
  - `IT/` = [ImTaneax/VIctory-RTX3050-4gb @864d8a3](https://github.com/ImTaneax/VIctory-RTX3050-4gb/tree/864d8a3cd9b8b84d520cf8884d9b89d3c344d224)
  - `RX/` = [real69xaros/victory-lowend-guide @eef96cb](https://github.com/real69xaros/victory-lowend-guide/tree/eef96cb08e989b2f3030d4af1af283fe96c810e2)
  - `DA/` = [Dathinel/victory-4gb, branch `coolfox-4gb` @1efbf41](https://github.com/Dathinel/victory-4gb/tree/1efbf4178ca486efe86a3dbdcc7199aec9a154b0)
  - `TN/` = [trustno1-coder/VIctory-NVIDIA @e1251c3](https://github.com/trustno1-coder/VIctory-NVIDIA/tree/e1251c3199465565147711887351d80359162bb0)
  - `KV/` = [stellarr-studio/kelvaroq @6fdf85a](https://github.com/stellarr-studio/kelvaroq/tree/6fdf85a5f99d09cf4eb9e5ac6e9fe2f41e178817)
  - `MD/` = [SomphHail/Mandy @a1c4535](https://github.com/SomphHail/Mandy/tree/a1c4535b45f505db411e1f08c569d5b4bd4ee2f0)
  - `C6/` = [mazenelnahal11/callisto6 @0280d06](https://github.com/mazenelnahal11/callisto6/tree/0280d0615b9b19f1ca6c579f066e2df86b469746)
  - `XM/` = [lobomfz/VIctory-xmem @a185b1e](https://github.com/lobomfz/VIctory-xmem/tree/a185b1e6e1961df5b267f444948ec446a8d3b321)

---

## 0. Summary

1. **The tracker site could not be read.** `https://portwatch-vi.xyz/lab/` was refused twice: the HTTPS fetch failed
   with a TLS error, and plain HTTP was redirected to the network's security filter (a "blocked site" warning page
   of the internet provider's router). The block was not bypassed. No archived copy was reachable and a web search
   found no copy of it. The project list below was therefore built from GitHub instead: the forks of
   Marvisak/VIctory sorted by stars, repository searches for low-VRAM and laptop forks, and the fork registry that
   ImTaneax keeps (`IT/docs/REPOSITORY_REGISTRY.md`, 33 remotes). Two projects mention the tracker: Kelvaroq calls
   it "an independent public tracker" of 44 projects, and Dathinel says cool_fox `f4b48ad` was "the leading public
   build on PortWatch until it was taken down". **So the list may differ from the site's.**
2. **Three forks were tuned and measured on this laptop's class** (RTX 3050 Laptop 4 GB, 16-24 GB RAM): ImTaneax,
   real69xaros (built on Dathinel) and Dathinel. They are the most useful sources here. Their measurements agree on
   these points:
   - RAM paging is the first wall: 14-17 GB private on 16 GB, 5,000-53,000 pages a second back from the SSD.
   - Several of our profile's card-copy settings *cost* time on a 4 GB card: `VICTORY_CARD_STEPS=2`, `VICTORY_CARD_BUFFERS_MIN_KB=64` and `VICTORY_CARD_BUFFERS_MB=512`.
   - Several of our own measured wins did not reproduce on their trees (`bvh_skinning` skips, residency priorities).
3. **The single best-measured win for this machine is not about VRAM at all.** Under RAM pressure our sweep throws
   away *every* spare scratch chunk each second (`crates/victory-gpu/src/host.rs:538-542`, `trim_spare_chunks`
   `host.rs:2185`), so the four list threads make new 4 MiB upload buffers and wait in `MakeResident` for them.
   ImTaneax measured exactly this on an RTX 3050 Laptop 4 GB with 16 GB RAM: 170-270 ms of waits per 10 s per
   thread. Keeping a floor of 192 MiB under pressure gave **+34 % median FPS** (`IT/bench/nightlog.md`, 30.11
   03:15). The same family of fixes (pooling per-list upload, budget and batch buffers) is next.
4. **Opening title memory in place is a loss on this card.** Every same-class measurement says so:
   - ImTaneax `VICTORY_PORT_PLAIN`: 2 GB less RAM, but 6.8 to 4.8 FPS with the card reading over the bus, and wrong colours.
   - real69xaros `VICTORY_INPLACE`: no RAM saved, more stutter.
   - Mandy explains why: on NVIDIA, shader loads from imported pages ran 8-24x slower than from a driver L0 heap (`MD/crates/victory-gpu/src/uma_driver.rs:1-20`).

   Our `VICTORY_PORT_CONSTANTS=1` (constants only) is the exception: ImTaneax measured it as a gain on this class.
5. **Render-target aliasing is less certain than research-memory C3 assumed.** trustno1 implemented physical-page
   aliasing and turned it off for block artifacts. real69xaros counted 1,174 MB of targets over 1,108 MB of
   distinct title *addresses* on the same laptop class, so aliasing by address would gain only about 60 MB. Physical
   pages mapped at several addresses were not counted, so a physical-page census decides it (item 10).
6. **Title quality patches did not pay on this class**: smaller shadow atlas, volumetrics, LOD scale and small-object
   cull. They are ported in Dathinel (`DA/crates/victory-loader/src/engine.rs`), but ImTaneax and real69xaros both
   measured no gain or a loss. The card's time is compute work in many small passes, not pixels.

---

## 1. Projects

"Fork" means a git or code-lineage fork of VIctory (most have the same crate layout). "Separate" means an
independent design. Dates are the newest commit read. Stars are from the GitHub API on 2026-11-30. "Gone" means
the GitHub API answered 404 on 2026-11-30 (deleted or made private).

| Project | Targets (GPU, VRAM, RAM) | Latest | License | Lineage | Read |
|---|---|---|---|---|---|
| [ImTaneax/VIctory-RTX3050-4gb](https://github.com/ImTaneax/VIctory-RTX3050-4gb) | NVIDIA RTX 3050 Laptop **4 GB**, 16 GB, i5-12450H | 2026-11-30 | GPL-3.0-or-later | Fork of snre-fluar, on trustno1 VIctory-NVIDIA (28 Nov snapshot) | Code, nightlog (German), docs |
| [real69xaros/victory-lowend-guide](https://github.com/real69xaros/victory-lowend-guide) | RTX 3050 Laptop **4 GB**, 16 GB, i5-12450H | 2026-11-30 | GPL (as VIctory) | Fork of Dathinel `main` (fxceless line) | Code, `laptop/docs/TRICKS.md` (145 entries) |
| [Dathinel/victory-4gb](https://github.com/Dathinel/victory-4gb) (`coolfox-4gb`, `main`) | RTX 3050 Laptop **4 GB**, 24 GB, Ryzen 7 7435HS | 2026-11-30 | GPL-3.0-or-later | `coolfox-4gb` = cool_fox `f4b48ad`; `main` = fxceless | Code, README, docs/*.patch |
| [snre-fluar/VIctory-RTX3050-laptop](https://github.com/snre-fluar/VIctory-RTX3050-laptop) | RTX 3050 Laptop 4 GB, 16 GB | 2026-11-30 | GPL-3.0 | trustno1 VIctory-NVIDIA | README, switch diff |
| [e85442695-beep/anaconda](https://github.com/e85442695-beep/anaconda) | GTX 1650 4 GB, 16 GB | 2026-11-29 | GPL-3.0 | cool_fox | README |
| [trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA) | NVIDIA RTX, 8-16 GB, 32-64 GB (has 16 GB RAM branches in its launcher) | 2026-11-30 | GPL-3.0 | Fork (cool_fox, foxhound, many PRs); base of many NVIDIA forks | Code, launcher |
| [skornuta/victory-memory-stack](https://github.com/skornuta/victory-memory-stack) | Any fork; measured RTX 5080 16 GB, 32 GB | 2026-11-27 | **none now** (GPL-3.0 file removed in `85c86c1`) | Patch series for VIctory forks | Docs, patch list |
| [stellarr-studio/kelvaroq](https://github.com/stellarr-studio/kelvaroq) | NVIDIA/AMD desktop, RTX 5080 | 2026-11-29 | GPL-3.0 (`research/` GPL-2.0-or-later) | Fork-based ("built on VIctory and victory-fork"), shipped as 64 patches | `documentation.md`, patches |
| [SomphHail/Mandy](https://github.com/SomphHail/Mandy) | RTX 3060 12 GB, 32 GB | 2026-11-28 | GPL-3.0 | trustno1 VIctory-NVIDIA | Selected modules |
| [mazenelnahal11/callisto6](https://github.com/mazenelnahal11/callisto6) | RTX 4060 Laptop **8 GB**, **16 GB** | 2026-11-27 | GPL-3.0 | cool_fox `f4b48ad` (our base) | README, `lazy.rs` |
| [lobomfz/VIctory-xmem](https://github.com/lobomfz/VIctory-xmem) | Linux, RX 9070 XT, 32 GB | 2026-11-30 | GPL-3.0 (+ Mesa/vkd3d/Wine patches) | Fork + patched RADV | `um/` modules |
| [Voltexs/VIctory-RTXNvidia](https://github.com/Voltexs/VIctory-RTXNvidia) | RTX 3070 Laptop 8 GB, 32 GB | 2026-11-27 | GPL-3.0 | avatarmanz + Belobug | README |
| [Krighz/krighz_nvidia](https://github.com/Krighz/krighz_nvidia) | NVIDIA 12 GB, 32-64 GB | 2026-11-29 | GPL-3.0 | cool_fox | README |
| [OBERON-gg/miranda](https://github.com/OBERON-gg/miranda) | 16 GB card | 2026-11-29 | GPL-3.0 | VIctory-NVIDIA line | Via ImTaneax notes |
| [DoubleGhosty/cool_fox](https://github.com/DoubleGhosty/cool_fox) | NVIDIA | 2026-11-30 | GPL-3.0 | cool_fox continuation | Via ImTaneax notes (#164, #166) |
| [PastiiJay/klbf-lab](https://github.com/PastiiJay/klbf-lab) | RX 9070 XT 16 GB; "Low spec" 8 GB / 16 GB | 2026-11-30 | GPL-3.0 | Fork | README |
| [ZigZagBoi1/ScarlettPort](https://github.com/ZigZagBoi1/ScarlettPort) | RTX 3060 12 GB | 2026-11-30 | engine GPL-3.0-or-later; `runtime/xcl` **GPL-2.0-only** | Engine rebased on trustno1; ships XCL beside it | README, `docs/PERFORMANCE_FINDINGS.md` |
| [edsuuu/VI-BR-PORT](https://github.com/edsuuu/VI-BR-PORT) | NVIDIA 8 GB | 2026-11-29 | GPL-3.0 | Fork (241 switch names we lack) | README only |
| [DexNom/VIctory](https://github.com/DexNom/VIctory) | AMD first, ray tracing, Series X | 2026-11-27 | GPL-3.0 | Fork | Switch diff |
| [crossducking/RAZDA4A-XEN](https://github.com/crossducking/RAZDA4A-XEN) | AMD RDNA | 2026-11-30 | GPL-3.0 | Fork; default branch holds binaries only, source on a branch | Not studied (already credited in our README) |
| [Fayberr/Victory-United](https://github.com/Fayberr/Victory-United) | Merge of open PRs | 2026-11-30 | GPL-3.0 | Fork | Via real69xaros notes |
| [Marvisak/VIctory](https://github.com/Marvisak/VIctory) upstream | - | 2026-11-26 (PRs to 2026-11-30) | GPL-3.0 | Upstream | PRs #2162, #3438, #3848 |
| [devadobe11-pixel/victory-series-s-profile](https://github.com/devadobe11-pixel/victory-series-s-profile) | Series S, 4 GB | 2026-11-30 | **none** | One C file plus a profile | Not studied in depth |
| [red-m00n/...-Memory-Optimized](https://github.com/red-m00n/red-m00n-VIctory-NVIDIA-Lite-Memory-Optimized) | RTX 4060 Ti 8 GB, 16 GB | 2026-11-30 | GPL-3.0 | Supplementary files for another build | README only (asks users to copy files into the game folder; not followed) |
| [sammwyy/xvalkyrie](https://github.com/sammwyy/xvalkyrie) | Windows/Linux, generic | 2026-11-29 | GPL-3.0 | **Separate**, C++20 | Architecture, heap code |
| [zortos293/XSEmu](https://github.com/zortos293/XSEmu) | Generic | 2026-11-30 | GPL-3.0 on top of XCL (GPL-2.0-only) | **Separate** (XCL line) | Metadata only |
| [rpatty-dev/PercyScarlett](https://github.com/rpatty-dev/PercyScarlett) | Generic | 2026-11-29 | GPL-2.0 (SPDX: only) | **Separate** | Metadata only |
| [itsinvin/loony](https://github.com/itsinvin/loony), [Tiny-Lane/boxpcxs](https://github.com/Tiny-Lane/boxpcxs), [GuoqiFish/WelcomeToFlorida](https://github.com/GuoqiFish/WelcomeToFlorida), [reversed-coffee/xcompat](https://github.com/reversed-coffee/xcompat) | Generic, early | 2026-11-30 | MIT / Apache-2.0 / Unlicense / GPL-3.0 | **Separate** | Metadata only |
| codec-d/cool_fox, avatarmanz/VIctory-7900XTX, Belobug/VIctory-Belobug-AMD, vitutu1/victory-perf | - | - | GPL-3.0 when public | Our ancestors | **Gone** (404) |
| FQY55kai/ZJOU-VICTORY | - | 2026-11-27 | none in the API | fxceless + shader fixes | Not studied |

Also seen and not studied, because they target 8-16 GB desktops or are launchers only: OBERON-gg/miranda, monte-alt/vesper,
ReTerryDavis/ReVIctory, GamingCommunityCC/VIctory-TUFF, HexNomad23/victory-rdna4-0326, Keel62155/VictoryUnified,
dazacode/vilauncher, Linox-IDK/LNX-victory, azterisx/VIctory-NVIDIA-Azter, xtr-hub/victory-small-vram,
commitsfelonies/VIctory-RTX4060-8GB, KevinPratap/ApexVI.

Not followed, as asked: the "Whiplash" team build is distributed as a torrent and through a chat server.
ImTaneax built it from source and measured it at about half the FPS of their own fork on this laptop class
(`IT/docs/FORKS.md`).

---

## 2. Per-project data handling

### 2.1 ImTaneax/VIctory-RTX3050-4gb (same laptop class: the best source)

Base: trustno1 VIctory-NVIDIA of 28 November. Their machine is an RTX 3050 Laptop 4 GB (budget 3.37 GB), i5-12450H
and 16 GB RAM. Every change was measured walking and A/B'd within one run (`VICTORY_AB`) ([nightlog](https://github.com/ImTaneax/VIctory-RTX3050-4gb/blob/864d8a3cd9b8b84d520cf8884d9b89d3c344d224/bench/nightlog.md),
[HANDOFF](https://github.com/ImTaneax/VIctory-RTX3050-4gb/blob/864d8a3cd9b8b84d520cf8884d9b89d3c344d224/docs/HANDOFF.md),
[HARDWARE_PROFILE](https://github.com/ImTaneax/VIctory-RTX3050-4gb/blob/864d8a3cd9b8b84d520cf8884d9b89d3c344d224/docs/HARDWARE_PROFILE.md)).

- **Memory picture** (their log line, 29.11 20:35):
  - 16.4 GB private, of which 13.4 GB is the layer's own;
  - host copies of title buffers 3.3 GB, 2.9 GB of them "loose windows";
  - 5.4-5.6 GB of GPU memory in system RAM;
  - about 7 GB of heap unexplained.

  It is the same shape as our `plan-30fps.md` 0.1 (8-9 GB unexplained).
- **Allocator**: our own allocations through mimalloc (`IT/crates/victory-gpu/src/heap.rs:1-14`). The comment records the
  process heap holding 3.96 GB committed for 1.25 GB alive. Measured: free RAM 0.1 to 1.0 GB, FPS within noise.
  `mi_collect(true)` every 10 s was much worse (17.5 GB private, 5.6 FPS).
- **Scratch chunks under pressure** (`IT/crates/victory-gpu/src/host.rs:2197-2245`, `VICTORY_SPARE_FLOOR`, `VICTORY_SCRATCH_KEEP`).
  - Problem: under RAM pressure (present all through play on 16 GB) the sweep freed every spare 4 MiB chunk. The list
    threads then made 340-440 new ones per 10 s and waited 170-270 ms in `MakeResident`, up to 63 ms at once.
  - Change: keep 192 MiB under pressure and 64 MiB at critical commit.
  - Result: median 6.8 to 9.1 FPS (+34 %); the wait at that site went to 0 (nightlog 30.11 03:15).
- **Per-list buffer pools**:
  - `VICTORY_UPLOAD_POOL`: a list's upload buffers in quarter-octave size classes, at most 128 MB, back at list reset
    (`IT/.../host.rs:1335-1365`). Before it, each `HostList::upload` waited about 1.2 ms in `resident`.
  - `VICTORY_LIST_BUDGET_POOL`, `VICTORY_BATCH_POOL`: lists' budget words and `batch_place` buffers reused (`host.rs:1366-1390`).
- **Loose windows**:
  - `VICTORY_LOOSE_CONTAIN`: a missing window takes an existing one that contains the range, up to 64 MiB below
    (`IT/.../shadow.rs:5424-5480`). Duplicated bytes went from about 320 to about 160 MB.
  - Finer grids (`VICTORY_WINDOW_KB=1024` or `2048`) gave *more* duplicates and RAM on this tree.
  - None of the 2.9 GB was idle for 10 s: everything is read every frame.
- **Submission pacing** (all A/B'd on walks):
  - `VICTORY_JOIN_FEWER`: at most 4 title submissions joined, not 16 (`host.rs:3483-3489`). Joined parts are reported
    done only when the last has run, and the title polled up to 81 ms a frame for that. 5 of 6 pairs faster, up to 238 to 172 ms.
  - `VICTORY_RELAY_EACH`: the landing thread signals the title at the first signal, not after all landed work
    (`host.rs:3906-3912`). -8 ms a frame.
  - `VICTORY_SUBMIT_FRAMES=3`: the default became 3 (`IT/.../queue/behind.rs:718-724`). 2 was already better than 1 at p90 (195 to 157 ms).
- **Thread priorities**: title threads one step up (`VICTORY_TITLE_BOOST=2`), DirectStorage workers above normal
  (`VICTORY_DSTORAGE_PRIORITY=1`), our helpers *not* raised (`VICTORY_HELPER_PRIORITY=0`). Small gains each (about 4 %, 8.0 to 8.7 FPS).
- **Measured and rejected** on this class:
  - `VICTORY_CARD_BUFFERS_MB=960` (5.5 vs 6.8 FPS: buffers take textures' room);
  - `VICTORY_CARD_BUFFERS_MIN_KB=64` (no gain);
  - `VICTORY_LEVELS_ON_DEMAND=1` (5.4-5.7 GB on a 3.3 GB budget, then device loss);
  - `VICTORY_KEEP_RAM_GB=8` (device loss) and `=5` (no effect);
  - DLSS Performance vs Balanced (CPU-bound);
  - lower shadow and volumetric settings (no gain);
  - `VICTORY_TEXTURE_DROP_MIPS=1` (driver crash in their tree);
  - VIctory-LITE's five extra light-probe skips (4.8 vs 5.9 FPS, overexposed).
- **Other**: a title time-step fix (`victory-hle/src/timestep.rs`, `VICTORY_MAX_STEP_MS=250`). At about 8 FPS the
  title's own 1/15 s step cap ran the world at about 55 % of real time. Not a speed gain, but it matters at our FPS.

### 2.2 real69xaros/victory-lowend-guide (same laptop class)

Base: Dathinel `main` (fxceless line). Measured on an RTX 3050 Laptop 4 GB with 16 GB RAM, at 1280x720 output
and half render scale. It reports about 7.6-7.9 FPS walking. Every trick has a status and a number in
[TRICKS.md](https://github.com/real69xaros/victory-lowend-guide/blob/eef96cb08e989b2f3030d4af1af283fe96c810e2/laptop/docs/TRICKS.md).

- **CPU/GPU overlap**:
  - `VICTORY_FILL_AHEAD_KEEP=1` (`RX/crates/victory-gpu/src/host.rs:4057-4131`): fills that read title memory ahead
    of in-flight work keep going after one read is found stale, instead of switching every later fill to waiting.
    Two waits a frame (115.7 ms) went to 0; 230 to 138 ms a frame.
  - Kelvaroq does the same per 64 KiB block (§2.6).
- **Our card passes**: `VICTORY_CARD_SYNC_BATCH=1`, `VICTORY_CARD_HASH_LEN=1` and `VICTORY_CARD_HASH_WIDE=1` (64 threads
  hash one piece). Card time on them went from 22 to 5-7 ms a frame.
- **Small textures**: 4 KiB placement (`smallpool.rs`). Textures shown empty 1,144 to 0, about 300 MB less card memory.
- **Texture keep**: streamed-out textures kept 8 s (`VICTORY_TEXTURE_KEEP_MS=8000`, `RX/.../draw.rs:1064-1080`).
  Frames over 250 ms on the walk went from 115 to 26. 20 s was worse.
- **Presents**: they go behind the queue with the interface plane (`VICTORY_PRESENT_PLANES_BEHIND=1`, `RX/.../queue.rs:85`)
  with `VICTORY_PRESENTS_AHEAD=3`. A profile showed the title's present waiting about 92 ms a frame for the submitting
  thread's lock. About 9 % more frames.
- **List upload pool**: on since the flights land on their own thread. The landing thread had spent about 20 ms a frame
  in driver frees (`DestroyAllocation2`).
- **Measured and dropped**:
  - residency priorities (targets high, sampled low): shared memory -1 GB but a 1-2 FPS stretch; targets high only: no FPS change;
  - render-target aliasing by address: census of 738 targets, 1,174 MB over 1,108 MB of distinct title memory, so about 60 MB to gain;
  - in-place windows (no RAM saved);
  - working-set pinning (20-85k faults a frame);
  - `VICTORY_CARD_BUFFERS_MB=512` (copy-back 27 to 56 ms);
  - window grid 1 MiB (copies 95 to 169 MB a frame);
  - our `bvh_skinning` skip list (4.62 vs 5.07 FPS);
  - title LOD, cull and shadow switches;
  - frame generation at about 7 real FPS;
  - **hardware-accelerated GPU scheduling on** (4.97 vs 6.38 FPS off).
- **Where the time goes**:
  - card about 106 ms (about 99 ms the title's compute-heavy passes);
  - preparation 50-55 ms, of which 26-30 ms copying about 55-60 MB with 2,000-7,000 page faults a frame;
  - copy-back about 30 ms;
  - a bindless "heap buffer pass" of about 75 ms every other frame (made 4-threaded: `VICTORY_HEAP_PASS_THREADS=4`).

### 2.3 Dathinel/victory-4gb (same class, 24 GB RAM)

Two lines; `coolfox-4gb` is cool_fox `f4b48ad` plus ports. Its
[README](https://github.com/Dathinel/victory-4gb/blob/1efbf4178ca486efe86a3dbdcc7199aec9a154b0/README.md) measures
on an RTX 3050 Laptop 4 GB.

- **cool_fox's own NVIDIA launcher set ran at 2.4 FPS**: card 97 % busy, 344-370 ms on the GPU. Dathinel isolated the
  cost to "`VICTORY_CARD_STEPS=2` and/or `VICTORY_CARD_BUFFERS_MIN_KB`". With them removed: 4.4-4.9 FPS. "The
  continuation's 4 GB launcher, which keeps them, runs at 2.2 to 2.8 fps here." **Our profile sets both**
  (`Play-4GB-VRAM.cmd:126,168`).
- **Also measured**:
  - `VICTORY_CARD_BUFFERS_MB=128`: 30 % slower.
  - `VICTORY_CARD_WINDOWS_MB=1024` with `VICTORY_TEXTURE_BUDGET_MB=300`: no gain.
  - `VICTORY_TEXTURE_BUDGET_MB` 1024/1536/2048: 154/186/272 ms a frame.
  - Render scale 0.4: slower.
  - Card time is spread over 1,068 kinds of commands, the largest 3.1 ms.
- **Textures**: `VICTORY_TEXTURE_DROP_MIPS=2` (from cool-fox-12gb) fits about 10,000 textures where 5,500 fit before.
  `VICTORY_TEXTURE_KEEP_SIDE` keeps no texture below a given side length (the largest give up the most levels).
- **Title patches**, each byte-compared against build 1.0.2.1 before writing, all off by default:
  - output size `VICTORY_OUTPUT`: `VICTORY_DISPLAY_MODE` "changes nothing" because the title matches against its own mode
    list (`DA/crates/victory-loader/src/resolution.rs:1-40`);
  - `VICTORY_UPSCALER=6` picks the title's own upscaler on Series S;
  - shadow atlas, volumetrics, trees, tessellation (`DA/.../engine.rs`, ported from ToLIManl/VIctory-Hydra);
  - `VICTORY_LOD_SCALE`, `VICTORY_SMALL_CULL` (`resolution.rs:250-385`).
- **Release vs diagnostics build**: the release build was 9-16 % faster a frame.

### 2.4 trustno1-coder/VIctory-NVIDIA (the NVIDIA hub most forks track)

Desktop-tuned, but it holds most of the memory machinery that the laptop forks pick from.

- **`alias_rt.rs`** (`VICTORY_ALIAS_TARGETS=1`, off): transient targets backed by reserved resources mapped onto 16 MiB
  tier-2 heaps, indexed by the title's *physical* page (section, page). Aliasing barriers are emitted on owner change.
  The header claims the console fits its transient targets in 710 MiB that become 1.5-3.1 GiB as one committed
  resource each ([alias_rt.rs:1-60](https://github.com/trustno1-coder/VIctory-NVIDIA/blob/e1251c3199465565147711887351d80359162bb0/crates/victory-gpu/src/alias_rt.rs#L1-L60)).
  Turned off in `4ffb47b` because it "left blocks of stale content on screen".
- **`host/recycle.rs`, `host/uav_pool.rs`**: list upload buffers and per-list device-local scratch recycled by size class.
  Rationale: 11,000 of each kind made per minute while streaming, 7.5 s of waits.
- **`host/lazy.rs`** (`VICTORY_LAZY_COMPARE_MB`): of big card copies, compare only recently hot pieces plus a rotating sweep.
  The constants heap (174 MB) cost 2.2 GB of card reads a frame.
- **`gpudetile.rs`** (`VICTORY_GPU_DETILE`): textures staged as tiled bytes and detiled by a compute shader.
- **`fetchmem.rs`**: copy-back buffers step down (16 MiB, 1 MiB, exact) and skip instead of ending the run when memory is short.
- **`host/bus.rs`**: a microbenchmark of shader reads from L0, VRAM and CPU-mapped VRAM.
- **Launcher, 16 GB RAM branch**: `VICTORY_WINDOW_KB=1024` with tails (an RTX 5060 Laptop 8 GB: windows 3,400 to 2,598 MB).
  The memory stack switches `VICTORY_SLOT_EVICT`, `VICTORY_ALLOCATOR_TRIM` and `VICTORY_BUDGET_PACK`
  ([play-nvidia.ps1:137-180](https://github.com/trustno1-coder/VIctory-NVIDIA/blob/e1251c3199465565147711887351d80359162bb0/scripts/play-nvidia.ps1#L137-L180)).

### 2.5 skornuta/victory-memory-stack (no license now)

A patch series for any fork ([MEMORY_STACK.md](https://github.com/skornuta/victory-memory-stack/blob/85c86c17f7dd129350a815be92432293e9c6b409/MEMORY_STACK.md)).
Measured on an RTX 5080 16 GB: VRAM 12.6 to 8.55 GB, private commit 26 to 20.3 GB, FPS unchanged.

- `VICTORY_GPU_DETILE` with ring trim.
- `VICTORY_SLOT_EVICT`: idle texture copies freed above 60 % of budget, down to 50 %.
- `VICTORY_BINDLESS_FEEDBACK`: shaders mark which heap textures they read; unread for 60 s means evictable.
- `VICTORY_ALLOCATOR_TRIM`: command allocators replaced every 30 s, since an allocator keeps its largest recording.
- `VICTORY_PRELUDE_POOL`.
- `VICTORY_BUDGET_PACK`: 602 lists each held a 64 KiB buffer for 256 bytes.
- `VICTORY_COMPARE_PIECES`: 1 MiB refresh buffers per thread instead of the largest range, about 270 MB.

It also notes that `VICTORY_GUARD_HOT` and `VICTORY_INPLACE` made things worse.

### 2.6 stellarr-studio/kelvaroq (patches plus a French design document)

[documentation.md](https://github.com/stellarr-studio/kelvaroq/blob/6fdf85a5f99d09cf4eb9e5ac6e9fe2f41e178817/documentation.md)
and `native/patches/0000-0064`.

- **`VICTORY_MESH_LAUNCH`** (patch 0041): an amplification stage of ours reads, clamps and launches each indirect mesh draw.
  It replaces a clamp pass and two full waits around every draw (3,200 of 3,950 full waits a frame were these).
  Together with a 64-thread card hash, p50 went 198 to 120 ms and card busy 78 to 35 % (RTX 5080, 4K).
- **Fills** (patch 0038 and the table at "fill_ahead"):
  - `VICTORY_DIRECT_CONSTANTS`: table constants read from the GPU copy in queue order.
  - A fill waits only for the 64 KiB blocks where a flight changed constants, not globally.
- **`VICTORY_REBAR_COPIES_MB`** (patch 0039): what the GPU only reads goes in one `GPU_UPLOAD` (ReBAR VRAM) buffer that the
  CPU fills at submission. It leaves a tenth of the budget and the target reserve free.
- **`VICTORY_COPY_PLAIN`** (patch 0044): `rep movsb` with a fault handler instead of `ReadProcessMemory`.
- **Unified memory layer**: the README claims "22 ms GPU work per open-world frame with the game's data in video memory".
  It is **not public yet**; patch 0063 (`uma.rs`, `inplace/pool.rs`) holds pieces of it. The claims could not be verified.

### 2.7 SomphHail/Mandy

- [`uma_driver.rs`](https://github.com/SomphHail/Mandy/blob/a1c4535b45f505db411e1f08c569d5b4bd4ee2f0/crates/victory-gpu/src/uma_driver.rs)
  (`VICTORY_UMA_DRIVER=1`, off). Title memory is re-made as a driver `CUSTOM` write-back heap at the title's own
  address (`D3D12_HEAP_FLAG_ALLOW_WRITE_WATCH`), because imported pages were 8-24x slower for GPU loads on NVIDIA
  (a replay took 1,427 vs 172 ms of GPU time). The method is credited to XCL (GPL-2.0-only).
- `host/lean.rs` (`VICTORY_CARD_COMPARE_EVERY`): whole compares only every D submissions.
- Per-pipeline card profile in release builds (`host/card_profile.rs`).

### 2.8 mazenelnahal11/callisto6 (8 GB laptop, 16 GB RAM, our cool_fox base)

[`lazy.rs`](https://github.com/mazenelnahal11/callisto6/blob/0280d0615b9b19f1ca6c579f066e2df86b469746/crates/victory-gpu/src/lazy.rs) (`VICTORY_LAZY_GPU`):

- Mechanism: 64 KiB blocks of large card-resident buffers that only shaders write stay authoritative in VRAM. The
  title's CPU view is set `PAGE_NOACCESS`; on the first CPU touch, a fault handler fetches the block and promotes it
  to "CPU hot" for good.
- Claimed result: GPU-to-CPU fetches 63.8 to 8.3-10 MB a frame, and compare elision of 2.2-2.4 GB a frame of card hashing.
- Also claimed: zero-copy sections (`VICTORY_UMA_ZEROCOPY`), 4 KiB sub-page guards, and `VICTORY_SEND_CHANGED_CLEAN`
  (AVX2 diff of never-GPU-written buffers, uploads 43-73 to 12-13 MB a frame).
- Its history includes a fix for "ring-buffer pointer corruption crash and SEC_COMMIT OOM on 16GB PCs" (`f9bc973`). Treat it as experimental.

### 2.9 lobomfz/VIctory-xmem (Linux, patched RADV)

The title's memory is mapped straight into the GPU through a patched Mesa driver with aliasing. A residency manager
moves 4 MiB cells between card and RAM by heat. It ticks every 200 ms, keeps a 768 MB reserve (384 MB low mark), and
uses cold, probation and strike counters ([um/residency.rs:1-60](https://github.com/lobomfz/VIctory-xmem/blob/a185b1e6e1961df5b267f444948ec446a8d3b321/crates/victory-gpu/src/um/residency.rs#L1-L60)).
It is not portable to Windows/NVIDIA. The heat policy is an idea for our card windows.

### 2.10 Others in brief

- **snre-fluar/VIctory-RTX3050-laptop**: ImTaneax's parent (trustno1 base plus a laptop launcher with frame generation).
  ImTaneax supersedes it.
- **anaconda** (GTX 1650 4 GB, 16 GB):
  - `VICTORY_VRAM_MB=3050`, a hard budget cap; we have it as `VICTORY_VRAM_BUDGET_MB`;
  - 16 MiB best-fit tiled heaps, 832 to 480 MiB;
  - a "very low" `settings.xml` (`lodScale=0.5`, `manualMipBias=2.0`).
- **Voltexs** (RTX 3070 Laptop 8 GB):
  - `VICTORY_PORT_SECTIONS` (port 1 beyond 4 GiB);
  - `VICTORY_TEXTURE_POOL=staging` (textures unpooled, about 2.5 GB of fragmented 64 MiB blocks saved);
  - `VICTORY_WAIT_RESIDENT=0`;
  - a recycled `shadow::exact()` buffer pool;
  - early dynamic-descriptor recycling;
  - `VICTORY_CARD_RESERVE_BUDGETS`.
- **Krighz**:
  - `VICTORY_VRAM_CACHE_MB`: an LRU of immutable host textures by content digest, 25 % of budget, trimmed above 82 %. Desktop-sized.
  - A 4-slot copy-queue ring.
  - `VICTORY_MIP_TAIL_FIRST`.
- **Upstream VIctory**:
  - [#2162](https://github.com/Marvisak/VIctory/pull/2162), merged: depth twins share scratch, about 280 MB. We have it: `shared_twin_scratch`, `crates/victory-gpu/src/resource.rs:496`.
  - [#3848](https://github.com/Marvisak/VIctory/pull/3848), open: retire regenerable textures and LRU-retire loose windows idle for 300 frames above 256 MiB.
  - [#3438](https://github.com/Marvisak/VIctory/pull/3438), open: lazy commit. real69xaros found it saves commit, not RAM.
- **ScarlettPort**: engine rebased on trustno1 with `SCARLETT_` names. Its performance notes point at relay copy-back
  waits ("48 ms of a 120 ms frame") and at `FILL_TITLE`. Its XCL runtime is GPL-2.0-only.
- **xvalkyrie** (separate, C++20):
  - title physical pages as 64 KiB views of one 16 GiB section committed on use;
  - write-watched upload heaps;
  - `OpenExistingHeapFromFileMapping` for spans.

  No low-VRAM policy; nothing new for us.
- **klbf-lab**: "Memory Light" is credited to VIctory-LITE. Its "Low spec" tier is 8 GB VRAM and 16 GB RAM.

---

## 3. Technique matrix

"Src" names the best source. "Same-class result" is a measurement on an RTX 3050 Laptop 4 GB, where one exists.

| Technique | Src | Same-class result | Ours |
|---|---|---|---|
| Write tracking: `MEM_WRITE_WATCH` + read-only guards, 64 KiB pages / 4 KiB parts | all VIctory forks | - | *yes*: `watch.rs`, `VICTORY_PAGE_PARTS` |
| Sub-page (4 KiB) hardware guards for partial writes | C6 `VICTORY_SUBPAGE_GUARDS` | - | *partial*: 4 KiB parts in write watch; guards are page-sized |
| Copies through `rep movsb` + fault handler, not the kernel | KV 0044, ours | - | *yes*: `crates/victory-gpu/src/safecopy.rs:1-12,325` (`VICTORY_SAFE_COPY`, on) |
| Title memory opened in place (`OpenExistingHeapFromAddress`) | IT `PORT_PLAIN`, RX, C6 | **loss**: 6.8 to 4.8 FPS (IT); no RAM saved (RX) | *yes, off*: `inplace.rs:65-89` (`VICTORY_INPLACE`). Keep off |
| Constants heap in place (renderer port 1) | IT, foxhound | **gain** on IT (about 9.2 to 11-14 FPS at peaks; port 2, descriptor stores, about 8 to 9.2) | *yes, on*: `port.rs:71-78`, profile `:182`. Keep; foxhound's desktop loss does not transfer |
| Title memory as a driver L0 heap at its own address | MD `uma_driver.rs` (XCL idea) | - | *no* |
| GPU-written blocks kept only in VRAM, fetched on CPU fault | C6 `lazy.rs` | - | *partial*: `VICTORY_WC_NO_BACK` for write-combined copies only (`shadow.rs:2157-2161`, profile on) |
| Fewer / lazy card compares | TN `lazy.rs`, MD `lean.rs`, C6 | - | *no*; our compare/hash measured about 0.7 ms (`plan-30fps.md` 0.2), so low value |
| Wide (64-thread) card hash, batched send-and-hash | RX, KV 0041 | RX: card 22 to 5-7 ms | *partial*: `VICTORY_CARD_HASH_LEN` (`shadow.rs:4452-4456`); no wide hash, no sync batch |
| Scratch-chunk floor under RAM pressure | IT `SPARE_FLOOR` | **+34 % median** | *no*: all spares dropped when pressured (`host.rs:538-542`, `2185-2202`); limit `min(SPARE_MOST)` and profile `VICTORY_SCRATCH_SPARE_MB=32` |
| Per-list upload / budget / batch buffer pools | IT, TN `recycle.rs`/`uav_pool.rs`, SK `BUDGET_PACK`, RX list upload pool | RX: 20 ms a frame of driver frees to 0 | *no*: "shortcut: one buffer per copy" (`host.rs:7187-7197`); `budget` `7258`; `batch_place` `7403` |
| mimalloc for the layer's heap | IT `heap.rs` (from victory-sley) | free RAM 0.1 to 1.0 GB | *no*: `copystat.rs:429` wraps the process heap |
| Command-allocator trim, prelude pool | SK, TN | - (desktop: -254 MB heap) | *no* |
| Loose windows: reuse a containing window | IT `LOOSE_CONTAIN` | duplicates 320 to 160 MB | *partial*: `holder()` only within the cell with `fine()` (`shadow.rs:5486-5530`) |
| LRU retirement of idle loose windows | upstream #3848 | - | *partial*: `VICTORY_WINDOW_IDLE_MS` (profile 2000) |
| Window grid 1 MiB + tails on 16 GB | TN launcher | **worse** on RX and IT | *ours*: 512 KiB + tails (`shadow.rs:5273-5320`, profile `:129-130`). Keep |
| Card copies of title buffers (`CARD_BUFFERS_MB`, `MIN_KB`) | all | **worse** at 512/960 MB and `MIN_KB=64` (DA, RX, IT) | *yes, on*: profile `:125-126` 512 MB / 64 KiB |
| Copies done on the card (`CARD_STEPS=2`) | cool_fox | **2.2-2.8 vs 4.4-4.9 FPS** with it (DA) | *yes, on*: profile `:168`, `host/card_steps.rs:10,79` |
| Card windows (bus-read windows in VRAM) | ours, TN | DA: no gain at 1024 MB with a 300 MB texture budget | *yes, off*: `shadow.rs:466-495` (`VICTORY_CARD_WINDOWS_MB`) |
| ReBAR / `GPU_UPLOAD` for read-only copies | KV 0039, miranda | - | *yes, off*: `VICTORY_WINDOWS_BAR_MB` (`shadow.rs:511-524`), `VICTORY_SEND_BAR` (`host/send.rs:137-145`). With ReBAR on, test small sizes; it competes with textures for the 3.37 GB |
| Hot/cold migration of title memory between card and RAM | XM `um/residency.rs` | - | *no* (static card budgets) |
| VRAM budget cap for every consumer | foxhound, anaconda | - | *yes*: `host.rs:1019-1032` (`VICTORY_VRAM_BUDGET_MB`) |
| No room credited near budget | foxhound `ROOM_REAL` | - | *yes*: `resource.rs:1899-1920` |
| Best-fit pool placement | foxhound, anaconda | - | *yes*: `pool.rs:191-223` (`VICTORY_POOL_BEST_FIT`) |
| 4 KiB placement of small textures | RX, TN `POOL_SMALL`, Voltexs | RX: about 300 MB less, empty textures 1,144 to 0 | *yes*: `pool.rs:675-690` (`small_placement`) |
| Residency priorities | ours, RX | RX: shared -1 GB but no FPS | *yes*: `host.rs:355-397` (`VICTORY_RESIDENCY_PRIORITY`, on) |
| Idle-texture eviction above a line | SK `SLOT_EVICT`, upstream #3848 | - | *partial*: `let_go_idle` (`resource.rs:2337`), `VICTORY_TEXTURE_PRESSURE_CAP` |
| Bindless read feedback for eviction | SK | - | *no* |
| Keep streamed-out textures a while | RX `TEXTURE_KEEP_MS=8000` | stutter frames 115 to 26 | *yes*: `descriptor/host.rs:2217-2222` (`VICTORY_TEXTURE_AWAY_MS`, 3000) |
| Mip drop / caps | DA, RX `DROP_MIPS=2` | kept on RX/DA; IT crashed | *yes*: `VICTORY_TEXTURE_MAX_DIM=512` (`texture.rs:893-904`); `DROP_MIPS` (`texture.rs:928-939`, profile 0) |
| Levels on demand (tiled) | TN `auto`, RX | IT: device loss; RX: kept | *yes, off*: `tiles.rs:75-102` |
| GPU detiling | TN, SK | - | *no* |
| Fill-ahead without a global switch to waiting | RX `FILL_AHEAD_KEEP`, KV per-block | **RX: 230 to 138 ms** | *partial*: `VICTORY_FILL_TITLE` (`host.rs:3017-3037`, off; not in profile); no per-block fill wait |
| Render-target aliasing by physical page | TN `alias_rt.rs` | RX census by address: about 60 MB | *no*: `TARGETS_AT` (`resource.rs:1561`) |
| Depth twins share scratch | upstream #2162 | - | *yes*: `resource.rs:496` |
| Mesh draws launched by an amplification stage | KV 0041 | - | *partial*: clamps batched (`indirect/batch.rs`, `VICTORY_INDIRECT_BATCH=2`) |
| Fewer joined submissions, relay at the first signal, frames ahead | IT | 238 to 172 ms; -8 ms; p90 -20 % | *partial*: `VICTORY_JOIN_PARTS` (`host.rs:3302-3325`, profile 8); `VICTORY_SUBMIT_FRAMES` (`queue/behind.rs:627-631`, default 1); no relay-each |
| Presents with the interface plane behind the queue | RX | +9 % frames | *no* (no such switch found) |
| Title threads raised, our helpers not | IT | about 4 % | *partial*: `VICTORY_HELPER_PRIORITY` raises ours (`cores.rs:96-99`, profile 1: the opposite); `VICTORY_PROCESS_PRIORITY` (`victory-hle/src/runtime.rs:280-289`) |
| Title time-step cap raised | IT `timestep.rs` | world at real time below 15 FPS | *no* |
| Title quality patches (shadows, volumetrics, LOD) | DA `engine.rs` | **no gain** (IT, RX) | *no*; low value here |
| Memory telemetry per class | SK, TN `membench.rs` | - | *yes*: `victory-hle/src/memreport.rs` (`VICTORY_MEM_REPORT`) |

---

## 4. Top 10 to adopt on this laptop

Ranked by expected effect on the measured walls (paging, memory movement, VRAM overflow), discounted by how sure the
evidence is. Expected effects are transfers from the source's machine, not measurements here.

### 1. Keep a floor of spare scratch chunks under RAM pressure

- **Expected:** large, +10 to +35 % median FPS. On the same laptop class and RAM, ImTaneax went 6.8 to 9.1 FPS, and
  the `MakeResident` waits on list threads went to 0. Our profile keeps only 32 MB of spares and drops all of them
  each sweep while pressured, which is all the time on this machine.
- **Effort:** S. **Risk:** low (about 150 MB more upload memory, which was being remade anyway).
- **Source:** ImTaneax, GPL-3.0-or-later (`IT/crates/victory-gpu/src/host.rs:2197-2300`, nightlog 30.11 03:15).
- **Sketch:**
  - In `crates/victory-gpu/src/host.rs`, replace `trim_spare_chunks()` (`:2185`) with `trim_spare_chunks_to(keep)`,
    which frees the oldest chunks down to `keep` bytes.
  - In `sweep_now` (`:538-542`) and the periodic trim (`:631`), call it with a floor: 192 MiB when
    `residency::pressured()`, 64 MiB when `residency::critical_commit()`, 0 only on the OOM emergency path.
  - In `scratch_spare_limit()` (`:2133-2150`), apply the same floor instead of `min(SPARE_MOST)`.
  - Behind `VICTORY_SPARE_FLOOR` (on unless 0). In the profile, raise `VICTORY_SCRATCH_SPARE_MB` from 32 to 192.
  - Log `MakeResident` waits by caller (ImTaneax's `#[track_caller]` counter on `resident`, `host.rs:325`) to confirm.

### 2. Pool the per-list buffers: uploads, budget words, batch arguments

- **Expected:** medium, fewer stalls on the list threads and less driver allocation churn. On real69xaros: 20 ms a
  frame of driver frees to 0, and 2,042-2,133 frames on the walk against 1,950-2,069 without. ImTaneax measured each `HostList::upload` at
  about 1.2 ms of `resident` wait, about 60 per thread per 10 s.
- **Effort:** S-M. **Risk:** low-medium (the buffer must be back in `COMMON` and past its fence; callers must write
  everything they read).
- **Source:** ImTaneax (`IT/.../host.rs:1335-1390`, `UPLOAD_POOL`, `LIST_BUDGET_POOL`, `BATCH_POOL`), trustno1
  `host/recycle.rs` and `host/uav_pool.rs`, all GPL-3.0. skornuta `BUDGET_PACK` as an idea, since it has no license now.
- **Sketch:**
  - `HostList::upload` (`crates/victory-gpu/src/host.rs:7187-7197`, marked "shortcut: one buffer per copy"): take from a
    size-class free list (quarter octaves from 64 KiB, 128 MB cap), and return the buffers in the list's reset path
    next to `give_chunks`.
  - `HostList::budget` (`:7258`, a 256-byte `shared_buffer` per list): carve 256-byte slots out of shared 64 KiB
    buffers. `batch_place` (`:7403`): reuse the `uav_buffer`s of dropped lists.
  - Note: with `VICTORY_CARD_STEPS=2` the upload is a `shared_buffer`; with item 3 it becomes an `upload_buffer`.

### 3. A/B the card-copy settings that same-class forks found costly

- **Expected:** possibly large GPU time. Dathinel (RTX 3050 Laptop 4 GB) measured cool_fox's set with
  `VICTORY_CARD_STEPS=2` and `VICTORY_CARD_BUFFERS_MIN_KB` at 2.2-2.8 FPS against 4.4-4.9 without them. real69xaros saw
  `VICTORY_CARD_BUFFERS_MB=512` double copy-back (27 to 56 ms). ImTaneax saw no gain from `MIN_KB=64` and a loss at 960 MB.
- **Effort:** S (configuration). **Risk:** low.
- **Source:** Dathinel, real69xaros, ImTaneax (measurements only).
- **Sketch:** in the Launcher's Variables column, one change a run, on the same route, with the F3 HUD's GPU ms and
  `vram breakdown`:
  - (a) `VICTORY_CARD_STEPS=0`;
  - (b) (a) plus `VICTORY_CARD_BUFFERS_MIN_KB=1024`;
  - (c) (b) plus `VICTORY_CARD_BUFFERS_MB=256`.

  Change `Play-4GB-VRAM.cmd:125-126,168` only for what wins. `VICTORY_RELAY=2` and `VICTORY_WC_NO_BACK` stay.

### 4. mimalloc as the layer's allocator

- **Expected:** medium RAM gain. ImTaneax: free RAM 0.1 to 1.0 GB at the same FPS, on 16 GB. The process heap held 3.96 GB
  committed for 1.25 GB alive, which may be part of our 8-9 GB of unexplained private memory (`plan-30fps.md` 0.1).
  Less paging is the expected FPS path.
- **Effort:** S. **Risk:** low-medium (do not call `mi_collect` periodically: ImTaneax measured it as much worse).
- **Source:** ImTaneax `IT/crates/victory-gpu/src/heap.rs` (GPL-3.0, from victory-sley `9597deb9`). mimalloc is MIT.
- **Sketch:**
  - Add `mimalloc = { version = "0.1", default-features = false }` to the workspace and to `victory-gpu`.
  - Make the global allocator in `crates/victory-gpu/src/copystat.rs:429` (`Counting`) forward to `mimalloc::MiMalloc`
    instead of `System`, chosen once at the first allocation, with `VICTORY_ALLOC=system` for A/B, as `heap.rs` does
    without allocating while it reads the variable.
  - Compare `ours private` and free RAM in `VICTORY_MEM_REPORT`.

### 5. Submission pacing: fewer joined parts, more frames ahead, relay at the first signal

- **Expected:** medium, smaller p90 and some median.
  - ImTaneax: joining at most 4 parts instead of 16 gave 5 of 6 pairs faster, up to 238 to 172 ms.
  - Relay-each: -8 ms.
  - 2-3 frames ahead: p90 195 to 157 ms.
  - real69xaros found `JOIN_PARTS=8` no better than 1.
- **Effort:** S (config) plus S (relay-each port). **Risk:** low; more frames ahead add latency and in-flight memory.
- **Source:** ImTaneax, GPL-3.0 (`host.rs:3483-3489`, `3906-3912`, `queue/behind.rs:718-724`).
- **Sketch:**
  - A/B `VICTORY_JOIN_PARTS=4` (profile `:181` has 8) and `VICTORY_SUBMIT_FRAMES=2`, then 3 (`queue/behind.rs:627-631`,
    default 1). Our `crate::ab::pick("VICTORY_JOIN_PARTS")` already allows an in-run A/B (`host.rs:3325`).
  - Port `RELAY_EACH` into our relay's landing loop: stop the batch at the first title signal and publish it before
    landing later flights.

### 6. Loose windows: reuse a containing window, and retire idle ones

- **Expected:** RAM -150 to -500 MB. ImTaneax halved duplicated window bytes (320 to 160 MB); upstream #3848 LRU-retires
  windows idle 300 frames above 256 MiB.
- **Effort:** S (contain) plus M (retire). **Risk:** low / medium (retirement must bump the generation so page tables and
  heap slots stop pointing at the copy).
- **Source:** ImTaneax `IT/.../shadow.rs:5424-5480`, upstream PR #3848, both GPL-3.0.
- **Sketch:**
  - In `shadow::loose` (`crates/victory-gpu/src/shadow.rs:5486`), before making a new window, look up
    `LOOSE.range(..=(address, MAX))` for a window that starts up to 64 MiB below and ends at or past `end`. Insert it
    under the new key and count hits.
  - Then extend the existing `VICTORY_WINDOW_IDLE_MS` trim into an LRU with a byte line (above X MB down to Y).

### 7. Fills that read ahead of flights: no global fall-back to waiting

- **Expected:** possibly large where it applies. On real69xaros's base, one stale read switched every later fill to
  waiting: two waits a frame, 115 ms, and 230 to 138 ms a frame once removed. On our base the analogous wait is
  "title memory read". ImTaneax measured `VICTORY_FILL_TITLE=1` taking it from 9.2 to 1.6-2.3 ms a frame. ScarlettPort's
  notes quote "some 30 ms of a 130 ms frame" for the same code path.
- **Effort:** S (A/B) then M (per-block wait). **Risk:** medium (a fill may see the previous frame's GPU result, as a
  late-readback emulator would).
- **Source:** real69xaros `RX/.../host.rs:4057-4131`, Kelvaroq documentation ("fill_ahead" table), GPL-3.0.
- **Sketch:**
  - First A/B `VICTORY_FILL_TITLE=1` (`crates/victory-gpu/src/host.rs:3017-3037`, off and not in the profile).
  - If it helps, replace the all-or-nothing decision with a set of 64 KiB blocks known to be written by in-flight
    shaders: a fill waits only when its range meets one.

### 8. Texture keep window and two system settings (configuration only)

- **Expected:**
  - streaming stutter down: real69xaros, frames over 250 ms 115 to 26 with 8 s;
  - possibly +20 % FPS from turning off hardware-accelerated GPU scheduling (real69xaros: 4.97 on vs 6.38 off).
- **Effort:** S. **Risk:** low (a little more VRAM held for textures).
- **Source:** real69xaros (measurements).
- **Sketch:**
  - `VICTORY_TEXTURE_AWAY_MS=8000` (`crates/victory-gpu/src/descriptor/host.rs:2217-2222`, default 3000); not 20000,
    which was worse there.
  - In the README troubleshooting, add: try "Hardware-accelerated GPU scheduling: Off" (a Windows setting the user
    changes) and close other apps before measuring. real69xaros saw 4.84 vs 3.96 FPS from RAM state alone.

### 9. GPU-written blocks stay on the card until the CPU touches them

- **Expected:** medium-large less copy-back and bus traffic (callisto6 claims 63.8 to 8-10 MB a frame of GPU-to-CPU
  fetches). It also shortens the landing work that our relay does every frame.
- **Effort:** M-L. **Risk:** high (fault-handler ordering with guards, aliasing views, DirectStorage and kernel writes).
  callisto6 needed a crash fix on 16 GB PCs.
- **Source:** callisto6 `C6/crates/victory-gpu/src/lazy.rs`, GPL-3.0. Its base is cool_fox `f4b48ad`, ours too.
- **Sketch:**
  - In `shadow.rs`'s landing path (where `VICTORY_WC_NO_BACK` decides at `:3191-3218`), for card copies at least
    256 KiB, mark 64 KiB blocks found written as GPU-only instead of fetching them.
  - `VirtualProtect` their title pages `PAGE_NOACCESS`.
  - In `watch.rs`'s handler, a fault on such a block fetches it synchronously (copy queue), restores the protection
    and promotes the block to CPU-hot for good.
  - Exclude fences, descriptor heaps, DirectStorage targets and small buffers, as callisto6 does.

### 10. Render targets: a physical-page census, then aliasing only if it pays

- **Expected:** unknown, from about 60 MB (real69xaros, aliasing by *address*) to the 0.8-2.4 GB trustno1's header
  implies (aliasing by *physical page*). Our targets hold 1.7 GB.
- **Effort:** S (census) then L (aliasing). **Risk:** none for the census; high for aliasing (trustno1 turned it off for
  stale blocks).
- **Source:** trustno1 `alias_rt.rs` (GPL-3.0); real69xaros TRICKS #78 (method).
- **Sketch:**
  - Census: next to `TARGETS_AT` (`crates/victory-gpu/src/resource.rs:1561`), for every live non-fill target, resolve
    its title range to (section, 64 KiB page) through `victory-hle` xmem's page tables. Log
    `sum(host bytes)`, `distinct address bytes` and `distinct physical bytes` on the `vram breakdown` line.
  - Only if physical is far below the sum: port `alias_rt.rs`'s reserved resources on 16 MiB tier-2 heaps keyed by
    (section, page), with aliasing barriers (`host/place.rs:167` has the form).
  - Add what trustno1 lacked: a discard (`DiscardResource`) or clear on the first write after an owner change, which is
    the likely cause of its stale blocks.

### Next after the ten

- **Kelvaroq mesh launch** (M-L, GPL-3.0, patch 0041). It removes per-draw clamp passes and full waits; on the RTX 5080
  the card's busy share fell from 78 to 35 %. We already batch clamps (`VICTORY_INDIRECT_BATCH=2`), so first count our
  full waits per frame.
- **Presents behind the queue** (real69xaros `VICTORY_PRESENT_PLANES_BEHIND`, +9 % frames). Check first whether our
  present waits on the submitting thread's lock.
- **Wide card hash and batched send-and-hash** (real69xaros, Kelvaroq). Only if `VICTORY_CARD_METER`-style timing shows
  more than the 0.7 ms our replay found.
- **Allocator trim and prelude pool** (skornuta, via trustno1).
- **Title time step** (ImTaneax `timestep.rs`): not FPS, but below 15 FPS the world otherwise runs slow.
- **Heat-based card windows** (xmem idea): move the hottest windows into VRAM within a reserve, instead of a static
  `VICTORY_CARD_WINDOWS_MB`.

---

## 5. What the evidence says not to do here

- **In-place title memory** (`VICTORY_INPLACE`, a `PORT_PLAIN` equivalent, callisto6's zero-copy sections) on a 4 GB card
  over x8: slower in every same-class run, sometimes wrong colours.
- **Larger card budgets for buffers** (`VICTORY_CARD_BUFFERS_MB` 512 or more) on 4 GB: textures lose room, copy-back grows.
- **Finer window grids** (1-2 MiB) on this tree family: more duplicates and copies.
- **Working-set pinning** (`VICTORY_KEEP_RAM_GB`, 9 GB minimum): device loss, or 20-85k page faults a frame.
- **Periodic heap collection** (`mi_collect`): RAM is refaulted at once.
- **Frame generation** at 5-10 real FPS: all three same-class forks dropped it.
- **Title quality patches and lower render scale** below 0.5: no gain, because the card's time is many compute passes.
- **`VICTORY_LEVELS_ON_DEMAND=1`**: device loss on ImTaneax's 4 GB tree, but kept on real69xaros's. Our profile keeps
  it off; leave it off unless the texture cap changes.
- **Our `bvh_skinning` and light-probe skips** lost on both other same-class trees. They are not obviously wrong for our
  tree (our measurement was on it), but they are worth re-checking after items 1-3.

---

## 6. Licenses

Our fork is GPL-3.0-or-later.

| Source | License | May code be ported? |
|---|---|---|
| ImTaneax, Dathinel, real69xaros, snre-fluar, trustno1, Mandy, callisto6, Voltexs, Krighz, xmem (Rust), Kelvaroq (main), anaconda, klbf-lab, DexNom, DoubleGhosty, miranda, VI-BR-PORT, xvalkyrie, Victory-United, upstream VIctory | GPL-3.0 (most say -or-later) | Yes, with the author named in the commit, as our README already does |
| Kelvaroq `research/` | GPL-2.0-or-later | Yes |
| mimalloc (crate) | MIT | Yes |
| Mandy `uma_driver.rs` | GPL-3.0, but "XCL's way" | The method only, in our own words, unless it is confirmed that no XCL code is in it |
| skornuta/victory-memory-stack | None at HEAD; GPL-3.0 at `57fb136`; the patches modify GPL-3.0 code | Take the same code from trustno1's GPL-3.0 tree, where it is merged; otherwise ideas only |
| XCL (ScarlettPort `runtime/xcl`, XSEmu's base), PercyScarlett | GPL-2.0-only | Ideas only, no code |
| devadobe11-pixel/victory-series-s-profile, FQY55kai/ZJOU-VICTORY | No license | Ideas only |
| loony (MIT), boxpcxs (Apache-2.0), WelcomeToFlorida (Unlicense) | Permissive | Yes with attribution (nothing taken here) |
| cool_fox, avatarmanz, Belobug, vitutu1 | GPL-3.0 when public; now gone | Code already in our tree keeps its license |

Nothing in this note depends on game files, keys or SDK material. Projects that ship binaries, ask users to copy files
into the game folder, or point to non-GitHub downloads were read for their text only.

---

## 7. Method

- **Site:** `portwatch-vi.xyz/lab/`, tried by WebFetch (TLS error) and curl (redirected to the provider's block page).
  Not read.
- **GitHub API, unauthenticated:**
  - forks of Marvisak/VIctory by stars (2,693 forks, top 100 listed);
  - repository searches `victory 4gb`, `victory laptop`, `victory vram`, `victory gtx`, `victory low vram`,
    `scarlett xbox` (forks included);
  - metadata of 18 repositories;
  - upstream PRs #2162, #3438 and #3848.
- **Shallow clones** into a scratch folder outside this repository, read with grep and sed, nothing built or run:
  ImTaneax, real69xaros, Dathinel (`main` and `coolfox-4gb`), snre-fluar, trustno1, skornuta, anaconda, straightstatic2108-hub,
  DexNom, Krighz, callisto6, Voltexs, red-m00n, devadobe11, crossducking, upstream VIctory, xmem, Kelvaroq, Mandy,
  DoubleGhosty, miranda, ScarlettPort, klbf-lab, VI-BR-PORT, xvalkyrie.
- **Switch names:** the `VICTORY_*` names each tree reads were diffed against ours (414 names) to find what is new.
  Candidates were then grepped in our tree for an equivalent under another name.
- **Not verified:** README claims of projects without measurements in their own logs (Kelvaroq's unreleased memory
  layer, callisto6's figures, Krighz's figures). straightstatic2108-hub's GitHub description ("GTX 1060 3 GB, card-memory
  accounting") does not match its README (an RX 7900 XTX copy) and was not pursued.
