# Levels and loading

## Levels

Far voxels are smaller than a pixel, so drawing every one of them would be slow and would
shimmer. Jord therefore has 14 copies of the world, called levels. Voxels of level 0 are full
size. Those of level 1 are twice as wide, and so on up to level 13 with voxels of 512 metres. Even
wider ones would show no hills any more.

Each level is loaded as a box around the camera, on the [map](world.md#coordinates) that shows the
planet's grid flat. The boxes are nested: a ray looks through the box of level 0 first, then
through the rest of the box of level 1, and so on. The last one ends behind the horizon:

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

### How wide the boxes are

A level takes over where its voxels are narrower than 0,45 pixels at the image's centre.
The width of the boxes follows from this, so it changes with the window's height and the
field of view:

| Lines of the window | Sectors along a box's side, at 85° |
| --- | --- |
| up to 1.055 | 20 |
| 1.080 | 22 |
| 1.440 | 28 |
| 2.160 | 42 |
| from 3.062 | 60 |

These boxes have at least 20 sectors along each side, which keeps the next level away from you, and
at most 60. In windows of more than 3.170 lines, coarse voxels are slightly larger than 0,45 pixels.
Boxes do not shrink for a small change: the wider view while you sprint calls for 26 sectors
instead of 28, and the loaded 28 stay.

No box is loaded further than you can see. Such a box ends a tenth behind the horizon, and may have
as few as 12 sectors along a side.

Every box is 52 sectors high, or as high as it is wide if that is more. Only a few of the sectors
above each other hold ground, and those share most of the work, so the height costs little. In
return, you can rise and sink by 12 sectors before the box has to follow.

With 28 sectors, the levels are:

| Level | Voxel | Width of the box | Begins |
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
| 10 | 64 m | up to 459 km | 115 km away |
| 11 | 128 m | up to 918 km | 229 km away |
| 12 | 256 m | up to 1.835 km | 459 km away |
| 13 | 512 m | 3.670 km | 918 km away |

Coarse voxels are lit as the full-size voxels they stand
for, with the hills that they are too wide to show, which hides where one level ends.
[Light](light.md#voxels-smaller-than-a-pixel) explains how.

### Which levels are loaded

The horizon of the ground is the line of sight that grazes the lowest valley and still meets the
highest peak. A level is loaded only if the finer boxes end before this distance. From high up, the
finest levels are left out as well, since their boxes would not reach down to the ground:

| Height | Horizon | Levels |
| --- | --- | --- |
| 2 m | 168 km | 0 to 10 |
| 1 km | 235 km | 1 to 11 |
| 10 km | 468 km | 6 to 12 |
| 100 km | 1.229 km | 9 to 13 |
| 1.000 km | 3.464 km | 12 and 13 |
| 2.500 km | 5.009 km | None |

Beyond level 13 the planet is drawn as a [smooth ball](space.md#bodies-from-afar), which is what its
ground looks like from there: from 205 kilometres up it begins to show at the horizon, and from
2.300 kilometres up it is all there is. Below the highest peaks the ball never shows, not even while
levels are missing.

While boxes are small, more levels are needed. The last one then grows until it reaches the
horizon.

## What happens when you move

1. `Streamer::update` in [streaming.rs](../src/streaming.rs) compares the camera with each
   level's box. When the camera is more than one sector from the middle along the ground, or too far
   above or below it, the box has to move.
2. The missing sectors become jobs, one for each column of them. Background threads take
   the job with the finest level first, and of one level the nearest. Sectors changed by edits
   come before the others of their level. Jobs that only make a box larger come last of all.
3. A thread computes the heights of the column's 256×256 voxel columns once, then builds
   each sector the ground passes through.
4. It writes the finished sector straight into graphics memory.
5. When every sector of the new box is ready, the box replaces the old one.

What is visible therefore never has holes, and nothing appears piece by piece. If
the camera comes within a sector of a box's side before the next box is ready, that level
disappears and the next coarser one shows in its place.

A level always starts with a box of only 12 sectors, less than a fifth of the work of a
box of 28. The whole view up to the horizon is there early, and gets sharper as the boxes
grow:

```mermaid
flowchart LR
    A[Small boxes, level 0 to 12] --> B[Full boxes, level 0 to the last one needed] --> C[Only what comes into the boxes as you move]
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
its voxels round off. Light on voxels smaller than a pixel is computed from this plane. It takes 8
bytes: two for each of two numbers that give its direction, and four for its distance from the
middle of the leaf. The last 8 bits of the distance hold how
[rough](light.md#ground-rougher-than-its-voxels-show) the ground is instead, in steps of 1/512. That
moves the plane by at most 1/32.768 of its distance.

| Part | Bytes | Holds |
| --- | --- | --- |
| Node | 32 | Two masks, where its children are, and the slab |
| Leaf | 16 | 64 voxels of one bit each, and the plane |

A sector with ground in it takes about 60 kilobytes on average. Around the start, the full boxes
hold some 14.400 of them.

## How a sector is found

Each level has a table with 64×64×64 places. A sector's place is its position modulo 64, so its
entry stays where it is while the box moves, and only what comes in is written. A box has at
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
about an eighth of the blocks is empty. Blocks are given back only when you
[change over to another body](space.md#one-body-in-voxels-at-a-time).

Jord takes a new block only while its own use stays below 90 % of what the driver grants it, which
leaves room for other programs. If the processor can reach only a small part of the graphics
memory, the remaining blocks lie in main memory, where the graphics card reads them more slowly.

When graphics memory runs out, boxes become smaller, so far ground loses detail but
nothing goes missing. The game tries again after 5 seconds. The boxes then grow by two sectors
at a time until they have their full size or memory runs out again, and they keep the largest
size that fitted. Each time memory runs out, the wait before the next attempt doubles, up to
about 5 minutes. It is 5 seconds again once every box has its full size.

Boxes follow you as usual meanwhile. One that does not fit at its next place becomes smaller
there. If even 20 sectors do not fit, the box stays behind until the next attempt, or until you
leave it. It then starts over with 12 sectors, and follows you at that size until more fit.
