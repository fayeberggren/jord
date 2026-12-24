# Performance

## Goals

- 99,5 % of all frames take less than 3,33 milliseconds on the graphics card, which is 300
  frames per second. The reference is 2560×1440 pixels at an 85° field of view on a Radeon RX
  9070 XT.
- Being underground costs no more than being above ground. This holds in a cave, but not inside
  solid ground, where you see through it.
- The rest of the computer stays responsive while terrain loads and while frames are drawn.

## Time per frame

Milliseconds on the reference card, with everything loaded and a camera that stands still. The card
had next to nothing else to do.

The times of *Rays* and *Edges* are out of date where there is ground: they were measured when rays
took [more instructions](#work-for-each-ray), and still have to be measured again. *Sky and shading*
is as it was.

| View | Rays | Sky and shading | Edges | Copy | Total |
| --- | --- | --- | --- | --- | --- |
| Standing, looking level | 1,75 | 1,07 | 0,58 | 0,04 | 3,44 |
| Standing, looking 15° down | 1,82 | 1,04 | 0,59 | 0,04 | 3,49 |
| Standing, looking 30° down | 2,01 | 1,07 | 0,62 | 0,04 | 3,74 |
| 150 m up, looking 15° down | 2,06 | 0,94 | 0,42 | 0,04 | 3,46 |
| 100 km up, looking 60° down | 2,58 | 0,96 | 0,18 | 0,04 | 3,76 |
| 10 m underground, looking level | 2,21 | 1,18 | 0,64 | 0,04 | 4,07 |
| Standing at a corner of the grid, looking level | 3,77 | 1,12 | 0,87 | 0,04 | 5,80 |
| 10 m underground at a corner, looking level | 5,05 | 1,10 | 0,56 | 0,04 | 6,75 |
| Standing, looking 60° up | 0,37 | 0,91 | 0,15 | 0,04 | 1,47 |
| In space between planets | 0,18 | 1,20 | 0,07 | 0,04 | 1,49 |
| Above a galaxy that fills the image | 0,18 | 1,33 | 0,07 | 0,04 | 1,62 |
| In the disc of a large galaxy, looking at its middle | 0,17 | 2,38 | 0,07 | 0,04 | 2,66 |

*Rays* includes [placing and listing the ground](rendering.md#following-a-ray), *Sky and shading* the
[gas and the dots](rendering.md#the-steps-of-a-frame), and *Edges* all three steps that
[find and smooth them](rendering.md#edges). Measuring openness costs nothing while the camera
stands still. While you fly or turn in the disc of a large galaxy, new [voxels of
gas](galaxies.md#voxels-of-gas) add up to 0,4 milliseconds. The table leaves out the processor. For
each frame it only moves the camera, decides what to load, lists what is in view, and tells the
graphics card what to do.

The card only runs as fast as its work calls for: at about 1,5 GHz while the game keeps up with a
300 Hz screen. When it speeds up to between 3,0 and 3,1 GHz, the same work takes about 54 % of the
time.

The [benchmark](building.md#run-the-benchmark) moves the camera along eight paths, while the world
loads around it:

| Path | Median | 99,5 % take less than |
| --- | --- | --- |
| Standing, turning, looking level | 3,44 | 3,65 |
| Standing, turning, looking down | 2,18 | 2,97 |
| Sprinting | 1,98 | 2,01 |
| Flying 30 m above the ground | 3,21 | 3,38 |
| Flying 300 m above the ground | 3,90 | 4,15 |
| 100 m up, looking straight down | 2,38 | 2,48 |
| Inside solid ground, 10 m deep | 4,72 | 5,57 |
| In a cave, 10 m deep | 2,35 | 2,51 |

These times are from the same card, with `seed=1` and `frames=150`.

## Work for each ray

The graphics card works on 32 pixels at a time, in groups of 8×4. For the instructions that it needs
to find what they show, it does not matter what else the card has to do, or how fast it runs. These
are for an image of 2560×1440 pixels with `seed=1`:

| View | Instructions | Reads of memory |
| --- | --- | --- |
| Standing, looking level | 1.170 | 19 |
| 150 m up, looking 15° down | 1.940 | 30 |
| 100 km up, looking 60° down | 2.920 | 42 |
| 10 m underground, looking level | 2.920 | 43 |
| Standing at a corner of the grid, looking level | 2.610 | 34 |
| 10 m underground at a corner, looking level | 5.390 | 70 |

Only vector instructions count, which are nearly all. They come from two numbers: how often each part
of [trace.comp](../shaders/trace.comp) runs in an image, counted by a copy of it with counters, and how
many instructions that part has for the reference card. One frame of 3,33 milliseconds has room for
about 10.000 of them for each group, for everything that a pixel needs.

Inside solid ground is the slowest place: you see through it, and rays pass close under the surface
for kilometres before they come out of it. Rays also take long where they pass close above the
ground without touching it, because empty space can only be skipped where nothing is near.

Near the eight [corners of the grid](world.md#the-grid) the grid bends inside the pieces of ground. Rays
have to follow that, and voxels are narrower.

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

At the reference settings the game uses about 1,8 gigabytes of graphics memory at the start:

| What | Megabytes | Grows with |
| --- | --- | --- |
| Columns of ground | 867, in blocks of 67 | The [squares](loading.md#levels) around you: with pixels, up to a window of 3.160 lines |
| Voxels of gas | 216 | 65.536 bricks, 9³ samples of 4 bytes for each |
| Maps of galaxies, swirls, and small clouds | 239 | 24 small maps, 3 large ones, and two cubes of 128³ places, with 8 bytes for each place |
| Images and lists between the steps of a frame | 241 | Pixels, 63 bytes for each |
| Pieces of ground in view, and lists of them | 31 | Pieces in view, 128 bytes for each |
| Lists of stars and galaxies | 67, in blocks of that size | Stars around you, 16 bytes for each |
| Up to four images shared with the compositor | 59 | Pixels, 4 bytes for each in each image |
| Openness cubes | 29 | Cubes, 128³ measurements of one byte for each |

[Memory](loading.md#memory) in the page about loading says what happens when it runs out. In main
memory, each edited chunk takes about 76 kilobytes.

## What the cost of each algorithm grows with

On the graphics card, for each frame:

| Algorithm | Cost | Where |
| --- | --- | --- |
| Placing pieces of ground | O(pieces in view), about 50.000 | [place_ground.comp](../shaders/place_ground.comp) |
| Listing them | O(columns in view + pieces of those behind it) for each area of 32×32 pixels | [list_ground.comp](../shaders/list_ground.comp) |
| Choosing the pieces for a tile | O(pieces listed for its area) for each 8×8 pixels | `sort_pieces` in [trace.comp](../shaders/trace.comp) |
| Following a ray through a piece | O(parts of any size crossed) | `find_solid` in [search.glsl](../shaders/search.glsl) |
| Getting out of solid ground | O(parts crossed around the surface) for each piece | `end_of_ground` in [trace.glsl](../shaders/trace.glsl) |
| Light on a large voxel | O(1) | `face_light` in [shading.glsl](../shaders/shading.glsl) |
| Light on voxels of about a pixel | O(8 short rays · voxels between the steps) | `stepped_light` in [shading.glsl](../shaders/shading.glsl) |
| Light on smaller voxels | O(steps under the pixel), at most 6 | `plane_light` in [shading.glsl](../shaders/shading.glsl) |
| Light on ground with hidden hills, and on the smooth ball | O(16 slopes) | `relief_light` in [relief.glsl](../shaders/relief.glsl) |
| Openness of a point | O(openness cubes), 14 | `openness_at` in [openness.glsl](../shaders/openness.glsl) |
| Measuring openness | O(measurements that changed · 64 leaves) | [openness.comp](../shaders/openness.comp) |
| Stars and small galaxies | O(1) for each listed one in sight, of about 400.000 | [draw_dots.comp](../shaders/draw_dots.comp) |
| Finding the voxels of gas in front | O(bricks in front of it) for each area of 32×32 pixels that shows sky | [list_gas.comp](../shaders/list_gas.comp) |
| Adding up voxels of gas | O(voxels in front) for each square of 4×4 pixels, and for each pixel O(those that look narrower than 4 pixels) | [gather_gas.comp](../shaders/gather_gas.comp), [draw_gas.comp](../shaders/draw_gas.comp) |
| Choosing which voxels of gas there are | O(places for bricks), 65.536 | [update_gas.comp](../shaders/update_gas.comp) |
| Making voxels of gas | O(sizes of clouds) for each of the 9³ samples of a new brick | [make_gas.comp](../shaders/make_gas.comp) |
| Finding edges | O(pixels · 4 neighbours) | [find_edges.comp](../shaders/find_edges.comp) |
| Smoothing a pixel between near faces | O(16 places · 4 neighbours) | [smooth_edges.comp](../shaders/smooth_edges.comp) |
| Tracing a pixel that this leaves | O(4 rays · steps), at most 64 steps each | [trace_edges.comp](../shaders/trace_edges.comp) |

On the processor, only when something changes:

| Algorithm | Cost | Where |
| --- | --- | --- |
| Heights of a column | O(256²) | [terrain.rs](../src/terrain.rs) |
| Building a sector | O(chunks the ground crosses · 64² + leaves stored) | [sector.rs](../src/sector.rs), [tree.rs](../src/tree.rs) |
| Putting a column together | O(bytes of its trees + pieces) | [column.rs](../src/column.rs) |
| Storing a column | O(bytes + log free places) | [storage.rs](../src/storage.rs) |
| Freeing a column | O(log free places) | [storage.rs](../src/storage.rs) |
| Choosing which squares to divide | O(squares there are), at most every 8 milliseconds | [cut.rs](../src/cut.rs) |
| Listing the jobs of a choice | O(jobs · (threads + log jobs)) | [workers.rs](../src/workers.rs) |
| Taking a job | O(1) | [workers.rs](../src/workers.rs) |
| Listing the columns in view, for each frame | O(squares shown + those in view · log of these) | [ground.rs](../src/ground.rs) |
| Choosing which openness to measure | O(blocks of the cubes that move or have changed), 16³ for each | [openness.rs](../src/openness.rs) |
| Making a list of stars | O(stars in it + pieces that may have any) | [population.rs](../src/population.rs), [spread.rs](../src/spread.rs) |
| Making a list of galaxies | O(galaxies in it · 192 waves) | [web.rs](../src/web.rs), [galaxies.rs](../src/galaxies.rs) |
| Making the map of a galaxy | O(places on it · arms + groups of young stars) | [anatomy.rs](../src/anatomy.rs), [groups.rs](../src/groups.rs) |
| Making the swirls and the small clouds, once | O(places in them), 128³ | [swirls.rs](../src/swirls.rs), [wisps.rs](../src/wisps.rs) |
| Copying maps to the graphics card | O(bytes), at most half a megabyte for each frame | [textures.rs](../src/textures.rs) |
| Finding out whether another star is close | O(listed stars), once for about every star that you pass | `nearest` in [stars.rs](../src/stars.rs) |
| Looking up a voxel in the world | O(log edited chunks) | [world.rs](../src/world.rs) |
| Editing a voxel | O(log edited chunks + 64²) | [world.rs](../src/world.rs) |

The number of levels grows with the logarithm of the viewing distance, so seeing twice as far costs
one more level. A ray pays only for the pieces that are behind its tile, not for how much of the world is
loaded. In the
same way, a list pays only for the stars or galaxies that it gets, not for how many there are.

## Measure it yourself

[Building, testing, and measuring](building.md#print-the-times-of-each-second) describes how to
print the times of each second while you play, run a benchmark without a window, and render an
image that shows the steps of each ray.
