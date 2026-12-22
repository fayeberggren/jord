# Plans

This page lists what does not exist yet. Everything here can still change.

## World space

The goal is one continuous space with planets, moons, and galaxies at their real
distances. You could fly from the ground of one planet to that of another without
loading screens or stand-ins.

The [planet](world.md#the-planet) that exists now is the first part of it. The rest builds on that:

**Positions.** Each position in space is three 128-bit whole numbers in steps of 2⁻³²
metres, a quarter of a nanometre. That covers far more than the observable universe and is
equally precise everywhere. The camera counts from the centre of the body that it is closest to, and
changes to the next one on the way between them. The graphics card still receives only positions near
the camera.

**Planets, moons, and asteroids** are solid balls of voxels like the first planet, down to rocks of a
few metres. Hills are lower and narrower on small ones. Bodies keep so far apart that only the closest
one is ever near enough to show its voxels. All others are drawn as
[smooth balls](loading.md#which-levels-are-loaded), which is exactly what their voxels look like
from there, and as points of light from still further away.

**Stars and galaxies** follow from the seed, as terrain does. Bright ones are looked up in a large
region and faint ones only near the camera, so their number stays bounded. Every star that you see is
a place that you can fly to. The glow of a galaxy is computed from the same density as its stars.

Undecided are:

- how bright galaxies are. At their true brightness, the eye sees little more than their cores.
- how you find a planet among thousands of points of light

## Physics

- Gravity, walking, jumping, and collision with voxels.
- Speeds that grow with the distance to the ground, so that you can cross the space between planets and
  between stars, and slow down by themselves before you arrive.
- Free flight in space, where no direction is up, and a gentle turn upright on the way down to a
  planet.

## Building

- Digging and placing voxels. The storage, loading, and light for edits exist, but no input
  uses them.
- A material for every single voxel. Groups of voxels may share storage where they are all the
  same, but never look the same because of it. A pixel that covers many voxels shows the average
  of their own colours.
- Caves and other shapes that a height for each column cannot describe.
- Edits that show at any distance. They now end at level 6, about 14 kilometres away.
- Edits on several planets.

## Rendering

- Shadows from the direct light.
- Light from more than one source, and light that bounces between voxels.

The [steps of a frame](rendering.md#the-steps-of-a-frame) are separate so that these can be
added without changing how voxels are found.

### Light that bounces

Every voxel face keeps its one brightness, worked out once and kept until something around it
changes. A frame then only looks it up. There is no noise and nothing to smooth over time.
Two ways have been tried in programs that run on the processor alone. Their error is the root
mean square of the difference to a slow and exact reference, in steps of brightness from 0 to 255.
Both took the shadows of the direct light from that reference. A closed room behind a wall one
voxel thick stays completely black in both.

| | Probes near surfaces | Light carried through cells |
| --- | --- | --- |
| How | Each face looks 3 voxels far in 192 directions, and leaves what is further away to probes 2, 4, and 8 voxels apart. | A coarse grid passes light on in 64 directions. Each face looks 8 voxels far and takes the rest from the grid. |
| Error outdoors | 0,6 to 0,8 | 0,9 to 1,0 |
| Error in a room | 2,0 | 1,7 |
| Error in a tunnel with a lamp | 3,6 | 4,5 |
| Cost | O(faces · levels of probes) | O(cells · directions · bounces) |
| Memory (estimated) | 34 megabytes for 256³ voxels | 12 megabytes for 512³ voxels |

Not solved, or not tried:

- light through small openings far away, which gets blotches or comes out too dark
- many lamps, as each one has to be checked from every face it reaches
- the borders between the boxes of voxels, where the light must not jump
- the time that either way takes on a graphics card

## Ideas that passed a first test

Small programs outside the game have tried these. None is decided.

| Idea | What it gives | Limit |
| --- | --- | --- |
| Generate only the caves that could be seen: a search runs outwards from the camera through the air, in 96 narrow cones | Ground full of caves takes 53 to 373 megabytes at level 0, where storing all of them takes 1.500 to 2.200 | Works for levels 0 to 2, which reach 900 metres. Further away, narrow tunnels fill the ground like a sponge and take 1.100 megabytes or more for a single level. |
| Keep still water as flat pieces: connected air in one layer of a chunk fills together, so it needs one number | Lakes and flooded caves that hold exactly their water, with 1 piece for 1.159 to 3.570 voxels | Tells where water comes to rest, not how it moves |
| Tell a player far away about an edit only when a voxel changes at the level that the player sees | With 82.208 people building, 50.000 changes a second instead of 82 million | Does not help where everyone stands in one place |
| Refine ground from coarse to fine instead of computing a height for each column | Overhangs and rough rock for 2,7 to 5,5 million instructions a sector. Building a sector takes about 2 million now. | Three to four times as much with caves |

## Networking

Terrain is the same on every computer that knows the seed. A server therefore needs to send
only the seed, the edits, and what moves. A chunk with edits is at most 33 kilobytes: 64³
voxels of one bit each.

Undecided are:

- whether one server simulates the whole world, or players host their own
- how edits by two players in the same place are ordered
- how far away other players and their changes are sent
- how positions are checked, since a player moves on their own computer first
