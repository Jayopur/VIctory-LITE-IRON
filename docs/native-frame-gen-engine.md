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
| 6 | **Direct card reads** of gathered memory (no copy) | `VICTORY_PORT_HIGH=1` | built; needs runs unbroken by aliases |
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
