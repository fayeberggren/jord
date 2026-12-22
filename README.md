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

Terrain is generated from the constants in `terrain.constants`. `World` holds the
seed and the voxels that differ from the generated ones.

**Loading.** Twelve nested cubes of voxels surround the camera. Each level's voxels
are twice as wide as those of the next finer one, and the coarsest level ends behind
the horizon for cameras up to 57 km high. The cubes are divided into sectors of 256³
voxels, which background threads generate nearest first and write straight into
graphics memory. Every level starts with a small cube, so that the whole view is there
early, and grows afterwards. A cube that has to move or grow is replaced at once when all
of it is ready, so what is visible never has holes.

**Level of detail.** The cubes are as large as the image needs: a coarser level takes
over where its voxels are smaller than 0,45 pixels at the image's centre. Window size
and field of view therefore change how much is loaded. The largest cube has 60 sectors
along each edge, which is enough down to a vertical field of view of about 48° at 1440
lines; narrower views show slightly larger coarse voxels. When graphics memory runs out,
cubes shrink instead of leaving gaps.

**Drawing.** A frame passes through these steps:

1. *Openness* measures how much of the space around the camera is solid, in 14 nested
   cubes from a quarter of a metre per texel up to kilometres. Only what the camera's
   movement or an edit has changed is measured again.
2. *Beams*, one for each corner of the image's 8×8-pixel tiles, find between which
   distances the rays of a tile might meet anything.
3. *Rays*, one per pixel, search that stretch in sparse trees with 4×4×4 children per node.
   Every node also stores two parallel planes that enclose its part of the surface, so a
   ray jumps to where it passes between them, or over the whole node.
4. *Shading* turns what the rays hit into colours.
5. *Edges*: pixels that differ clearly from a neighbour get four more rays, and SMAA
   smooths what is left.

**Underground.** While the camera is inside solid ground, voxels stay invisible to a ray
until it has reached air, so the way through a surface is clear.

**Light.** Every face of a voxel has one brightness: its material's colour with a slight
random grain, times the light on it. Direct light depends on the direction a face looks in.
Indirect light also depends on the openness around it, so hollows and caves are darker
without dimming what is lit directly. Voxels at least three pixels wide are drawn face by
face. For smaller ones, every group of 4×4×4 voxels stores the flat surface it lies on, and
the pixel gets the average light of the full-size voxels that make up this surface. Coarse
levels are lit the same way, as the full-size voxels they stand for.

**Pacing.** Frames follow the display's refresh rate. Nothing is drawn while the view
stands still and nothing new has loaded. Generation uses a quarter of the processor's
threads, at most eight, with lowered priority.

| File | Responsibility |
| --- | --- |
| `src/app.rs` | Window, input, frame loop |
| `src/camera.rs` | Position, direction, field of view |
| `src/world.rs`, `src/terrain.rs` | Voxels, edits, generated heights |
| `src/sector.rs` | Trees built from the world |
| `src/streaming.rs`, `src/storage.rs` | What is loaded, and where |
| `src/frame.rs` | What the shaders know about a frame |
| `src/openness.rs` | Which parts of the openness cubes to measure |
| `src/renderer.rs`, `src/pass.rs` | The steps of a frame, their pipelines and bindings |
| `src/presentation.rs`, `src/gpu.rs` | Swapchain, device, memory |
| `shaders/world.glsl`, `shaders/traversal.glsl` | Looking up voxels, following rays |
| `shaders/image.glsl` | The image, its rays, and what they have found |
| `shaders/material.glsl`, `shaders/lighting.glsl`, `shaders/openness.glsl` | Colour of voxels, light on their faces |
| `shaders/shading.glsl` | What a pixel sees of them |

## Requirements

- Rust 1.89 or newer and Cargo
- CMake and a C compiler for the bundled GLFW
- `glslc`
- Linux development files for X11, Wayland, and xkbcommon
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
