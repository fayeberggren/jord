# Plans

This page lists what does not exist yet. Everything here can still change.

## World space

The goal is one continuous space with planets, moons, and galaxies at their real
distances. You could fly from the ground of one planet to that of another without
loading screens or stand-ins.

**Positions.** Each position in space is three 128-bit whole numbers in steps of 2⁻³²
metres, a quarter of a nanometre. That covers far more than the observable universe and is
equally precise everywhere. The graphics card still receives only positions near the camera.

**Planets, moons, and asteroids** are to be real, solid spheres of every size, from small
rocks to planets as large as Earth:

- Walking straight on brings you back to where you started.
- You always stand flat on the voxels and never at an angle to them.
- Nothing jumps, flips, or changes its grid while you move.
- No place has bent, squashed, or missing voxels.
- The ball you see from space consists of the same voxels as the ground.

How is undecided. No grid of squares covers a sphere without irregular points, so either
those points have to go unnoticed, or the voxels have to work differently.

**Stars and galaxies** follow from the seed, as terrain does. Bright ones are stored for a
large region and faint ones only near the camera, so their number stays bounded. The glow of
a galaxy is computed from the same density as its stars.

## Physics

- Gravity, walking, jumping, and collision with voxels.
- Speeds that suit the distances between planets.

## Building

- Digging and placing voxels. The storage, loading, and light for edits exist, but no input
  uses them.
- A material for every single voxel. Groups of voxels may share storage where they are all the
  same, but never look the same because of it. A pixel that covers many voxels shows the average
  of their own colours.
- Caves and other shapes that a height for each column cannot describe.
- Edits that show at any distance. They now end at level 6, about 14 kilometres away.

## Rendering

- Shadows from the direct light.
- Light from more than one source, and light that bounces between voxels.

The [steps of a frame](rendering.md#the-steps-of-a-frame) are separate so that these can be
added without changing how voxels are found.

## Networking

Terrain is the same on every computer that knows the seed. A server therefore needs to send
only the seed, the edits, and what moves. A chunk with edits is at most 32 kilobytes: 64³
voxels of one bit each.

Undecided are:

- whether one server simulates the whole world, or players host their own
- how edits by two players in the same place are ordered
- how far away other players and their changes are sent
- how positions are checked, since a player moves on their own computer first
