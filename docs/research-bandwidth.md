# Bandwidth and transfer granularity on the 4 GB laptop

Research notes, written 2026-11-30. Nothing in the code or the system was
changed. This note builds on [research-memory.md](research-memory.md),
[research-foxhound.md](research-foxhound.md) and [plan-30fps.md](plan-30fps.md).
It refers to their items (research-memory #N / C N, Foxhound T N, plan S N / A N)
and does not repeat them.

It answers two questions:

1. What makes the PCIe link and the VRAM effectively faster on this laptop?
2. What is the right transfer size ("spoonful") at each stage of the emulator?

`file:line` references were read from the working tree on 2026-11-30, which has
uncommitted changes in `host.rs`, `shadow.rs`, `pool.rs` and `resource.rs`.
Line numbers may drift; function names are stable.

---

## 0. Summary

- **The link is as fast as it will get.** Measured: PCIe 3.0 x8, no link errors,
  ASPM already off on AC, ReBAR on. The CPU (5800H) and the laptop's wiring fix
  it at Gen3 x8, about 7.9 GB/s per direction, roughly 6.5-7 GB/s in practice.
  No setting raises that. "Faster" here means two things: **send fewer bytes over
  the link**, and **stop Windows moving memory behind our back** (paging RAM and
  demoting VRAM).
- **The frame is serial.** In the logs, preparing + on the GPU + copying back is
  about equal to ms/frame. Example, `C:\Games\victory-logs\run5.log`: 59.2 + 54.6
  + 11.9 = 125.7 ms of a 130.1 ms frame. So every millisecond removed from any
  stage shows up in the frame time. CPU-side wins count as much as GPU-side wins.
- **The copy stage is bound by page faults, not by memcpy.**
  - It moves 29 MB in 14-21 ms, about 1.7 GB/s.
  - One Zen 3 core copies resident memory at 10+ GB/s, and the copy is a single
    `rep movsb` (`safecopy.rs:30`).
  - At 4,000-13,000 pages in per second and about 7 FPS, that is roughly
    600-1,900 hard faults a frame.
  - At about 0.1 ms per NVMe fault, spread over 9 threads, that comes to about
    7-25 ms. This matches the measured copy time.
  - So the right "smaller spoonful" for the copy stage is **fewer faults and
    bigger reads**: free RAM, prefetch, more requests in flight. A different copy
    routine will not help.
- **VRAM has no headroom.** `run5.log` vram breakdown:
  - In use: `vram_mb` 3,364-3,377 against the system's budget of 3,368 MB. The cap
    `VICTORY_VRAM_BUDGET_MB=3000` is only an admission line; it does not evict
    what is already there.
  - Breakdown: render targets 1,245 MB, card copies 669 MB, filled textures
    606-655 MB, and 169-207 MB free inside pool blocks.
  - `shared_mb` (3,457-3,925) is 0.9-1.2 GB more than `shadow_live_mb +
    pool_stage_mb + scratch_mb`. The likeliest reading is about 0.5-1 GB of
    demoted VRAM. That is an inference, not a measurement (research-memory C1).
- **Two findings that change earlier notes:**
  1. **ReBAR is on** (BAR1 = 4,096 MiB = all of VRAM). Windows build 26300 is past
     the 26080 that GPU upload heaps need, and the binary asks for Agility SDK 614
     (`apps/victory/src/main.rs:30`). So `D3D12_HEAP_TYPE_GPU_UPLOAD` is
     **probably available**, against research-memory section 5. It is still not a
     win until VRAM has headroom; see 2.6.
  2. **`prioritize` (`host.rs:384`) sets exactly `D3D12_RESIDENCY_PRIORITY_HIGH`.**
     Windows' own default for render-target, depth and UAV heaps is HIGH *plus*
     size/10 MB in the low 16 bits [M1]. The call therefore removes the size
     tie-break and leaves targets no better placed than by default, possibly
     worse. Code fix in 2.8.

---

## 1. The PCIe link and VRAM on this laptop

### 1.1 What was measured now (read-only queries, game not running)

| Item | Value | Source |
|---|---|---|
| Laptop | 2021 gaming laptop: RTX 3050 Ti 95 W, no MUX switch, no Advanced Optimus | `Win32_ComputerSystem`, `Win32_BIOS` |
| dGPU link | Current Gen1 x8 (idle, P8); link max Gen3; GPU max Gen4; host max Gen3; width max x16, wired x8; **0 replays** (no link errors) | `nvidia-smi -q` |
| dGPU | 95 W enforced limit, memory clock max 6,001 MHz (GDDR6, 128-bit, about 192 GB/s), 134 MiB reserved, 3,962 MB visible | `nvidia-smi` |
| BAR1 | 4,096 MiB total, so ReBAR is on and covers all VRAM | `nvidia-smi -q` |
| Display | Internal 1080p 144 Hz panel on the **AMD iGPU**; NVIDIA `display_mode` Disabled, so Optimus routing | `dxdiag /t`, `nvidia-smi` |
| HAGS | NVIDIA: `DriverSupportState:Stable Enabled:True`; AMD iGPU: `AlwaysOff` | `dxdiag /t` |
| iGPU UMA carve-out | **496 MB** dedicated (already the usual minimum) | `dxdiag /t` |
| iGPU driver | 30.0.13002.19003 (2021-22 era) | `dxdiag /t` |
| Power plan | "Turbo"; PCIe Link State Power Management: **AC Off**, DC Maximum savings; min CPU state on AC 100 % | `powercfg /q` |
| Pagefile | `C:\pagefile.sys`, system-managed, 23.7 GB allocated, peak use 8.2 GB; commit limit 39.5 GB | `Win32_PageFileUsage` |
| Memory compression | On (the "Memory Compression" process holds 496 MB) | `Get-Process`; `Get-MMAgent` needs admin |
| dGPU VRAM users now | **None**: 0 MiB in use. DWM (357 MB), Explorer, Chrome and Discord all sit on the iGPU's adapter | GPU Process/Adapter Memory counters |
| Other processes' RAM now | About 11.2 GB private in total (with the game not running). Largest groups: dev tools and IDE about 3.1 GB, Discord 1.1 GB, Chrome 0.9 GB, McAfee firewall host 0.8 GB, Edge/WebView 0.5 GB, Copilot 0.4 GB; available RAM 6.8 GB | `Get-Process`, `\Memory\Available MBytes` |
| Stage times (logs) | run5: 6.2-7.8 FPS; preparing 49-59 ms (copies 16-21 ms for 29-31 MB); GPU 55-104 ms; copy-back 12-13 ms. run6 (`VICTORY_INPLACE=1`): GPU 108-172 ms | `C:\Games\victory-logs\run5.log`, `run6.log` |

### 1.2 Ranked levers (system, driver, firmware)

Ranked by expected effect on this machine. "Verify" says how to check each one.

| # | Lever | State now | Expected effect | Why | Verify |
|---|---|---|---|---|---|
| 1 | **Free physical RAM before playing.** Quit the IDE/dev tools, Discord, browsers, Copilot, Edge WebView hosts; pause the AV real-time scan or exclude the game and cache folders | 11.2 GB private and about 4 GB working set in other processes. Free RAM in play is often under 1 GB | **Large** if paging is the wall: the copy stage and the GPU stall both fall. Estimated 10-30 % FPS from freeing 3-4 GB | Every hard fault is about 0.1 ms. The copy stage is fault-bound (section 0). WDDM must also keep the 3.5-6 GB of system-memory GPU allocations resident, and Windows lets the GPU use at most half of RAM [M2]. Nothing else on this list touches the measured wall as directly | During play: `typeperf "\Memory\Pages Input/sec" "\Memory\Available MBytes" -si 1`. Aim for under 1,000 pages/s and over 2 GB available. In the frame line, `copies … ms` per MB should rise toward 5+ GB/s |
| 2 | **Stay in Optimus (Standard) mode; keep other apps off the dGPU** | Display on the iGPU, nothing on the dGPU | **Protects about 0.4-0.6 GB of VRAM budget.** Switching costs that budget | The 2021 the test laptop has **no MUX and no Advanced Optimus** [W1][W2]. ASUS added a MUX to its whole line in 2022 [W3]. The only dGPU-direct output is the rear USB-C DisplayPort [W1]. A monitor there puts DWM's surfaces on the 4 GB card: DWM now holds 357 MB on the iGPU. The Optimus frame copy is about 8 MB a frame at 1080p, about 1.2 ms of x8 bus time at 7 FPS: negligible. The usual "MUX gives +5-15 %" applies at high frame rates, not here | Windows Settings > Display > Graphics: Discord, browsers and launchers on "Power saving". In play, list dGPU VRAM users: `nvidia-smi --query-compute-apps=pid,used_memory --format=csv`, or the `\GPU Process Memory(*)\Dedicated Usage` counters filtered to the NVIDIA adapter's LUID |
| 3 | **Confirm Gen3 under load and keep the card awake** | Gen1 at idle is normal dynamic link speed. ASPM is off on AC. `VICTORY_CARD_AWAKE=1` in the profile keeps clocks up between submissions (`host/awake.rs:1-13`) | 0 % if it already trains to Gen3 (expected). A large loss if it ever stays at Gen1 (2 GB/s) | Gen3 x8 is the ceiling. Gen1 under load would quarter it. NVIDIA "Prefer maximum performance" for `victory.exe` keeps P0 between the CPU-bound gaps. It is free, but the awake kernel already does most of this | During play: `nvidia-smi --query-gpu=timestamp,pstate,pcie.link.gen.current,pcie.link.width.current,clocks.mem,clocks.gr,power.draw,utilization.gpu,clocks_event_reasons.active --format=csv -l 1`. Expect gen 3, width 8, P0, mem 6001. `nvidia-smi dmon -s ut` adds **PCIe rx/tx MB/s**: sustained rx above about 4,000 MB/s means the bus itself is the limit in that moment [W4] |
| 4 | **Power: AC, Armoury Crate Turbo (or Manual with CPU PPT up)** | Turbo, on AC | 0-10 %. The CPU stage is about 40 % of the serial frame, so CPU clocks matter as much as GPU clocks | The 95 W figure includes Dynamic Boost, which shifts power between CPU and GPU. Silent or Performance mode lowers both | HWiNFO: CPU package power and clocks during preparing; `nvidia-smi` `power.draw` and `clocks_event_reasons` (SW Power Cap, Thermal) |
| 5 | **Pagefile: system-managed, or fixed at 32 GB minimum on C:** | Auto, 23.7 GB, peak 8.2 GB, commit limit 39.5 GB | Small: avoids growth stalls and commit failures (the 0x8007000E crash class fixed in v5.2) | Commit is fine today. Moving the pagefile to the second NVMe would split page-ins from the title's DirectStorage reads, but that disk has no drive letter and is **not to be touched**; not recommended | `Win32_PageFileUsage` PeakUsage after a session; commit in Task Manager |
| 6 | **Keep memory compression on** | On | Neutral to positive | Under this much pressure, compressing is cheaper than writing to the pagefile. 8 cores have spare time while the frame waits. Turning it off would push more pages to disk. Whether compression-store faults show in `Pages Input/sec` was not confirmed | Task Manager > Memory "Compressed"; compare `Pages Input/sec` |
| 7 | **HAGS** | On (NVIDIA) | About 0 ± 3 %; A/B only if curious (needs a reboot) | HAGS changes who schedules GPU work, not bus or VRAM speed [W5]. Some users report slightly higher VRAM use with it; not verified here | Settings > Display > Graphics > Default settings; compare `vram_mb` and FPS |
| 8 | **iGPU UMA carve-out** | 496 MB | None left | Already at the common minimum; research-memory's "lower the carve-out" is done | `dxdiag` "Dedicated Memory" of the AMD adapter |
| 9 | **VRAM overclock** (for example MSI Afterburner memory offset) | Stock 6,001 MHz | 0-3 % | The GPU loses about 33 ms a frame to residency (76 live vs 43 resident replay), not to VRAM bandwidth. Risk of artifacts or a device hang | Replay timing (`victory replay … --timing`) before/after |
| 10 | **Update the AMD iGPU driver** (ASUS or AMD package for Cezanne) | 2021-22 driver; HAGS AlwaysOff on iGPU | Small, mainly stability of the Optimus present path | The iGPU composes every frame | `dxdiag` driver date |

**Cannot be changed on this laptop:**

- The x8 wiring and the Gen3 host (no Gen4 on Cezanne).
- The MUX (absent).
- The 4 GB of VRAM.
- How Windows computes the budget. Measured: the local budget is 3,368 MB of
  3,962 MB visible (85 %). The shared budget is 7,237 MB, about half of RAM minus
  others' use [M2]. Microsoft documents what happens past the budget ("the process
  will be intermittently frozen", demotion "only as an extreme last resort"), not
  the formula [M1].
- With the display on the iGPU and no other dGPU users, there is no external VRAM
  consumer left to remove. The budget is as large as it gets.

### 1.3 Resizable BAR, now that it is on

- GPU upload heaps need ReBAR with all VRAM CPU-visible, and the
  `GPUUploadHeapSupported` flag in `D3D12_OPTIONS16` [W6][W7]. Microsoft's 1.613
  post names Windows build 26080 or later [W8]; this machine runs 26300.
- The layer logs the answer once a switch asks for it: `card memory the CPU maps
  supported=` (`host.rs:9804-9820`). No log in `C:\Games\victory-logs` has the line
  yet, because no run used those switches.
- **Verify:** one run with `VICTORY_WINDOWS_BAR_MB=64`, then look for that line.
- **What it buys here.** A CPU-written, GPU-read buffer that lives in VRAM, with
  fast CPU writes, very slow CPU reads, and no copy step [W9][W7]. Two switches use
  it:
  - `VICTORY_SEND_BAR=1` (`host/send.rs:136-145`). Measured on another machine:
    card copy commands 5.4 to 0.4 ms of GPU, but filling took 8-9 ms of CPU instead
    of 3. Here the frame is serial, so the net is about zero. Not recommended.
  - `VICTORY_WINDOWS_BAR_MB` (`shadow.rs:510-555`). Windows the GPU reads in place
    move from system RAM to VRAM, with no CPU-side copy. The comment there
    measured lists 29 to 26 ms. **It is gated at 80 % of budget**
    (`shadow.rs:540-543`), exactly like `VICTORY_CARD_WINDOWS_MB`
    (`shadow.rs:575-579`). At 100 % of budget **both do nothing**. The profile's
    current `VICTORY_CARD_WINDOWS_MB=256` is very likely inert for new windows
    today.
- **Conclusion:** ReBAR is a tool for *after* VRAM headroom exists (action 2).

---

## 2. "Smaller spoonfuls": transfer granularity per stage

How to read the per-second log lines (`host.rs:9171`, and "preparing per frame by
stage" at `host.rs:7763`):

- `copies X ms Y MB` is the title-memory refresh stage. **Y/X is the effective
  copy speed**: about 1.7 GB/s now; 6-10 GB/s means faults are gone.
- `textures X ms Y MB` is texture refresh and detile.
- `copying back X ms` is fetch and merge of shader writes.
- In the stage line, "the lists' steps (refreshes, copies, fills)" is about 20 ms
  and "copies in the card's memory and declared writes" about 13 ms.

| Stage | Current unit (file:line, switch) | Recommendation | Why | Risk | Measure with |
|---|---|---|---|---|---|
| **Write tracking** | 64 KiB page with 4 KiB parts (`watch.rs:36-55`, `VICTORY_PAGE_PARTS`, on) | **Keep.** 4 KiB is the smallest the OS can report and the fault unit; going to 4 KiB *pages* everywhere was measured slower in checks (`watch.rs:33-35`) | Parts already cut 114 MB to 29 MB a frame (`watch.rs:44-48`) | - | - |
| **Refresh fan-out** | One `wide_each` item per span (`host.rs:8305`); spans over 1 MiB cut into 256 KiB parts on the same pool (`shadow.rs:4109-4135`); threads: `VICTORY_WIDE_THREADS` (default cores/4 = 4, `shadow.rs:1566-1576`), 8 in the best settings | **A/B `VICTORY_WIDE_THREADS=12`, then 15.** With fault-bound copies, more threads means more NVMe reads in flight. The code comment says exactly this (`shadow.rs:1562-1565`) | NVMe random-read throughput grows with queue depth; each blocked thread is one outstanding read. 256 KiB parts are already the right size: big enough to amortize, small enough to balance | Low: more threads competing with the title's own threads (16 logical cores) | `copies ms` per MB; Task Manager disk queue length; FPS |
| **Prefetch of pages about to be copied** | None (no `PrefetchVirtualMemory` in the tree) | **Code (S-M):** right after the submission's write-watch asking (`watch::ask_ahead`, called at `host.rs:8301`), gather the runs that will be copied: source title pages, plus destination pages of plain-heap CPU sides (`CardCpu::Cpu`). Issue one `PrefetchVirtualMemory` with all of them. Better still, issue it for the *previous* frame's written ranges at the end of each submission, so the I/O overlaps the GPU stage | Microsoft: it "can provide performance improvements by issuing a single large I/O rather than the many smaller I/Os that would be issued via page faulting" [M3]. Pages land in RAM, not the working set, so the copy then takes a cheap soft fault | Medium-low. It is a hint that can fail under low memory [M3]. Over-prefetch adds pressure. Whether it helps for pagefile-backed private pages (vs mapped files) is not documented [M3]; measure | First add a diagnostic: `QueryWorkingSetEx` [M4] on the pages of each refresh (source and destination); log non-resident 4 KiB pages per frame. Then `copies ms` per MB before/after |
| **Keep the hot set resident** | Not done | **Code (S), experiment:** raise the process **minimum** working set (`SetProcessWorkingSetSizeEx`, soft min, no hard max) to about 6-8 GB once in the world | The memory manager trims processes above their minimum first [M5]. Our process holds both the title and our copies, so this shields its hot pages from Windows' own trimming in favour of background apps and file cache. The right needs the "increase working set" privilege that ordinary users have [M5] | Medium: it starves other apps. Useless if the process alone exceeds RAM. Do it after lever 1 | Working set in Task Manager; `Pages Input/sec` |
| **Card-copy sends (CPU to VRAM)** | Ranges of changed 4 KiB parts and dword runs (`shadow.rs:2198` `send_changed`, `host/send.rs`); send memory by powers of two from 8 MiB, spare up to `VICTORY_SEND_SPARE_MB` (profile 32; default 768 MB, `host/send.rs:126-133,150`); copies joined (`VICTORY_JOIN_COPIES=1`). Logged: 6.9 MB in 263 ranges a frame, about 26 KB each | **Keep.** Optionally join ranges whose gap is under 4 KiB, to issue fewer and larger `CopyBufferRegion`s | 263 copies × a few µs of command overhead is under 1 ms; 6.9 MB is about 1 ms of x8 bus. Not the wall. The copy engine "is generally built to saturate PCIe" but is not worth it for small or immediate work [W10] | Low | "host copies in the card's memory … per frame: X MB sent up in N ranges" (every 5 s) |
| **Fills (title bytes into upload memory)** | About 500 B each, 7-12 k a frame, 64 per job across threads (`host.rs:8381-8405`) via `copy_mapped` and `rep movsb` | **Keep.** Optional: align fill destinations to 64 B so WC lines are written whole | Writes into write-combined memory are fast only as full 64 B lines and **must never be read back** [W9]. Partial lines at each 500 B fill's ends cost a few extra bus transactions. Gain under 1 ms | Low | stage line "the lists' steps" |
| **Texture uploads (copy queue)** | Batch 24 MB / 128 textures, at most 96 MB in flight (`texture/ahead.rs:35-37`, `VICTORY_UPLOAD_AHEAD=1`); per-frame staging `VICTORY_TEXTURE_STAGE_MB` (profile 256, best settings 128; `draw.rs:2579-2592`); `VICTORY_TEXTURE_STAGE_MS=450` | **Keep 24 MB batches** (about 3.7 ms of x8 bus: large enough for full DMA efficiency, small enough not to block). Keep `TEXTURE_STAGE_MB=128`; try **64** once the world is loaded | Copy-queue use for uploads is NVIDIA's own advice [W10]. Staging lives in upload heaps, which count against the shared (RAM) budget: `pool_stage_mb` 256 in run5 | Low: slower streaming, more pop-in | `textures X ms Y MB`; `pool_stage_mb` in the vram breakdown |
| **Texture pool blocks** | 4 MiB blocks (`pool.rs:54-65`, `VICTORY_POOL_BLOCK_MB=4`; default 64), pieces up to 512 KiB (`VICTORY_POOL_MAX_KB=512`), best-fit on (`pool.rs:190-198`, `VICTORY_POOL_BEST_FIT`), `VICTORY_POOL_IDLE_BLOCKS=2` | **Keep 4 MiB.** Try `VICTORY_POOL_IDLE_BLOCKS=0`. Larger textures stay committed | Residency and demotion work per heap [M1]. 4 MiB heaps demote and return in small pieces. `pool_free_mb` is still 169-207 MB, about 6 % of VRAM in holes | Low | `pool_free_mb`, `pool_tex_mb` |
| **Residency granularity and priority** | Committed resource per target (own heap); pool blocks 4 MiB; `prioritize` sets HIGH on drawn-into textures only (`host.rs:355-395`, `VICTORY_RESIDENCY_PRIORITY`) | **Code (S):** see 2.8 | The OS demotes by priority, then size [M1] | Low | Demoted MB estimate; GPU ms |
| **Submission size** | Late path cut only at joined parts (`host.rs:5943-5951`; `VICTORY_JOIN_PARTS=8`) | **Port `VICTORY_SPLIT_SUBMIT` only as an A/B** (Foxhound T5, plan S4) | D3D12 objects are resident from creation to eviction; residency is per heap, not tracked per command list [M1]. So smaller `ExecuteCommandLists` calls do not obviously shrink what must be resident. Foxhound's 209 vs 800+ ms was not a clean A/B. **Uncertain**: lower than plan S4 ranked it | Low | GPU ms |
| **Windows (title memory outside buffers)** | 512 KiB grid (`shadow.rs:5270-5296`, `VICTORY_WINDOW_KB=512`), tails on | **Try `VICTORY_WINDOW_KB=256`** (plan A1) | A window is allocated whole in RAM (L0); a finer grid holds less memory nobody reads. RAM is the wall | Low-medium: more windows, some overlap | `shadow_live_mb`, `shared_mb`, private MB |
| **Large pages** | None | **Do not use** | Large pages are non-pageable and need the "Lock pages in memory" right, which ordinary users lack [M6]. They would pin gigabytes on a 16 GB machine that is already paging. The write watch reports 4 KiB pages. TLB savings are small next to faults | - | - |
| **NUMA / cache** | - | **Nothing to do.** One CCX, 8 cores, 16 MB L3, one NUMA node | 29 MB a frame is larger than L3. Non-temporal stores would only matter for write-back destinations the CPU does not read again, worth under 1 ms | - | - |
| **CPU copy routine** | `rep movsb` (`safecopy.rs:30`); AVX2 masked stores for merges (`safecopy.rs:44-70`); AVX streaming store in one place (`indirect.rs:1420-1432`) | **Keep.** At 1.7 GB/s the copy runs at a fifth to a tenth of what Zen 3 does from resident memory, so faults, not instructions, set the speed. Rule to keep: never read an upload/WC or GPU-upload mapping [W9] (`host.rs:9823-9827` says the same) | - | - | `copies` GB/s after the RAM fixes; if it stays under 5 GB/s with no faults, profile then |

### 2.8 Residency priorities: a small code fix

- **Now:** `prioritize` (`host.rs:355-395`) sets exactly `D3D12_RESIDENCY_PRIORITY_HIGH`
  (0xA0000000) on drawn-into textures. Buffers are skipped. Windows' default for
  the same resources is HIGH plus (size / 10 MB) in the low 16 bits [M1]. The call
  therefore adds nothing over the default and drops the size ordering.
- **Change:**
  - Give targets, depth and card UAV buffers `D3D12_RESIDENCY_PRIORITY_HIGH +
    0xFFFF`, or `MAXIMUM` (0xC8000000) [M7]. Card buffers are made at `host.rs`
    `uav_buffer`.
  - Explicitly **lower** what can afford to sit in system memory:
    - upload/staging memory and pool blocks with no use for over about 10 s:
      `LOW`;
    - other pool blocks: `NORMAL`.
  - This is research-memory C4, with the HIGH-vs-default detail added.
- **Expected:** 0-15 % GPU time, and only while over budget. It decides *what* is
  demoted, not *whether*.

---

## 3. Top 5 to try next

Settings first, one change per run, same route, 60 s after a 60 s warm-up. Use the
median of the per-second lines. Before starting, confirm the baseline has
`VICTORY_INPLACE` unset or 0. run6 had it on, with GPU at 108-172 ms against
55-104 ms in run5, and the brief's own A/B found it costs about 10 ms of GPU.

| # | Action | Exact setting / location | Expected gain | Effort |
|---|---|---|---|---|
| 1 | **Free RAM**: quit IDE/dev tools, Discord, browsers, Copilot and WebView hosts before playing; exclude the game and `%LOCALAPPDATA%\VIctory` folders from AV real-time scanning | System. Today about 4 GB working set and 11 GB private sit in other processes | +10-30 % FPS; copies 14-21 ms down to about 6-10 ms if pages-in fall under about 1,000/s | Minutes |
| 2 | **Make real VRAM headroom (about 250 MB under the system budget)** so nothing is demoted, and only then give the room to bus-read data | `VICTORY_CARD_WINDOWS_MB=0` (inert at full VRAM anyway), `VICTORY_CARD_BUFFERS_MB=384`, `VICTORY_TEXTURE_BUDGET_MB=500`; keep `VICTORY_VRAM_BUDGET_MB=3000`. Target: `vram_mb` ≤ 3,100 for the whole run, and `shared_mb − (shadow_live + pool_stage + scratch)` falling. If it holds, step `CARD_BUFFERS_MB` back up by 64 while `vram_mb` stays under 3,100 | 0-25 % (GPU 76 toward 55-65 ms) if demotion is real; about 0 if not. Costs some texture sharpness | Minutes per A/B |
| 3 | **More reads in flight for the copy stage** | `VICTORY_WIDE_THREADS=12`, then 15 (`shadow.rs:1566`) | Copies -2 to -6 ms (0-5 % FPS); larger if action 1 is not done | Minutes |
| 4 | **Prefetch and fault diagnostic (code)** | Add a `QueryWorkingSetEx` count of non-resident pages per refresh (log once a second next to `host.rs:9171`). Then one `PrefetchVirtualMemory` per submission for the runs about to be copied, after `watch::ask_ahead` (`host.rs:8301`), and for the previous frame's ranges at the end of each submission | Copies -5 to -12 ms (5-10 % FPS) if faults are pagefile reads; 0 if they are compression-store faults or already gone after action 1 | S-M (a day) |
| 5 | **Residency priority fix plus de-prioritizing cold data (code)** | `host.rs:384`: HIGH+0xFFFF or MAXIMUM for targets, depth and card UAV buffers; LOW for upload/staging (`texture.rs` staging, `host/send.rs`, scratch `host.rs:2114`) and for pool blocks idle over 10 s (`pool.rs`) | 0-15 % GPU while over budget | S (hours) |

Next after these:

- `VICTORY_WINDOW_KB=256` (RAM).
- `VICTORY_TEXTURE_STAGE_MB=64` once in the world.
- With headroom proven, a run with `VICTORY_WINDOWS_BAR_MB=64`. First it confirms
  `supported=true`; then try 128-256.
- `VICTORY_SPLIT_SUBMIT` as a cheap A/B (uncertain).

---

## 4. Uncertainties

- **Demoted VRAM.** The 0.5-1 GB figure is inferred from `shared_mb` minus named
  counters; it is not measured (research-memory C1 is still open).
- **Where the faults land.** Whether the copy-stage faults are on title pages
  (source), plain-heap CPU sides (destination) or both is unknown. Resident L0
  heaps are locked while resident, so they should not fault. The `QueryWorkingSetEx`
  diagnostic in action 4 settles it.
- **`PrefetchVirtualMemory` on private memory.** Its effect on pagefile-backed
  private memory is not documented [M3]. It is clearly meant for mapped files.
- **Gen3 under load.** Not observed: the game was not run. Gen3 is the expected
  behaviour (link max Gen3, no replays).
- **GPU upload heaps.** Support is inferred from ReBAR, the OS build and the SDK
  version, not from the flag.
- **Gain ranges.** All are estimates from the mechanism and from this machine's
  logs. They overlap: once paging stops, the next wall decides.

---

## Sources

- [M1] Microsoft, D3D12 Residency (budget, demotion "extreme last resort", default priority buckets, heap granularity): https://learn.microsoft.com/en-us/windows/win32/direct3d12/residency
- [M2] Microsoft DirectX blog, GPUs in the Task Manager (shared GPU memory up to half of RAM): https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/
- [M3] Microsoft, PrefetchVirtualMemory: https://learn.microsoft.com/windows/win32/api/memoryapi/nf-memoryapi-prefetchvirtualmemory ; open question on pagefile-backed memory: https://community.osr.com/t/ot-prefetchvirtualmemory-questions/45340
- [M4] Microsoft, QueryWorkingSetEx: https://learn.microsoft.com/en-us/windows/win32/api/psapi/nf-psapi-queryworkingsetex
- [M5] Microsoft, SetProcessWorkingSetSizeEx: https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-setprocessworkingsetsizeex
- [M6] Microsoft, Large-page support: https://learn.microsoft.com/en-us/windows/win32/memory/large-page-support
- [M7] Microsoft, D3D12_RESIDENCY_PRIORITY: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_residency_priority ; SetResidencyPriority: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device1-setresidencypriority
- [W1]-[W3] The test laptop's specifications and a review (95 W RTX 3050 Ti, Advanced Optimus not supported, no MUX switch on the 2021 model; the 2022 model added one). Links omitted to keep the test machine anonymous.
- [W4] NVIDIA, nvidia-smi documentation (query fields, `dmon` PCIe throughput): https://docs.nvidia.com/deploy/nvidia-smi/index.html ; PCIe 3.0 data rates: https://www.truenas.com/docs/references/performance/interconnectdatarates
- [W5] Microsoft DirectX blog, Hardware Accelerated GPU Scheduling: https://devblogs.microsoft.com/directx/hardware-accelerated-gpu-scheduling/
- [W6] DirectX Specs, GPU upload heaps: https://microsoft.github.io/DirectX-Specs/d3d/D3D12GPUUploadHeaps.html
- [W7] AMD GPUOpen, Effective use of D3D12_HEAP_TYPE_GPU_UPLOAD: https://gpuopen.com/learn/using-d3d12-heap-type-gpu-upload/
- [W8] Microsoft DirectX blog, Agility SDK 1.613.0: https://devblogs.microsoft.com/directx/agility-sdk-1-613-0/
- [W9] NVIDIA, Optimizing DX12 resource uploads to the GPU using CPU-visible VRAM (write-combined: fast writes, slow reads): https://developer.nvidia.com/blog/optimizing-dx12-resource-uploads-to-the-gpu-using-cpu-visible-vram
- [W10] NVIDIA, Advanced API Performance: Async Copy: https://developer.nvidia.com/blog/advanced-api-performance-async-copy
