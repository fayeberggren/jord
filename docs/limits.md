# Limits

This page lists how far the present game goes. [Plans](plans.md) describes what may follow.

## What the game does not have

| Subject | Now |
| --- | --- |
| Moving | You fly. There is no gravity, and nothing stops you |
| Changing the world | No key digs or builds, although [edits](world.md#edits) work inside the game |
| Ground | One material, and no caves, water, or plants |
| Light | One direction that never changes, no shadows, and a black sky |
| Saving | Nothing is written to disk. Each start shows the same world from the same place |
| Other players | None |
| Sound, menus, settings, text on the screen | None |
| Choice of keys and seed | Only in the source: [app.rs](../src/app.rs) and [terrain.rs](../src/terrain.rs) |
| Systems | Only Linux with a Wayland compositor |

## How far things reach

The distances hold for a window of 1.440 lines, where [cubes](loading.md#levels) are 28 sectors
wide.

| What | Limit | Reason |
| --- | --- | --- |
| Voxels of the world | 5,8·10¹⁷ m from the origin | Signed 64-bit coordinates |
| Smooth movement | About 10¹³ m from the origin | [Precision of the camera's position](world.md#voxels-and-coordinates) |
| Generated ground | From -244 m to 532 m | The [layers](world.md#terrain) of the terrain |
| Full-size voxels | 224 m from the camera | The cube of level 0 |
| Edits | 14 km from the camera | Only levels 0 to 6 hold them |
| View up to the horizon | Up to a height of 57 km | The last level's cube has at most 60 sectors. From higher up, the ground ends before the horizon |
| Planet | No other side | [The grid is flat](world.md#the-planets-curve), so straight on never leads back |
| Sharpness of far levels | Up to 3.170 lines at 85° | Cubes of at most 60 sectors |

## Where edits look worse than generated ground

- An edited leaf has no [plane](loading.md#how-a-sector-is-stored). Each pixel shows the light of
  a single voxel of it, so it can flicker where voxels are smaller than a pixel.
- An edited chunk has no slabs, and neither has the sector around it. Rays take more steps there.
