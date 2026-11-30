# Foxhound: what it is and what VIctory-LITE could take from it

Research notes, written 2026-11-30. No code in this repository was changed.
The reference machine is the same as in [research-memory.md](research-memory.md): RTX 3050 Ti Laptop 4 GB on
PCIe 3.0 x8, Ryzen 7 5800H, 16 GB RAM. Measured there: about 4 FPS, the GPU about 78 % busy, 4.7 GB of GPU
memory spilled to system RAM, CPU threads mostly waiting. This note does not repeat research-memory.md. It
covers Foxhound only and refers back to that note's item numbers where they overlap.

Foxhound was read at commit `7281175` (2026-11-30, "Launcher: Recommended settings by card memory (v0.8.2
tiers)"). Links below point at that commit:
`F/` = `https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/`.
In the tables, `F/path#L` means that file and line in Foxhound. Paths without a prefix are in this repository.

---

## 1. What Foxhound is

**Foxhound is [readmet3xt-lab/foxhound](https://github.com/readmet3xt-lab/foxhound)**, a fork of
[Marvisak/VIctory](https://github.com/Marvisak/VIctory). It runs the same Xbox Series title natively on
Windows, and it is tuned for NVIDIA RTX. Its own description: "VIctory fork tuned for NVIDIA RTX: DLSS Super
Resolution and Frame Generation, Series X at native 1440p, fewer stalls"
([README](https://github.com/readmet3xt-lab/foxhound#readme)). It was created on 2026-11-26. When read it had
about 880 stars and 135 forks, and its newest release line was v0.8.2.

**How it was identified.** A search of GitHub repositories for "foxhound" returned 235 results. Only one of
them is a console compatibility layer. The others include:

- SAP's taint-tracking Firefox ([SAP/project-foxhound](https://github.com/SAP/project-foxhound));
- a WordPress theme ([ryelle/Foxhound](https://github.com/ryelle/Foxhound));
- a GPU ML library ([IndicoDataSolutions/Foxhound](https://github.com/IndicoDataSolutions/Foxhound));
- an OpenWrt theme, a Go scraper, and a FlightGear MiG-31 model.

Web searches for "Foxhound emulator", "foxhound xbox" and "foxhound ps5" found no other emulator by that name.

Foxhound is also clearly the project the VIctory community calls "foxhound":

- [randomkidmakesthis/foxvic-scarlett](https://github.com/randomkidmakesthis/foxvic-scarlett) describes itself
  as "foxhound (DLSS/FrameGen/1440p) merged with scarlett".
- [CertifiedCereal/VIctory-foxhound-3080](https://github.com/CertifiedCereal/VIctory-foxhound-3080) and
  [Hardrocksnail/VIctory-NVIDIA-8GB](https://github.com/Hardrocksnail/VIctory-NVIDIA-8GB) build on it.
- trustno1-coder/VIctory-NVIDIA moved onto foxhound `02fc18a`
  ([foxhound issue #10](https://github.com/readmet3xt-lab/foxhound/issues/10)).

**Relation to cool_fox and to this fork.** Foxhound "was taken from" `codec-d/cool_fox`. Its credits list the
same parents as ours: VIctory, fxceless/victory-fork, avatarmanz/VIctory-7900XTX, cool_fox and
Belobug/VIctory-Belobug-AMD. They also add DexNom/VIctory and trustno1-coder/VIctory-NVIDIA
([README, Credits](https://github.com/readmet3xt-lab/foxhound#credits)). The two trees are therefore close
relatives:

- The crate layout is the same, and `docs/architecture.md` is byte-identical.
- Many functions are line-for-line the same. For example, `legacy_mul`, `max_min`, `room()` and the submission
  send loop differ only by the additions described below.
- Ports are usually small diffs, not re-implementations.
- Foxhound's code reads 493 distinct `VICTORY_*` names and ours reads 402. About 160 names exist only in
  Foxhound.

**What it needs.** Its README lists:

- Windows 10 or 11, a CPU with AVX2 and an SSD;
- **32 GB of RAM or more**, plus RAM and page file together of at least 52 GB;
- an RTX card for DLSS;
- the user's own copy of the title, build v1.0.2.1;
- for DLSS, NVIDIA's Streamline SDK, which each user downloads from NVIDIA's own GitHub release
  ([README, What you need](https://github.com/readmet3xt-lab/foxhound#what-you-need)).

The repository ships no game files and no NVIDIA binaries. Its asset policy has one exception, the BCPack
constant tables `crates/victory-formats/src/bcpack-tables.bin`, which its licence does not cover
([F/docs/asset-policy.md](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/docs/asset-policy.md)).
That file is the same exception VIctory carries. Nothing else in the project depends on keys, firmware or SDK
material. This study read only its own Rust, C# and PowerShell code and its documents.

**What it is tested on.** One PC: RTX 4070 SUPER 12 GB, Ryzen 7 7800X3D, 32 GB, 1440p. Results there:

- Roughly 30 fps in light gameplay, 18-25 fps in heavy scenes.
- The limit is one CPU thread (the submitting thread). The card is idle about a third of the time when the
  frame rate falls.

It is **not** a low-VRAM fork:

- Its launcher sends every card under 10 GB to the Series S profile with DLSS Performance
  ([F/launcher/Launcher.cs#L761](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/launcher/Launcher.cs#L761-L790)).
- Its open issues report 8 GB cards running short of memory
  ([#5](https://github.com/readmet3xt-lab/foxhound/issues/5),
  [#68](https://github.com/readmet3xt-lab/foxhound/issues/68),
  [#76](https://github.com/readmet3xt-lab/foxhound/issues/76)).
- One RTX 2050 **4 GB** laptop user with 16 GB of RAM reports "approximately 4–7 FPS" of real rendering
  ([#33](https://github.com/readmet3xt-lab/foxhound/issues/33)). That is the same class of result as ours.

Foxhound is therefore a source of individual techniques. Running it in place of VIctory-LITE would not help.

---

## 2. License

- Foxhound's `LICENSE` is the GNU GPL v3 text.
- Its `Cargo.toml` declares `license = "GPL-3.0-or-later"`
  ([F/Cargo.toml#L11](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/Cargo.toml#L11)).
- Its README says "GPL-3.0-or-later, as VIctory".
- Ours is also GPL-3.0-or-later (`Cargo.toml:11`).

**Verdict: code may be ported**, with attribution:

- Keep copyright and licence notices.
- Name the source commit in the commit message, as the VIctory forks already do.
- For code Foxhound itself ported, also name the original author. The ported code includes the
  VIctory-NVIDIA commits it credits, Belobug's renderer ports, and contributor PRs such as #36, #77 and #80.

Two things are **not** covered:

- **`bcpack-tables.bin`.** Excluded from the licence, and we already have our own copy.
- **XCL** ([ivall/xcl](https://github.com/ivall/xcl), GPL-2.0-only). Foxhound says it read XCL for behaviour
  only and that "no code of it is here". Nothing in this note comes from XCL.

---

## 3. Architecture summary (where Foxhound differs from VIctory-LITE)

The pipeline is VIctory's (the README for VIctory-LITE and `docs/architecture.md` describe it):

- title x64 code runs natively;
- `victory-hle` implements the console APIs;
- `victory-gpu` turns D3D12.X into host D3D12;
- `victory-shader` recompiles RDNA2 code to DXIL at pipeline creation, keyed into a cache by a fingerprint of
  every switch it reads.

Foxhound's additions fall into five groups.

1. **NVIDIA-specific shader forms.** The translator already wrote some console float instructions as one host
   instruction on AMD RDNA hosts. Foxhound extends that to NVIDIA hosts: four forms, kept only where they are
   bit-exact on the card (`VICTORY_HOST_FLOAT`).
   Other shader changes:
   - wave32 correctness fixes: `VICTORY_LOOPS_WAVE`, `VICTORY_LDS_FIRST_INIT`, `VICTORY_LDS_BOUNDS`,
     `VICTORY_LDS_LOOP_ATOMICS`, and the underwater wave64 retry;
   - D3D12 early depth for pixel shaders whose console code tests depth first (`VICTORY_EARLY_DEPTH`).
2. **Card-memory accounting.**
   - Free space inside texture blocks no longer counts as room while the card is near its budget
     (`VICTORY_ROOM_REAL`).
   - The room line depends on the budget size (`line_for`).
   - A user cap on the budget (`VICTORY_VRAM_BUDGET_MB`).
   - Best-fit placement in pool blocks.
   - Textures that find no room go first into holes in existing blocks (`VICTORY_PC_HOLES`), then into system
     memory (`VICTORY_TEXTURES_IN_PC`), and come back later (`VICTORY_TEXTURES_BACK`).
3. **Submission.**
   - An option to cut one submission into several `ExecuteCommandLists` calls so each call's residency set is
     smaller (`VICTORY_SPLIT_SUBMIT`).
   - The card's compare/rehash passes over one buffer copy are batched into one dispatch (`VICTORY_CARD_BATCH`).
   - A separate submit thread (`VICTORY_SUBMIT_SPLIT`).
   - Many CPU-side lock and allocation cuts.
4. **CPU stalls.**
   - Tiled-heap page mappings kept without Windows views (`VICTORY_SOFT_VIEWS`).
   - Single-channel planes re-uploaded only when they change (`VICTORY_PLANE_SAME`).
   - A fixed static-sampler order so the driver's pipeline cache hits across runs (`VICTORY_SAMPLER_ORDER`).
   - Write-fault and guard fixes (`VICTORY_FAULT_ASK`, `VICTORY_STORE_BESIDE`, `VICTORY_GUARD_HOT`).
   - Retired objects released on their own thread (`VICTORY_BURY_ASIDE`).
5. **Upscaling and presentation.**
   - DLSS Super Resolution replaces the title's FidelityFX upscale dispatch. It works through an import
     interposer (`victory-hle/src/modules/fidelityfx.rs`) and Streamline loaded at run time
     (`victory-gpu/src/streamline.rs`).
   - DLSS or FSR 3 frame generation on the present.
   - A launcher (C#) that prepares shaders and pipelines with the run's own switches.

---

## 4. Techniques and how VIctory-LITE compares

Labels:

- **Ours:** whether VIctory-LITE has it: *yes*, *partial* or *no*, with `file:line`.
- **Impact:** an estimate for the 4 GB / PCIe 3.0 x8 laptop, which is GPU-bound and spilling, from Foxhound's
  measurements and the mechanism. Nothing here was measured on that laptop.
- **Effort:** S is hours to a day, M is days, L is weeks.

### 4.1 GPU time and card memory (most relevant to this machine)

| # | Technique (Foxhound source) | Ours? | Impact on the 4 GB laptop | Effort | Risk |
|---|---|---|---|---|---|
| T1 | **`VICTORY_PORT_CONSTANTS` off.** The title's constants heap read in place makes the card read title memory over the bus. Foxhound measured: constant fills 4,693 to 68 a frame and the CPU thread 31.5 to 27.5 ms, but the frame 34.3 to 37.2 ms with the card 98 % busy. So it is **off** in Foxhound ([F/docs/findings.md, "Measured and not worth it"](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/docs/findings.md); [F/README switch table](https://github.com/readmet3xt-lab/foxhound#switches-worth-knowing)) | *Opposite*: **on** in our profile (`Play-4GB-VRAM.cmd:182`, code `crates/victory-gpu/src/port.rs:78`). It also locks up to 512 MB per region into RAM (`port.rs:67-69`) | **Potentially large.** This machine is GPU-bound, its bus is half a desktop x16, and its RAM is short. Shifting work from the CPU, which waits, to the bus and GPU, which are the wall, is the wrong trade here | S (config) | Low (A/B only) |
| T2 | **NVIDIA host float forms (`VICTORY_HOST_FLOAT`).** `v_max/min_f32`, `v_med3_f32` and `v_mul_legacy_f32` written as single DXIL ops where they are bit-exact on NVIDIA, with a `ZERO_SIGN` variant of the legacy multiply ([F/crates/victory-shader/src/emit/mod.rs#L327-L404](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-shader/src/emit/mod.rs#L327-L404), [F/.../emit/lower.rs#L1450-L1476](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-shader/src/emit/lower.rs#L1450-L1476), [legacy_mul F/.../lower.rs#L4336](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-shader/src/emit/lower.rs#L4336), [set_host_nvidia F/crates/victory-gpu/src/host.rs#L1160](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/host.rs#L1160)). Measured on an RTX 4070 SUPER in replays 2 GB over budget: the title's GPU work 50.7 to 40.3 and 44.4 to 36.5 ms. The volumetric local lights went 5.0 to 1.2 ms and tiled lighting 4.1 to 0.2 ms. Two other replays showed no change; the authors say the old forms' cost "depends on where the system put memory" | *Partial*: same code, gated to AMD RDNA only (`crates/victory-shader/src/emit/lower.rs:1146` `host_rdna`, `emit/mod.rs:240` `rdna_float`, `crates/victory-gpu/src/host.rs:1081` `set_host_rdna`). No `ZERO_SIGN` path (`lower.rs:3960`) | **Medium to large GPU time** in lighting-heavy scenes. Foxhound saw the gain exactly when the card was over its budget, as this laptop always is | S-M | Low-medium: bit-exact by Foxhound's own on-card tests (`valu_tests.rs`), but a shader-cache rebuild is needed |
| T3 | **Budget cap `VICTORY_VRAM_BUDGET_MB`.** Clamps the budget everything is sized from: texture line, card buffer copies, room kept for targets ([F/crates/victory-gpu/src/host.rs#L995-L1009](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/host.rs#L995-L1009), applied in `video_memory` [#L11906](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/host.rs#L11906)) | *Partial*: `VICTORY_TEXTURE_BUDGET_MB` caps texture bytes only (`crates/victory-gpu/src/resource.rs:1848-1855`). Card copies and targets still size from the system budget (`host.rs:9542-9575`) | **Medium.** A deterministic way to keep headroom so WDDM stops demoting. It automates research-memory #2 for every consumer at once | S | Low (minimum 2048 MB in Foxhound) |
| T4 | **`VICTORY_ROOM_REAL`.** `room()` credited free space inside texture blocks as room, so the queue kept making textures with the card at 99-100 % of budget. Now: no room while in-use is within 256 MB of budget ([F/crates/victory-gpu/src/resource.rs#L1887-L1952](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/resource.rs#L1887-L1952)). Also `line_for(budget)`: the budget less max(768 MiB, 5 %), never under 90 % ([#L2115-L2134](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/resource.rs#L2115-L2134)) | *No*: ours has the same credit, `used.saturating_sub(crate::pool::texture_room())`, with no near-budget refusal (`resource.rs:1857-1881`). (`line_for` gives 90 % at 4 GB, so it changes nothing here) | **Medium.** It removes one known way the card goes past budget. Fixed device hangs and "out of VRAM" in Foxhound #27/#29 | S | Low |
| T5 | **`VICTORY_SPLIT_SUBMIT=N`.** One `ExecuteCommandLists` call per N runs instead of one call for the whole submission. Rationale in the code: "every call's memory has to be resident together, and a call that names more than fits is paged". A 12 GB RDNA2 card near budget took 209 ms of card time when lists were sent one by one, against 800-1250 ms in one call ([F/crates/victory-gpu/src/host.rs#L2167-L2185](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/host.rs#L2167-L2185), used at [#L7188-L7205](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/host.rs#L7188-L7205) and [#L7253-L7270](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/host.rs#L7253-L7270)) | *No*: ours cuts only at joined parts (`host.rs:5866-5873`, `VICTORY_JOIN_PARTS=8` in `Play-4GB-VRAM.cmd:181`) and sends the non-late group in one call (`host.rs:5923-5926`) | **Unknown, possibly large.** WDDM makes each call's allocation list resident before running it. With 4.7 GB spilled on a 4 GB card, smaller calls may stop whole-call paging. The 209 vs 800+ ms figure comes from a timing run, not a direct A/B of this switch; Foxhound leaves it off by default | S | Low (more calls, slightly more CPU per submission) |
| T6 | **Best-fit placement in pool blocks.** Picks the tightest hole (exact fit first) so holes merge and blocks drain and can be returned. Measured problem: 1.1-1.9 GB free inside blocks while textures spilled ([F/crates/victory-gpu/src/pool.rs#L180-L205](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/pool.rs#L180-L205); background in [PR #54](https://github.com/readmet3xt-lab/foxhound/issues/54)) | *No*: first-fit, "The lowest place for `len` bytes" (`crates/victory-gpu/src/pool.rs:198-199`) | **Small to medium.** Our 4 MiB blocks (`VICTORY_POOL_BLOCK_MB=4`) fragment less than Foxhound's 64 MiB ones, but every block returned is VRAM that stops pushing the card over budget | S | Low (pure allocator change with unit tests in Foxhound `pool.rs:1013+`) |
| T7 | **Holes before growth (`VICTORY_PC_HOLES`).** When there is no room, a texture is placed in free space of an existing block (`grow = false`), which does not raise in-use memory ([F/crates/victory-gpu/src/pool.rs#L805-L842](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/pool.rs#L805-L842), caller [F/.../resource.rs#L3058](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/resource.rs#L3058)) | *No*. Ours either credits holes as room, and then may grow (T4), or refuses | **Small to medium.** Pairs with T4: when T4 refuses, textures still fill existing holes instead of waiting | S-M | Low |
| T8 | **Textures in system memory (`VICTORY_TEXTURES_IN_PC`) and back (`VICTORY_TEXTURES_BACK`).** A texture with no room is placed in an L0 custom heap so it is not black, and is moved back when room returns ([F/.../resource.rs#L2895-L2904](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/resource.rs#L2895-L2904), [#L2524](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/resource.rs#L2524)) | *No*. Ours waits, and caps size with `VICTORY_TEXTURE_MAX_DIM` | **Negative for speed here.** Foxhound's own measurement: with textures in system memory, card time rose from 0-2 to 50-75 ms a frame and fps fell from 27 to 10 ([F/.../pool.rs#L830-L838](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/pool.rs#L828-L838)). On PCIe 3.0 x8 it would be worse. Only worth it as an opt-in fix for black textures | M | High for FPS |
| T9 | **Batched card compares (`VICTORY_CARD_BATCH`).** Multi-span rehash and compare passes for one card copy run as one dispatch from a piece table, not one dispatch per span ([F/crates/victory-gpu/src/host.rs#L2604-L2700](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/host.rs#L2604-L2700); port of VIctory-NVIDIA 330d1c27, README "New in v0.8.2") | *Partial*: one `card_pass` per span (`crates/victory-gpu/src/host.rs:2273`); `VICTORY_CARD_REHASH_RUNS=1` joins rehash runs only (`host.rs:2290-2300`) | **Small to medium GPU time.** Fewer tiny dispatches and barriers on a card that is the bottleneck. Foxhound gives no number | M | Low-medium (WARP bit-exact test exists, `F/.../indirect.rs#L1009`) |
| T10 | **Early depth (`VICTORY_EARLY_DEPTH`).** Pixel programs whose console code sets `DEPTH_BEFORE_SHADER` get `ForceEarlyDepthStencil` ([F/crates/victory-shader/src/emit/mod.rs#L162-L220](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-shader/src/emit/mod.rs#L162-L220)) | *No* (no `early_depth`/`DEPTH_BEFORE_SHADER` in `crates/victory-shader`) | Mainly a **correctness** fix (glass and hair depth, heat-haze distance). A possible small GPU saving, since rejected pixels no longer run shaders that write UAVs or discard; not measured | M | Medium (changes translations; part of the cache key) |
| T11 | **Plane uploads only when changed (`VICTORY_PLANE_SAME`).** Single-level R8 linear textures were re-uploaded by every list every frame. In one cutscene that was 21 % of the submitting thread and 25 MB of uploads a frame ([F/crates/victory-gpu/src/texture.rs#L120-L140](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/texture.rs#L120-L140), [#L1501](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/texture.rs#L1501)) | *No*: `fill_plane` (`crates/victory-gpu/src/texture.rs:1037`) and `movie_plane` (`texture.rs:1313`) with no unchanged check | **Small to medium.** Removes upload traffic on an x8 bus (25 MB is about 3.5 ms at about 7 GB/s) and staging memory | S-M | Low |

### 4.2 Upscaling (GPU time through resolution)

| # | Technique | Ours? | Impact | Effort | Risk |
|---|---|---|---|---|---|
| T12 | **DLSS Super Resolution in place of the title's FidelityFX upscale.** The executable's imports of `amd_fidelityfx_loader_xbox.dll` are bound to an interposer, and only the upscale `ffxDispatch` (type `0x10001`) is taken and sent to DLSS through Streamline, loaded at run time from a user-supplied SDK folder ([F/docs/dlss.md](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/docs/dlss.md), [F/crates/victory-gpu/src/streamline.rs](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/streamline.rs), [F/crates/victory-hle/src/modules/fidelityfx.rs](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-hle/src/modules/fidelityfx.rs)). Modes go down to `ultraperformance` (1/3) | *No.* Ours renders at `VICTORY_RENDER_SCALE=0.5` with the title's own TAAU forced (`VICTORY_OWN_UPSCALER=1`, `Play-4GB-VRAM.cmd:114-115`, `crates/victory-loader/src/hooks.rs:72`) plus CAS sharpening | **Quality at the same cost, or a lower internal resolution at the same quality.** The RTX 3050 Ti supports DLSS SR (not Frame Generation). At 4 FPS, DLSS's own cost of about 1-2 ms is negligible. It needs the FidelityFX path, so not `OWN_UPSCALER`, and Foxhound found that path broken on NVIDIA until a wave64 upscaler shader translated ([#10](https://github.com/readmet3xt-lab/foxhound/issues/10)) | L (about 5,000 lines in Foxhound) | Medium (Streamline is a separate NVIDIA licence; users must download it themselves; we cannot ship it) |

### 4.3 CPU stalls, first-run and correctness (less relevant while GPU-bound)

| # | Technique | Ours? | Impact here | Effort | Risk |
|---|---|---|---|---|---|
| T13 | **Fixed static-sampler order (`VICTORY_SAMPLER_ORDER`).** The driver keyed its compiled pipelines by sampler creation order, which changed per run, so "the driver compiled the same pipelines again each time" (3-9 fps for the first 30 s) ([F/crates/victory-gpu/src/pipeline/samplers.rs#L69](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/pipeline/samplers.rs#L69); README "Fixed since") | *No* | Faster scene starts on every launch; no steady-state FPS | M | Low |
| T14 | **Soft views (`VICTORY_SOFT_VIEWS=copies`).** Tiled-heap page mappings kept in the books, not as Windows views. 365,000 map calls in 4 minutes and 846 ms of 1.7 s on one streaming thread before ([F/crates/victory-hle/src/modules/xmem.rs#L2160-L2260](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-hle/src/modules/xmem.rs#L2160-L2260)) | *No* | Fewer freezes at scene cuts; no steady-state GPU win | L | Medium-high |
| T15 | **Wave32 correctness (`VICTORY_LOOPS_WAVE`, `VICTORY_LDS_FIRST_INIT`, `VICTORY_LDS_BOUNDS`, `VICTORY_LDS_LOOP_ATOMICS`, underwater retry)**: fixes water tiles, cloud tiles and underwater on 32-lane NVIDIA waves ([F/crates/victory-shader/src/emit/mod.rs#L979](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-shader/src/emit/mod.rs#L979), [F/docs/underwater-wave32.md](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/docs/underwater-wave32.md)) | *No* | Picture fixes, not speed | M | Medium (shader cache) |
| T16 | `VICTORY_LEAVE_OUT` (pipeline skip list in release builds) | *Yes, by other means*: `VICTORY_SKIP_PIPELINES` works in our release build (`crates/victory-gpu/src/pipeline.rs:633-650`) and our profile already skips decal defrag, heat-haze and more (`Play-4GB-VRAM.cmd:189`) | none | - | - |
| T17 | Placed-descriptor padding cleared (the memory leak fix) | *Yes*: `VICTORY_PLACED_NORMAL` (`crates/victory-gpu/src/descriptor.rs:1332`) | none | - | - |
| T18 | Retired objects released off the completion thread (`VICTORY_BURY_ASIDE`) | *Yes, similar*: `victory-bury` thread (`crates/victory-gpu/src/host.rs:627`) | none | - | - |
| T19 | CPU submission work: `VICTORY_SUBMIT_SPLIT`, `VICTORY_STORE_BESIDE`/`GUARD_HOT`, `VICTORY_FAULT_ASK`, `VICTORY_PLANE_PIN`, `VICTORY_WIDE_THREADS`, `VICTORY_DSTORAGE_PRIORITY` (README switch table) | *Partial*: `VICTORY_STORE_BESIDE` exists (`crates/victory-gpu/src/titlewrite.rs:78`), the others do not | Little while the GPU is the wall. Worth revisiting if T1-T5 move the bottleneck to the CPU | M each | Low-medium |

---

## 5. Top recommendations and porting sketches

Order: cheapest likely win first. Measure each change with the A1 diagnostics of research-memory.md: the
`vram breakdown` line, GPU-Z bus load, and frame time.

### R1. A/B `VICTORY_PORT_CONSTANTS=0` (T1), config only

- Where: `Play-4GB-VRAM.cmd:182`. The line sets it to `1` unless already defined. For the test, set
  `VICTORY_PORT_CONSTANTS=0` in the Launcher's Variables column.
- What to compare: FPS, GPU busy %, `shared_mb` and commit.
  - Expect more CPU work on the submitting thread (Foxhound: about +4 ms).
  - Expect less bus reading by the card, and up to 512 MB per region less locked RAM (`port.rs:67-69`).
- Keep it off if FPS does not fall. Foxhound measured it as a loss even on a 12 GB desktop with a full x16 link
  ([F/docs/findings.md](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/docs/findings.md)).

### R2. Port `VICTORY_HOST_FLOAT` (T2)

Changes, all small and mirroring Foxhound commit `03ab7396` ("Shaders on NVIDIA: max/min/med3 and the legacy
product in exact host forms"):

1. `crates/victory-shader/src/emit/mod.rs`, next to `rdna_float()` (line 240):
   - add `pub const ZERO_SIGN: u32 = 16` to `mod rdna`;
   - add `host_float()`, `HOST_FLOAT_ALL = MAX_MIN | LEGACY | MED3 | ZERO_SIGN` and `HOST_FLOAT_DEFAULT`.
   - Never include `FRACT`. Foxhound excludes it because NVIDIA can return 1.0.
2. `crates/victory-shader/src/emit/lower.rs`, next to `set_host_rdna` (line 1135):
   - add `static HOST_NVIDIA: AtomicBool` and `pub fn set_host_nvidia(on: bool)`;
   - re-export it at `emit/mod.rs:121`;
   - in `host_rdna()` (line 1146), add `else if HOST_NVIDIA { super::host_float() }`.
3. `lower.rs` `legacy_mul` (line 3960): add the `exact = bits & ZERO_SIGN != 0` branch.
   - With `exact`, a constant non-zero factor asks the *other* factor whether it is 0, and the plain-product
     early return is skipped.
   - See [F/.../lower.rs#L4336-L4375](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-shader/src/emit/lower.rs#L4336-L4375).
4. `crates/victory-gpu/src/host.rs:1079-1081`: call `set_host_nvidia(vendor == 0x10DE)`.
   - Ours only has `crate::indirect::amd(&device)`. Add a vendor-ID helper like Foxhound's
     `crate::indirect::vendor`.
5. `apps/victory/src/translate.rs:254` (offline `victory shaders`) and `apps/victory/src/replay.rs:469`: set the
   same host flag (Foxhound `replay.rs:474` reads `VICTORY_HOST_NVIDIA`).
   - Otherwise precompiled translations would not match the run's.
   - The cache key already includes `host_rdna()` through `host_settings()` (`lower.rs:1128`), so the translations
     change key by themselves.
6. Port the bit-exactness test `host_forms_give_what_the_spelled_out_ones_give` from Foxhound's
   `crates/victory-shader/src/emit/valu_tests.rs#L2065`.

Expect one full shader re-translation on first run.

### R3. Port `VICTORY_VRAM_BUDGET_MB` and `VICTORY_ROOM_REAL` (T3, T4)

**`VICTORY_VRAM_BUDGET_MB`:**

- In `crates/victory-gpu/src/host.rs`, add `vram_budget_cap()`, read once with a 2048 MB minimum and logged,
  copying [F/host.rs#L995-L1009](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/host.rs#L995-L1009).
- In `Host::video_memory` (`host.rs:9542-9575`), use
  `let budget = vram_budget_cap().map_or(own.Budget, |c| own.Budget.min(c))` in the returned array and in the
  budget-change log. Do the same in `video_memory_groups` (`host.rs:9582-9598`).
- Every consumer then sizes from it: `resource::room`, `targets_room_kept`, `shadow::card_room_for`,
  `host::vram_keep` and `residency::refresh`.

**`VICTORY_ROOM_REAL`:**

- In `crates/victory-gpu/src/resource.rs` `room()` (lines 1857-1881), keep the existing `credited` test.
- Add `const REAL_MARGIN: u64 = 256 << 20`, and return `false` when `credited && used + REAL_MARGIN > budget`,
  unless `VICTORY_ROOM_REAL=0`. Log the first time and then every 20,000 times, as Foxhound does
  ([F/resource.rs#L1910-L1945](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/resource.rs#L1910-L1945)).
- Callers: `draw.rs:2609`, `draw.rs:3093`, `resource.rs:1918` (`room_lately`).

**Profile:** try `VICTORY_VRAM_BUDGET_MB` at about 85 % of the reported budget (for example 3000-3200 on this
card). Together with research-memory C1 (demotion accounting), this is the "keep headroom" policy that
research-memory #2/#6 recommends.

### R4. Port `VICTORY_SPLIT_SUBMIT` (T5)

- In `crates/victory-gpu/src/host.rs`, add `split_submit() -> usize`, read once and logged.
- Late path (`host.rs:5866-5873`): after `let cuts = parts…`, make it `mut`, then
  `cuts.extend(firsts.iter().copied().skip(n).step_by(n)); cuts.retain(|&c| c > 0 && c < lists.len()); cuts.sort_unstable(); cuts.dedup();`.
- Non-late path (`host.rs:5913-5926`): when `groups.len() == 1`, call `ExecuteCommandLists` per cut slice before
  the single `Signal`.
- This copies [F/host.rs#L7188-L7205](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/host.rs#L7188-L7205)
  and [#L7253-L7270](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/host.rs#L7253-L7270).
- Test N = 8, 4, 2 with `VICTORY_JOIN_PARTS=8` kept. Fence semantics do not change, because there is still one
  signal per submission.

### R5. Best-fit pool placement plus "holes before growth" (T6, T7)

**Best-fit:**

- `crates/victory-gpu/src/pool.rs:198-215` (`take`, first-fit): replace it with Foxhound's `place()` plus `take()`
  (tightest leftover, exact fit returns at once, lowest start on a tie;
  [F/pool.rs#L180-L220](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/crates/victory-gpu/src/pool.rs#L180-L220)).
- Port its unit test `a_small_piece_takes_the_tightest_hole`.

**Holes before growth:**

- Add a `grow: bool` parameter on the path from `pool::texture` (`pool.rs:611`) to `Pool::take` (`pool.rs:284`),
  so that `grow = false` never calls `Pool::grow` (`pool.rs:361`). Expose it as `pool::texture_in_holes`.
- In the texture-creation path that consults `room()` (`draw.rs:2609`, `draw.rs:3093`, and `texture.rs:800` via
  `room_lately`), try `texture_in_holes` when `room()` is false before leaving the texture waiting.
- Count hits and misses for the frame line.
- **Do not** port the L0 fallback `texture_pc` (T8): Foxhound's own measurements show it is a large FPS loss.

### Next after the top five

- **T11 `VICTORY_PLANE_SAME`.** Add the digest/`plane_unchanged` check to `Staging` in `texture.rs` around
  `fill_plane` (`texture.rs:1037`) and `movie_plane` (`texture.rs:1313`).
- **T9 `VICTORY_CARD_BATCH`.** Add the `CARD_COMPARE_BATCH` HLSL next to `CARD_COMPARE` (`host.rs:2178`) and a
  piece-table dispatch next to `card_pass` (`host.rs:2273`).
- **T13 sampler order.** A one-time pipeline re-compile.
- **T12 DLSS.** The largest job. It requires moving off `VICTORY_OWN_UPSCALER=1` to the title's FidelityFX path,
  porting `fidelityfx.rs` and `streamline*.rs`, and documenting that users download Streamline themselves.

---

## 6. What Foxhound does not offer for this machine

- **No low-VRAM tier.**
  - The launcher's lowest tier is "under 10 GB: Series S, DLSS Performance" (`launcher/Launcher.cs#L761-L790`).
  - Recommended RAM is 32 GB, and the commit target is 52 GB.
  - Its "Texture loading: detail on demand" was dropped as the default because it left textures black on 8 GB
    cards ([#5](https://github.com/readmet3xt-lab/foxhound/issues/5)).
- **No residency priorities, no budget-change event, no render-target aliasing.** Searching its code finds no
  `SetResidencyPriority` and no `RegisterVideoMemoryBudgetChangeNotificationEvent`. Research-memory C3/C4 remain
  ours to do.
- **Many measurements come from replays or short runs on one 12 GB desktop.** Every impact estimate above is a
  transfer from that machine, not a measurement on the laptop.

---

## 7. What was searched

- GitHub repository search: `foxhound` (235 results), `foxhound emulator` (0), `foxhound xbox` (3, all VIctory
  forks), `foxhound ps5` (0), `foxhound d3d12` (2, VIctory forks), `foxhound gnm` (0), `foxhound console` (0),
  `cool_fox` (109, mostly cool_fox mirrors and forks).
- Web search: "Foxhound emulator github" and "Foxhound Xbox Series compatibility layer VIctory fork". Neither found
  a different emulator by that name.
- Foxhound was cloned shallow into a scratch folder outside this repository. It was read, not built or run.
- Issues read through the GitHub API: #5, #10, #33, #54, #68, and a search of VRAM-related issues.

## Sources

- Foxhound repository and README: https://github.com/readmet3xt-lab/foxhound
- Foxhound at the commit read: https://github.com/readmet3xt-lab/foxhound/tree/7281175102a5c5347380e3fb550962dfe6b73986
- Foxhound docs: [findings.md](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/docs/findings.md), [dlss.md](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/docs/dlss.md), [asset-policy.md](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/docs/asset-policy.md), [underwater-wave32.md](https://github.com/readmet3xt-lab/foxhound/blob/7281175102a5c5347380e3fb550962dfe6b73986/docs/underwater-wave32.md)
- Foxhound issues: [#5](https://github.com/readmet3xt-lab/foxhound/issues/5), [#10](https://github.com/readmet3xt-lab/foxhound/issues/10), [#33](https://github.com/readmet3xt-lab/foxhound/issues/33), [#54](https://github.com/readmet3xt-lab/foxhound/issues/54), [#68](https://github.com/readmet3xt-lab/foxhound/issues/68), [#76](https://github.com/readmet3xt-lab/foxhound/issues/76)
- Upstream VIctory: https://github.com/Marvisak/VIctory
- Other projects named "Foxhound" (ruled out): https://github.com/SAP/project-foxhound, https://github.com/ryelle/Foxhound, https://github.com/IndicoDataSolutions/Foxhound
- Forks that build on Foxhound: https://github.com/randomkidmakesthis/foxvic-scarlett, https://github.com/CertifiedCereal/VIctory-foxhound-3080, https://github.com/Hardrocksnail/VIctory-NVIDIA-8GB
- XCL (GPL-2.0-only, not used): https://github.com/ivall/xcl
- NVIDIA Streamline (separate licence, user-downloaded): https://github.com/NVIDIA-RTX/Streamline/releases
