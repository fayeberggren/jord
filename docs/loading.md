# Levels and loading

## Levels

Far voxels are smaller than a pixel, so drawing every one of them would be slow and would
shimmer. Jord therefore has 14 copies of the world, called levels. Voxels of level 0 are full
size. Those of level 1 are twice as wide, and so on up to level 13 with voxels of 512 metres. Even
wider ones would show no hills any more.

Every place on the ground shows one level: the coarsest one whose voxels look small enough in the
image. That depends on how far away the place is, on the window's size, on the field of view, and on
where you look. There is no distance at which "the real voxels" end, only voxels that get larger
where nobody can tell.

Each of the six faces of the planet's [grid](world.md#the-grid) is a tree of squares. A square is a
*column*: 256×256 voxels of its level, and everything above and below them. It has four squares of
the next finer level below it. Jord starts with whole faces and divides every square whose voxels
would look too large:

```text
one face, seen from above, with you at the x

┌───────────────┬───────────────┐
│               │               │
│               │               │
│               │               │
├───────┬───────┼───────────────┤
│       │       │               │
├───┬───┼───────┤               │
│ x │   │       │               │
├───┼───┼───┬───┤               │
└───┴───┴───┴───┴───────────────┘
```

### How large voxels may look

A square is divided if any of this holds:

| Which squares | Its voxels would look |
| --- | --- |
| All around you, also behind you | wider than 0,45 pixels, seen from the front without zoom |
| In view | wider than 0,45 pixels, seen from the front with the zoom that you use now |
| In view | wider than 0,8 pixels in the image. Things look larger towards its sides, so this decides in wide images |
| Closer than 5,5 sectors of their level | any size, because the [light](light.md#light-from-all-around) needs voxels of every size around you |

The game works this out for the closest point of a square's ground, and counts its height too: from
100 kilometres up, no fine square is close. Once a square's own ground has been generated, it goes
by where that is, and before by where the ground can be.

The first row holds in all directions, so nothing has to load when you turn around. Zooming in only
divides the squares that you then see. A larger window has smaller pixels, and squares are divided
further away from you:

| Lines of the window | Full-size voxels up to |
| --- | --- |
| up to 1.160 | 88 m |
| 1.440 | 109 m |
| 2.160 | 164 m |
| from 3.160 | 240 m, and further only in view |

That is at the usual 85° across the image's height.

Squares stay divided until their voxels would be a fifth smaller than they have to be, and for a
second longer in case you turn back. A camera that shakes therefore loads nothing.

A square behind the horizon is not divided at all. The horizon is the line of sight that grazes the
lowest valley and still meets the highest peak, and a tenth more, so that the ground is there when
you rise.

Coarse voxels are lit as the full-size voxels they stand for, with the hills that they are too wide
to show. [Light](light.md#voxels-smaller-than-a-pixel) explains how.

### Which levels are loaded

The higher you are, the further away everything is, and the coarser its levels can be. For a window
with 1.440 lines and the usual 85°:

| Your height | Horizon | Levels shown | Columns shown | Columns loaded | Memory |
| --- | --- | --- | --- | --- | --- |
| 2 m | 168 km | 0 to 13 | 6.234 | 8.304 | 867 MB |
| 1 km | 235 km | 2 to 13 | 4.748 | 6.496 | 689 MB |
| 10 km | 468 km | 6 to 13 | 3.114 | 4.128 | 446 MB |
| 100 km | 1.229 km | 9 to 13 | 2.050 | 2.632 | 305 MB |
| 1.000 km | 3.464 km | 13 | 400 | 400 | 43 MB |
| 2.500 km | 5.009 km | none | 0 | 0 | 0 |

These columns lie all around you. About a third of them is in view at once. The ones that are loaded
but not shown hold coarser voxels of the ground close to you, where finer ones are shown. The
[openness cubes](light.md#light-from-all-around) count them.

Beyond level 13 the planet is drawn as a [smooth ball](space.md#bodies-from-afar), which is what its
ground looks like from there. Below the highest peaks the ball never shows, not even while levels
are missing.

## What happens when you move

`Streamer::update` in [streaming.rs](../src/streaming.rs) runs once for each frame. If you have moved
or anything new is there, it goes through the squares again, at most every 8 milliseconds:

1. `Cut::choose` in [cut.rs](../src/cut.rs) starts at the six faces and divides squares as described
   above. That takes about 0,3 milliseconds.
2. A square without voxels in memory becomes a job. The job that matters most comes first: the one
   whose place shows voxels that look the most too large. What is in view counts four times as much.
   All jobs that no thread has begun are chosen anew each time, so nothing old is left waiting.
3. A background thread computes the heights of the column's 256×256 voxel columns once, then builds
   each sector the ground passes through.
4. It writes the finished column straight into graphics memory.
5. The square is shown from the next choice on, as soon as the three beside it are there as well.
   Until then, the coarser square that they are part of stays.

Every place therefore always shows exactly one level: no two squares lie above each other, and there
is no hole, also while you fly without a stop. If the threads cannot keep up, the ground ahead has
less detail for a moment, but no edge runs around you where it ends.

At the start the coarsest squares come first, so the view reaches the horizon early. Then it gets
sharper everywhere at once.

A level whose sectors you pass faster than 32 in a second gets no new ones until you slow down. You
would have left them before you could see them, and they would take the threads away from the
coarser levels that you do see.

Generation uses a quarter of the processor's threads, at least one and at most eight, with
lowered priority. [Terrain](world.md#terrain) says how the heights are computed.

## What happens after an edit

The columns that hold the changed voxel are built again, one for each level from 0 to 6. The old
ones stay visible until the new ones are ready. A column has only one such job at a time, and
further edits to it wait for that job. A voxel that changes all the time therefore never keeps
more than one thread busy for each level.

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
middle of the leaf. On [rough](light.md#ground-rougher-than-its-voxels-show) levels the same 8 bytes
hold a direction and a distance of fewer bits, how rough the ground is, and how the slopes of the
leaf's four quarters differ. `Plane` in [surface.rs](../src/surface.rs) lists the bits.

| Part | Bytes | Holds |
| --- | --- | --- |
| Node | 32 | Two masks, where its children are, and the slab |
| Leaf | 16 | 64 voxels of one bit each, and the plane |

A sector with ground in it takes about 60 kilobytes on average.

## How a column is stored

A column holds the trees of all its sectors that have a surface, one behind the other. Before them
stand a list that says which height each tree belongs to, and one *pose* for each chunk with a
surface. Each height in the first list also stands for all above it up to the next one, so air and
solid ground take no memory, however high they are.

The planet's grid is bent, but in a single chunk that can hardly be seen. A pose says where the chunk
is in space and how its rows of voxels lie there, as if they were straight. The graphics card can
therefore put the chunk where it belongs with 9 multiplications, and needs no
[map](world.md#coordinates) of the planet to follow a ray through it. A piece may stray from the bent
grid by at most 1/500 of a voxel on level 0, and a tenth of a voxel on coarser levels, where voxels
are smaller than a pixel.

Where the grid bends more than that, the pose also says how, and rays
[follow the bend](rendering.md#rays-through-pieces). Where even that is not exact enough, the chunk is cut
into smaller pieces with a pose of their own, down to 4 voxels wide.

| Part | Bytes |
| --- | --- |
| Pose | 120 |
| Bend | 40 |

A whole column takes about 105 kilobytes on average, nearly all of it trees.

## How a column is found

For each frame, the game writes a list of the columns in view and sorts it by how close they are. The
graphics card goes through [this list](rendering.md#the-steps-of-a-frame). A second list holds all
loaded columns, for the few questions about what is beside a chunk and for the openness cubes. It is
a hash table with at least two places for each column, so a look at one or two of them is enough.

## Memory

Columns live in blocks of 67 megabytes that the graphics card reads and the processor
writes. [storage.rs](../src/storage.rs) hands out places in them, each just as large as its
column. A column is freed only once no frame still reads it. Free places next to each other become
one, and a new column goes into the smallest that is large enough. Blocks are given back only when you
[change over to another body](space.md#one-body-in-voxels-at-a-time).

Jord takes a new block only while its own use stays below 90 % of what the driver grants it, which
leaves room for other programs. If the processor can reach only a small part of the graphics
memory, the remaining blocks lie in main memory, where the graphics card reads them more slowly.

When graphics memory runs out, squares may look a tenth larger everywhere, then another tenth, until
the rest fits. The ground loses detail but nothing goes missing. The game tries again after 5 seconds,
and takes the same steps back until squares have their full detail or memory runs out again. Each time
memory runs out, the wait before the next attempt doubles, up to about 5 minutes. It is 5 seconds again
once everything has its full detail.
