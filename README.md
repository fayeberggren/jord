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

The compositor may release the mouse as well, such as when you switch to another window. The
cursor then shows. Some compositors, such as Fæheimr, capture the mouse again only when you
click in the window.

## How it works

Jord draws no triangles: for each pixel, the graphics card follows a ray through trees of
voxels. Nested cubes of voxels surround the camera, each twice as coarse as the one inside
it, up to beyond the horizon. The [wiki](docs/README.md) describes all of it: the world,
loading, rendering, light, movement, performance, and what is planned.

| File | Responsibility |
| --- | --- |
| `src/app.rs` | Frame loop |
| `src/window.rs`, `src/input.rs` | Window, showing images, keyboard and mouse |
| `src/wayland.rs`, `src/system.rs` | Messages to the compositor, Linux system calls |
| `src/camera.rs` | Position, direction, field of view |
| `src/world.rs`, `src/terrain.rs` | Voxels, edits, generated heights |
| `src/sector.rs`, `src/surface.rs` | Trees built from the world, planes fitted to its surface |
| `src/streaming.rs`, `src/torus.rs`, `src/storage.rs` | What is loaded, and where |
| `src/workers.rs` | Building sectors in the background |
| `src/frame.rs` | What the shaders know about a frame |
| `src/openness.rs` | Which parts of the openness cubes to measure |
| `src/renderer.rs`, `src/pass.rs` | The steps of a frame, their pipelines and bindings |
| `src/presentation.rs`, `src/fences.rs` | Images that the window can show, taking turns with the compositor |
| `src/gpu.rs` | Device, memory |
| `src/glsl.rs` | Comparing the shaders with Rust in tests |
| `shaders/world.glsl` | Looking up voxels |
| `shaders/rays.glsl`, `shaders/search.glsl`, `shaders/trace.glsl` | The way of a ray, searching a line for voxels, following a ray |
| `shaders/hit.glsl`, `shaders/beams.glsl`, `shaders/edges.glsl`, `shaders/image.glsl` | What the steps of a frame leave for each other |
| `shaders/borders.glsl` | What lies between the faces behind two neighbouring pixels |
| `shaders/material.glsl`, `shaders/lighting.glsl`, `shaders/openness.glsl` | Colour of voxels, light on their faces |
| `shaders/shading.glsl` | What a pixel sees of them |

## Requirements

- 64-bit Linux 6.0 or newer
- Rust 1.89 or newer and Cargo
- `glslc`
- The Vulkan loader, and a graphics card and driver with Vulkan 1.3, 64-bit shader integers,
  scalar block layout, and images shared as dma-bufs with format modifiers
- A Wayland compositor with `xdg_wm_base` and version 4 of `wl_compositor` and
  `zwp_linux_dmabuf_v1`

Jord also uses these Wayland protocols where the compositor has them:

| Protocol | Without it |
| --- | --- |
| `wp_fractional_scale_manager_v1`, `wp_viewporter` | One pixel for each unit of the window's size |
| `wp_fifo_manager_v1` | Each frame waits until the compositor asks for it |
| `wp_linux_drm_syncobj_manager_v1` | An unfinished frame may show if the compositor does not wait for the fences of an image's memory |
| `wp_presentation` | Finished frames may queue up, so input shows a little later |
| `zwp_relative_pointer_manager_v1` | The mouse only turns the view as far as the cursor can move |
| `zwp_pointer_constraints_v1` | The hidden cursor can leave the window |
| `wp_cursor_shape_manager_v1` | The released cursor stays hidden above the window |
| `zxdg_decoration_manager_v1` | The compositor decides about borders |

## Build and run

```sh
./build.sh run       # build and start Jord
./build.sh release   # build target/release/jord
./build.sh install   # install Jord for this user
./build.sh test      # run the tests
```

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
