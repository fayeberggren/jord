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
| Standing, looking level | 1,54 | 0,38 | 0,58 | 0,04 | 2,54 |
| Standing, looking 15° down | 1,67 | 0,47 | 0,61 | 0,04 | 2,79 |
| Standing, looking 30° down | 1,85 | 0,57 | 0,60 | 0,04 | 3,06 |
| 150 m up, looking 15° down | 1,96 | 0,34 | 0,39 | 0,04 | 2,73 |
| 100 km up, looking 60° down | 2,41 | 0,57 | 0,19 | 0,04 | 3,21 |
| 10 m underground, looking level | 2,10 | 0,12 | 0,70 | 0,04 | 2,96 |
| Standing at a corner of the grid, looking level | 3,34 | 0,63 | 1,61 | 0,04 | 5,62 |
| 10 m underground at a corner, looking level | 9,22 | 0,10 | 0,91 | 0,04 | 10,27 |

*Rays* includes the [beams](rendering.md#following-a-ray), and *Edges* all three steps that
[find and smooth them](rendering.md#edges). Measuring openness costs nothing while the camera
stands still. The table leaves out the processor. For each frame it only moves the
camera, decides what to load, and tells the graphics card what to do, which takes about 0,15
milliseconds.

The card only runs as fast as its work calls for. All times here are at about 1,5 GHz, where it
mostly stays while the game keeps up with a 300 Hz screen. When it speeds up to between 3,0 and
3,1 GHz, the same work takes about 54 % of the time.

The [benchmark](building.md#run-the-benchmark) moves the camera along eight paths, for 600 frames
each, while the world loads around it:

| Path | Median | 99,5 % take less than |
| --- | --- | --- |
| Standing, turning, looking level | 2,72 | 2,96 |
| Standing, turning, looking down | 3,12 | 3,49 |
| Sprinting | 2,31 | 2,84 |
| Flying 30 m above the ground | 2,53 | 2,83 |
| Flying 300 m above the ground | 1,89 | 3,13 |
| 100 m up, looking straight down | 2,22 | 2,34 |
| Inside solid ground, 10 m deep | 3,29 | 4,68 |
| In a cave, 10 m deep | 2,76 | 4,25 |

Inside solid ground is the slowest place: you see through it, and rays pass close under the surface
for kilometres before they come out of it. Rays also take long where they pass close above the
ground without touching it, because empty space can only be skipped where nothing is near.

Near the eight [corners of the grid](world.md#the-grid) a ray needs more lines to follow its curve,
and voxels are narrower.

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

At the reference settings the game uses about 1,1 gigabytes of graphics memory at the start:

| What | Megabytes | Grows with |
| --- | --- | --- |
| Sectors | 872, in blocks of 67 | The area of ground in the boxes |
| Images and lists between the steps of a frame | 118 | Pixels, 32 bytes for each |
| Up to four images shared with the compositor | 59 | Pixels, 4 bytes for each in each image |
| Table of sectors | 59 | Levels, 64³ entries of 16 bytes for each |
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
| Light on ground with hidden hills, and on the smooth ball | O(16 slopes) | `relief_light` in [relief.glsl](../shaders/relief.glsl) |
| Openness of a point | O(openness cubes), 14 | `openness_at` in [openness.glsl](../shaders/openness.glsl) |
| Measuring openness | O(measurements that changed · 64 leaves) | [openness.comp](../shaders/openness.comp) |
| Stars | O(1) for each listed star, about 324.000 | [draw_stars.comp](../shaders/draw_stars.comp) |
| Glow of the galaxy | O(28 steps) for each of 9 lines through a tile of 8×8 pixels, or for each pixel where it is not smooth | [draw_glow.comp](../shaders/draw_glow.comp) |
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
| Moving a level's window or box | O(64² sector columns · (16 groups + log waiting jobs)) | [level.rs](../src/level.rs) |
| Adding the jobs of a level | O(jobs · log jobs) | [workers.rs](../src/workers.rs) |
| Taking a job | O(levels), 14 | [workers.rs](../src/workers.rs) |
| Choosing which openness to measure | O(blocks of the cubes that move or have changed), 16³ for each | [openness.rs](../src/openness.rs) |
| Making a list of stars | O(stars in it) | [population.rs](../src/population.rs) |
| Finding the star that a flight leads to | O(listed stars), once when it begins, and while it is slow | `aim` and `nearest` in [stars.rs](../src/stars.rs) |
| Looking up a voxel in the world | O(log edited chunks) | [world.rs](../src/world.rs) |
| Editing a voxel | O(log edited chunks + 64²) | [world.rs](../src/world.rs) |

The number of levels grows with the logarithm of the viewing distance, so seeing twice as far
costs one more level. A ray
pays only for what it crosses, not for how much of the world is loaded.

## Measure it yourself

[Building, testing, and measuring](building.md#print-the-times-of-each-second) describes how to
print the times of each second while you play, run a benchmark without a window, and render an
image that shows the steps of each ray.
