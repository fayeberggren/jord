# To do

What is being done, what comes next, and what is known to be wrong. [Plans](docs/plans.md) describes
the game that this leads to.

## Now: gas drawn from its voxels alone

- [ ] Draw every voxel of gas for every pixel. Large ones are now drawn once for 4×4 pixels, with the
      pixels between filled in, which shows as faint lines and breaks rule 2.
  - [x] Find the cause of the lines
  - [ ] Go through all cubes for each pixel, in at most 1,2 ms (first tries: 13, then 4,5 ms)
  - [ ] Go exactly from voxel to voxel, instead of taking 2 to 4 samples for each cube
  - [ ] Dim each star by the dust on its own way. That also comes from the 4×4 squares now
  - [ ] Research: exact algorithms, what the graphics card does best, new ideas
- [ ] No visible borders between cubes of different sizes (works, not finished: blending, smoother
      layers, and more detail where cubes look large)
- [ ] Compare with an image that is exact, and not with one that has the same squares

## Next

1. [ ] No repeating patterns
   - [ ] Swirls repeat every 1.700 parsecs, and wisps every 1.600
   - [ ] The middle of every galaxy has the same clouds
   - [ ] One seed is used for two things
   - [ ] The layers of the terrain line up every 2.048 metres
   - [ ] All planets have hills of the same size
2. [ ] Gas formed by what happened to it: every cloud, bubble, and shell from events with an age. It
       replaces the flat maps and noise, and so also:
   - [ ] no loading of galaxies, which now appear late and coarse at high speed
   - [ ] nothing left that can repeat
3. [ ] Levels of the ground that follow the screen: resolution, direction, field of view, and zoom,
       instead of 14 nested boxes
4. [ ] As light as possible: go through every part of the game for better algorithms, then make each
       one faster, without any change to be seen

## Paused

- [ ] Black holes in the middle of galaxies
- [ ] Galaxies that collide or form
- [ ] Nebulae, star clusters, and everything else in [space that is missing](docs/plans.md#what-space-still-lacks)
- [ ] Stars made of voxels
- [ ] Lumpy moons and asteroids

## Rules not kept yet

| Rule | Where |
| --- | --- |
| Only real data | Large voxels of gas, and dust in front of stars, are worked out for 4×4 pixels. Rays take samples in gas |
| 300 frames per second | On the ground, frames take 3,4 to 3,8 ms, and up to 6,8 ms at corners of the grid |
| No repetition | See above |

## Small faults

- [ ] Upright walls of dust near the middle of some galaxies
- [ ] Spirals that look very small have no arms
- [ ] Planets under 43 km show grain that is too coarse
- [ ] Edits on a planet are forgotten when you leave it
- [ ] The old galaxy's stars vanish at once when you change to another
- [ ] Tests of the traveller take minutes
