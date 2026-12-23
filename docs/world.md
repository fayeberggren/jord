# World

## The planet

You are on a planet as large as Earth: solid, with a mean radius of 6.371 kilometres. All of its
ground consists of voxels, and straight on leads around it, 40.030 kilometres back to where you
started. Nothing about it is a stand-in: the ball that you see from space is the ground that you
stand on.

Voxels are cubes about 1/16 metre wide, each either solid or air. Their tops lie level
everywhere on the planet, so you never stand at an angle to them.

### The bulge

Earth is no perfect ball. It turns, which pulls its equator outwards, so its poles are 21 kilometres
closer to its centre than its equator is. The planet in the game has the same shape.

[shape.rs](../src/shape.rs) makes it by a stretch: everything about the planet is worked out for a
perfect ball, its *round space*, and real space is the same with each axis a little longer or
shorter. A stretch keeps straight lines straight, so light needs no other way through it, and it
keeps level ground level. *Up* is at right angles to that ground. The sides of voxels lean away from
it by up to 0,19°, half way between the equator and the poles. On the flattest planet, Saturn, it is
5,9°.

### Small bodies

A body with a radius of less than about 200 kilometres is too light to pull itself into a ball.
Asteroids and small moons are therefore longer one way than the others, and have broad lumps:

| Layer | Width | Height |
| --- | --- | --- |
| The stretched ball | All of the body | Up to a third of the radius up or down |
| Lumps, one layer for each doubling of the width | From 4 kilometres to about the body's radius | Up to an eighth of their width. On bodies with a radius of 60 km half of that, and even less on larger ones |

There, the grid remains that of a perfect ball, and the shape is a part of the
[terrain](#terrain): ground that slopes for kilometres. The ways up and down lead from and to the
body's centre.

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

At height 0, all voxels are 6,25 centimetres high. Further out they grow and further in they
shrink, by the same share in all directions, so they stay cubes: at 10 kilometres they are 0,16 %
larger. No voxels exist closer to the centre than a quarter of the radius, and you cannot go there.

[globe.rs](../src/globe.rs) holds the mathematics: series with 20 terms for the way from the
sphere to the grid and back, exact to far less than a voxel.

## Coordinates

| What | Stored as |
| --- | --- |
| Voxel | One of six faces, two whole numbers for its column on the face, and one for its height |
| Camera | Metres from the planet's centre along three axes, as 64-bit floating-point numbers. On the surface they are exact to a nanometre |
| What the graphics card gets | Only places relative to the camera |

The six faces only matter for storing the world. Loading and drawing see the grid around the camera
as a flat map that continues in all directions, however often you cross an edge or go around the
planet. `Map` in [globe.rs](../src/globe.rs) says which face lies where on it, and
[placement.rs](../src/placement.rs) which columns of it a part of the map shows.

Around a corner, the map has a quarter too much: four faces fit around a point in the plane, but
only three around a corner. The missing part always lies behind the corner as seen from you, where
no line of sight leads. When you pass a corner, the part moves on, and the ground there is
loaded anew before it comes into view.

## Terrain

A function computes the height of the ground at every column of voxels from the world's
seed. The same seed always gives the same world, bit for bit, on every processor.

`Terrain::heights` in [terrain.rs](../src/terrain.rs) adds up layers of gradient noise, which is
smooth random relief of one typical width:

| Layer | Width | Height |
| --- | --- | --- |
| Broad hills | 2.048 m and 1.024 m, mixed 70 to 30 | up to 288 m up or down |
| Ridges, only on higher ground | 512 m | up to 160 m |
| Detail | 128 m | up to 20 m up or down |

The noise fills space, and the ground takes its values where the planet's surface runs through it.
The hills therefore know nothing of faces, edges, or corners, and close up around the planet by
themselves.

The hills lie around a middle height of 64 metres. Ridges begin where the broad hills alone reach
-8 metres, and have their full height where they reach 222. Three more layers, 2.048 metres wide,
push the others aside by up to 256 metres along each axis, which bends the hills into less regular
shapes.

Each layer is computed only at fixed points, 128 along its width for full-size voxels, and
smooth curves lead from point to point. The ground strays from the exact layers by less than a
twentieth of a voxel and costs about a ninth of computing them for every column. Eight times
larger voxels use half as many points, which keeps the error as small next to them.

The ground lies between -297 and 585 metres. On [small bodies](#small-bodies), the lumps and the
shape come on top. All numbers are at the top of
[terrain.rs](../src/terrain.rs).

A voxel is solid when its centre is not above this surface. A coarse level asks for the height
in the middle of each of its columns, so it follows the same surface within half of its own
voxels. A layer with fewer than 4 voxels along a wave is left out there, as it would only turn into
random dots. Its mean height remains. From voxels of 1.024 metres on, all ground would lie 86
metres high, and the planet would be a [smooth ball](loading.md#which-levels-are-loaded).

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

`Terrain::new` takes any radius from 2 metres on. The game has [ten bodies](space.md#bodies), from
300 metres to the 6.371 kilometres of the planet above. Every planet with a radius of 10 kilometres
or more has hills as described. For smaller ones, all widths and heights are halved until the hills
fit a planet of at least that size. A planet with a radius of 2 kilometres has hills an eighth as
large, up to 73 metres high, and three levels fewer.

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
