# Jord

Jord is a C++23 Vulkan voxel game project. Its logical world is an unbounded
Cartesian voxel grid. A camera-relative spherical mapping gives the rendered
world Earth-like curvature without adding a seam, pole, or world edge.

One world unit is one metre, and each voxel is 1/16 metre. Logical chunks
contain 64x64x64 voxels. Logical regions contain 8x8x8 chunks. The curvature
mapping uses an Earth mean radius of 6,371,000 metres.

`World` keeps sparse edits and a scalar terrain reference for queries. The
renderer streams 16x16x16 pages through a bounded Vulkan page pool. A batched
compute shader stores full-precision terrain heights and packed solid/air
columns, including a one-voxel border for exposed-face tests. Each page costs
2,624 bytes. Loading children does not change an existing parent's heightfield.
Fragment rays trace the loaded page data while applying Earth curvature.

Normal rendering chooses LOD from the ray's pixel footprint and a 0.25-pixel
error limit. It blends adjacent eligible levels. A missing child sets a
deduplicated GPU request bit; unavailable detail is not replaced with an
out-of-budget parent surface. Eligible pages are generated
nearest-first by horizontal distance from the player, giving streaming a stable
circular frontier. The internal exact mode descends mixed nodes to LOD0 and
remains available as a reference path.

The swapchain uses FIFO presentation so rendering is paced by the display
refresh cycle. This prevents the renderer from continuously submitting frames
that the compositor will never display.

## Requirements

- CMake 3.25 or newer
- Ninja
- A C and C++ toolchain with C++23 support
- `glslc`
- Linux development files for X11, Wayland, and xkbcommon
- A MinGW-w64 x86-64 cross-compiler for Windows release builds
- A Vulkan 1.1 driver with fragment subgroup votes at runtime

The build downloads pinned GLFW and Vulkan-Headers sources. GLFW, the shaders,
the C++ runtime, and the compiler runtime are part of the executable. Vulkan is
loaded from the graphics driver when Jord starts.

## Build both release executables

Run the release helper on Linux:

```sh
./build.sh release
```

The command writes the Linux executable to `build/release/jord` and the Windows
executable to `build/windows-release/jord.exe`.

## Build or run only the Linux executable

Use the presets directly for a Debug build:

```sh
cmake --preset debug
cmake --build --preset debug
./build/debug/jord
```

`./build.sh test`, `./build.sh run`, and `./build.sh install` build only the
Linux executable. The install command copies that executable and
`jord.desktop` under `$HOME/.local`.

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
JORD_RENDER_DEBUG=depth JORD_RENDER_DEBUG_CAMERA_HEIGHT=1000 ./build/debug/jord
```

`JORD_RENDER_DEBUG_CAMERA_PITCH` sets the initial pitch between -89 and 89
degrees. Negative values look down. This command points the exact reference at
nearby ground; magenta remains visible while required LOD0 pages are missing:

```sh
JORD_RENDER_DEBUG=exact JORD_RENDER_DEBUG_CAMERA_PITCH=-89 ./build/debug/jord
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
JORD_DIAGNOSTIC_CAMERA_FRAMES=1200 ./build/release/jord
```
