# Building, testing, and measuring

## What you need

| To build | |
| --- | --- |
| Rust 1.89 or newer with Cargo | Jord's one dependency is `ash`, which calls Vulkan |
| `glslc` | Compiles the shaders. The variable `GLSLC` names another path to it |

| To play | |
| --- | --- |
| 64-bit Linux 6.0 or newer | 6.6 if the compositor has [`wp_linux_drm_syncobj_manager_v1`](window.md#protocols) |
| glibc 2.36 or newer | Or another C library that knows compact relocations (`DT_RELR`) |
| The Vulkan loader | Jord opens it when it starts |
| A graphics card and driver with Vulkan 1.3 | See the list below |
| A Wayland compositor | With the [three needed interfaces](window.md#protocols) |

The graphics card has to support:

- 64-bit integers in shaders, scalar block layout, and anisotropic filtering
- 25 storage images at once, chosen by index, in formats such as one with 8 bits for each pixel
- 512 invocations in a compute group
- images shared as dma-bufs with format modifiers, and fences shared as files

Graphics memory limits only [how far you see full detail](loading.md#memory).

## Commands

```sh
./build.sh           # build target/release/jord
./build.sh run       # build and start Jord
./build.sh test      # run the tests
./build.sh install   # install Jord for this user
./build.sh update    # fetch the newest source, if you have changed nothing
```

`release` does the same as no word at all. `install` puts the game into `~/.local/bin/jord` and
an entry for your menu into `~/.local/share/applications/jord.desktop`.

The release binary contains no names of functions. For a tool that shows them, such as a profiler or
a debugger, build with `CARGO_PROFILE_RELEASE_STRIP=false ./build.sh`. If the game ends with a panic,
it prints the message and the place in the source, but never the functions that led there. A build
without `--release` does that if `RUST_BACKTRACE=1` is set.

## Print the times of each second

```sh
JORD_TIMING=1 ./target/release/jord
```

Once a second this prints a line of this form:

```text
<n> frames, loaded; median / P99.5 / worst ms: interval …, CPU …, GPU …
```

| Part | Meaning |
| --- | --- |
| `loaded` or `loading` | Whether terrain is still on its way |
| `interval` | Time from one frame to the next |
| `CPU` | Time the processor spent on a frame, without waits and without building sectors |
| `GPU` | Time the graphics card spent on a frame |
| `median` | Half of the frames took less |
| `P99.5` | 99,5 % of the frames took less |

## Render without a window

The example [headless](../examples/headless.rs) loads the world around a camera, renders, and
ends. To write one image as a PPM file:

```sh
cargo run --release --example headless -- image view.ppm above=30 pitch=-20
```

| Setting | Meaning | Without it |
| --- | --- | --- |
| `width`, `height` | Size in pixels | 2560, 1440 |
| `seed` | A whole number that chooses [where the game starts](space.md#where-a-game-starts) | 0 |
| `latitude`, `longitude` | Place on that planet in degrees, as on a globe | 20, 90 |
| `north`, `east` | Metres from there | 0 |
| `above` | Metres above the ground | 2 |
| `yaw`, `pitch` | Degrees to the right of north, and above the horizon | 0, -15 |
| `fov` | Vertical field of view in degrees | 85 |
| `mode` | `normal`, `reference`, or `steps` | `normal` |
| `frames` | Images to render, of which the shortest time is printed | 1 |

The two other modes help to judge the normal one:

- `reference` follows 64 rays through each pixel and averages what they meet. The normal mode
  has to look the same in a small part of the time. Hills that a level leaves out are not there to
  be met, so both modes compute [their light](light.md#ground-rougher-than-its-voxels-show).
- `steps` shows where the work goes. A pixel's red value, from 0 to 255, is the number of steps
  that its ray took, or 255 if there were more. Its green value is one more than the level that
  the ray ended in, and 0 for the sky. The image is therefore mostly red.

## Check what shaders read

Shaders read the world through addresses in memory. A wrong one ends the game with
`ERROR_DEVICE_LOST`, and can hold up other programs too. With the package
`vulkan-validation-layers`, Vulkan names the wrong address and the shader instead:

```sh
VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation VK_LAYER_GPUAV_ENABLE=true \
    cargo run --release --example headless -- image view.ppm width=640 height=360
```

It prints a `Validation Error` for each wrong address, and nothing of the kind if all are right.

## Run the benchmark

```sh
cargo run --release --example headless -- benchmark
```

It follows eight fixed paths of 600 frames each and prints the graphics card's times. The setting
`frames` changes the length. The benchmark keeps the graphics card fully busy for several seconds.

| Path | Camera |
| --- | --- |
| `standing, level` and `standing, down` | 1,7 m above the ground, turning |
| `sprinting` | 1,7 m above the ground, 2 cm further each frame |
| `flying 30 m`, `flying 300 m` | At that height, looking slightly down |
| `above, down` | 100 m up, looking straight down |
| `underground` | 10 m deep in solid ground |
| `in a cave` | At the same depth, in a cave that the benchmark digs first |

`trace` is the time for [beams and rays](rendering.md#following-a-ray). `frame` is the time for
everything.
