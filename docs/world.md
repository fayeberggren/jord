# World

## Voxels and coordinates

The world is a grid of cubes, each 1/16 metre wide and either solid or air. A voxel's
position is three signed 64-bit whole numbers: x, y, and z, with y upwards. The grid
reaches 5,8·10¹⁷ metres in every direction, about 61 light-years.

The camera's position is stored in metres as 64-bit floating-point numbers. These are exact to
a millimetre up to 8,8·10¹² metres from the origin, about 59 times as far as the Sun is from
Earth. Further out you move in ever larger jumps, which from 5,6·10¹⁴ metres on are wider than
a voxel. The graphics card receives only positions relative to the camera, so the image loses
nothing more.

## The planet's curve

The grid itself is flat and has no edge. It is bent when it is drawn: a view ray, which is
straight in space, becomes a curve through the flat grid. The curve is that of a planet with
Earth's mean radius, 6.371 kilometres, so land sinks behind the horizon as it does on Earth.

From standing height the curve hardly shows. In an image of 2560×1440 pixels with an 85° field
of view, the middle of a bare horizon stands above its ends by:

| Height of the camera | Pixels |
| --- | --- |
| 1,7 m | 0,5 |
| 600 m | 10 |
| 3 km | 22 |
| 12 km | 44 |
| 55 km | 94 |

Hills on the horizon hide a little of it.

The planet has no other side: you can go straight on forever without coming back.
[Plans](plans.md) describes real round planets.

## Terrain

A function computes the height of the ground at every column of voxels from the world's
seed. The same seed always gives the same world, bit for bit, on every processor.

`Terrain::heights` in [terrain.rs](../src/terrain.rs) adds up four layers of gradient noise,
which is smooth random relief of one typical width:

| Layer | Width | Height |
| --- | --- | --- |
| Broad hills | 2.048 m and 1.024 m, mixed 70 to 30 | up to 288 m up or down |
| Ridges, only on higher ground | 512 m | up to 160 m |
| Detail | 128 m | up to 20 m up or down |

The hills lie around a middle height of 64 metres. Ridges begin where the broad hills alone reach
-8 metres, and have their full height where they reach 222. Two more layers, 2.048 metres wide,
push the others sideways by up to 256 metres, which bends the hills into less regular shapes.

Each layer is computed only at fixed points, 128 along its width for full-size voxels, and
smooth curves lead from point to point. The ground strays from the exact layers by less than a
twentieth of a voxel and costs about a ninth of computing them for every column. Eight times
larger voxels use half as many points, which keeps the error as small next to them.

The ground lies between -244 and 532 metres. All numbers are at the top of
[terrain.rs](../src/terrain.rs).

A voxel is solid when its centre is not above this surface. A coarse level asks for the height
in the middle of each of its columns, so it follows the same surface within half of its own
voxels. There are no caves, water, or plants, and all ground is of one
[material](light.md#material).

The heights of a grid of columns cost O(columns). The code for them exists three times in the
game, for processors with vectors of 128, 256, and 512 bits, and Jord picks the widest that yours
has. All three give the same bits.

## Edits

`World` in [world.rs](../src/world.rs) keeps the seed and every 64³ chunk with a voxel that
differs from the generated one. An edited chunk holds each of its voxels twice, in one bit each:
as it is now, and whether it differs from the generated one. With its coarse copies that takes
about 76 kilobytes of main memory. When no voxel of a chunk differs any more, the chunk is
forgotten.

Changing a voxel rebuilds the sectors that hold it on levels 0 to 6. Each level follows from the
next finer one: a voxel is solid if at least four of the eight finer voxels in it are. A small
edit therefore disappears where levels get coarse, and no edit appears beyond level 6, which
ends about 14 kilometres away. [After an edit](loading.md#what-happens-after-an-edit) says how the
sectors follow.

An edit costs O(log edited chunks + 64²). Edits work at any height that the grid reaches, also far
above the ground.

The game has no input for digging or building. The storage, loading, and light for it are in
place, and the benchmark uses them to [dig a cave](building.md#run-the-benchmark). Edits are not
saved.
