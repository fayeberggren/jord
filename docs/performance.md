# Performance

## Goals

- 99,5 % of all frames take less than 3,33 milliseconds on the graphics card, which is 300
  frames per second. The reference is 2560×1440 pixels at an 85° field of view on a Radeon RX
  9070 XT.
- Being underground costs no more than being above ground. This holds in a cave, but not inside
  solid ground, where you see through it.
- The rest of the computer stays responsive while terrain loads and while frames are drawn.

## Counted work

Times change with the card, its clock, and whatever else it does. The work that the shaders ask for does
not, so it shows what a change to them does before any card runs it. The headless example
[counts it](building.md#count-the-work-of-a-frame).

The reference card has [4.096 lanes at 2,40 to 2,97
GHz](https://www.amd.com/en/products/graphics/desktops/radeon/9000-series/amd-radeon-rx-9070xt.html), and
each does one operation per clock, or two where the driver finds a pair that fits together. In 3,33
milliseconds, single operations alone make 8.900 to 11.000 for each pixel. The card gets much less done,
because lanes also wait for memory and for each other: in the first ten views below, 870 to 1.480 operations
per pixel in a [millisecond](#time-per-frame). At that rate, a view meets the goal with fewer than about 2.900
of them, and misses it with more than about 4.900.

The work for each pixel, with everything loaded and a camera that stands still:

| View | Rays | Sky and shading | Edges | All lane operations | Group operations | Filtered reads | Single texels | Shared memory | Bytes read |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Standing, looking level | 1.354 | 1.782 | 338 | 3.474 | 1.950 | 8,4 | 20,9 | 21,6 | 301 |
| Standing, looking 15° down | 1.567 | 1.976 | 346 | 3.889 | 2.142 | 10,3 | 20,1 | 20,2 | 348 |
| Standing, looking 30° down | 1.877 | 2.198 | 362 | 4.438 | 2.406 | 12,4 | 19,0 | 18,4 | 414 |
| 150 m up, looking 15° down | 2.074 | 1.734 | 331 | 4.139 | 2.247 | 7,1 | 19,8 | 20,4 | 327 |
| 100 km up, looking 60° down | 2.038 | 2.409 | 144 | 4.591 | 2.165 | 1,5 | 17,3 | 16,6 | 329 |
| 10 m underground, looking level | 2.272 | 1.278 | 307 | 3.857 | 2.251 | 4,5 | 21,6 | 26,5 | 354 |
| Standing at a corner of the grid, looking level | 3.415 | 2.641 | 520 | 6.576 | 2.820 | 10,0 | 20,5 | 21,0 | 790 |
| 10 m underground at a corner, looking level | 7.836 | 1.381 | 700 | 9.916 | 4.356 | 4,7 | 21,7 | 27,4 | 1.410 |
| Standing, looking 60° up | 52 | 1.048 | 142 | 1.242 | 765 | 2,5 | 23,4 | 26,5 | 65 |
| In space between planets | 12 | 1.272 | 142 | 1.426 | 833 | 3,6 | 23,5 | 30,2 | 101 |
| Above a galaxy that fills the image | 12 | 3.182 | 142 | 3.336 | 1.221 | 13,5 | 23,9 | 62,2 | 443 |
| In the disc of a large galaxy, looking at its middle | 12 | 3.419 | 142 | 3.573 | 1.232 | 15,5 | 23,5 | 64,2 | 497 |

The steps are the same as for the times, and [building](building.md#count-the-work-of-a-frame) explains the
other columns. The two views of galaxies are from `seed=4`, and the others from `seed=0`.

The numbers are good for comparing two versions of a step, but they do not replace the times:

- **They know nothing of waiting.** Rays do 770 to 1.550 operations per pixel in a millisecond where they meet
  the ground, and shading 1.060 to 2.510. One cause is that lanes run in groups, which go on until the last one
  is done: looking level, the rays of 8×8 pixels are busy for only 71 % of the steps of the longest one.
- **They are about the shader, not about what the driver makes of it.** Compared with the program that Mesa
  makes for the reference card, with each instruction counted once, there are 24 % more lane operations in
  [trace.comp](../shaders/trace.comp), and 7 % more in [shade.comp](../shaders/shade.comp) and
  [draw_gas.comp](../shaders/draw_gas.comp). In the loops that take most of their time, it is 3 to 28 %. To find
  [edges](rendering.md#edges), the card probably does a third less than counted, as the driver writes out loops.
- **They are exact to the last digit, but for gas that has not come to rest.** Near a galaxy it
  goes on changing a little, so that three runs of the last two views differed by up to 0,012 %.

## Time per frame

Milliseconds on the reference card, with everything loaded and a camera that stands still. The card
had next to nothing else to do. Looking at the ground, the game is still a little slower than its
goal.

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

*Rays* includes the [beams](rendering.md#following-a-ray), *Sky and shading* the
[gas and the dots](rendering.md#the-steps-of-a-frame), and *Edges* all three steps that
[find and smooth them](rendering.md#edges). Measuring openness costs nothing while the camera
stands still. The table leaves out the processor. For each frame it only moves the camera, decides
what to load, and tells the graphics card what to do, which takes about 0,15 milliseconds.

Views of a galaxy are missing, as nobody has measured the drawing of [gas](galaxies.md#voxels-of-gas) on
a card yet. By the number of instructions that the driver's compiler makes of it, adding up all gas in
the densest view takes 0,8 milliseconds of the reference card at 2,8 GHz, if nothing has to wait.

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
start, with the map of the galaxy there, takes about one second before that. Unpacking the
[shaders](code.md#shaders-in-the-binary) takes about 0,02 seconds.

## Memory

At the reference settings the game uses about 1,9 gigabytes of graphics memory at the start:

| What | Megabytes | Grows with |
| --- | --- | --- |
| Sectors | 872, in blocks of 67 | The area of ground in the boxes |
| Voxels of gas | 426 | 65.536 bricks, two times 9³ samples of 4 bytes for each |
| Maps of galaxies, swirls, and small clouds | 239 | 24 small maps, 3 large ones, and two cubes of 128³ places, with 8 bytes for each place |
| Images and lists between the steps of a frame | 182 | Pixels, 49 bytes for each |
| Lists of stars and galaxies | 67, in blocks of that size | Stars around you, 16 bytes for each |
| Up to four images shared with the compositor | 59 | Pixels, 4 bytes for each in each image |
| Table of sectors | 59 | Levels, 64³ entries of 16 bytes for each |
| Openness cubes | 29 | Cubes, 128³ measurements of one byte for each |

[Memory](loading.md#memory) in the page about loading says what happens when it runs out. In main
memory, each edited chunk takes about 76 kilobytes.

## Size of the binary

The release binary takes 1,02 megabytes and has to stay below 1 MiB, which is 1,05:

| What | Kilobytes |
| --- | --- |
| Code | 776 |
| [Packed shaders](code.md#shaders-in-the-binary) | 98 |
| Messages, names of Vulkan functions, and constants | 57 |
| Which function called which, for debuggers | 53 |
| Addresses, and what Linux needs to load it | 32 |

Generic code is what makes it grow fastest, because the compiler repeats it for each type that it is
used with. Sorting a list takes 5 to 9 kilobytes for each type, or nothing more with
[order.rs](../src/order.rs). Writing a fraction as text takes 30 once anything does it, which a panic
that shows one is enough for.

To see how large each function is, build a binary that still has their names:

```sh
CARGO_PROFILE_RELEASE_STRIP=false cargo build --release --target-dir target/names
nm --demangle --size-sort --print-size target/names/release/jord | tail -n 40
```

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
| Stars and small galaxies | O(bricks of gas in front of its area) for each listed one in sight, of about 400.000 | [draw_dots.comp](../shaders/draw_dots.comp) |
| Mixing voxels of gas where two sizes meet | O(sizes that meet) for each of the 9³ samples of a brick, only when that changes | [blend_gas.comp](../shaders/blend_gas.comp) |
| Finding the voxels of gas in front | O(bricks in front of it) for each area of 32×32 pixels that shows sky | [list_gas.comp](../shaders/list_gas.comp) |
| Adding up voxels of gas | O(voxels in front) for each ray, at most one for each pixel, and O(groups), at most 16, for each pixel | [draw_gas.comp](../shaders/draw_gas.comp) |
| Choosing which voxels of gas there are | O(places for bricks), 65.536 | [update_gas.comp](../shaders/update_gas.comp) |
| Making voxels of gas | O(sizes of clouds) for each of the 9³ samples of a new brick | [make_gas.comp](../shaders/make_gas.comp) |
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
| Unpacking the shaders, once | O(words in them), 285.000 | [shaders.rs](../src/shaders.rs) |
| Making a list of stars | O(stars in it + pieces that may have any) | [population.rs](../src/population.rs), [spread.rs](../src/spread.rs) |
| Making a list of galaxies | O(galaxies in it · 192 waves) | [web.rs](../src/web.rs), [galaxies.rs](../src/galaxies.rs) |
| Making the map of a galaxy | O(places on it · arms + groups of young stars) | [anatomy.rs](../src/anatomy.rs), [groups.rs](../src/groups.rs) |
| Making the swirls and the small clouds, once | O(places in them), 128³ | [swirls.rs](../src/swirls.rs), [wisps.rs](../src/wisps.rs) |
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
