# System map: the title at the hardware boundary, Xbox vs this PC

Why not "every function": the executable has ~300,000 functions (its exception table). What decides the
frame rate is not inside them but where they meet the system: the title's 587 imported functions from 68
DLLs, and the D3D12.X objects whose methods it calls through vtables. This maps that boundary: what each
part does on the console, what VIctory does with it here, and where the cost lands.

Sources: `victory inspect --imports` on the title (v1.0.2.1); this repository's HLE modules and GPU layer;
public Microsoft material (the Xbox GDK reference pages that are not behind the NDA developer program,
the GDK DirectStorage overview, the Hot Chips 2020 Xbox Series X talk). The full GDK memory and graphics
documentation is NDA-only and was not used.

## The two machines

| | Xbox Series S (the profile used) | This laptop |
|---|---|---|
| CPU | 8 Zen 2 cores, 3.4-3.6 GHz (7 for the game) | Ryzen 7 5800H, 8 Zen 3 cores / 16 threads, up to 4.4 GHz |
| Memory | 10 GB GDDR6, **one memory for CPU and GPU** | 16 GB DDR4 for the CPU + 4 GB GDDR6 on the card, joined by PCIe 3.0 x8 (~6-7 GB/s measured) |
| GPU | RDNA 2, 20 CUs, ~4 TFLOPS, wave64 native | RTX 3050 Ti (Ampere), ~5.3 TFLOPS, wave32 (wave64 shaders are split) |
| Storage | NVMe + **hardware decompression** (BCPACK, DEFLATE) | NVMe, decompression on the CPU |
| Audio | audio coprocessor (APU / "shape" / DSP blocks) | emulated on the CPU |

## The boundary, by system

### 1. Memory (xmem.dll, 12 functions; VirtualAlloc/VirtualFree/VirtualQueryEx)

`XMemAlloc[Default]`, `XMemFree[Default]`, `XMemVirtualAlloc`, `XMemAllocatePhysicalPages`,
`XMemMapPhysicalPages[Scatter]`, `XMemFreePhysicalPages`, `XMemTransferMemory`,
`XMemGetWorkingSetStatistics`, `XMemIsToolsMemAvailable`.

- **On the Xbox:** the title allocates physical pages and maps them where it wants, one 64 KiB page
  at a time if it likes. The same pages may be mapped more than once (with one cache attribute: coherent,
  uncached or write-combined), and this gives it "complete control" over RAM (public GDK reference
  summaries). The GPU reads and writes the same physical memory: a GPU address of title memory *is*
  title memory.
- **Here (xmem.rs):** each physical allocation is a Windows section (6.1 GiB in one call), committed
  page by page as views are mapped; views are mapped at the title's addresses with placeholders.
  The CPU side works as on the console.
- **The mismatch:** the PC's GPU cannot read this memory. Every buffer the GPU uses gets a **host copy**
  (`shadow.rs`), kept current by write tracking (`watch.rs`: write-watch and guards). What shaders write
  is copied back (the relay). This is the single largest cost:
  - the copy stage, ~25-40 MB a frame;
  - forced waits before the CPU reads memory the GPU may be writing (45-90 ms a frame before today's fixes);
  - ~2.2 GB of copies in RAM, which makes 16 GB too small, so pages go to disk.
- **The title's own budgets:** it picks its heap pools by console type
  (registry `ConsoleMode`, RVA 0x55deb88; table at RVA 0x6186250): Series S is the smallest already.

### 2. Graphics (d3d12_xs.dll: `D3D12XboxCreateDevice`, `D3D12ConfigureVirtualMemoryX`, `D3D12SerializeVersionedRootSignature`; everything else through COM vtables)

The layer implements D3D12.X methods by vtable slot: device 49, command list 69, queue 16,
resource 12 (plus heaps, fences, pipelines, descriptors).

- **On the Xbox:**
  - Command lists are written by the CPU into memory the GPU reads directly. The title's own
    calls are cheap.
  - Resources are placed in title memory at GPU addresses the title computes itself.
  - Two hardware queues run at once (graphics and async compute), synced by fences and memory-value waits.
  - Shaders are native RDNA 2 code, wave64.
- **Here:**
  - Every list call is re-recorded as a D3D12 call (45,000-60,000 a frame; the "thin" recorder does it
    on 8 threads).
  - Shaders are translated from RDNA 2 to DXIL, wave64 programs split into wave32.
  - Resources become host resources, and title buffers become host copies.
  - Everything went to one D3D12 queue (decision 0007); a compute queue now exists behind
    `VICTORY_COMPUTE_QUEUE`.
- **Measured:**
  - The GPU is ~78 % busy, ~80-85 ms a frame in the world.
  - The title's compute queue alone costs ~38 ms.
  - Resolution matters little (0.6 → 0.5 render scale saved 6 ms).
  - A replayed indoor frame takes 50 ms on the idle card. No single pipeline is over 1.9 ms; the time is
    1,881 small dispatches.

### 3. Texture layout (xg_xs.dll: `XGCreateTextureComputer`, `XGSuggestSwizzleMode`)

- **On the Xbox:** textures sit in memory in the GPU's tiled/swizzled layouts, which the title computes
  with XG.
- **Here (xg.rs, texture code):** textures are detiled into PC layouts on upload (on the CPU, or the
  GPU with `VICTORY_GPU_DETILE`). Each change of a texture in title memory means detecting it,
  detiling it and uploading it again.

### 4. Storage (XCRDAPI.dll: `DStorageGetFactory`; 22 file functions)

- **On the Xbox:** DirectStorage reads go from the NVMe drive straight to a **hardware decompression
  block** (BCPACK for textures, DEFLATE/zlib), faster than the drive can feed it, at no CPU cost. It can
  also decompress from memory (GDK DirectStorage overview, public).
- **Here (dstorage.rs, files.rs):** the same requests are served by host file reads with decompression
  on the CPU, BCPACK in software. That costs CPU while the world streams.

### 5. Audio (AcpHal.dll 9, xapu.dll 5, chad.dll 5 `XDsp*`, Bink2Scarlett 23)

- **On the Xbox:** an audio coprocessor with its own memory mappings (`ApuMapVirtualAddress`) and
  command queues (`XApuEnqueueCommand`, `XDspSubmitCommand`), including XMA decoding.
- **Here (apu.rs, dsp.rs, audio.rs):** emulated on CPU threads (the profile shows an XMA decoder thread
  at ~1.6 % of samples). Not a bottleneck.

### 6. Ray tracing (XboxBvhBuilder.dll, 7 C++ methods)

- **On the Xbox:** the title builds acceleration structures in the console's own format, and its
  shaders walk them, with a hardware node test.
- **Here:** the structures are rebuilt, and the walk is translated shader code. The profile sets
  `VICTORY_BVH_MISS=1` (rays miss: cheap, less lighting). VIctory-NVIDIA has a native path on the PC's
  DXR hardware (`VICTORY_RT_NATIVE`): 3.4 ms against 33-190 ms for one frame's ray programs on an RTX 4070.

### 7. CPU, threads, sync, time (~60 functions in api-ms-win-core-*)

`CreateThread`, `SetThreadGroupAffinity`, `SetThreadPriority`, critical sections, events, SRW locks,
`WaitOnAddress`, `QueryPerformanceCounter`...

- **On the Xbox:** fixed cores, and a known core layout the title pins threads to.
- **Here:** mostly passed to Windows. The profile shows the title's threads mostly waiting. Its hottest
  spot (RVA 0x4fb0ad0) is an `MWAITX` wait for a value in memory (the GPU's progress), not work.

### 8. Everything else

- **C and C++ runtime** (~300 functions: MSVCP140, VCRUNTIME, api-ms-win-crt-*): Windows' own,
  passed through. Free.
- **Network** (WS2_32 25, WINHTTP 15, libHttpClient 38): emulated (net.rs); no effect on the frame rate.
- **Input** (`GameInput`): gameinput.rs (keyboard and pads as a console pad).
- **Media** (MFPlat, MFReadWrite) and **crypto** (bcrypt): passed through or emulated; minor.
- **Lifecycle** (`RegisterAppStateChangeNotification`), **system info**, **registry**
  (`ConsoleMode` read): xsystem.rs, lifecycle.rs.

## Where the frame goes (clean machine, best settings so far: 7.6 FPS, ~132 ms)

| Part | Time | Caused by (system above) |
|---|---|---|
| GPU work | ~80 ms busy | 2: translated shaders, compute after graphics, buffers read over PCIe |
| CPU preparing submissions | ~50-55 ms | 1 + 2: refreshing copies (~25 ms list steps), card copies, write tracking |
| CPU waiting for in-flight GPU work | ~45-50 ms (was 90) | 1: no shared memory, so reads of GPU-written memory wait |
| Copy-back | ~10 ms | 1: GPU results copied into title memory |
| Paging stalls | spread over all of it | 1: copies + title + other programs > 16 GB |

Nearly everything traces back to system 1: the console shares one memory between the CPU and GPU, and
the PC doesn't.

## Ideas this map suggests

1. **Share the memory (removes most of system 1's cost).** VIctory-xmem does it on Linux with an AMD
   GPU: a patched RADV maps title memory into the GPU. This laptop's Radeon (Vega 8) integrated GPU
   qualifies and shares RAM like the console (handoff: `C:\Games\linux-handoff`). Not possible with
   NVIDIA's closed Windows driver.
2. **Use the title's own mapping calls as hints.** `XMemMapPhysicalPages` with write-combined
   attributes marks memory the CPU only writes (GPU-bound data). That memory could skip write tracking
   and copy-back entirely, and go straight into CPU-writable VRAM (`VICTORY_WINDOWS_BAR_MB`, Resizable
   BAR). The allocation flags also mark the title's "graphics memory" (port.rs: the 32-bit graphics heap).
3. **Size copies to what is mapped, not to 4 MiB windows.** The title maps its graphics memory 64 KiB
   at a time, and most of a window is never mapped or read. blackbebecomp's `sparse.rs` (reserved buffers
   with 64 KiB tiles mapped on demand) reports shared GPU memory falling from ~4 GB to ~2 GB. On a 4 GB
   card, back the tiles with system memory.
4. **Let the GPU wait for the GPU.** The title syncs its two queues with memory-value waits (~23 a
   frame). Turning those into GPU-side waits, as the compute queue's level 3 does for fences, lets
   CPU preparation overlap with GPU work.
5. **Treat the constant ring specially.** The remaining forced waits are the title's 272-byte copies
   into its 174 MB graphics heap, where constants live. Tracking that heap's GPU writes by declared
   range instead of whole lets those reads go ahead.
6. **Move decompression to the GPU** (system 4). BCPACK and DEFLATE on compute shaders would free CPU
   time while streaming; GPU detiling already exists.
7. **Native ray tracing** (system 6), ported from VIctory-NVIDIA, if ray tracing is turned back on:
   better lighting at a fraction of the translated cost.
