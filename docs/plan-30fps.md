# Plan: from 4 FPS toward 30 FPS on a 4 GB laptop

Research and planning notes, written 2026-11-30. No code was changed for this
note. It builds on [research-memory.md](research-memory.md) (memory and VRAM,
items #1-#14, C1-C6) and [research-foxhound.md](research-foxhound.md)
(Foxhound techniques T1-T19). It does not repeat them; it refers to their item
numbers. The Layer B starting map is in [rhi-map.md](rhi-map.md).

`file:line` references were read on 2026-11-30 while other work was being done
in `crates/victory-gpu`, `crates/victory-shader`, `crates/victory-hle` and
`apps/`. Line numbers may drift by a few dozen; the function names are stable.

Reference machine: RTX 3050 Ti Laptop 4 GB on PCIe 3.0 x8, Ryzen 7 5800H
(8C/16T), 16 GB RAM, Windows 11.

---

## 0. Summary

1. **The first wall is host RAM, not the GPU.** A memory report of a session on
   this machine (`VICTORY_MEM_REPORT=1`, 2026-11-30, about 22 minutes, numbers
   below in 0.1) shows 14.5-16.4 GB of process private commit, a working set of
   only **0.9-3.1 GB**, and **140-950 MB of free RAM** for the whole session. The
   process is paging all the time. That alone can explain threads that "mostly
   wait" and a 250 ms frame while the card renders the same frame in 43 ms in a
   replay.
2. **The second wall is VRAM over budget** (3.41-3.45 GB used of a 3.37 GB
   budget, 5.5-6.0 GB shared). The replay showed what settling residency is
   worth: 141 ms to 43 ms per loop.
3. **Most of the brief's Layer A already exists in some form.** Per-kind
   placement exists for the GPU-side copy but not for the title side; dirty
   tracking is write-watch (no faults) for private memory and guards (faults)
   only for physical-page views; dirty uploads exist but run on the drawing
   queue; GPU write-backs are already queue-ordered and landed off the
   submitting thread by the relay. What is missing is mostly **policy** (budgets
   that see RAM and demotion, residency priorities, routing by the title's
   declared flags) and **removing duplicate RAM copies**, not new pipelines.
4. **Layer B (RHI replacement) does not attack the measured wall** and is XL.
   Do its census step (B0) because it is cheap and informs Layer A; defer
   replacement.
5. **Odds of 30 FPS.** Even with memory movement removed, the replay's render
   cost is about 43 ms (23 FPS) and the submitting thread on a 5800H is likely
   35-45 ms per frame (extrapolated from Foxhound's 27.5-31.5 ms on a Ryzen 7
   7800X3D, research-foxhound T1). **Sustained 30 FPS in gameplay on this machine
   is unlikely (under 10 %).** 10-20 FPS in gameplay is a realistic goal; 25-30 FPS
   in light indoor scenes and cutscenes is possible only if the top strategies all
   work and render cost is cut by about a quarter.

### 0.1 The memory report (evidence for item 1)

From `%LOCALAPPDATA%\VIctory\memory\memory-<start>.csv` of one session (MiB, sampled
every 15 s; columns from `crates/victory-hle/src/memreport.rs`):

| t (s) | private | working set | free RAM | ours private | title private | sections | vram used / budget | vram shared | shadow_live | tex filled / targets |
|---|---|---|---|---|---|---|---|---|---|---|
| 278 | 14,828 | 6,054 | 952 | 11,695 | 2,927 | 4,679 | 3,282 / 3,368 | 4,773 | 3,199 | |
| 848 | 16,400 | 1,637 | 301 | 13,229 | 2,927 | 4,679 | 3,427 / 3,368 | 5,979 | 4,393 | |
| 1,281 | 16,401 | 940 | 142 | 13,287 | 2,927 | 4,679 | 3,410 / 3,368 | 6,053 | 4,432 | 1,021 / 1,187 |
| 1,298 | 16,033 | 3,107 | 369 | 12,874 | 2,927 | 4,679 | 3,432 / 3,368 | 5,507 | 3,974 | 1,061 / 1,187 |

Read it this way:

- **Private 16 GB plus 4.7 GB of section commit is more than the machine's RAM**,
  before the OS, the desktop and the GPU's own pinned system memory (`vram shared`
  5.5-6 GB, which WDDM must keep resident while the card uses it).
- **`ours private` is 12.9-13.3 GB.** Only about 4.4 GB of it is named by the GPU
  side's counters (`shadow_live`, L0 host copies of title buffers and windows).
  **About 8-9 GB of our own private memory is not explained by any counter.**
  The 7900 XTX notes ([findings.md](findings.md), "What is next" 5) found "lists'
  allocators 9 GB" of a similar total; this is the first thing to name (Phase A0).
- `shadow_live` tracks `vram shared` closely (shared minus shadow_live is
  1.5-2.0 GB: staging, scratch, send buffers and possibly demoted VRAM).
- The report was taken before the session's latest launch settings
  (texture caps 256/128, `VICTORY_TEXTURE_ROOM_PERCENT=85`,
  `VICTORY_CARD_WINDOWS_MB=256`, 1600x900 at render scale 0.6). Repeat it with them.

### 0.2 What the measured facts already rule out

- **"Make the CPU faster" first.** Not CPU-bound now (73 % of running-thread
  samples in waits, translation threads idle). CPU work only matters once paging
  and VRAM thrash are gone; then it probably becomes the wall (section 4).
- **Our own GPU passes.** Argument clamps 1.3 ms and compare/hash 0.7 ms of the
  frame. `VICTORY_CARD_BATCH` (Foxhound T9) is worth at most about 1 ms.
- **One costly pipeline.** The costliest is about 4 % of the frame. Render cost
  falls only through broad cuts (resolution, many passes, upscaling), not one fix.

---

## 1. Pillar-by-pillar map of the repository

Labels: **exists**, **partial**, **missing**. Each with `file:line` and switch.

### Pillar 1: memory kinds, one primary home per allocation

How title memory is made today:

| Path | What it does | Where |
|---|---|---|
| `XMemVirtualAlloc` | Host `VirtualAlloc2` with the address limits the flags ask for. **The console's GPU-access bits (0x800-0x40000), uncached and write-combined bits are dropped**: only `protect & 0x1ff` reaches the host. Every reservation at an address of our choice gets `MEM_WRITE_WATCH` (not placeholders). | `crates/victory-hle/src/modules/xmem.rs:88-199`, `HOST_PROTECTION` `:64`, write watch `:131-140` |
| Kind hints that reach the GPU side | Only two: `title_memory_allocated` (every committed region) and `title_memory_write_combined` (protect bit 0x400) | `xmem.rs:184-190`, `crates/victory-gpu/src/watch.rs:1120`, `crates/victory-gpu/src/shadow.rs:2111` |
| What the title asks for | Logged, not used: `(protect, kind, flags)` with counts and MB, 1st/2nd/4th... time | `note_protection`, `xmem.rs:206-221` |
| `XMemVirtualQuery` | Reports every committed page as graphics memory ("shortcut... remember the flags... if a title tells CPU-only memory apart") | `xmem.rs:233-236` |
| Physical pages | One pagefile-backed `SEC_RESERVE` section per `XMemAllocatePhysicalPages`, committed per page when first mapped or written; views per `XMemMapPhysicalPages`; freed pages get `MEM_RESET` | `xmem.rs:688-759`, `:767-805`, `:1257` |
| D3D12.X `CreateHeap` | **Plain CPU memory from our allocator** (`alloc_zeroed`), logged when 32 MB or more ("memory for the title from our allocator") | `crates/victory-gpu/src/resource.rs:1149-1182`, `Memory::new` `:1109-1129` |
| Committed resources through the title's allocator | Zeroed with `write_bytes` over the whole size (touches every page, so it becomes working set at once) | `resource.rs:1082-1098` |

How the host copy is placed (the GPU side's "home"):

| Data | Host home | Where, switch |
|---|---|---|
| Render targets, depth, UAV textures | Committed resource in a DEFAULT heap (card) | `resource.rs` `host_texture_as` `:2808` |
| Textures the title fills | Pool blocks in DEFAULT heaps, or committed; admission by `room()` | `resource.rs:1857` (`VICTORY_TEXTURE_ROOM_PERCENT`, `VICTORY_TEXTURE_BUDGET_MB`, `VICTORY_ROOM_REAL` `:1904`), `pool.rs` (`VICTORY_POOL_BLOCK_MB`) |
| Title buffers of `VICTORY_CARD_BUFFERS_MIN_KB` or more | Card copy (UAV buffer, DEFAULT) plus a CPU side (plain heap or L0), while card use stays under 80 % (97 % with room kept) of budget and under `VICTORY_CARD_BUFFERS_MB` | `shadow.rs:226-257`, `:378-463` (`card_room_for`, gate `:428-431`), `CardCpu` `:113`, `VICTORY_CARD_CPU_HEAP` `:262` |
| Other title buffers | L0 custom heap (system RAM the card reads over PCIe) | `host.rs:9651` `shared_buffer` |
| Windows of title memory outside buffers | L0 by default; card copy up to `VICTORY_CARD_WINDOWS_MB` **only while card use is under 80 % of budget**; GPU-upload heap with `VICTORY_WINDOWS_BAR_MB` (needs ReBAR) | `shadow.rs:483-488`, `window_room_for` `:566-590` (gate `:575-579`), `:521-553` |
| Title memory used in place (no copy) | Heap opened on the title's own pages (L0) | `crates/victory-gpu/src/inplace.rs:65-98` (`VICTORY_INPLACE`, `VICTORY_INPLACE_MB`), `crates/victory-gpu/src/port.rs:1-80` (`VICTORY_PORT_CONSTANTS`) |

Verdict:

- **Exists:** usage-driven placement of host copies (targets and filled textures on
  the card, big buffers on the card when there is room).
- **Partial:** routing by the title's declared kind. The flags are logged
  (`note_protection`) and one bit is used (write-combined: no copy-back,
  `VICTORY_WC_NO_BACK`, `shadow.rs:2143`). GPU-access bits are dropped at
  `xmem.rs:106`.
- **Missing:**
  - A single home. **Every GPU-visible byte exists in title memory (RAM) plus at
    least one host copy.** L0 copies are a second RAM copy (4.4 GB in the report);
    card copies with a plain-heap CPU side keep a third (`CardCpu::Cpu`).
  - CPU-only title memory (no GPU bits) is still write-watched and still eligible
    for windows.
  - Budget-aware placement that counts RAM pressure and demotion
    (research-memory C1/C2).
- **Important interaction found while mapping:** with VRAM at 101-102 % of budget,
  `window_room_for` (80 % gate) and `card_room_for` (80/97 % gate) refuse new card
  copies. **`VICTORY_CARD_WINDOWS_MB=256` likely does nothing today** until VRAM
  headroom exists. Check the `card_buf_mb` field of the vram breakdown line before
  and after.

### Pillar 2: persistent coherent mappings and dirty-range tracking

| Mechanism | State | Where, switch |
|---|---|---|
| Kernel write watch (`GetWriteWatch`, no faults) on private title memory; 64 KiB tracked unit with 4 KiB parts | **exists** | `watch.rs:1-60`, `:249-262`; `VICTORY_PAGE_PARTS` `:46` (on), `VICTORY_TAKE_PARTS` `:786`, `VICTORY_ASK_EARLY` `:385`, `VICTORY_ASK_ONCE` `:504` |
| Read-only guards plus vectored handler on physical-page views (these cannot be write-watched) | **exists**; this is the "OS page-fault tracking" the brief wants to replace | `watch.rs:1636` `guard`, `:1852-1907` (`VirtualProtect`), handler `:2560-2651`; `VICTORY_VIEW_GUARD` `:26`, `VICTORY_GUARD_REST` `:1330`, `VICTORY_GUARD_ASK` `:1643` |
| Stores into guarded memory done without opening the block | **exists, off** | `crates/victory-gpu/src/titlewrite.rs:1-25` (`VICTORY_STORE_BESIDE`, `VICTORY_COPY_BESIDE`) |
| Title instructions that rewrite unchanged bytes, patched to compare first | **exists, off** | `crates/victory-loader/src/write_sites.rs:1-15` (`VICTORY_WRITE_SITES=<file>`) |
| DirectStorage writes told to the tracker without faults | **exists** | `xmem.rs:1031` `pages_written`, `VICTORY_STREAM_NOTICE`, `VICTORY_PAGE_WRITES` (`watch.rs:2100`) |
| Changed-dword diffs against the CPU side before sending | **exists** | `shadow.rs:2198` `send_changed` (`VICTORY_SEND_CHANGED`), `crates/victory-gpu/src/host/send.rs:1-60` (`VICTORY_SEND_OWN`, `VICTORY_UNDER_WORDS`) |
| Persistent coherent mapping (CPU and card share bytes, nothing tracked) | **partial, off**: in-place heaps on title memory (L0 only); renderer port 1 for the 32-bit heap (profile on) | `inplace.rs`, `port.rs`; CPU-mapped VRAM (`VICTORY_WINDOWS_BAR_MB`, `VICTORY_SEND_BAR`) needs ReBAR, likely absent on this laptop |
| Software dirty marks from the writer (no OS involvement) | **missing** (needs title hooks: Layer B or write_sites) | - |

Verdict: the brief's "smart dirty-range tracking instead of page faults" is
**mostly there for private memory** (write watch is not fault-based) and **fault-based
only for physical-page views**. On a machine whose wall is paging, the guards matter
less than whether the pages are resident at all.

### Pillar 3: dirty-range uploads on the copy queue, persistent GPU mirror

| Mechanism | State | Where, switch |
|---|---|---|
| Dirty ranges of card copies sent each submission (`CopyBufferRegion` from the CPU side, or offset/value pairs by one dispatch) | **exists, on the drawing queue** (`self.queue.ExecuteCommandLists` ahead of the submission) | `host.rs:4424-4600` `card_before` (copies `:4498-4506`, execute `:4566`); `send.rs` |
| First texture uploads on a copy queue of their own | **exists** (profile on) | `crates/victory-gpu/src/texture/ahead.rs:1-60`, copy queue `:207-238`; `VICTORY_UPLOAD_AHEAD`; limits `MOST` 96 MB, `BATCH` 24 MB / 128 |
| Fetches of shader-written pieces on the copy queue | **exists** (profile on) | `host.rs:2663-2682` `relay_copy` (`VICTORY_RELAY_COPY=1`), `make_relay_fetch` `:4723` |
| Descriptor records on a copy queue | **exists** | `crates/victory-gpu/src/descriptor/host.rs:354-358` |
| A persistent mirror of the console GPU address space | **partial**: per-buffer copies plus 4 MiB / `VICTORY_WINDOW_KB` windows for the rest, let go when idle (`VICTORY_WINDOW_IDLE_MS`) | `shadow.rs:5248-5290`, `let_go_idle` `:2943` |
| Texture refreshes (re-uploads of changed textures) on a copy queue | **missing**: recorded into the lists | `texture.rs` |

Verdict: **partial.** Moving `card_before`'s sends to a copy queue is a contained
change, but the gain is bounded by how long those copies take on the drawing queue
(measure first; section 3, S6). A Xenia-style single mirror is a bad fit here:
every mirror byte the card reads would cross PCIe 3.0 x8 (research-memory, section
2 takeaways), and a VRAM mirror of 7.6 GB of title memory does not fit.

### Pillar 4: queue-ordered GPU write-backs without CPU lock-and-wait

| Mechanism | State | Where, switch |
|---|---|---|
| Submissions sent without waiting ("flights"); the present sent as a flight | **exists** (profile: `VICTORY_RELAY=2` turns on stage 3) | `host.rs:2549-2610` (`VICTORY_LATE_WAIT`), `send_late` `:5352` |
| A thread of ours lands flights in order: fetch and merge shader writes, then read-backs, bottom-of-pipe writes and fence values | **exists** | `host.rs:2612-2647` `relay`, `relay_worker` `:3584`, `relay_land` `:5026`; `Late::Write` / `Late::Signal` `:5586-5587` |
| Waits only for the flights that declared the memory a submission reads | **exists** | `relay_exact` `:2649-2661` |
| Shader-written ranges found on the card (hash compare) and merged byte-exact | **exists** | `card_back` `host.rs:5171`, `card_merge` `shadow.rs:4493`, `copy_back` `shadow.rs:3332`, `put_changed` `shadow.rs:2324`, counters `COPY_BACK` `host.rs:774` |
| Title fences | Value in our object; titles also read the value in memory; set behind flights | `crates/victory-gpu/src/fence.rs:30-40`, `host.rs:3333` `late_signal` |
| Queries (occlusion, timestamps of the title) | **missing**: query heaps only remember their description; no result is ever produced | `crates/victory-gpu/src/query.rs:1-2` |
| Title waits on GPU-written memory values | **exists**: met by a flight's bottom-of-pipe write without a wait | `host.rs:3300` `will_meet`, `:3358` `late_met` |

Verdict: **largely exists.** The remaining stalls are visible as settle reasons in
`late_line` (`host.rs:3749`: stale reads, reads of memory flights write, lists in
the air, blocking fence waits). A GPU-side write into a system-RAM mirror would
only help where the relay thread itself is late; measure `late_line` first.

### Pillar 5 (brief's Layer B): RHI-like hooks that exist

See [rhi-map.md](rhi-map.md). In short: every D3D12.X call already arrives at our
methods (command lists keep the packet limit at zero, `crates/victory-gpu/src/lib.rs:1-7`);
build-gated code patches exist (`crates/victory-loader/src/hooks.rs`); runtime
instruction-site patches exist (`write_sites.rs`); stack attribution to
`module+rva` exists (`crates/victory-loader/src/profile.rs`, `stacks.rs`,
`apps/victory-profile`); per-object method-table shims exist (replay,
`crates/victory-gpu/src/replay/hook.rs`). `crates/victory-game` has no known build
or hook yet (`KNOWN_BUILDS` is empty).

---

## 2. Metrics: what measures what

Compare runs on the same route for at least 60 s after a 60 s warm-up. Use the
median of the once-a-second lines.

| Metric | Existing source | State |
|---|---|---|
| FPS, ms/frame; **ms preparing vs ms waiting for the GPU**; copies ms/MB, textures ms/MB, copy-back ms/MB per frame | The frame line, `host.rs:9083` (`SUBMISSION_US`, `PREPARING`, `COPY_BACK`) | exists |
| Card idle per frame (card busy %) | `card_clock_line`, `host.rs:864` | exists |
| Settles and their reasons, relay waits | `late_line` `host.rs:3749`; `queue::behind_line` | exists |
| MB sent up to card copies per frame, pieces compared, fetched | "host copies in the card's memory" line, `host.rs:9066` (every 5 s) | exists |
| VRAM local/non-local MB, our parts (targets, filled textures, pool, shadows, staging) | vram breakdown, `resource.rs:2260` (`VICTORY_VRAM_STATS=1`, every 15 s) | exists |
| RAM private, working set, free RAM, commit, title vs ours | `VICTORY_MEM_REPORT=1` CSV, `crates/victory-hle/src/memreport.rs` | exists (15 s) |
| Committed vs resident by kind | memory map line, `crates/victory-gpu/src/copystat.rs:529` (diagnostics build, `VICTORY_MEMORY_MAP`) | exists (diag) |
| Page faults per frame | `copystat.rs:1121` (`PageFaultCount`: soft and hard together) | exists (diag), **not hard faults** |
| **Hard faults/s** | Resource Monitor, Memory tab, "Hard Faults/sec" per process | manual; **add**: log `\Memory\Pages Input/sec` via PDH on the frame line |
| **Free RAM and working set on the frame line** | only in the 15 s CSV | **add** (cheap: `GlobalMemoryStatusEx`, `K32GetProcessMemoryInfo`) |
| Write-watch askings, guard faults | copystat line "watches ... guard faults" (diag); `watch::ASKS` `watch.rs:1195`; "writes behind the guards" `host.rs:9049`; slow askings `host.rs:9058` | exists (part diag) |
| **Demoted MB** (VRAM allocations moved to system RAM) | none | **add** (research-memory C1) |
| **L0 bytes the card may read per frame** (windows and copies not on the card named by submissions) | none | **add** (`copystat` has per-copy statistics to start from) |
| **Unattributed private MB** (the 8-9 GB) | regions file of the memory report (addresses only) | **add**: tag our big allocations by owner (list allocators, upload chunks, descriptor memory, pipeline library, D3D12 heaps from `resource.rs:1121`) |
| GPU render cost per pass | `victory replay <capture> --timing detailed` ([replay.md](replay.md)) | exists |

---

## 3. Phased plan

Order: measure, stop paging, stop VRAM thrash, remove duplicates, then cut render
cost. Each step: files, risk, metric. "S/M/L" as in research-memory.

### Layer A

**A0. Name the memory (S, no risk).** Before any change.

- Run with `VICTORY_MEM_REPORT=1`, `VICTORY_VRAM_STATS=1`, a diagnostics build for
  the memory map line, Resource Monitor open on the Memory tab.
- Add to the frame line: free RAM MB, working set MB, private MB, `Pages Input/sec`.
  Files: `host.rs` `frame` (`:8884`).
- Add demoted MB (research-memory C1). Files: `resource.rs` `log_vram_stats`
  (`:2260`), `host.rs` `ALIVE`/`MADE` counters.
- Attribute the unexplained 8-9 GB of `ours private`: add per-owner live-byte
  counters to `resource::memory_counters` (`resource.rs:2309`) for list allocators
  and the idle list pool (`crates/victory-gpu/src/list.rs:231-300`, `IDLE_MOST`
  512 lists / 256 MB), upload chunks, D3D12.X heaps and descriptor heaps from our
  allocator (`resource.rs:1109-1129`), the pipeline library, thin streams.
- Exit: every GB of private memory has an owner; hard faults/s known.

**A1. Stop host paging (S-M, low risk).** Strategy S1 below.

- Config first, one change per run: `VICTORY_PORT_CONSTANTS=0` (frees up to 512 MB
  locked per region, `port.rs:67`, and research-foxhound T1); `VICTORY_WINDOW_KB=256`
  with `VICTORY_WINDOW_TAILS=1` (windows hold memory nobody reads,
  `shadow.rs:5259-5266`); `VICTORY_WINDOW_IDLE_MS=1000`; `VICTORY_SNAPSHOT_POOL_MB=64`;
  `VICTORY_SCRATCH_SPARE_MB=16`, `VICTORY_SEND_SPARE_MB=16`.
- Code, depending on A0: shrink the owner A0 finds largest. Make the idle list pool
  limit RAM-aware (`list.rs` `IDLE_MOST`). Drop `write_bytes` zeroing for memory that
  is fresh and already zero (`resource.rs:1092`).
- System: pagefile 32 GB+ on NVMe, iGPU UMA carve-out at minimum, no browser.
- Metric: working set rises, free RAM over 1.5 GB, hard faults/s down by an order of
  magnitude; then ms/frame and "ms waiting for the GPU".

**A2. Keep VRAM under budget with headroom (S-M, low risk).** Strategy S2.

- Already in progress: `VICTORY_VRAM_BUDGET_MB` (`host.rs:980`), `VICTORY_ROOM_REAL`
  (`resource.rs:1904`), best-fit pool placement.
- Add: residency priorities and the budget-change event (research-memory C4; no
  `SetResidencyPriority` anywhere in the tree today); demotion-aware admission
  (C2).
- Then, only once headroom exists, let card windows and card buffers use it:
  re-test `VICTORY_CARD_WINDOWS_MB` (its 80 % gate, `shadow.rs:575`).
- Metric: `vram_mb` below `budget_mb` minus 200 MB for a whole run; shared MB down;
  ms waiting for the GPU down; `card_buf_mb` up.

**A3. Smaller residency sets per submission (S, low risk).** Strategy S4: port
Foxhound's `VICTORY_SPLIT_SUBMIT` (research-foxhound R4). Files: `host.rs`
`submit` (`:5889-5898` late path, `:5944-5968` waited path). Metric: ms waiting for
the GPU; card busy %.

**A4. Remove duplicate RAM copies (M, medium risk).** Strategy S5.

- Windows over private memory in place: `VICTORY_INPLACE=1` (stage 1 is windows only;
  `inplace.rs:65-88`). The card reads the title's own pages over PCIe, which it does
  already for L0 windows, so bus cost is unchanged, while the L0 copy, its refresh and
  its RAM go. Not with stage 2 and late wait together (comment at `inplace.rs:77-82`).
- Then windows over physical-page views: make sections committable on demand as
  heaps. Today `xmem` makes them `SEC_RESERVE` (`xmem.rs:713`), which
  `OpenExistingHeapFromFileMapping` refuses (`inplace.rs:20-26`). Options: a
  `SEC_COMMIT` section per allocation (charges commit up front: the title asks 6.1 GiB
  at once, `xmem.rs:701-703`; the commit limit must allow it), or route the hot views
  the way `port.rs` does for the 32-bit heap (`arrange`, `xmem.rs:1180`).
- Card copies: replace the full CPU side by per-4 KiB hashes (research-memory C5).
- Metric: `shadow_live_mb` and `vram shared` down by GB; private down; copies MB per
  frame down; ms preparing unchanged or down; picture unchanged (replay compare).

**A5. Uploads off the drawing queue, fewer bytes (M, medium risk).** Strategy S6.

- Move `card_before`'s copies (`host.rs:4498-4566`) to a copy queue with a fence the
  drawing queue waits on (`ID3D12CommandQueue::Wait`). Keep the hash passes on the
  drawing queue. Keep `QUEUE_ORDER` (`host.rs:2699`) semantics with the relay.
- Port `VICTORY_PLANE_SAME` (research-foxhound T11).
- Route by declared kind (Pillar 1 gap): stop write-watching and windowing memory the
  title declares CPU-only. Pass the GPU bits through from `xmem.rs:106` to a new
  `victory_gpu::title_memory_kind(at, len, bits)`, and remember them for
  `XMemVirtualQuery` (`xmem.rs:233`). Confirm with `note_protection` logs first which
  combinations the title uses.
- Metric: card idle %, MB sent up per frame, write-watch askings, ms preparing.

**A6. Render cost (S, quality risk).** Strategies S3, S7, S8, S9 (section 4).
Metric: replay GPU ms per loop, then live ms/frame.

### Layer B

**B0. Census (S-M, no risk to the picture).** Find where the title's rendering layer
calls D3D12.X and the allocation functions, as function start RVAs, with counts per
frame. Design in [rhi-map.md](rhi-map.md), section 3. Output is per-build offsets
under names we choose, in `crates/victory-game` (allowed by
[asset-policy.md](asset-policy.md)). Metric: coverage (share of D3D12.X calls and of
title allocations attributed to a named function).

**B1. Shadow-validation harness (M).** The per-thread call trace and compare,
rhi-map section 4. Metric: mismatches per 1,000 calls, overhead ms/frame.

**B2. Replace in batches of 3-5 functions (L each batch, high risk).** Only for
functions whose replacement saves something measurable: allocation and placement
(gives the title's intent per resource, so GPU-only resources need no title
memory backing and no tracking). Metric: RAM private MB, write-watch askings,
mismatches stay at 0 over a 30-minute route.

**B3. Native split RAM/VRAM allocations (XL).** Only after B2 shows the title never
reads the CPU bytes of a class of resource. Expected saving: part of the title's own
7.6 GB. Speculative.

Critical view of Layer B: the measured wall is paging and VRAM thrash, which A1-A4
address directly. B2/B3 could save RAM that A4 cannot (the title's own backing of
GPU-only resources), but they are title- and build-specific, and every function
replaced is a new place for silent divergence. Do B0 because it also feeds A5 and
S10; decide on B2 with A0-A4 numbers in hand.

---

## 4. Ten strategies, ranked by expected gain per effort

Gain ranges are estimates from the mechanisms and from measurements on this
machine (the replay) and others (GTX 1650, 7900 XTX, Foxhound's 4070 SUPER). They
compound only partly: each removes one wall, and the next wall decides.

Ceiling check first. Replay steady state: 43 ms GPU (23 FPS). CPU: Foxhound's
submitting thread took 27.5-31.5 ms per frame on a 7800X3D; the 5800H has lower
single-thread speed (roughly 25-35 % lower in common single-thread benchmarks), so
expect 35-45 ms here once nothing waits. **Both walls sit above 33 ms.** 30 FPS
needs S1+S2 to remove nearly all memory movement, render cuts of about 25 %, and a
CPU cut of about 20 %, together.

### S1. Stop host paging: a RAM diet (gain: large, likely the biggest; effort S-M)

- **Mechanism.** Bring process private commit plus section commit plus pinned GPU
  system memory under physical RAM, so the working set stops thrashing.
- **Why it should help here.** Working set 0.9-3.1 GB against 14.5-16.4 GB private,
  free RAM 140-950 MB for the whole session (0.1). A hard fault costs from about
  0.1 ms (NVMe) up; a frame that touches thousands of paged-out pages waits hundreds
  of ms. That matches 73 % of running-thread samples in waits and a 250 ms frame for
  43 ms of rendering. WDDM also has to page our L0 allocations in before a submission
  that names them can run.
- **Expected gain.** 1.5x-3x frame rate (4 to 6-12 FPS) if hard faults are the main
  wait; little if Resource Monitor shows few hard faults (then S2 is the wall).
  Reasoning: the replay, which runs without the title's RAM use, is 6x faster.
- **Effort.** S for config, M for the code A0 points to. **Risk.** Low.
- **Prerequisites.** A0 (name the 8-9 GB).
- **Measure.** Hard faults/s, working set, free RAM, ms waiting for the GPU.

### S2. VRAM headroom and residency policy (gain: large; effort S-M)

- **Mechanism.** Budget cap, `ROOM_REAL`, best-fit (in progress); residency
  priorities (MAXIMUM for targets and card buffers, LOW for idle pool blocks and
  staging); budget-change event; demotion-aware admission. research-memory #2, #6,
  #7, C1-C4; research-foxhound T3, T4, T6.
- **Why.** 3.41-3.45 GB used of a 3.37 GB budget for the whole session. The replay
  went 141 ms to 43 ms per loop when residency settled. Microsoft: an over-budget
  process is "intermittently frozen" (research-memory [S5]).
- **Expected gain.** 1.2x-2x on top of S1. Cost: blurrier textures, more pop-in.
- **Effort.** S-M. **Risk.** Low.
- **Measure.** `vram_mb` vs `budget_mb`, demoted MB, shared MB, card idle %.

### S3. Resolution and pass skipping chosen from replay timings (gain: GPU -15 to -35 %; effort S)

- **Mechanism.** Lower `VICTORY_RENDER_SCALE` (0.6 to 0.5, then 0.45) and skip
  passes whose cost is high and whose visual value is low, chosen with
  `victory replay --timing detailed --compare --skip-shader <hash>` and then added to
  `VICTORY_SKIP_PIPELINES` (`crates/victory-gpu/src/pipeline.rs:633-650`). The profile
  already skips 48 pipelines.
- **Why.** Dispatches are 41 ms of a 96 ms median replay loop; no single pipeline is
  over 4 %, so the gain comes from resolution (pixel-bound passes scale with it) and
  from several mid-cost passes together.
- **Expected gain.** 0.6 to 0.5 scale cuts pixels by 31 %; pixel-bound passes are
  perhaps half the frame, so about 10-15 % of GPU time. Skipping 5-8 passes of 1.5-3 %
  each: another 10-20 %. Only shows in FPS once S1/S2 are done.
- **Effort.** S. **Risk.** Visual (missing effects, broken passes that later passes
  read). Use `--compare` pictures.
- **Measure.** Replay GPU ms per loop, then live ms/frame.

### S4. Smaller residency sets: split submissions (gain: unknown, possibly large; effort S)

- **Mechanism.** Port `VICTORY_SPLIT_SUBMIT` (research-foxhound T5, R4): one
  `ExecuteCommandLists` per N lists so each call's allocation list fits the budget.
- **Why.** WDDM makes every call's referenced allocations resident before it runs; our
  calls are joined (`VICTORY_JOIN_PARTS=8`) and name more than fits on a card over
  budget. Foxhound saw 209 ms vs 800-1,250 ms of card time on a near-budget card
  (timing run, not a clean A/B).
- **Expected gain.** 0-50 %; larger while over budget, near zero once S2 holds.
- **Effort.** S. **Risk.** Low (slightly more CPU per submission).
- **Measure.** ms waiting for the GPU, card idle %. A/B N = 8, 4, 2.

### S5. Zero-copy windows: remove L0 duplicates (gain: RAM -1 to -3 GB, FPS 0-30 %; effort M)

- **Mechanism.** Windows read in place from the title's pages
  (`VICTORY_INPLACE=1` for private memory; extend to section views, A4). Card copies
  without a full CPU side (research-memory C5).
- **Why.** `shadow_live` is 3.2-4.4 GB of L0 copies that duplicate title memory and
  are pinned for the card. L0 windows already cross the bus when read, so in place
  costs no extra bus traffic and removes copies, refreshes and RAM.
- **Expected gain.** Mostly through S1 (less RAM). Direct gain from fewer refresh
  copies: "copies ms" on the frame line.
- **Effort.** M (private memory), L (views). **Risk.** Medium: pages opened as a heap
  are locked in RAM and cannot be freed by the title while open; races with flights
  in the air (see `port.rs:44-50` for the assumption).
- **Measure.** `shadow_live_mb`, private MB, copies MB and ms per frame.

### S6. Upload volume and the copy engine (gain: 5-15 %; effort M)

- **Mechanism.** Card-copy sends on a copy queue (A5), unchanged single-plane textures
  not re-uploaded (`VICTORY_PLANE_SAME`, research-foxhound T11: 25 MB a frame in one
  cutscene), routing by declared kind so CPU-only memory is neither watched nor
  windowed. Optionally finer send granularity for big card copies (4 KiB parts exist;
  dword pairs exist for runs up to 256 bytes, `send.rs:31-37`).
- **Why.** NVIDIA's copy engine runs beside the 3D engine and is built for PCIe
  uploads; local copies should stay on the 3D queue
  ([NVIDIA, async copy](https://developer.nvidia.com/blog/advanced-api-performance-async-copy)).
  On PCIe 3.0 x8 (about 7 GB/s) 25 MB is about 3.5 ms of bus time.
- **Expected gain.** Bounded by the send copies' share of the drawing queue (measure
  with the "MB sent up" line and replay texture copies, 9 ms of a 96 ms loop).
- **Effort.** M. **Risk.** Medium (ordering with the relay's `QUEUE_ORDER`).
- **Measure.** Card idle %, MB sent up per frame, ms preparing.

### S7. Temporal pass decimation, novel (gain: GPU -5 to -20 %; effort M; speculative)

- **Mechanism.** For passes whose outputs change slowly (probe or reflection updates,
  low-frequency volumetrics, some shadow cascades), run their dispatches only on
  every other frame and leave their output textures as they were. Selection by
  pipeline hash from the replay; a per-pipeline "run every N frames" table beside
  `VICTORY_SKIP_PIPELINES`.
- **Why.** Same mechanism engines use on purpose (cascade and probe amortization);
  the outputs are persistent render targets in our layer (committed resources), so
  the previous frame's result is still there.
- **Expected gain.** Half the cost of the passes chosen. With 4-6 passes of 2-4 %
  each, 5-12 %.
- **Effort.** M. **Risk.** High: a pass may write a target another pass ping-pongs or
  clears, or the title may alias the memory; temporal shimmer. Prove each pass with
  replay pictures over several loops.
- **Measure.** Replay GPU ms with the decimation table; live picture check.

### S8. DLSS Super Resolution in place of the title's upscale (gain: GPU -20 to -35 % at equal quality; effort L)

- **Mechanism.** Foxhound's route (research-foxhound T12): interpose the title's
  FidelityFX upscale dispatch and send it to DLSS through Streamline, which each user
  downloads. Lets the internal scale drop to 0.4-0.33 with quality comparable to the
  title's TAAU at 0.5-0.6.
- **Why.** Render cost scales with internal pixels; DLSS costs 1-2 ms on this class of
  card (research-foxhound). The RTX 3050 Ti supports DLSS SR (not frame generation).
- **Expected gain.** Going from 0.6 to 0.4 scale removes 55 % of pixels; on a frame
  about half pixel-bound that is 20-30 % of GPU time, minus the DLSS cost.
- **Effort.** L (about 5,000 lines in Foxhound). **Risk.** Medium: requires leaving
  `VICTORY_OWN_UPSCALER=1`; a translated upscaler shader was broken on NVIDIA until
  fixed in Foxhound; separate NVIDIA licence, nothing of it can ship here.
- **Measure.** Replay GPU ms at equal output quality (picture compare), live FPS.

### S9. Variable rate shading injected by pipeline (gain: 0-10 %; effort M; speculative)

- **Mechanism.** Ampere supports VRS tier 2. Set `RSSetShadingRate(2x2)` (or 2x1)
  around draws of chosen pixel-heavy pipelines in our host lists (blurry by nature:
  volumetrics, particles, post-process at full screen), keyed by pipeline hash.
- **Why.** Pixel shader invocations scale with the rate (2x2: a quarter)
  ([NVIDIA, VRS](https://developer.nvidia.com/blog/advanced-api-performance-variable-rate-shading),
  [Microsoft, VRS](https://learn.microsoft.com/en-us/windows/win32/direct3d12/vrs)).
  Firaxis saw about 20 % FPS with a tier 1 version
  ([DirectX blog](https://devblogs.microsoft.com/directx/variable-rate-shading-a-scalpel-in-a-world-of-sledgehammers/)).
- **Expected gain.** Small here: 41 ms of the 96 ms loop are dispatches (compute,
  which VRS does not touch), mesh draws 13 ms. Gains only on the pixel share of draws.
- **Effort.** M (list recording in `draw.rs`, `ID3D12GraphicsCommandList5`; the replay
  does not record shading rates yet). **Risk.** Visual; derivative-sensitive shaders.
- **Measure.** Replay with the rate set, picture compare.

### S10. Title quality knobs through build-gated hooks (gain: GPU -10 to -40 % and title RAM; effort L-XL; speculative)

- **Mechanism.** Use the Layer B census (rhi-map) to find the title's own settings
  that a Series S profile uses (shadow map sizes, LOD distances, volumetric quality,
  streaming pool sizes) and patch them per build, as the render-scale patch does
  (`crates/victory-loader/src/hooks.rs`, `render_scale_patches`). This is the only
  lever on the title's own 7.6 GB and on its pass structure (research-memory 1.3).
- **Why.** Every translation-layer lever above works around the title's choices; this
  changes them. A smaller streaming pool also shrinks what S1 has to fit.
- **Expected gain.** Unknown until the knobs are found; PC ports commonly gain 20-40 %
  from medium-vs-high shadows and volumetrics. Speculative.
- **Effort.** L-XL. **Risk.** High: title- and build-specific; quality; crashes if a
  knob is read in a place not patched. Store only offsets, our names and short
  signatures ([asset-policy.md](asset-policy.md)).
- **Measure.** Replay GPU ms (replay of a capture made with the patch), RAM private.

### Considered and not ranked

- **`VICTORY_HOST_FLOAT` (research-foxhound T2).** Being implemented now: 10-25 % GPU in
  lighting-heavy scenes on Foxhound's over-budget replays. Count it as the baseline
  for S3/S7-S9.
- **More CPU/GPU overlap.** Already deep: the relay, flights with the present sent
  ahead (`late_free_present`, `host.rs:2608`), the submission line
  (`crates/victory-gpu/src/queue/behind.rs`, `VICTORY_SUBMIT_FRAMES=1`,
  `VICTORY_SUBMIT_DEPTH=64`), thin recording on eight threads
  (`crates/victory-gpu/src/list/thin.rs`). Deeper overlap (`VICTORY_SUBMIT_FRAMES=2`)
  holds more lists, uploads and descriptor slots in the air, which costs the RAM S1
  needs. Revisit only when the frame line shows the card idle behind the CPU.
- **CPU work of the submitting thread.** Will matter after S1/S2. Foxhound's CPU cuts
  (`VICTORY_SUBMIT_SPLIT`, lock and allocation cuts, research-foxhound T19) are the
  starting list.
- **GPU decompression, BCn recompression, ReBAR switches.** Low value here
  (research-memory, "Not recommended").
- **Textures in system memory** (research-foxhound T8). Large FPS loss.

### Top three to do next

1. **A0 + S1**: name the 8-9 GB of unattributed private memory, add free RAM,
   working set and hard faults to the frame line, then cut RAM until the working set
   holds (config first: `VICTORY_PORT_CONSTANTS=0`, `VICTORY_WINDOW_KB=256` with
   tails).
2. **S2**: finish the budget cap, `ROOM_REAL` and best-fit (in progress), then add
   residency priorities and demoted-MB accounting; aim for 200-300 MB of headroom for
   a whole run.
3. **S4**: port split submit, A/B N = 8/4/2 while still over budget; cheap, and
   decides whether residency-set size is part of the wait.

Then S3 with replay timings to get the render cost toward 33 ms.

---

## Sources

- NVIDIA, Advanced API Performance: Async Copy: https://developer.nvidia.com/blog/advanced-api-performance-async-copy
- NVIDIA, Optimizing DX12 resource uploads with CPU-visible VRAM: https://developer.nvidia.com/blog/optimizing-dx12-resource-uploads-to-the-gpu-using-cpu-visible-vram
- AMD GPUOpen, GDC 2017 D3D12 and Vulkan Done Right (copy timing): https://gpuopen.com/download/GDC2017-D3D12-And-Vulkan-Done-Right.pdf
- Microsoft, multi-engine synchronization: https://msdn.microsoft.com/en-us/library/windows/desktop/dn899217
- Microsoft, GetWriteWatch: https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-getwritewatch
- LWN, an ioctl() to detect memory writes (write-watch emulation cost on Wine): https://lwn.net/Articles/941132
- Microsoft, Variable-rate shading: https://learn.microsoft.com/en-us/windows/win32/direct3d12/vrs
- NVIDIA, Advanced API Performance: Variable Rate Shading: https://developer.nvidia.com/blog/advanced-api-performance-variable-rate-shading
- DirectX blog, VRS: a scalpel in a world of sledgehammers: https://devblogs.microsoft.com/directx/variable-rate-shading-a-scalpel-in-a-world-of-sledgehammers/
- Microsoft Q&A, hard faults/sec in Resource Monitor: https://learn.microsoft.com/en-gb/answers/questions/1136605/what-are-hard-faults-sec-in-resource-monitor
- Microsoft, xperf hard faults: https://learn.microsoft.com/en-us/previous-versions/windows/desktop/xperf/hard-faults
- Residency, demotion, budgets, PCIe and DLSS sources: see [research-memory.md](research-memory.md) and [research-foxhound.md](research-foxhound.md).
