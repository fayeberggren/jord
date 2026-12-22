# Performance

## Goals

- 99,5 % of all frames take less than 3,33 milliseconds on the graphics card, which is 300
  frames per second. The reference is 2560×1440 pixels at an 85° field of view on a Radeon RX
  9070 XT.
- Being underground costs no more than being above ground. This holds in a cave, but not inside
  solid ground, where you see through it.
- The rest of the computer stays responsive while terrain loads and while frames are drawn.

## Time per frame

Milliseconds on the reference card, with everything loaded and a camera that stands still:

| View | Rays | Shading | Edges | Copy | Total |
| --- | --- | --- | --- | --- | --- |
| Standing, looking level | 1,26 | 0,41 | 0,61 | 0,02 | 2,30 |
| Standing, looking 15° down | 1,51 | 0,58 | 0,56 | 0,03 | 2,68 |
| Standing, looking 30° down | 1,67 | 0,64 | 0,62 | 0,03 | 2,96 |
| 150 m up, looking 15° down | 1,70 | 0,31 | 0,34 | 0,02 | 2,37 |
| 10 m underground, looking level | 2,74 | 0,09 | 0,73 | 0,03 | 3,59 |

The card ran at 1,64 GHz during these measurements, well below the 2,4 GHz it can reach. At
full speed the times shrink to about two thirds, which puts every view below 2,5 milliseconds.
Underground is the slowest place: there, rays pass close under the surface for
kilometres before they come out of it.

Rays take longest where they pass close to the ground without touching it, because empty
space can only be skipped where nothing is near.

## Next to the desktop

Jord computes on a queue of the graphics card that only computes. The compositor and other
windows draw on another one, and the card works on both at once. A job the size of a
compositor's frame, one drawn image of 2560×1440 pixels, therefore finishes about as fast beside
the game as on an idle card, even while the game draws without a pause:

| Time until the job is done, in milliseconds | Median | 99 % take less than |
| --- | --- | --- |
| Idle card | 0,16 | 0,29 |
| Beside the game | 0,11 | 0,33 |

Where a card has only queues that also draw, the compositor has to wait for whole frames.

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
| Smoothing a pixel between near faces | O(places in the pixel · neighbours), 16 · 4 | [smooth_edges.comp](../shaders/smooth_edges.comp) |
| Openness of a point | O(openness cubes), 14 | `openness_at` in [openness.glsl](../shaders/openness.glsl) |
| Heights of a sector column | O(256²) | [terrain.rs](../src/terrain.rs) |
| Building a sector | O(chunks the ground crosses · 64² + leaves stored) | [sector.rs](../src/sector.rs) |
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
