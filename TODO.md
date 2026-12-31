# To do

What is being done, what comes next, and what is known to be wrong. [Plans](docs/plans.md) describes
the game that this leads to; detailed open problems are in [PROBLEMS.md](PROBLEMS.md).

## Now: gas drawn from its voxels alone

- [ ] Draw every voxel of gas for every pixel. On `master`, large ones are still drawn once for
      4×4 pixels, with the pixels between filled in, which shows as faint lines and breaks rule 2.
  - [x] Find the cause of the lines
  - [x] Research: exact algorithms, what the graphics card does best, new ideas (branch `research`)
  - [ ] Finish and merge branch `long` (every pixel gets its own ray through 8× long voxels in 48
        leaning grids; ~1,2 ms estimated on software renderer; open: 96 one-way grids from the
        camera, exact front-to-back sort, remaining views, flight, docs, real-card check; pickup
        notes and half-written patch on branch `research`)
  - [ ] Go exactly from voxel to voxel, instead of taking 2 to 4 samples for each cube
  - [ ] Dim each star by the dust on its own way. That also comes from the 4×4 squares on `master`
- [ ] No visible borders between cubes of different sizes (solved on branch `long` for one full-size
      view; remaining views and flight still open)
- [ ] Compare all views with an image that is exact, and not with one that has the same squares

## Next

1. [ ] No repeating patterns
   - [ ] Swirls repeat every 1.700 parsecs, and wisps every 1.600
   - [ ] The middle of every galaxy has the same clouds
   - [ ] All planets have hills of the same size
2. [ ] Gas formed by what happened to it: every cloud, bubble, and shell from events with an age. It
       replaces the flat maps and noise, and so also:
   - [ ] no loading of galaxies, which now appear late and coarse at high speed
   - [ ] nothing left that can repeat
   - [ ] combine the two standalone prototypes on branch `research` (`causes-opus` for spiral
         galaxies, `causes-neon` for nebulae) into the game
3. [ ] Levels of the ground that follow the screen: resolution, direction, field of view, and zoom,
       instead of 14 nested boxes. A first working version is parked on branch `ground` (unreviewed;
       open: 3,1 % to 6,7 % jumping pixels on level swaps, up to 56 frames for light updates beside
       grid corners, recount after last commit, rebase onto `master`, real-card check)
4. [ ] As light as possible: go through every part of the game for better algorithms, then make each
       one faster, without any change to be seen

## Parked branches

All branches below are backed up on `origin`.

| Branch | State | Notes |
| --- | --- | --- |
| `long` | Rebased on `master`, builds, 174 tests pass, < 1 MiB | Long gas voxels, own ray per pixel; software-rendered only |
| `ground` | Based on `0425f95` (pre-shrink), unreviewed, 167 tests pass | Screen-space ground voxel sizing; level-swap pixel jumps remain |
| `holes` | WIP (`a5c8af7`) | Black holes and gravitational lensing |
| `shapes` | WIP (`87f4418`) | Shapes of small bodies |
| `research` | Orphan archive | Design notes (`notes/long-voxels.md`, `notes/ground-design.md`, `notes/causes-*.md`), half-written patch for `long`, and causal-gas prototype sources |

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
