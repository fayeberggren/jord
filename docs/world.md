# World

## The planet

A game starts on [a planet](space.md#where-a-game-starts) with a radius between 3.300 and 8.000
kilometres. It is a solid ball, and all of its ground consists of voxels. Straight on leads around
it and back to where you started, which is 40.030 kilometres on a planet of Earth's size. The
numbers on this page hold for such a one. Nothing about it is a stand-in: the ball that you see from
space is the ground that you stand on.

Voxels are cubes about 1/16 metre wide, each either solid or air. Their tops lie level
everywhere on the planet, and gravity's direction, straight to the centre, runs along their
sides. You therefore never stand at an angle to them.

## The grid

Squares cannot cover a ball evenly. Jord's grid comes from a cube whose faces are divided into
squares and blown up into a sphere. It does so *conformally*: a small square of the cube remains
a square on the ball, only its size differs from place to place. Where two faces meet, the rows of
voxels run on straight across the edge, so nothing there shows that a face ends.

The only odd places are the eight corners of the cube, where three faces meet instead of four. On a
planet like Earth, neighbouring ones are 7.800 kilometres apart. Squares would shrink to nothing
towards a corner. Within 476 kilometres of it, in its *cap*, the grid is therefore spaced more
evenly, and voxels become up to a third longer one way than the other. All caps together take up 1 %
of the planet.

| Voxels, by the shorter side of their top | Share of the planet's ground |
| --- | --- |
| under 2,5 cm | None |
| under 4,1 cm | 1 % |
| under 5 cm | 5 % |
| under 6,25 cm | 50 % |
| under 6,7 cm | 90 % |
| over 6,8 cm | None |

At height 0, all voxels are 6,25 centimetres high. Further out they grow and further in they shrink,
by the same share in all directions, so they stay cubes: at 10 kilometres they are 0,16 % larger. No
voxels exist closer to the centre than a quarter of the radius, and you see nothing there.

[globe.rs](../src/globe.rs) holds the mathematics: series with 20 terms for the way from the
sphere to the grid and back, exact to far less than a voxel.

## Coordinates

| What | Stored as |
| --- | --- |
| Voxel | One of six faces, two whole numbers for its column on the face, and one for its height |
| Camera | Metres from the planet's centre along three axes, as 64-bit floating-point numbers. On the surface they are exact to a nanometre |
| What the graphics card gets | Only places relative to the camera |

The ground is generated, stored, and drawn for each face on its own. What lies beside something, across
the edge of a face, comes from the *map*: the grid around the camera or around a face, rolled out flat, which
continues in all directions. `Map` in [globe.rs](../src/globe.rs) says which face lies where on it, and
[placement.rs](../src/placement.rs) which columns of it a part of the map shows. The generator uses it for
the edges of faces, and the [openness cubes](light.md#light-from-all-around) for what is around you.

Around a corner, the map has a quarter too much: four faces fit around a point in the plane, but
only three around a corner. The missing part always lies behind the corner as seen from you. Rays do not
need the map: they go through each piece of ground [where it really is](rendering.md#following-a-ray).

## Terrain

A function computes the height of the ground at every column of voxels from the planet's seed, a
number that follows from where its star is. The same seed always gives the same planet, bit for bit,
on every processor.

`Terrain::heights` in [terrain.rs](../src/terrain.rs) adds up layers of gradient noise, which is
smooth random relief of one typical width:

| Layer | Width | Height |
| --- | --- | --- |
| Broad hills | 2.048 m and 1.024 m, mixed 70 to 30 | up to 288 m up or down |
| Ridges, only on higher ground | 512 m | up to 160 m |
| Detail | 128 m | up to 20 m up or down |

The noise fills space, and the ground takes its values where the planet's surface runs through it.
The hills therefore know nothing of faces, edges, or corners, and close up around the planet by
themselves. The grid of random numbers that a layer is made from lies elsewhere for each layer, so
their hills never line up.

The hills lie around a middle height of 64 metres. Ridges begin where the broad hills alone reach
-8 metres, and have their full height where they reach 222. Three more layers, 2.048 metres wide,
push the others aside by up to 256 metres along each axis, which bends the hills into less regular
shapes.

Each layer is computed only at fixed points, 128 along its width for full-size voxels, and
smooth curves lead from point to point. The ground strays from the exact layers by less than a
twentieth of a voxel and costs about a ninth of computing them for every column. Eight times
larger voxels use half as many points, which keeps the error as small next to them.

The ground lies between -297 and 585 metres. All numbers are at the top of
[terrain.rs](../src/terrain.rs).

A voxel is solid when its centre is not above this surface. A coarse level asks for the height
in the middle of each of its columns, so it follows the same surface within half of its own
voxels. A layer with fewer than 4 voxels along a wave is left out there, as it would only turn into
random dots. Its mean height remains. From voxels of 1.024 metres on, all ground would lie 86
metres high, and the planet would be a [smooth ball](loading.md#which-levels-are-loaded).

Levels that leave out hills, from 6 on, have heights at the corners of their columns instead, and keep
waves down to 2 voxels. Each column is as high as the mean of its four corners.

What a level leaves out still changes the [light](light.md#ground-rougher-than-its-voxels-show).
`Terrain::roughness` says how far the slopes of that are spread, in metres for each metre. It comes
from a table with a row for each level and a column for every 64 metres of height, as only high
ground has steep ridges. The numbers are measured on the terrain. When its layers change, they have
to be measured again, and a test fails until then.

There are no caves, water, or plants, and all ground is of one [material](light.md#material).

The heights of a grid of columns cost O(columns). The code for them exists three times in the
game, for processors with vectors of 128, 256, and 512 bits, and Jord picks the widest that yours
has. All three give the same bits.

### Planets of other sizes

`Terrain::new` takes any radius from 2 metres on. [Space](space.md#stars-and-their-planets) has
bodies from 1 kilometre to 72.000. Every planet with a radius of 10 kilometres or more has hills as
described. For smaller ones, all widths and heights are halved until the hills fit a planet of at
least that size. A planet with a radius of 2 kilometres has hills an eighth as large, up to 73
metres high, and three levels fewer.

## Edits

`World` in [world.rs](../src/world.rs) keeps the seed and every 64³ chunk with a voxel that
differs from the generated one, named by its face and its place there. An edited chunk holds each
of its voxels twice, in one bit each: as it is now, and whether it differs from the generated one.
With its coarse copies that takes about 76 kilobytes of main memory. When no voxel of a chunk
differs any more, the chunk is forgotten.

Changing a voxel rebuilds the sectors that hold it on levels 0 to 6. Each level follows from the
next finer one: a voxel is solid if at least four of the eight finer voxels in it are. A small
edit therefore disappears where levels get coarse, and no edit appears beyond level 6, which
ends about 14 kilometres away. [After an edit](loading.md#what-happens-after-an-edit) says how the
sectors follow.

An edit costs O(log edited chunks + 64²). Edits work at any height, also far above the ground.
Around you, [levels](loading.md#which-levels-are-loaded) are loaded as if the peaks reached as high
as the highest voxel ever placed.

The game has no input for digging or building. The storage, loading, and light for it are in
place, and the benchmark uses them to [dig a cave](building.md#run-the-benchmark). Edits are not
saved.
