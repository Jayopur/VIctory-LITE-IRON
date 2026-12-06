# VIctory LITE Steel

A fork of [vix0e0e/VIctory-LITE](https://github.com/vix0e0e/VIctory-LITE) for **ordinary PCs**: built and measured
on an **RTX 3050 Ti laptop (4 GB graphics memory) + Ryzen 7 5800H + 16 GB RAM**. It comes with one launcher that
sets everything up for your machine, so you don't have to touch settings.

> **This repository and its releases contain no game files, code or assets.** You need your own legally obtained
> dump of the title. Not affiliated with or endorsed by the game's developer or publisher.
> **Only download builds from this repository's [Releases](../../releases) page**: fake "emulator" downloads
> carrying malware are going around.

## Start in three steps

```mermaid
flowchart LR
    A["Download the zip<br/>from Releases"] --> B["Unzip into a<br/>new folder"]
    B --> C["Double-click<br/><b>Steel.cmd</b>"]
    C --> D["Step 1: pick your<br/>game_scarlett_master.exe"]
    D --> E["Step 2: your machine tier<br/>is picked for you"]
    E --> F["Step 3: <b>PLAY</b>"]
```

1. Download **`VIctory-LITE-Steel-v4-windows-x64.zip`** from [Releases](../../releases) and unzip it into a new folder.
2. Double-click **`Steel.cmd`**. It's the only thing you need to click. Everything else lives in the `engine` folder.
3. Pick your game file and press **PLAY**. (If you haven't picked a game file yet, PLAY asks for it.)

The launcher detects your graphics card and RAM on first start and fills in all the settings for your machine
(**LOW**, **MID** or **HIGH**). Only click another tier if it guessed wrong.

| Tier | For | What it sets |
|---|---|---|
| **LOW** | 4 GB graphics card or less, 16 GB RAM or less (laptops, older desktops) | Series S, textures up to 256 px, 60% of 1600x900, every load-saving feature |
| **MID** | 6-8 GB graphics card (RTX 3060 Ti / 4060 / RX 6600 class) | Series S, textures up to 1024 px, 70% of 1920x1080, every load-saving feature |
| **SAFE** | If the game doesn't start on another tier | Turns off the main features only tested on our own PC; slower |
| **HIGH** | 10 GB graphics card or more and 32 GB RAM (RTX 3080 / 4070 / 5070 class) | Series X, full textures at 1920x1080, every load-saving feature |

**NVIDIA cards (2026-12-04):** the launcher also reads your NVIDIA card's name, memory, generation and power limit,
and fits the tier to it:
- On 6 GB or more, the game's whole memory pool is kept on the card.
- On 5 GB or more, LOW's 3,000 MB memory cap is dropped, so your card's full memory is used.
- On 8 GB or more, heat placement is on: memory the game mostly reads gets a copy on the card.
- It warns you if your card has no mesh shaders (older than GTX 16 / RTX 20), or if it is held under 60% of its power
  limit (common on laptops).

These settings are only tested on the 4 GB laptop so far, where none of them change anything. If you have a bigger card,
please send your numbers.

**First start:** shaders are built while you play, so expect a few minutes of low FPS and missing objects.
After that they load from the cache. (Optional: **Tools, Precompile shaders** does it ahead of time.)

**Requirements:** Windows 10 2004+ or 11 (x64), a CPU with AVX2, and a graphics card with mesh shaders and Shader
Model 6.6: NVIDIA GTX 16xx / RTX 20-50, AMD RX 6000 or newer, or Intel Arc. GTX 10xx, RX 400/500/5000 and
integrated graphics **cannot** draw the world. Nothing else to install: the engine carries its own Visual C++ runtime. 16 GB RAM with a system-managed pagefile on an SSD; close browsers,
Discord and torrent clients while playing.

## How it works

The title's own x64 code runs natively on your CPU. VIctory supplies the console's system services, translates its
graphics calls to Direct3D 12 and its GPU programs to ones your card runs. Most of the cost is in **moving memory**
between what the console shares and what a PC keeps apart (CPU RAM and graphics memory). That's what the Native
Frame Gen Engine works on.

```mermaid
flowchart TD
    G["Title code<br/>(runs natively on the CPU)"] -->|"maps memory"| M
    G -->|"graphics calls (D3D12.X)"| T["Translator to Direct3D 12"]
    G -->|"GPU programs (RDNA2)"| S["Shader translator<br/>(cached on disk)"]

    subgraph M["Native Frame Gen Engine: memory"]
        M1["Gathering<br/>scattered pages kept in one piece"]
        M2["Pool mirror<br/>the 1.3 GB pool lives on the graphics card"]
        M3["Arena upload<br/>big arenas refreshed from their writers"]
        M4["Descriptor heap hooks<br/>only changed slots are read"]
    end

    M --> P["Submitting thread<br/>prepares frame N+1 while the card draws N"]
    T --> P
    S --> P
    P --> C["Graphics card<br/>draws the frame"]
    C --> FG{"Frame generation<br/>(optional, off)"}
    FG -->|"off"| D["Screen"]
    FG -->|"on: a made frame<br/>between every two"| D
```

What each part saves, measured on the test laptop:

| Part | What it does | Measured |
|---|---|---|
| **Gathering** | Each 64 MB stretch of title memory gets one continuous backing, and pages move into place as the title maps them | 8.3 -> 12.5 FPS; graphics card 99 -> 67 ms a frame |
| **Pool mirror** | The title's 1.3 GB pool gets a copy in graphics memory; only what the CPU changed is sent | graphics card 67 -> 56 ms, CPU 63 -> 46 ms a frame |
| **Frame pipelining** | The next frame is prepared while the card draws this one | with the mirror: about +1 FPS |
| **Arena upload** | The 16 GB arenas are refreshed from their writers instead of being watched page by page | arena refreshes 1,200/s -> 126/s; a stale-texture glitch fixed |
| **Descriptor heap hooks** | The title's writes to its descriptor tables are caught as they happen, so only changed slots are read | submitting thread ~68 -> ~49 ms a frame |
| **Upstream shader translator** | The latest VIctory shader translator, with the 64-wide wave fold | refused shaders 6 -> 0; fewer dropped draws |

Where it stands on the test laptop: **about 12-13 FPS median** (start of this fork: ~4; steel-v1: ~7.5). The CPU's
work per frame dropped from ~63 to ~38 ms. On this laptop the **graphics card** is busy about 95% of the time (~60 ms a frame). Stronger PCs are not measured yet. Please send your numbers.

## What's new in steel-v4

- **NVIDIA cards get their own fit.** The launcher reads your NVIDIA card's memory, generation and power limit, and
  adjusts the tier to it (see above). It warns you if the card is held well under its power limit, which is common on laptops.
  Only tested on the 4 GB laptop so far.
- **Less flicker:** textures that used to show black, gray or blank for a frame now show a small copy of the right
  texture until the full one is ready.
- **Fewer stalls:** the engine skips waiting on the graphics card when there's nothing to wait for, and upload space is
  made ahead of time on a helper thread.
- **Crash fixes:** the MID start crash, and a crash when textures shared memory (`0x80070057`).
- **Works out of the box:** nothing extra to install, since the Visual C++ runtime is now built into the engine. The
  Windows 10 Direct3D helper that steel-v3's zip left out is back in. Each zip is tested by unzipping it into a fresh
  folder and starting it there (`scripts\pack.ps1`). A `START HERE.txt` sits beside `Steel.cmd`.
- **SAFE tier:** if the game won't start, this turns off everything only tested on our own PC.
- **On Windows 10:** PLAY offers Microsoft's newer Direct3D file. This did not fix the start crash for one tester.
- **Built, but off by default (turn on in Tuning to test):**
  - Memory saver: gives memory only to the parts of game memory that hold data. Uses 0.35-0.55 GB less of the PC's
    memory, with no change in speed.
  - Operative Engine: learns where heavy data runs best. No gain proven yet.

Test laptop (RTX 3050 Ti 4 GB, 35 W): **about 10-13 FPS**, depending on the scene.

## What was new in steel-v3

- **One launcher, three steps.** The Play page is just: your game file, your machine tier, PLAY. Runner, console,
  profile and capture moved to **Tools, Advanced**. The old `Launcher.cmd` window is gone. The zip has only
  `Steel.cmd` at the top; everything else is in `engine\`.
- **Pool mirror + frame pipelining** (on in every tier): see the table above.
- **Arena upload** and **descriptor heap hooks** (on in every tier): far less CPU work per frame.
- **Upstream shader translator** (VIctory's `victory-shader`, via VIctory-SandBar).
- **Heat map finished:** counts how often each piece of title memory is read and written, learns between sessions
  (saved when the game closes, matched by content next time) and can steer what stays in graphics memory
  (**card fit**). In short runs on a 4 GB card it showed no gain, so it's **off** in the tiers. Turn it on in **Tuning** on a card with spare memory and report back.
- **Measuring:** a render-target map and per-region copy census in the logs, for anyone who wants to dig in.

## Reporting results

**Benchmarks, Run 7-minute benchmark**, then post the row (FPS, frame ms, CPU and GPU ms) with your tier, graphics
card, CPU and RAM in an issue.

## Known issues

- MID and HIGH are starting points, not yet tested on such machines. HIGH on a 4 GB card runs out of graphics memory.
- Frame generation (Tuning, off) doubles the frames shown, but at today's frame rates motion is large, so it looks
  choppy and wobbly. It's meant for faster PCs.
- Lighting: the ray-traced bounce light is off to save ~40 ms a frame, and a screen-based stand-in fills in, so
  light can look flat and shift as you turn.
- `VICTORY_DISPLAY_MODE=1280x720` makes the title assert at the menus.

| Symptom | Fix |
|---|---|
| Only eyes and mouth draw, the rest is missing | Your graphics card lacks mesh shaders, or Windows picked the integrated GPU: set `engine\victory.exe` to High Performance in Windows Graphics Settings, update drivers |
| Crash at start on **Windows 10** (log says `root signature flags c00`) | Not solved yet. Windows 10's own Direct3D may be too old: PLAY offers Microsoft's newer file, but it did not help one tester. Try **SAFE**, and post your log. By hand: put `D3D12Core.dll` (x64, from [Microsoft.Direct3D.D3D12 1.614.1](https://www.nuget.org/packages/Microsoft.Direct3D.D3D12/1.614.1)) in `engine\D3D12\` |
| Crash with `0x8007000E` | Out of memory: let Windows manage the pagefile on an SSD and close other programs |
| Black screen for minutes on first start | Shaders compiling: wait, or run Tools, Precompile shaders |

## For developers

- Build: `cargo build --release --locked -p victory` (pinned toolchain in `rust-toolchain.toml`). `Steel.cmd` in the
  repository root uses `target\release\victory.exe`.
- [docs/BUILD-LEDGER.md](docs/BUILD-LEDGER.md): everything built, measured, still to build and ruled out, with the
  numbers. Start here.
- [docs/native-frame-gen-engine.md](docs/native-frame-gen-engine.md): the engine's layers in detail.
- [docs/steel-architecture.md](docs/steel-architecture.md), [docs/system-map.md](docs/system-map.md): how the
  pieces fit.
- [docs/HISTORY.md](docs/HISTORY.md): the earlier IRON and LITE front pages, with their full notes and community thanks.

## Credits

This is a tree of other people's work with more on top. The history is kept, and commits taken from elsewhere name
the commit and its author.

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its contributors: the loader, the runtime
  services, the Direct3D 12 back end and the shader recompiler.
- **[vix0e0e/VIctory-LITE](https://github.com/vix0e0e/VIctory-LITE)**: the 4 GB fork this one starts from, and
  everyone thanked in [docs/HISTORY.md](docs/HISTORY.md).
- **[VIctory-SandBar](https://github.com/SandBar-developer/VIctory-SandBar)** (GPL-3.0): the pool mirror idea, the
  descriptor heap hooks and the route to the upstream shader translator.
- **[codec-d/cool_fox](https://github.com/codec-d/cool_fox)**, **[avatarmanz/VIctory-7900XTX](https://github.com/avatarmanz/VIctory-7900XTX)**,
  **[crossducking/RAZDA4A-XEN](https://github.com/crossducking/RAZDA4A-XEN)**, **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)**,
  **[DexNom/VIctory](https://github.com/DexNom/VIctory)**, **[Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD)**,
  **[FQY55kai/ZJOU-VICTORY](https://github.com/FQY55kai/ZJOU-VICTORY)**, **[myokex/victory-amd](https://github.com/myokex/victory-amd)**,
  **Geckomacabre** and **cxy0072019-sketch**: see [docs/HISTORY.md](docs/HISTORY.md) for what each brought.
- **[trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA)**,
  **[Foxhound](https://github.com/readmet3xt-lab/foxhound)** and
  **[ImTaneax/VIctory-RTX3050-4gb](https://github.com/ImTaneax/VIctory-RTX3050-4gb)** (all GPL-3.0-or-later):
  ported pieces, credited where used.
- This fork's changes were made with [Claude Code](https://claude.com/claude-code).

## License

GPL-3.0-or-later, as VIctory. See [LICENSE](LICENSE); the one file that is not covered is named in
[docs/asset-policy.md](docs/asset-policy.md).
