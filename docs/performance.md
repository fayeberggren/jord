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

| View | Rays | Shading | Edges | Copy | Total | Total at full speed |
| --- | --- | --- | --- | --- | --- | --- |
| Standing, looking level | 1,27 | 0,39 | 0,60 | 0,04 | 2,30 | 1,24 |
| Standing, looking 15° down | 1,51 | 0,55 | 0,54 | 0,04 | 2,64 | 1,43 |
| Standing, looking 30° down | 1,66 | 0,62 | 0,59 | 0,04 | 2,91 | 1,59 |
| 150 m up, looking 15° down | 1,76 | 0,33 | 0,37 | 0,04 | 2,50 | 1,34 |
| 10 m underground, looking level | 2,77 | 0,09 | 0,86 | 0,04 | 3,76 | 1,98 |

*Rays* includes the [beams](rendering.md#following-a-ray), and *Edges* all three steps that
[find and smooth them](rendering.md#edges). Measuring openness costs nothing while the camera
stands still. The table leaves out the processor. For each frame it only moves the
camera, decides what to load, and tells the graphics card what to do, which takes about 0,15
milliseconds.

The card only runs as fast as its work calls for. The first five columns are times at 1,64 GHz,
where it mostly stays while the game keeps up with a 300 Hz screen. After half a second of drawing
without a pause it speeds up, to between 3,0 and 3,1 GHz.

The [benchmark](building.md#run-the-benchmark) moves the camera along eight paths, for 600 frames
each, while the world loads around it. The card starts each path slowly and speeds up on the way,
so the slowest frames are those at the start:

| Path | Median | 99,5 % take less than |
| --- | --- | --- |
| Standing, turning, looking level | 1,59 | 2,53 |
| Standing, turning, looking down | 1,54 | 1,70 |
| Sprinting | 1,32 | 1,38 |
| Flying 30 m above the ground | 1,86 | 2,58 |
| Flying 300 m above the ground | 1,66 | 2,72 |
| 100 m up, looking straight down | 1,64 | 2,04 |
| Inside solid ground, 10 m deep | 1,99 | 3,81 |
| In a cave, 10 m deep | 1,46 | 2,62 |

Inside solid ground is the slowest place: you see through it, and rays pass close under the surface
for kilometres before they come out of it. Rays also take long where they pass close above the
ground without touching it, because empty space can only be skipped where nothing is near.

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

The whole view at the start takes about 5 seconds of processor time to generate, spread over a
[quarter of the processor's threads](loading.md#what-happens-when-you-move).

## Memory

At the reference settings the game uses about 1,2 gigabytes of graphics memory at the start:

| What | Megabytes | Grows with |
| --- | --- | --- |
| Sectors | 940, in blocks of 67 | The area of ground in the cubes |
| Images and lists between the steps of a frame | 118 | Pixels, 32 bytes for each |
| Up to four images shared with the compositor | 59 | Pixels, 4 bytes for each in each image |
| Table of sectors | 50 | Levels, 64³ entries of 16 bytes for each |
| Openness cubes | 29 | Cubes, 128³ measurements of one byte for each |

[Memory](loading.md#memory) in the page about loading says what happens when it runs out. In main
memory, each edited chunk takes about 76 kilobytes.

## What the cost of each algorithm grows with

On the graphics card, for each frame:

| Algorithm | Cost | Where |
| --- | --- | --- |
| Following a ray or a beam | O(cubes of any size crossed) | `advance` in [search.glsl](../shaders/search.glsl) |
| Jumping to a slab | O(1) for each node | `clear_until` in [search.glsl](../shaders/search.glsl) |
| Light on a large voxel | O(1) | `face_light` in [shading.glsl](../shaders/shading.glsl) |
| Light on voxels of about a pixel | O(8 short rays · voxels between the steps) | `stepped_light` in [shading.glsl](../shaders/shading.glsl) |
| Light on smaller voxels | O(steps under the pixel), at most 6 | `plane_light` in [shading.glsl](../shaders/shading.glsl) |
| Openness of a point | O(openness cubes), 14 | `openness_at` in [openness.glsl](../shaders/openness.glsl) |
| Measuring openness | O(measurements that changed · 64 leaves) | [openness.comp](../shaders/openness.comp) |
| Finding edges | O(pixels · 4 neighbours) | [find_edges.comp](../shaders/find_edges.comp) |
| Smoothing a pixel between near faces | O(16 places · 4 neighbours) | [smooth_edges.comp](../shaders/smooth_edges.comp) |
| Tracing a pixel that this leaves | O(4 rays · steps), at most 64 steps each | [trace_edges.comp](../shaders/trace_edges.comp) |

On the processor, only when something changes:

| Algorithm | Cost | Where |
| --- | --- | --- |
| Heights of a sector column | O(256²) | [terrain.rs](../src/terrain.rs) |
| Building a sector | O(chunks the ground crosses · 64² + leaves stored) | [sector.rs](../src/sector.rs), [tree.rs](../src/tree.rs) |
| Storing a sector | O(bytes of its tree + log free places) | [storage.rs](../src/storage.rs) |
| Freeing a sector | O(log free places) | [storage.rs](../src/storage.rs) |
| Moving a level's cube | O(64² sector columns · (16 groups + log waiting jobs)) | [level.rs](../src/level.rs) |
| Adding or taking a job | O(log waiting jobs) | [workers.rs](../src/workers.rs) |
| Choosing which openness to measure | O(blocks of the cubes that move or have changed), 16³ for each | [openness.rs](../src/openness.rs) |
| Looking up a voxel in the world | O(log edited chunks) | [world.rs](../src/world.rs) |
| Editing a voxel | O(log edited chunks + 64²) | [world.rs](../src/world.rs) |

The number of levels grows with the logarithm of the viewing distance, so seeing twice as far
costs one more level. A ray
pays only for what it crosses, not for how much of the world is loaded.

## Measure it yourself

[Building, testing, and measuring](building.md#print-the-times-of-each-second) describes how to
print the times of each second while you play, run a benchmark without a window, and render an
image that shows the steps of each ray.
