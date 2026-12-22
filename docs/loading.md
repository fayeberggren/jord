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
| up to 1.055 | 20 |
| 1.080 | 22 |
| 1.440 | 28 |
| 2.160 | 42 |
| from 3.062 | 60 |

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

1. `Streamer::update` in [streaming.rs](../src/streaming.rs) compares the camera with each
   level's cube. When the camera is more than one sector from the middle along any axis, the cube
   has to move.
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
cube of 28. The whole view up to the horizon is there early, and gets sharper as the cubes
grow:

```mermaid
flowchart LR
    A[Small cubes, level 0 to 11] --> B[Full cubes, level 0 to the last one needed] --> C[Only what comes into the cubes as you move]
```

Generation uses a quarter of the processor's threads, at least one and at most eight, with
lowered priority. [Terrain](world.md#terrain) says how the heights are computed.

## What happens after an edit

The sectors that hold the changed voxel are built again, one for each level from 0 to 6. The old
ones stay visible until the new ones are ready. A sector has only one such job at a time, and
further edits to it wait for that job. A voxel that changes all the time therefore never keeps
more than one thread busy for each level. Changed sectors above each other share a job, and with it
the heights of their column.

## How a sector is stored

A sector is a tree. Each node covers a cube and divides it into 4×4×4 smaller cubes, from
256 voxels wide down to single voxels:

```text
sector 256³ ── 64 chunks 64³ ── 64 bricks 16³ ── 64 leaves 4³ ── 64 voxels
   node            node             node            one bit for each voxel
```

Two 64-bit masks tell which of the 64 parts are not air, and which hold both air and solid.
Only mixed parts need nodes of their own, so solid ground and open air cost nothing. Leaves at
the surface are the exception: they are stored even where they are solid throughout, because the
light needs their planes.

Each node also stores a *slab*: two parallel planes with a direction of their own. Below the
lower one everything is solid, and above the upper one everything is air. Rays use it to jump
over the space where nothing can be found.

Each leaf of 4×4×4 voxels near the surface has a *plane* next to it: the smooth surface that
its voxels round off. Light on voxels smaller than a pixel is computed from this plane.

| Part | Bytes | Holds |
| --- | --- | --- |
| Node | 32 | Two masks, where its children are, and the slab |
| Leaf | 16 | 64 voxels of one bit each, and the plane |

A sector with ground in it takes about 60 kilobytes on average. Around the start, the full cubes
hold some 15.600 of them.

## How a sector is found

Each level has a table with 64×64×64 places. A sector's place is its position modulo 64, so its
entry stays where it is while the cube moves, and only what comes in is written. A cube has at
most 60 sectors along an edge, which leaves room for the sectors of its next position. The
graphics card writes new entries itself, between two frames, so no frame sees one change.

An entry has 16 bytes: where the tree is, and the slab around the whole sector. Two bits for each
sector stand apart from the table and tell whether it is not air and whether it has a tree. They
are grouped by 4×4×4 sectors, so a ray crosses 64 empty sectors in one step.

## Memory

Sectors live in blocks of 67 megabytes that the graphics card reads and the processor
writes. [storage.rs](../src/storage.rs) hands out places in them, each just as large as its
sector. A sector is freed only once no frame still reads it. Free places next to each other become
one, and a new sector goes into the smallest that is large enough. After 25 kilometres of flight,
about an eighth of the blocks is empty. Blocks are never given back while the game runs.

Jord takes a new block only while its own use stays below 90 % of what the driver grants it, which
leaves room for other programs. If the processor can reach only a small part of the graphics
memory, the remaining blocks lie in main memory, where the graphics card reads them more slowly.

When graphics memory runs out, cubes become smaller, so far ground loses detail but
nothing goes missing. The game tries again after 5 seconds. The cubes then grow by two sectors
at a time until they have their full size or memory runs out again, and they keep the largest
size that fitted. Each time memory runs out, the wait before the next attempt doubles, up to
about 5 minutes. It is 5 seconds again once every cube has its full size.

Cubes follow you as usual meanwhile. One that does not fit at its next place becomes smaller
there. If even 20 sectors do not fit, the cube stays behind until the next attempt, or until you
leave it. It then starts over with 12 sectors, and follows you at that size until more fit.
