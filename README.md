# Jord

Jord is a voxel game written in Rust and Vulkan. Its world is a grid of voxels
1/16 metre wide, addressed with signed 64-bit coordinates and bent around a planet
of Earth's size when drawn, without seams, poles, or edges.

| Input | Action |
| --- | --- |
| Mouse | Look |
| `W` `A` `S` `D` | Move |
| `Space`, `Shift` | Rise, sink |
| `R` | Sprint |
| `Escape` | Release or capture the mouse |

## How it works

Jord draws no triangles: for each pixel, the graphics card follows a ray through trees of
voxels. Nested cubes of voxels surround the camera, each twice as coarse as the one inside
it, up to beyond the horizon. The [wiki](docs/README.md) describes all of it: the world,
loading, rendering, light, movement, performance, and what is planned.

| File | Responsibility |
| --- | --- |
| `src/app.rs` | Window, input, frame loop |
| `src/camera.rs` | Position, direction, field of view |
| `src/world.rs`, `src/terrain.rs` | Voxels, edits, generated heights |
| `src/sector.rs`, `src/surface.rs` | Trees built from the world, planes fitted to its surface |
| `src/streaming.rs`, `src/torus.rs`, `src/storage.rs` | What is loaded, and where |
| `src/workers.rs` | Building sectors in the background |
| `src/frame.rs` | What the shaders know about a frame |
| `src/openness.rs` | Which parts of the openness cubes to measure |
| `src/renderer.rs`, `src/pass.rs` | The steps of a frame, their pipelines and bindings |
| `src/presentation.rs`, `src/gpu.rs` | Swapchain, device, memory |
| `src/glsl.rs` | Comparing the shaders with Rust in tests |
| `shaders/world.glsl` | Looking up voxels |
| `shaders/rays.glsl`, `shaders/search.glsl`, `shaders/trace.glsl` | The way of a ray, searching a line for voxels, following a ray |
| `shaders/hit.glsl`, `shaders/beams.glsl`, `shaders/edges.glsl`, `shaders/image.glsl` | What the steps of a frame leave for each other |
| `shaders/material.glsl`, `shaders/lighting.glsl`, `shaders/openness.glsl` | Colour of voxels, light on their faces |
| `shaders/shading.glsl` | What a pixel sees of them |

## Requirements

- Rust 1.89 or newer and Cargo
- CMake and a C compiler for the bundled GLFW
- `glslc`
- Linux development files for Wayland and xkbcommon
- The `x86_64-pc-windows-gnu` Rust target and a MinGW-w64 x86-64 cross-compiler for
  Windows builds
- A graphics card and driver with Vulkan 1.3, 64-bit shader integers, and scalar block
  layout

## Build and run

```sh
./build.sh run       # build and start the Linux version
./build.sh release   # build target/release/jord and the Windows jord.exe
./build.sh install   # install the Linux version for this user
./build.sh test      # run the tests
```

`jord.exe` ends up in `target/x86_64-pc-windows-gnu/release`.

## Inspect

`JORD_TIMING=1 ./target/release/jord` prints the frame rate, the time between frames,
and the processor and graphics card time per frame once a second.

The `headless` example renders without a window:

```sh
cargo run --release --example headless -- image view.ppm above=30 pitch=-20
cargo run --release --example headless -- benchmark
```

`mode=reference` renders 64 rays per pixel through the voxels themselves, which is what
the normal mode has to match. `mode=steps` shows the work done for each pixel. The
source lists the other settings. The benchmark keeps the graphics card fully busy for
several seconds.
