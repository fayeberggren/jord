# Performance

## Goals

- 99,5 % of all frames take less than 3,33 milliseconds on the graphics card, which is 300
  frames per second. The reference is 2560×1440 pixels at an 85° field of view on a Radeon RX
  9070 XT.
- Being underground costs no more than being above ground. This holds in a cave, but not inside
  solid ground, where you see through it.
- The rest of the computer stays responsive while terrain loads and while frames are drawn.

## Time per frame

Milliseconds on the reference card, with everything loaded and a camera that stands still. The
desktop kept the card about 40 % busy with other things meanwhile, which makes all of these times
longer. With the card to itself, the game takes about three quarters of them, which is an estimate.

| View | Rays | Sky and shading | Edges | Copy | Total |
| --- | --- | --- | --- | --- | --- |
| Standing, looking level | 1,85 | 1,09 | 0,85 | 0,04 | 3,83 |
| Standing, looking 15° down | 1,95 | 1,09 | 0,92 | 0,07 | 4,03 |
| Standing, looking 30° down | 2,25 | 1,03 | 0,90 | 0,09 | 4,27 |
| 150 m up, looking 15° down | 2,18 | 0,96 | 0,84 | 0,04 | 4,02 |
| 100 km up, looking 60° down | 2,81 | 0,88 | 0,35 | 0,08 | 4,12 |
| 10 m underground, looking level | 3,04 | 0,96 | 1,62 | 0,05 | 5,67 |
| Standing at a corner of the grid, looking level | 3,54 | 1,14 | 1,18 | 0,10 | 5,96 |
| 10 m underground at a corner, looking level | 6,63 | 0,92 | 1,58 | 0,05 | 9,18 |
| Standing, looking 60° up | 0,53 | 0,89 | 0,20 | 0,04 | 1,66 |
| In space between planets | 0,20 | 0,83 | 0,07 | 0,04 | 1,14 |
| Above a galaxy that fills the image | 0,27 | 1,33 | 0,07 | 0,04 | 1,71 |

*Rays* includes the [beams](rendering.md#following-a-ray), *Sky and shading* the
[glow and the dots](rendering.md#the-steps-of-a-frame), and *Edges* all three steps that
[find and smooth them](rendering.md#edges). Measuring openness costs nothing while the camera
stands still. The table leaves out the processor. For each frame it only moves the
camera, decides what to load, and tells the graphics card what to do, which takes about 0,15
milliseconds.

The card only runs as fast as its work calls for: at about 1,5 GHz while the game keeps up with a
300 Hz screen. When it speeds up to between 3,0 and 3,1 GHz, the same work takes about 54 % of the
time.

The [benchmark](building.md#run-the-benchmark) moves the camera along eight paths, while the world
loads around it:

| Path | Median | 99,5 % take less than |
| --- | --- | --- |
| Standing, turning, looking level | 3,73 | 4,46 |
| Standing, turning, looking down | 2,31 | 3,13 |
| Sprinting | 2,07 | 2,43 |
| Flying 30 m above the ground | 3,51 | 4,15 |
| Flying 300 m above the ground | 4,36 | 5,11 |
| 100 m up, looking straight down | 3,06 | 3,72 |
| Inside solid ground, 10 m deep | 4,49 | 6,25 |
| In a cave, 10 m deep | 2,91 | 3,57 |

These times are from the same busy card, with `seed=1` and `frames=150`.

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
[quarter of the processor's threads](loading.md#what-happens-when-you-move). Choosing where to
start, with the map of the galaxy there, takes about one second before that.

## Memory

At the reference settings the game uses about 1,5 gigabytes of graphics memory at the start:

| What | Megabytes | Grows with |
| --- | --- | --- |
| Sectors | 872, in blocks of 67 | The area of ground in the boxes |
| Maps of galaxies, and swirls | 220 | 24 small maps, 3 large ones, and 128³ places of swirls, with 8 bytes for each place |
| Images and lists between the steps of a frame | 176 | Pixels, 48 bytes for each |
| Lists of stars and galaxies | 67, in blocks of that size | Stars around you, 16 bytes for each |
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
| Stars and small galaxies | O(14 steps through dust) for each listed one, about 400.000 | [draw_dots.comp](../shaders/draw_dots.comp) |
| Glow of galaxies | O(steps), at most 80 for each galaxy behind a pixel, for each square of 4×4 pixels that shows sky, and again for each smaller square or pixel where the glow is not smooth | `add_galaxy` in [glow.glsl](../shaders/glow.glsl) |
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
| Making a list of stars | O(stars in it + pieces that may have any) | [population.rs](../src/population.rs), [spread.rs](../src/spread.rs) |
| Making a list of galaxies | O(galaxies in it · 192 waves) | [web.rs](../src/web.rs), [galaxies.rs](../src/galaxies.rs) |
| Making the map of a galaxy | O(places on it · arms + groups of young stars) | [anatomy.rs](../src/anatomy.rs), [groups.rs](../src/groups.rs) |
| Making the swirls, once | O(places in them), 128³ | [swirls.rs](../src/swirls.rs) |
| Copying maps to the graphics card | O(bytes), at most half a megabyte for each frame | [textures.rs](../src/textures.rs) |
| Finding out whether another star is close | O(listed stars), once for about every star that you pass | `nearest` in [stars.rs](../src/stars.rs) |
| Looking up a voxel in the world | O(log edited chunks) | [world.rs](../src/world.rs) |
| Editing a voxel | O(log edited chunks + 64²) | [world.rs](../src/world.rs) |

The number of levels grows with the logarithm of the viewing distance, so seeing twice as far costs
one more level. A ray pays only for what it crosses, not for how much of the world is loaded. In the
same way, a list pays only for the stars or galaxies that it gets, not for how many there are.

## Measure it yourself

[Building, testing, and measuring](building.md#print-the-times-of-each-second) describes how to
print the times of each second while you play, run a benchmark without a window, and render an
image that shows the steps of each ray.
