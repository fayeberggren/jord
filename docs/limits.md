# Limits

This page lists how far the present game goes. [Plans](plans.md) describes what may follow.

## What the game does not have

| Subject | Now |
| --- | --- |
| Moving | You fly. There is no gravity, and only the core of a planet and the stars stop you |
| Changing the world | No key digs or builds, although [edits](world.md#edits) work inside the game |
| Ground | One material, and no caves, water, or plants |
| Light | One star that stands still, no shadows, and a black sky |
| Space | One galaxy, in which everything stands still. Giant planets are solid. Its stars are dots, without a glow of all that are too faint to be seen |
| Finding your way | No map, and nothing that leads you back to a star you have left |
| Saving | Nothing is written to disk. Each start shows the same world from the same place |
| Other players | None |
| Sound, menus, settings, text on the screen | None |
| Choice of keys and seed | Only in the source: [app.rs](../src/app.rs) and [terrain.rs](../src/terrain.rs) |
| Systems | Only Linux with a Wayland compositor |

## How far things reach

The distances hold for a window of 1.440 lines, where [boxes](loading.md#levels) are 28 sectors
wide.

| What | Limit | Reason |
| --- | --- | --- |
| Down | A quarter of the planet's radius from its centre | Voxels get ever smaller further down |
| Out | 10²⁷ m from the sun | There is nothing further out |
| Generated ground | From -297 m to 585 m | The [layers](world.md#terrain) of the terrain |
| Full-size voxels | 224 m from the camera | The box of level 0 |
| Edits | 14 km from the camera | Only levels 0 to 6 hold them |
| Stars | 40.000 at once, or magnitude 7,5 | More would cost more and look like noise |
| Smallest planet | A radius of 2 m | The generator |
| Sharpness of far levels | Up to 3.170 lines at 85° | Boxes of at most 60 sectors |

## Where voxels are not cubes

Around eight places on the planet, the corners of its [grid](world.md#the-grid), voxels are up to a
third longer one way than the other, and at the corners themselves 2,6 centimetres wide at 6,25
centimetres of height. Frames take longer there as well: from the ground right at a corner about
twice as long as elsewhere, and from inside solid ground more than three times.

## Where edits look worse than generated ground

- An edited leaf has no [plane](loading.md#how-a-sector-is-stored). Each pixel shows the light of
  a single voxel of it, so it can flicker where voxels are smaller than a pixel.
- An edited chunk has no slabs, and neither has the sector around it. Rays take more steps there.
