# Plans

This page lists what does not exist yet. Everything here can still change.

## World space

One continuous space holds [planets, moons, stars](space.md), and [galaxies](galaxies.md) at their
real distances. The rest builds on that.

**Travel** between bodies takes real effort, because all distances are real. You begin with
nothing that leaves the ground. Later in the game, you get engines that are faster than light, and
later still wormholes between far places. Until then, flying at any speed is free.

**Time** stands still now. Once it runs, planets turn and move, stars and galaxies grow older, space
expands, and light from further away arrives. So everything that is added to space follows one rule:
its state comes from its age by a formula. Nothing has to be simulated from the beginning, and any
moment can be looked up. The universe is then generated in four dimensions: what is at a place follows
from the place, the time, and the seed, and making it costs the same at any time. Time also passes
where nobody has been, at no cost.

Two things have no ready formula. Several bodies that pull at each other for long need orbits that are
chosen to stay stable. What players change is kept as events with a time, and everything after them
follows from these again.

**A start** needs a planet that you can live on. Now, any one of about the right size will do.

Undecided is how you find a planet among thousands of points of light, and the way back home.

### What space still lacks

Each of these is to be generated like everything else, in all of its states, and where real ones
are. Only what looks large is drawn in detail. The rest is a dot, or part of the glow. They come
roughly in this order:

| What | How it could look and work |
| --- | --- |
| Black holes in the middle of galaxies | Real masses and sizes, a black disc, bent light around it. Those with gas have a glowing disc and jets, and the brightest of these are quasars |
| Galaxies that collide | Tails, bridges, rings, and bent discs, by a formula for how each one pulls at the other's stars, and many new stars |
| Nebulae | Clouds with detail up close: pink ones around hot stars, blue ones that reflect light, dark ones, and shells around dying stars |
| Star clusters | Young ones in the arms, and old ones with up to a million stars all around a galaxy |
| Stars being born | Dense clouds, discs of gas around young stars, and jets |
| Stars as voxels | Surfaces, spots, and layers inside, for every type |
| Remains of stars | Neutron stars, pulsars, small black holes, exploding stars, and what these leave behind |
| Pairs of stars | Most stars have partners. Some take gas from each other |
| Smaller bodies | Lumpy moons and asteroids, belts, comets, rings, and brown dwarfs |
| Other planets | Air, oceans, and ground of their own materials |

Black holes and shapes that change quickly are the hardest to draw exactly in so little time for
each image. Where something cannot be done well, it stays out, and this page will say so.

## Physics

- Gravity, walking, jumping, and collision with voxels.

## Building

- Digging and placing voxels. The storage, loading, and light for edits exist, but no input
  uses them.
- A material for every single voxel. Groups of voxels may share storage where they are all the
  same, but never look the same because of it. A pixel that covers many voxels shows the average
  of their own colours.
- Caves and other shapes that a height for each column cannot describe.
- Edits that show at any distance. They now end at level 6, about 14 kilometres away.
- Edits on several planets. The game now forgets those on a planet that you leave.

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
- the borders between voxels of different sizes, where the light must not jump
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

The universe is the same on every computer. A server therefore needs to send only the edits and what
moves. A chunk with edits is at most 33 kilobytes: 64³
voxels of one bit each.

Undecided are:

- whether one server simulates the whole world, or players host their own
- how edits by two players in the same place are ordered
- how far away other players and their changes are sent
- how positions are checked, since a player moves on their own computer first
