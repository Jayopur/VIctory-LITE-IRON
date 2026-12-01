# The async-compute problem, for research

## Setup

- An Xbox Series (RDNA 2) game runs on Windows through a translation layer: the game's D3D12.X command
  lists are re-recorded as plain D3D12 lists, its shaders translated to DXIL.
- PC: RTX 3050 Ti Laptop (4 GB, Ampere), PCIe 3.0 x8, Ryzen 7 5800H, 16 GB.

## The problem

The game uses two hardware queues, as console games do: a **graphics queue** and an **async compute
queue**. On the console both run at the same time on the GPU. The game syncs them with fences (the
graphics queue waits for a value the compute queue signals), and it was tuned on the assumption that
compute work overlaps with drawing.

The translation layer was built with **one D3D12 direct queue** for everything. All of the game's
compute work runs *after* the drawing, one after the other.

## Measurements (one outdoor scene, ~60 s each)

| | FPS | Frame | GPU busy |
|---|---|---|---|
| baseline, one queue | 6.4 | 158 ms | 85 ms |
| game's compute queue not run at all (picture breaks; measurement only) | 8.7 | 115 ms | 47 ms |

- The compute queue sends only ~12 command lists a frame, but they cost ~38 ms of GPU time.
- With perfect overlap the GPU frame would be ~max(47, 38) ms instead of 85.

## What was built

1. **Compute-type lists on a second D3D12 queue** (`D3D12_COMMAND_LIST_TYPE_COMPUTE`). Every barrier
   recorded into them is filtered to compute-legal states (no `PIXEL_SHADER_RESOURCE`, render target,
   depth...). A setup list ("prelude": state transitions) still runs on the direct queue first,
   linked with a fence (`direct Signal -> compute Wait`). Then the direct queue waits for the compute
   queue (`compute Signal -> direct Wait`). Same order as one queue: works, no speedup (6.4 FPS).
2. **The direct queue no longer waits** when compute lists end a submission. "Submission done" now
   means both fences have passed. Still no speedup (6.1-6.3 FPS): 5 of 12 runs a frame are free,
   but the graphics work that follows still can't start.
3. **Why:** the layer handles the game's cross-queue fence waits **on the CPU**. A graphics submission
   that waits for a compute fence is held until the compute work has finished on the GPU *and* its
   results have been copied back to the game's memory. Only then is the graphics submission prepared
   (~50 ms of CPU) and sent. So the GPU never has graphics work queued while compute runs.
4. **Being tested now:** when the fence is one the compute queue will set, the wait is met
   for scheduling purposes and becomes a GPU-side `ID3D12CommandQueue::Wait` on the compute queue's
   fence. The graphics submission is prepared and queued while compute still runs.

## Open questions worth researching

- **Overlap on NVIDIA Ampere.** How well does it overlap a COMPUTE queue with a DIRECT queue, especially
  when the compute work is a few long dispatches? (Async compute on NVIDIA has historically been weaker
  than on AMD.) Does queue priority (`D3D12_COMMAND_QUEUE_PRIORITY_HIGH`) matter?
- **How other translation layers do it.** How do vkd3d-proton (D3D12 on Vulkan) and console emulators
  (Xenia, RPCS3, shadPS4, Ryujinx) map a guest's async compute queue onto host queues, and how do they
  handle guest fences between queues: CPU-side or GPU-side?
- **CPU memory consistency when a guest GPU write must be copied back** to guest memory before the guest
  CPU reads it, while host GPU work continues (here: "relay" copy-back plus write tracking).
- **Barrier state rules** for resources shared between a direct and a compute queue: implicit state
  promotion and decay, `COMMON` state at queue boundaries, and whether filtering states per list type is
  safe or needs explicit transitions.
- **Resource contention.** If the game's compute work is memory-bound (scattered reads over PCIe, since
  buffers live in system RAM), overlap may help little: both queues share the same bus and memory.

## Where it lives

- Switch: `VICTORY_COMPUTE_QUEUE` (0 off, 1 same order, 2 free tails, 3 GPU-side waits).
- `crates/victory-gpu/src/host.rs`: `ComputeQueue`, `Host::send`, `Host::finished`, `Host::wait_compute`,
  `compute_legal`.
- `crates/victory-gpu/src/host/rec.rs`: the barrier filter.
- `crates/victory-gpu/src/queue/behind.rs`: `met_on_card`, `note_signal` (level 3).
- `crates/victory-gpu/src/list.rs`: the kind-aware host list pool.
- Measurement switch: `VICTORY_SKIP_QUEUE_KIND=2`.
