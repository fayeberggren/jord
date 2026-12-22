# Levels and loading

## Levels

Far voxels are smaller than a pixel, so drawing every one of them would be slow and would
shimmer. Jord therefore keeps twelve copies of the world, called levels. Voxels of level 0
are full size. Those of level 1 are twice as wide, and so on up to level 11 with voxels of
128 metres.

Each level is loaded as a cube around the camera. The cubes are nested: a ray looks through
the cube of level 0 first, then through the rest of the cube of level 1, and so on. The
last one ends behind the horizon.

A level takes over where its voxels are narrower than 0,45 pixels at the image's centre.
The size of the cubes follows from this, so it changes with the window's height and the
field of view. At 1440 lines and 85° a cube is 28 sectors wide, and level 1 begins 224
metres away. Coarse voxels are lit as the full-size voxels they stand for, which hides
where one level ends. [Light](light.md) explains how.

A cube has 20 to 60 sectors along each edge. The upper limit is enough for windows of up to
about 3.170 lines at 85°. Taller ones show slightly larger coarse voxels.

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
