# Jord

Jord is a Rust Vulkan voxel game project. Its logical world uses a signed 64-bit
Cartesian voxel grid. A camera-relative spherical mapping gives the rendered
world Earth-like curvature without adding a seam, pole, or world edge.

One world unit is one metre, and each voxel is 1/16 metre. Logical chunks
contain 64x64x64 voxels. Logical regions contain 8x8x8 chunks. The curvature
mapping uses an Earth mean radius of 6,371,000 metres.

Terrain features use wavelengths of 128, 512, 1,024, and 2,048 metres,
with a conservative height range of -244 to 532 metres. Terrain generation
is scaled 16x horizontally and vertically from the original profile; voxel,
chunk, and region sizes are unchanged.

`World` keeps sparse edits and a scalar terrain reference for queries. The
renderer streams 16x16x16 pages through a bounded Vulkan page pool. A batched
compute shader stores either full-precision terrain heights for coarse surface
pages, five-bit solid-column counts for unedited voxel pages, or complete
occupancy masks for edited pages. All include a one-voxel border and quadrant
height bounds. Each 1,328-byte pool slab holds one full payload or five 248-byte
packed payloads. Coarse procedural pages with the same seed, LOD, and horizontal
coordinates share one height payload across vertical pages. Generation writes
each distinct payload once; logical page identities, revisions, and links stay
independent. Edits detach affected pages to private occupancy masks; reverting
the edits rejoins the shared heights. Admission accounts for distinct payload
size and page-table capacity. Compaction moves packed pages before publishing
their new addresses. The pool starts at at most 256 MiB and appends banks when
unresolved demand approaches capacity. Each addition grows payload capacity by
50%, capped at a 1 GiB bank. A background thread checks the selected heaps'
current Vulkan memory budgets, including existing banks, replacement metadata,
and a 10% reserve. Loaded payloads are not copied or moved during growth.
The preceding frame completes before new descriptors and metadata become active;
fresh request feedback follows a full upload of the current table. Sixteen
slab-aligned banks remove the single payload buffer's 4 GiB ceiling. Growth still
depends on available memory, 32-bit word addresses, and the page-table buffer's
device limit; it does not guarantee full render-distance residency.
No height precision or voxel occupancy is discarded. Loading children
does not change an existing parent's heightfield.
Fragment rays trace the loaded page data while applying Earth curvature.
Neighboring rays schedule a common hierarchy page when possible, while keeping
each ray's original traversal order, hit decisions, and completion state.

Normal rendering chooses LOD from the ray's pixel footprint and a 0.25-pixel
error limit. It blends adjacent eligible levels. A separate compute pass requests
terrain in every direction around the player, using distance, terrain bounds,
and LOD requirements rather than visible rays. Generation runs nearest-first by
horizontal distance within the page-pool and per-frame generation budgets.
Turning does not change this generation frontier. Fragment rays only trace
loaded terrain; unavailable detail is not replaced with an out-of-budget parent
surface. The internal exact mode descends mixed nodes to LOD0 and
remains available as a reference path.

The swapchain uses FIFO presentation so rendering is paced by the display
refresh cycle. Rendering uses the native framebuffer resolution. Once a stationary
view has no unresolved requests, GPU submissions stop until the camera or
framebuffer changes. Capacity-limited views also pause after growth is denied;
that state is not reported as fully loaded. Minimized windows pause rendering.

Cache admission and page-table construction run on one background worker. The
renderer keeps drawing the last published terrain until the next table, payload
moves, and generation jobs are ready. Frame-critical generation targets at most
20% of total work when rendering is below the display refresh rate. Above it, generation uses
measured spare time, reserving room for p95/p99 variation. Vulkan presentation
feedback supplies the current display period; if unavailable, the 20% policy
applies. This is an adaptive estimate, not a hard deadline: initial roots publish
atomically, and already-submitted GPU work cannot be preempted.

For GPU timing without per-ray counter overhead, run with
`JORD_TRAVERSAL_DIAGNOSTICS=timing`. Use `JORD_TRAVERSAL_DIAGNOSTICS=1` for
traversal counters and voxel audits, not for production frame-rate measurements.
Budget diagnostics report CPU+GPU work percentiles, excluding presentation waits
and the background worker. They are not displayed-frame latency measurements.
Timing diagnostics also log each completed frame's publication CPU cost, payload
types, LOD range, relocation volume, and next batch limit. GPU generation ends
before requests and fragment shading begin; those two consumers may overlap.
Request completion latency is conservatively charged to publication by the budget,
not reported as an isolated request duration or a complete draw duration.

## Requirements

- Rust 1.88 or newer and Cargo
- CMake and a C compiler for the bundled GLFW dependency
- `glslc`
- Linux development files for X11, Wayland, and xkbcommon
- The `x86_64-pc-windows-gnu` Rust target and a MinGW-w64 x86-64 cross-compiler
  for Windows release builds
- A Vulkan 1.1 driver with fragment subgroup arithmetic, graphics timestamps,
  and `VK_EXT_descriptor_indexing` with nonuniform storage-buffer array indexing

`Cargo.lock` pins the dependencies. The application and CPU reference tests use
Rust. Vulkan shaders remain GLSL and compile to embedded SPIR-V during the Cargo
build. GLFW is built from its bundled C source. Vulkan is loaded from the graphics
driver when Jord starts. No C++ application or wrapper remains.

## Build both release executables

Run the release helper on Linux:

```sh
./build.sh release
```

The command writes the Linux executable to `target/release/jord` and the Windows
executable to `target/x86_64-pc-windows-gnu/release/jord.exe`.

## Build or run only the Linux executable

Use Cargo for a Debug build:

```sh
cargo build --locked
./target/debug/jord
```

`./build.sh test`, `./build.sh run`, and `./build.sh install` build only the
Linux executable. The install command copies that executable and
`jord.desktop` under `$HOME/.local`.

Use `cargo build --locked --release` to build only the native release executable.
Old binaries under `build/` are not updated by the Rust build.

Run `cargo clippy --all-targets -- -D warnings` for the Rust lint checks.
Run window-opening tests in a private Fæheimr agent realm. Jord requires an
explicitly authorized accelerated Vulkan realm; the default safe realm has no
GPU access. Keep GPU checks bounded and stop the realm after each check.

## Inspect render data

`JORD_RENDER_DEBUG` selects internal render diagnostics. These values do not
add an in-game setting:

- `exact` renders a four-sample-per-pixel exact LOD0 reference. Magenta marks
  pixels whose required exact pages are not resident yet.
- `normal` displays the first-hit surface normal.
- `depth` displays first-hit distance.
- `compare` displays color, depth, normal, and coverage error against the
  supersampled exact reference. Magenta marks missing exact data.

Set `JORD_RENDER_DEBUG_CAMERA_HEIGHT` to a height in metres to inspect horizon
behavior at altitude. For example:

```sh
JORD_RENDER_DEBUG=depth JORD_RENDER_DEBUG_CAMERA_HEIGHT=1000 ./target/debug/jord
```

`JORD_RENDER_DEBUG_CAMERA_PITCH` sets the initial pitch between -89 and 89
degrees. Negative values look down. This command points the exact reference at
nearby ground; magenta remains visible while required LOD0 pages are missing:

```sh
JORD_RENDER_DEBUG=exact JORD_RENDER_DEBUG_CAMERA_PITCH=-89 ./target/debug/jord
```

Set `JORD_RENDER_DEBUG_SCENE=stress` to add the checkerboard, pole, wire,
stair-step, and overhang scene used for live LOD inspection.

Set `JORD_TRAVERSAL_DIAGNOSTICS=1` to print sampled adaptive-traversal counters
every 60 frames. The shader samples one pixel in each 8x8 block. Each line
reports page intersections, DDA cell steps, hierarchy descents,
refinement requests, generated and resident
page counts, the finest reached LOD, exact-reference incomplete pixels,
projected-error violations and a sampled maximum, hit-to-heightfield residual
violations and a sampled maximum, GPU frame and generation time, CPU streaming
and page-table time, and LOD0
surface-page residency within 8-page and 16-page radii. The refinement feedback
uses one fixed bit per child, so its overflow count is always zero.
When a diagnostic frame generates an exact page, it also compares all 5,832
interior and border voxels in its GPU column masks with the CPU world reference.

Set `JORD_DIAGNOSTIC_CAMERA_FRAMES` to run the same camera path and exit after
the specified number of frames. This option also enables traversal diagnostics.
The first third of the path crosses page and LOD boundaries while looking at
the stress scene; the remaining frames hold the final view so residency can
converge. For example, this command captures initial streaming and steady state
from the release executable:

```sh
JORD_RENDER_DEBUG=compare JORD_RENDER_DEBUG_SCENE=stress \
JORD_DIAGNOSTIC_CAMERA_FRAMES=1200 ./target/release/jord
```
