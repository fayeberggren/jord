# Performance

## Goals

- 99,5 % of all frames take less than 3,33 milliseconds on the graphics card, which is 300
  frames per second. The reference is 2560×1440 pixels at an 85° field of view on a Radeon RX
  9070 XT.
- Being underground costs no more than being above ground.
- The rest of the computer stays responsive while terrain loads.

## Time per frame

Milliseconds on the reference card, with everything loaded and a camera that stands still:

| View | Rays | Shading | Edges | Copy | Total |
| --- | --- | --- | --- | --- | --- |
| Standing, looking level | 1,25 | 0,41 | 1,05 | 0,03 | 2,74 |
| Standing, looking 15° down | 1,50 | 0,59 | 1,17 | 0,03 | 3,29 |
| Standing, looking 30° down | 1,67 | 0,65 | 1,03 | 0,03 | 3,38 |
| 150 m up, looking 15° down | 1,70 | 0,32 | 0,50 | 0,02 | 2,54 |
| 10 m underground, looking level | 2,82 | 0,10 | 1,28 | 0,02 | 4,22 |

The card ran at 1,64 GHz during these measurements, well below the 2,4 GHz it can reach. At
full speed the times shrink to about two thirds, which puts every view below 3 milliseconds.
Underground is still the slowest place: there, rays pass close under the surface for
kilometres before they come out of it.

Rays take longest where they pass close to the ground without touching it, because empty
space can only be skipped where nothing is near.

## Loading

The whole view takes about 20 seconds of processor time to generate, spread over a quarter
of the processor's threads. At the reference settings the game uses about 1,1 gigabytes
of graphics memory, of which most holds sectors.

## What the cost of each algorithm grows with

| Algorithm | Cost | Where |
| --- | --- | --- |
| Following a ray | O(tree children crossed) | `advance` in [search.glsl](../shaders/search.glsl) |
| Jumping to a slab | O(1) for each node | `clear_until` in [search.glsl](../shaders/search.glsl) |
| Light on a pixel of small voxels | O(steps under the pixel), at most 6 | `plane_light` in [shading.glsl](../shaders/shading.glsl) |
| Openness of a point | O(openness cubes), 14 | `openness_at` in [openness.glsl](../shaders/openness.glsl) |
| Heights of a sector column | O(256²) | [terrain.rs](../src/terrain.rs) |
| Building a sector | O(chunks the ground crosses · 64³ / 64) | [sector.rs](../src/sector.rs) |
| Storing or freeing a sector | O(words), O(1) | [storage.rs](../src/storage.rs) |
| Moving a level's cube | O(64² sector columns · 16 groups + waiting jobs) | [streaming.rs](../src/streaming.rs) |
| Looking up a voxel in the world | O(log edited chunks) | [world.rs](../src/world.rs) |

The number of levels grows with the logarithm of the viewing distance, so seeing twice as far
costs one more level. How much of the world is loaded does not change the cost of a frame.

## Measure it yourself

Print the times of each second while you play:

```sh
JORD_TIMING=1 ./target/release/jord
```

Fly eight fixed paths without a window:

```sh
cargo run --release --example headless -- benchmark
```

The benchmark keeps the graphics card fully busy for several seconds. To see where the work
goes, render one view with `mode=steps`. Red shows the steps of each ray:

```sh
cargo run --release --example headless -- image steps.ppm mode=steps above=2 pitch=-15
```
