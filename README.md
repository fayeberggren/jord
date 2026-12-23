# Jord

Jord is a voxel game written in Rust and Vulkan. Each game starts on another planet, a solid ball of
cubes 1/16 metre wide. Go straight on for long enough, and you come back to where you started.

You fly through generated hills, and see as far as the horizon. Every star in the sky is a place
that you can fly to, with planets of its own, and so is every galaxy, with its own stars. There are
about two trillion galaxies within sight, in one universe that is the same for everyone.

There is no gravity, digging, or building. [Limits](docs/limits.md) lists what the game lacks.

| Input | Action |
| --- | --- |
| Mouse | Look |
| `W` `A` `S` `D` | Move |
| `Space`, `Shift` | Rise, sink |
| `Q`, `E` | Lean, in space |
| `R` | Sprint |
| Mouse wheel | Fly faster, slower |
| `Escape` | Release or capture the mouse |

To leave the game, close its window.

## How it works

Jord draws no triangles: for each pixel, the graphics card follows a ray through trees of
voxels. Nested boxes of voxels surround the camera, each twice as coarse as the one inside
it, up to beyond the horizon. The [wiki](docs/README.md) describes all of it: the world,
loading, rendering, light, movement, the window, performance, the source code, and what is
planned.

## Build and run

You need 64-bit Linux with a Wayland compositor, a graphics card with Vulkan 1.3, Rust 1.89 or
newer with Cargo, and `glslc`. [Building](docs/building.md#what-you-need) has the exact list.

```sh
./build.sh run       # build and start Jord
./build.sh install   # install Jord for this user
./build.sh test      # run the tests
```

The same page explains how to print frame times, render images without a window, and run the
benchmark.
