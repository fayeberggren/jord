# Levels and loading

## Levels

Far voxels are smaller than a pixel, so drawing every one of them would be slow and would
shimmer. Jord therefore keeps up to twelve copies of the world, called levels. Voxels of level 0
are full size. Those of level 1 are twice as wide, and so on up to level 11 with voxels of
128 metres.

Each level is loaded as a cube around the camera. The cubes are nested: a ray looks through
the cube of level 0 first, then through the rest of the cube of level 1, and so on. The
last one ends behind the horizon:

```text
side view, not to scale

                                horizon
┌──────────────────────────────────────┐
│ level 2, voxels of 1/4 m             │
│        ┌────────────────────┐        │
│        │ level 1, 1/8 m     │        │
│        │    ┌──────────┐    │        │
│        │    │ level 0  │    │        │
│        │    │    you   │    │        │
│        │    └──────────┘    │        │
│        └────────────────────┘        │
└──────────────────────────────────────┘
```

### How wide the cubes are

A level takes over where its voxels are narrower than 0,45 pixels at the image's centre.
The size of the cubes follows from this, so it changes with the window's height and the
field of view:

| Lines of the window | Sectors along a cube's edge, at 85° |
| --- | --- |
| up to 1055 | 20 |
| 1080 | 22 |
| 1440 | 28 |
| 2160 | 42 |
| from about 3.170 | 60 |

A cube has at least 20 sectors along each edge, which keeps the next level away from you, and at
most 60. In windows of more than 3.170 lines, coarse voxels are slightly larger than 0,45 pixels.
Cubes do not shrink for a small change: the wider view while you sprint calls for 26 sectors
instead of 28, and the loaded 28 stay.

With 28 sectors, the levels are:

| Level | Voxel | Width of the cube | Begins |
| --- | --- | --- | --- |
| 0 | 1/16 m | 448 m | at the camera |
| 1 | 1/8 m | 896 m | 224 m away |
| 2 | 1/4 m | 1,8 km | 448 m away |
| 3 | 1/2 m | 3,6 km | 896 m away |
| 4 | 1 m | 7,2 km | 1,8 km away |
| 5 | 2 m | 14 km | 3,6 km away |
| 6 | 4 m | 29 km | 7,2 km away |
| 7 | 8 m | 57 km | 14 km away |
| 8 | 16 m | 115 km | 29 km away |
| 9 | 32 m | 229 km | 57 km away |
| 10 | 64 m | 459 km | 115 km away |
| 11 | 128 m | 918 km | 229 km away |

Coarse voxels are lit as the full-size voxels they stand for, which hides where one level ends.
[Light](light.md#voxels-smaller-than-a-pixel) explains how.

### How far you can see

The horizon of the ground is the line of sight that grazes the lowest valley and still meets the
highest peak. That is 155 kilometres away at height 0, 199 at 532 metres, and 460 at
10 kilometres. A level is loaded only if the finer cubes end before this distance. Fully grown,
level 10 is therefore the last one needed up to about 770 metres. From higher up, or while cubes
are small, level 11 is needed too, and its cube grows until it reaches the horizon.

## What happens when you move

1. `Streamer::update` compares the camera with each level's cube. When the camera is more
   than one sector from the middle, the cube has to move.
2. The missing sectors become jobs, one for each column of them. Background threads take
   the job with the finest level first, and of one level the nearest. Sectors changed by edits
   come before the others of their level. Jobs that only make a cube larger come last of all.
3. A thread computes the heights of the column's 256×256 voxel columns once, then builds
   each sector the ground passes through.
4. It writes the finished sector straight into graphics memory.
5. When every sector of the new cube is ready, the cube replaces the old one.

What is visible therefore never has holes, and nothing appears piece by piece. If
the camera comes within a sector of a cube's side before the next cube is ready, that level
disappears and the next coarser one shows in its place.

A level always starts with a cube of only 12 sectors, less than a fifth of the work of a
full one. The whole view up to the horizon is there early, and gets sharper as the cubes
grow.

Generation uses a quarter of the processor's threads, at most eight, with lowered priority.

## How a sector is stored

A sector is a tree. Each node covers a cube and divides it into 4×4×4 smaller cubes, from
256 voxels wide down to single voxels. Two 64-bit masks tell which of the 64 parts are not
air, and which hold both air and solid. Only mixed parts need nodes of their own, so solid
ground and open air cost nothing.

Each node also stores a *slab*: two parallel planes with a direction of their own. Below the
lower one everything is solid, and above the upper one everything is air. Rays use it to jump
over the space where nothing can be found.

Each leaf of 4×4×4 voxels near the surface has a *plane* next to it: the smooth surface that
its voxels round off. Light on voxels smaller than a pixel is computed from this plane.

A sector with ground in it takes about 95 kilobytes on average.

## Memory

Sectors live in blocks of 67 megabytes that the graphics card reads and the processor
writes. Freed places are reused by size, with at most an eighth of each wasted. A sector is
freed only once no frame still reads it.

When graphics memory runs out, cubes become smaller, so far ground loses detail but
nothing goes missing. The game tries again after 5 seconds. The cubes then grow by two sectors
at a time until they have their full size or memory runs out again, and they keep the largest
size that fitted. Each time memory runs out, the wait before the next attempt doubles, up to
about 5 minutes.
