# To do

What is being done, what comes next, and what is known to be wrong. [Plans](docs/plans.md) describes
the game that this leads to; detailed open problems are in [PROBLEMS.md](PROBLEMS.md).

## Now: gas drawn from its voxels alone

- [x] Draw every layer of voxels that is in front, without 4×4 squares
- [x] No visible borders between voxels of different sizes
- [x] Dim each star by the dust on its own way
- [x] Compare every image with one that has a ray of its own for every voxel and pixel
- [ ] Try it on a graphics card. So far it has only run on a renderer that uses the processor
- [ ] Decide whether voxels that look wider than 3 pixels may share rays, see [below](#rules-not-kept-yet)

## Next

1. [ ] No repeating patterns
   - [ ] Swirls repeat every 1.700 parsecs, and wisps every 1.600
   - [ ] The middle of every galaxy has the same clouds
   - [ ] All planets have hills of the same size
2. [ ] Gas formed by what happened to it: every cloud, bubble, and shell from events with an age. It
       replaces the flat maps and noise, and so also:
   - [ ] no loading of galaxies, which now appear late and coarse at high speed
   - [ ] nothing left that can repeat
3. [ ] Levels of the ground that follow the screen: resolution, direction, field of view, and zoom,
       instead of 14 nested boxes
4. [ ] As light as possible: go through every part of the game for better algorithms, then make each
       one faster, without any change to be seen

## Later: everything there is in space, at any time

- [ ] Generate in four dimensions. What is at a place follows from the place, the time, and the seed. So any
      moment can be made directly, at the cost of making it once, and only for what is looked at. Nothing is
      simulated up to now, and time also passes where nobody has been
  - [ ] Every thing has a place and a time at which it begins, and its state is a formula of its age
  - [ ] Find all things that reach a place at a time without going through all others
  - [ ] Orbits that have a formula and stay stable, also with several bodies
  - [ ] What players change is kept as events with a time, after which everything goes on by formula
  - [ ] Time that runs, stops, and can be looked up at any moment
- [ ] Galaxies: black holes, quasars, jets, collisions, and how galaxies form
- [ ] Stars: birth in clouds, every stage of their lives, pairs that take gas from each other, supernovae and
      what they leave behind, neutron stars, pulsars, clusters, stars made of voxels
- [ ] Nebulae of every kind
- [ ] Systems: how they form, asteroid belts, comets, rings, lumpy moons and asteroids, brown dwarfs, planets
      with air, oceans, and ground of their own
- [ ] Everything else that is known, as in [what space still lacks](docs/plans.md#what-space-still-lacks)

## Rules not kept yet

| Rule | Where |
| --- | --- |
| Only real data | Voxels of gas that look wider than 3 pixels are met by 1,4 to 2,8 rays along each axis, and pixels between these take what is between them. A ray for every pixel gives the same image to within 1 of 255 steps for nearly all pixels, and 3 for the others, but takes four times as long |
| 300 frames per second | On the ground, frames take 3,4 to 3,8 ms, and up to 6,8 ms at corners of the grid |
| No repetition | See above |

## Small faults

- [ ] Upright walls of dust near the middle of some galaxies
- [ ] Spirals that look very small have no arms
- [ ] Planets under 43 km show grain that is too coarse
- [ ] Edits on a planet are forgotten when you leave it
- [ ] The old galaxy's stars vanish at once when you change to another
- [ ] Tests of the traveller take minutes
