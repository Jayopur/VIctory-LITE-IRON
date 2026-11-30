# RHI map: where the title's rendering layer meets our D3D12.X

Starting map for Layer B of [plan-30fps.md](plan-30fps.md), written 2026-11-30.
No code was changed for it. `file:line` references were read while other work
went on in `crates/victory-gpu`, `crates/victory-hle` and `apps/`; line numbers
may drift.

**What Layer B is.** Runtime interception, for interoperability, of the title's
own render-hardware-interface (RHI) functions: the layer of its engine that sits
above D3D12.X and turns "make a texture", "allocate a buffer", "draw this mesh"
into D3D12.X calls and memory allocations. The goal is to learn the title's intent
per resource (GPU-only or CPU-visible, read or written, by whom) and, much later,
to serve some of those functions ourselves.

**Rules that apply to everything below** ([asset-policy.md](asset-policy.md)):

- Nothing of the title is stored: no code bytes beyond short locating signatures,
  no disassembly, no decompiled code, no strings or tables. This file names no
  title function by any name of the title's; it describes methods only.
- What may be stored: the build identity (BLAKE3 of the executable), per-build
  offsets of functions we hook **under names we choose**, short byte-pattern
  signatures, and enum values we write ourselves.
- Every hook checks the build hash and the exact bytes it replaces, and does
  nothing otherwise, as `crates/victory-loader/src/hooks.rs` already does.
- Findings (offsets, counts) are produced on the user's machine at run time and
  kept outside the repository (`cache_dir`), except offsets promoted on purpose
  into `crates/victory-game` under our own names.

---

## 1. Where the title meets us today

The title's x64 code runs natively. It reaches the platform in four ways, and we
already stand at all four.

### 1.1 Imports

Every `dll!function` the title imports is bound by the loader, ours first
([architecture.md](architecture.md), "Import resolution"). Relevant groups:

| Area | Our implementation |
|---|---|
| Device creation, root signatures, virtual memory setup (`d3d12_xs.dll`) | `crates/victory-hle/src/modules/d3d12x.rs` (exports listed around `:83-110`: `D3D12ConfigureVirtualMemoryX`, `D3D12XboxCreateDevice`, root signature (de)serializers) |
| Console memory (`XMemVirtualAlloc`, physical pages, page mapping, `XMemAlloc`) | `crates/victory-hle/src/modules/xmem.rs:88`, `:310`, `:688`, `:1257`, `:1318` |
| DirectStorage | `crates/victory-hle/src/modules/dstorage.rs` |
| Thread wait/wake primitives (wrapped when a timeline is asked for) | `crates/victory-gpu/src/timeline/hooks.rs:1-30` |
| `memcpy`/`memmove`/`memset` (optional) | `crates/victory-gpu/src/titlewrite.rs:14-18` (`VICTORY_COPY_BESIDE`) |

### 1.2 D3D12.X objects and their method tables

Everything the device creates is an object of ours with our method table
(`crates/victory-gpu/src/object.rs`; device `device.rs`, queues `queue.rs`, lists
`list.rs`, resources and heaps `resource.rs`, fences `fence.rs`, query heaps
`query.rs`, descriptor heaps `descriptor.rs`, pipelines `pipeline.rs`).

The key fact for Layer B: **D3D12.X records commands from code inlined into the
title**, which writes packets while the list's put pointer is below a limit and
calls the list's method otherwise. **Our lists keep the limit at zero, so every
command arrives here as a call** (`crates/victory-gpu/src/lib.rs:1-7`). The title
cannot issue GPU work that bypasses us. With `VICTORY_THIN=1` each call only
writes its arguments down and threads of ours translate them later
(`crates/victory-gpu/src/list/thin.rs:1-28`).

Consequence: **the D3D12.X call stream is already a complete, ordered record of
the RHI's output.** That is the "I/O" a shadow validation compares (section 4).

### 1.3 Code patches by build

`crates/victory-loader/src/hooks.rs`: patches at fixed RVAs of one known build,
each with the exact bytes expected, applied only if the executable's BLAKE3
matches (`BUILD_1_0_2_1`). In use: the watchdog, the title's own upscaler choice
(`VICTORY_OWN_UPSCALER`), the internal render scale (`VICTORY_RENDER_SCALE`).
This is the pattern for every Layer B hook.

### 1.4 Code patches found at run time

- `crates/victory-gpu/src/titlewrite.rs` (and `titlewrite/decode.rs`): decodes the
  instruction at a write fault in guarded memory and does the store itself
  (`VICTORY_STORE_BESIDE`).
- `crates/victory-loader/src/write_sites.rs` (`VICTORY_WRITE_SITES=<file>`): sites
  found by those faults are written to a file outside the repository (image name
  and offset only); at the next load each `or byte [m], imm` there becomes a jump to
  code of ours that compares first. This is a working detour mechanism with
  trampolines; it proves the loader can patch title code safely before it runs.
- `crates/victory-loader/src/console_insn.rs`: illegal-instruction handler for
  Zen 2-only instructions.

### 1.5 Knowledge of the title's memory layout

`crates/victory-gpu/src/port.rs:1-50` (renderer port 1, `VICTORY_PORT_CONSTANTS`)
recognises the title's 32-bit graphics heap from its pattern of API calls and maps
it in place. It records one per-build offset in a comment; nothing else of the
code. This shows the second way to learn RHI intent: from call patterns at our
boundary, without touching title code.

### 1.6 Attribution tools that already exist

| Tool | What it gives | Where |
|---|---|---|
| Crash reporter | `module+rva` names and an unwound stack (uses the PE's unwind data) | `crates/victory-loader/src/crash.rs` (`locate`, `unwind_into`) |
| Stack dumps | every thread's stack as `module+rva` at given times | `crates/victory-loader/src/stacks.rs` (`VICTORY_STACKS`) |
| In-process sampler | stacks of the busiest threads, counted | `crates/victory-loader/src/profile.rs` (`VICTORY_PROFILE`) |
| Out-of-process sampler | per-thread shares, self/total by function; the title as `module+offset` | `apps/victory-profile/src/main.rs` |
| Per-object method shims | an object's method table replaced by a copy with some entries changed | `crates/victory-gpu/src/replay/hook.rs:1-30` |
| Frame capture and replay | one frame's D3D12 work and memory, re-run with experiments | `crates/victory-gpu/src/replay`, [replay.md](replay.md) |

`crates/victory-game` is where title-specific hooks belong; its `KNOWN_BUILDS` is
empty today (`crates/victory-game/src/lib.rs:17-18`).

---

## 2. What is known and unknown about the RHI boundary

Known from our side, without looking at title code:

- Which D3D12.X methods the title calls, how often, with which arguments (the
  thin stream and the frame line count them).
- Which memory it allocates with which console flags (`note_protection`,
  `xmem.rs:206-221`): the flags carry the console's CPU cache mode and GPU-access
  bits, dropped today at `xmem.rs:106`.
- That the title places resources in memory it manages itself (D3D12.X placed
  resources on its own heaps and on `XMemVirtualAlloc`/physical-page memory), and
  that its 32-bit graphics heap holds a large ring of constants (`port.rs:13-18`).
- That it streams textures through DirectStorage into physical pages and maps
  pages with `CopyPageMappings`.

Unknown, and what B0 must answer:

1. Which title functions are the RHI's entry points (create resource, allocate from
   its pools, update buffer, map/unmap equivalents, submit), as function start RVAs.
2. For each title allocation: the RHI function that made it, and whether the
   title's CPU ever reads or writes it after creation (GPU-only candidates).
3. Which RHI functions write per-frame data into GPU-visible memory (the writers
   behind the write-watch and guard traffic).
4. Whether the title aliases transient render targets in the same memory
   (research-memory C3).

---

## 3. B0: finding RHI functions safely (census)

Method: **caller census at our boundary.** No disassembly, no breakpoints in title
code.

1. **Capture the return address** at every D3D12.X method of ours and at the
   allocation entry points (`XMemVirtualAlloc`, `XMemAlloc`, physical pages, D3D12.X
   `CreateHeap`, `CreatePlacedResource`, `CreateCommittedResource`). In Rust this is
   a read of the caller's frame (`_ReturnAddress`-style intrinsic via a small asm
   shim, or `RtlCaptureStackBackTrace` with a depth of 4-8, sampled 1 in N calls for
   the hot list methods).
2. **Map an address to its function start** with the executable's exception
   directory: every x64 function with unwind data has a `RUNTIME_FUNCTION` entry
   (begin RVA, end RVA, unwind info). `RtlLookupFunctionEntry` gives it in-process;
   `crash.rs` already unwinds with the same data. This yields function boundaries
   without reading instructions.
3. **Walk 2-4 frames up** (`unwind_into`) to get the caller chain: the innermost title
   frame is usually a thin wrapper; the RHI function is one or two frames above it.
4. **Aggregate per frame** into a table keyed by (function start RVA, D3D12.X method
   or allocation kind): calls per frame, argument shapes (resource dimension, flags,
   heap kind, sizes in buckets), threads. Write it to a CSV under `cache_dir`
   (`victory_core::ensure_outside_repo`).
5. **Label** stable entries with names we choose (`rhi_create_texture_a`,
   `rhi_pool_alloc_b`, ...) and the build hash, and only then promote chosen ones to
   `crates/victory-game` as offsets plus a short signature for re-location in other
   builds.
6. **Answer question 2** by joining the census with the tracker: for each allocation
   (keyed by the RVA that made it), count write-watch hits, guard faults, `wrote`
   notes and CPU reads seen through guards over a long run. Allocations with zero CPU
   writes after their first upload are GPU-only candidates.

Cost and risk: a few hundred nanoseconds per sampled call; no effect on the picture.
Switch proposal: `VICTORY_RHI_CENSUS=<sample 1 in N>`.

Safety notes:

- Do not single-step or set breakpoints in title threads; the title's watchdog ends
  the process when the main thread stalls (`hooks.rs`, watchdog patches).
- Functions without unwind data (leaf functions) do not appear; their callers do,
  which is the level wanted anyway.
- Inlined RHI code shows as its caller. The census reports what is callable, which is
  what can be hooked.

---

## 4. B1: hooking and shadow validation

### 4.1 Hooking a title function

- **Mechanism.** A detour at the function's entry: copy the first instructions to a
  trampoline, write a jump to our code, the trampoline jumps back behind the copied
  bytes. This is the classic Detours design
  ([Microsoft Detours overview](https://github.com/microsoft/Detours/wiki/Overview),
  [Hunt and Brubacher, USENIX 1999](https://www.usenix.org/events/usenix-nt99/full_papers/hunt/hunt_html/index.html)).
  `write_sites.rs` already builds jumps to code of ours; a function-entry detour is
  the same with a relocating copier.
- **x64 pitfalls.** RIP-relative operands and short branches in the copied bytes must
  be rewritten ([MinHook notes](https://github.com/TsudaKageyu/minhook/wiki)). Refuse
  to hook when the copied span contains a branch target or an instruction we do not
  relocate, and log it.
- **When.** At load, before any title thread runs, as `hooks.rs` does. Each hook
  checks the build hash and the expected bytes at the RVA.
- **Unwind data.** The trampoline must have its own `RUNTIME_FUNCTION`
  (`RtlAddFunctionTable`) so exceptions and our own stack walks pass through it; the
  title's exceptions and our vectored handlers (`watch.rs:2560`) rely on unwinding.

### 4.2 The shadow-validation harness

Goal from the brief: call both the title's function and our replacement and compare
their I/O 1:1, in batches of 3-5 functions, before switching any over.

Problem with calling both directly: RHI functions have side effects (they allocate,
create D3D12.X objects, write title memory). Running both doubles every side effect.

Design: **one real run, one recorded run, compared at our own boundary.**

1. **Real path.** The title's function runs as normal. While it runs, a per-thread
   "scope" is open (entered by the detour, closed when it returns). Every D3D12.X call
   and allocation of ours made on that thread inside the scope is appended to a trace
   (method, normalized arguments: object identities replaced by creation order,
   addresses by (allocation id, offset), sizes, flags; and results).
2. **Shadow path.** Our replacement runs against a **dry device**: the same
   `victory-gpu` entry points with a per-thread flag that records the call into a
   second trace and returns stand-in results (fresh identities, addresses inside a
   reserved scratch range) without creating anything. Memory it would write goes to a
   copy-on-write scratch buffer, not to title memory.
3. **Compare.** Same sequence of calls, same normalized arguments, same return value
   and out-parameters (the struct the function fills, compared by bytes), and the
   same bytes written to the function's output memory (the title-memory writes the
   real path made inside the scope, found by the write watch and guards, against
   the shadow's scratch writes). Report the first difference with both traces.
4. **Order of rollout per function:** off, census only, shadow (compare, title's result
   used), on (ours used, title's still run in shadow for N frames), on alone.
   Switch proposal: `VICTORY_RHI=<name>:<off|shadow|on>,...`.
5. **Batches of 3-5 functions** that call each other (for example one resource
   creation function and the pool allocator it uses), so the scope boundaries line up.

What it costs: the trace on the real path (a few hundred bytes per call; the RHI's
creation functions are not per-draw hot), and running the replacement in the dry
device. Validation runs on a capture first (`victory replay`) where frames are
deterministic, then live.

What it cannot see: effects outside our boundary (title CPU state the function
changes, such as its own bookkeeping structures). Those are compared only as bytes
of the function's declared outputs; a replacement that keeps the title's own
bookkeeping consistent must call the title's helpers or be validated over long runs.

Precedent for "two implementations, compare outputs": emulators keep a slow exact
path beside a fast high-level one and diff them when something breaks, as Dolphin's
DSP HLE and LLE modes are used
([Dolphin readme](https://raw.githubusercontent.com/dolphin-emu/dolphin/master/Readme.md)).

---

## 5. What replacement would buy, and what it would not

Would buy (after B0-B2):

- **Intent per allocation.** GPU-only resources could get a native DEFAULT-heap
  resource and no title-memory backing at all, and no write watch or windows. That is
  RAM no Layer A step can save (the title's own backing; part of its 7.6 GB).
- **Software dirty marks.** An RHI "update buffer" function known to us can mark
  dirty ranges directly, replacing write-watch askings and guard faults for those
  buffers.
- **Pool sizes.** The title's streaming pools sized for a Series S could be shrunk at
  their source (plan-30fps S10).

Would not buy:

- Render cost: the passes and shaders stay the title's.
- Anything for memory the title's CPU really shares with the GPU every frame
  (constants, skinning outputs, culling results): those still need tracking or in-place
  mapping.

Risk summary: title- and build-specific, silent divergence when a function has
effects outside our boundary, x64 detour pitfalls. Start with B0; it carries no risk
to the picture and its census also serves Layer A (routing by kind, plan-30fps A5)
and the title quality knobs (plan-30fps S10).

---

## 6. First concrete steps

1. Add the census (section 3) behind `VICTORY_RHI_CENSUS`: return-address capture in
   `xmem.rs` allocation entry points, `resource.rs` `create_heap` and resource
   creation, and sampled in `list.rs` methods; function-start lookup through the
   exception directory; CSV under `cache_dir`.
2. Run 10 minutes on a fixed route; list the top 30 caller functions by D3D12.X calls
   and the top 30 by allocated MB, with the CPU-write counts of their allocations.
3. Choose the first batch of 3-5 functions by the RAM their allocations hold that the
   CPU never writes after upload.
4. Build the per-thread scope and the dry device (section 4.2) and validate the batch on
   a capture before any live switch.

## Sources

- Microsoft Detours wiki, overview: https://github.com/microsoft/Detours/wiki/Overview
- Hunt and Brubacher, Detours: Binary Interception of Win32 Functions (USENIX 1999): https://www.usenix.org/events/usenix-nt99/full_papers/hunt/hunt_html/index.html
- MinHook wiki (x64 relocation of RIP-relative code): https://github.com/TsudaKageyu/minhook/wiki
- Microsoft, GetWriteWatch: https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-getwritewatch
- Dolphin readme (HLE and LLE modes): https://raw.githubusercontent.com/dolphin-emu/dolphin/master/Readme.md
