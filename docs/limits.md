# Limits

This page lists how far the present game goes. [Plans](plans.md) describes what may follow.

## What the game does not have

| Subject | Now |
| --- | --- |
| Moving | You fly. There is no gravity, and nothing stops you |
| Changing the world | No key digs or builds, although [edits](world.md#edits) work inside the game |
| Ground | One material, and no caves, water, or plants |
| Light | One star that stands still, no shadows, and a black sky |
| Space | Everything stands still. Giant planets are solid, and all bodies are white. Galaxies do not collide, and have no black holes, nebulae, or star clusters |
| Finding your way | No map, no display of your speed, and nothing that leads you back to a star you have left |
| Saving | Nothing is written to disk. Each game starts [somewhere else](space.md#where-a-game-starts) |
| Other players | None |
| Sound, menus, settings, text on the screen | None |
| Choice of keys and of where to start | Only in the source: [app.rs](../src/app.rs) and [start.rs](../src/start.rs) |
| Systems | Only Linux with a Wayland compositor |

## How far things reach

The distances hold for a window of 1.440 lines at the usual field of view of 85°.

| What | Limit | Reason |
| --- | --- | --- |
| Voxels | From a quarter of the planet's radius on | They get ever smaller further down |
| Out | None | The universe [closes on itself](galaxies.md#how-far-you-can-see) after 8,4 trillion light-years |
| What you see of the universe | 46 billion light-years | Light from further away has not arrived yet |
| Generated ground | From -297 m to 585 m | The [layers](world.md#terrain) of the terrain |
| Full-size voxels | 109 m from the camera, and further where the image needs it | Beyond that, voxels twice as wide are [smaller than half a pixel](loading.md#how-large-voxels-may-look) |
| Edits | About 14 km from the camera | Only levels 0 to 6 hold them |
| Stars as dots | About 150.000 at once, or magnitude 15 | More would cost more and look like noise |
| Galaxies as dots | Magnitude 14 | More would cost more, and fainter ones are hardly visible |
| Voxels of gas | 65.536 bricks at once | [Memory and time](galaxies.md#voxels-of-gas). Where there is more to see, voxels are larger |
| Smallest planet | A radius of 2 m | The generator |
| Sharpness behind you | Up to 3.160 lines at 85° | Squares reach at most 15 sectors far in directions that you do not look. In view, there is no limit but memory |

## What is there only as a sum

A galaxy has up to a trillion stars. The brightest ones around you are single stars that you can fly
to. The light of all others is added up for each stretch of space, from the number of stars there
and from how bright stars of each age are. They turn into single stars when you come closer.

## Where voxels are not cubes

Around eight places on the planet, the corners of its [grid](world.md#the-grid), voxels are up to a
third longer one way than the other, and at the corners themselves 2,6 centimetres wide at 6,25
centimetres of height. Rays also need [more instructions](performance.md#work-for-each-ray) there: from
the ground right at a corner about twice as many as elsewhere, and from inside solid ground nearly five times.

## Where edits look worse than generated ground

- An edited leaf has no [plane](loading.md#how-a-sector-is-stored). Each pixel shows the light of
  a single voxel of it, so it can flicker where voxels are smaller than a pixel.
- An edited chunk has no slabs. Rays take more steps there.
