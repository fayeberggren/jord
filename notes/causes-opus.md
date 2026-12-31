# Gas shaped by what happened to it

Research report of the "opus" agent, 24/12/2026. Folder: `/home/faye/.cache/jord/causes-opus/`. Numbers marked *measured* come from the prototype, *estimated* from arithmetic on measured parts. Real-world numbers without a link are in `gas-anatomy.md`.

## Result

**It works, but it is still too expensive.** One question makes all the gas: *where did the gas of this place come from?* Each event is a map from a place to an earlier place. The gas in a voxel is the volume its eight corners came from, times the density of a smooth disc there. Nothing else is stored or drawn from noise. Filaments, walls, dust lanes, pillars, and dark clouds appear because the map squeezes gas there.

| Check | Measured |
|---|---|
| Gas of a whole galaxy, 64 pc voxels | +0,4 to +0,5 % when volumes keep their sign; **+3,5 to +5,5 % as drawn** |
| Brick from its parent, or from the beginning | Mean difference 0,06 to 0,08 % from 4 pc to 0,06 pc wide, 0,18 % at 0,008 pc (cause not found); 0,15 to 0,19 % inside a nebula, worst sample 19 % |
| Samples shared by two bricks side by side | 0,12 % mean, 2,2 % worst; inside a nebula 0,26 % and 20 %. Without the folded map (see below) 0,004 % and 0,14 % |
| Voxel, or the mean of its eight | **poor**: dust 16 to 26 % off per voxel in the disc and 25 to 48 % in a nebula (8 to 28 % along a line of 7 voxels); hydrogen light 9 to 39 % in the disc and about 30 to 60 % in a remnant. Sums of dust agree to 4 %, in one set to 11 % |
| Cost per sample | **about 3.300 vector instructions in the disc, 5.500 inside a nebula** (estimated; limit 3.000) |

**In pictures:** galaxies and nebulae 100 pc wide mostly pass for photos, and most views 10 pc wide do too. **Views 1 pc wide do not yet:** dense dust shows the voxel grid, and thin fronts are too smooth.

## Causes at each size

| Size (pc) | Cause | Leaves behind | For how long |
|---|---|---|---|
| 30.000–3.000 | Rotation, density wave, pull of a neighbour | Disc, arms, a disc off its middle | Billions of years |
| 9.000–1.000 | Slow eddies, shear | Bent and broken arms | 50–100 Myr |
| 1.000–200 | Gas entering an arm | Lane, then pink, then blue; spurs | One passage |
| 1.000–100 | Clusters exploding | Holes, walls, families of clouds | 40–60 Myr |
| 100–10 | Clouds gather along threads; hot stars; one explosion | Hubs, blisters, pillars; lit shells | 10–30 Myr; 1–5 Myr; under 0,1 Myr |
| 10–0,1 | Stirring, jets, cores | Threads, knots | 1 Myr |
| 1–0,01 | Dying stars, ripples in fronts | Nested shells, thin filaments | 0,02 Myr |

**A galaxy looks real with four of these:** arms that squeeze, spurs, old sheared bubbles, and light in the right order behind the arm. **A nebula needs four:** a cloud with threads, a star off its middle, a bubble that goes furthest where gas is thin and stops at threads, and dust in front.

New sources beyond `gas-anatomy.md`, whose abstracts or passages I opened: stars form as [gas to the power 1,4 ± 0,15](https://arxiv.org/abs/astro-ph/9712213); young clusters form [families up to a few hundred parsecs that dissolve in 40–60 Myr](https://arxiv.org/abs/1704.06321); there are [6,38 × 10⁻⁸ planetary nebulae per pc³](https://arxiv.org/abs/1909.04601) near the Sun, or about one in each cube of 256 pc.

**Left out:** magnetic fields and striations, pulsars, light echoes, bow shocks, sulphur light, bars and rings, shadows in starlight (dust near a star does not dim it further out), and events that depend on the gas they meet beyond their own cloud.

## Algorithm

**Per brick** (9³ samples, spacing `h`, width `w = 8h`): evaluate 10³ places at half steps around the samples. Follow them back through the steps below, newest first, then combine.

**Hash.** `pcg4d(cell x, y, z, seed ^ size ^ lattice)` gives eight numbers of 16 bits. It is one-to-one, so no two cells of a galaxy get the same numbers.

**Lattice of balls.** For size `s`, turn the place by a random rotation of that size, divide by `s`, and add an offset. Each cell holds one ball that lies inside it: radius `ρ = .34 + .16 r`, middle `ρ + (1−2ρ) r`. So a place looks at one cell. Each size has two lattices, half a cell apart. With `d` the vector from the middle, `u = |d|/ρ`, and `W = 1 − u²`:

- *Turn:* around a random axis by `5 (r−.5) W² a`.
- *Bubble:* `d ← d·cbrt(1 − e(1−T)²)`, `T = clamp((v−b)/(1−b))`, `v = u(1.46 + .28·two sines of direction)`, `b = .62 + .32r`, `e = (.35+.63r)·a·gap(direction)`. Gaps in the wall cost no mass.
- *Sheet:* along a random axis, `t ← t(1 + .6a(.35+.65r) W²/sqrt((t/ρ)² + τ²))`, `τ = .05 + .12r`.

**Order of undoing:**

1. **Stirring.** Turns only, `s = 512·2⁻ᵏ`, largest first, `a = .4` (`.12` above 100 pc).
2. **Stories**, those of short life first, then the smallest first (next section).
3. **Old pushes.** All three kinds, `s = 1.200·2⁻ᵏ`, largest first. Shares 50/28/22 %; the share of bubbles falls to 0 between 32 and 2 pc. `a = min(1, (s/30)^.22)`. Before each size, turn the disc back by its age `min(60, 55 (s/1000)^.8)` Myr.
4. **Eddies** in the plane: 9.000, 4.500, 2.250, 1.125 pc, turning by `(r−.5)·2·a·W²`, `a = .7(1−.2k)`.
5. **Spurs and arm.** Phase `p = fract((ln(R/1000+.05)/tan θ + wobble − φ) M/2π)`. Density in the arm `J = b + S·exp(−p/.045)`, with mean 1, so `p₀ = b p + S·.045 (1−exp(−p/.045))`; `S ≤ 8`, varying along each arm. Move by `D = (p−p₀)2π/M`: 70 % around, 30 % outwards (`R ← R exp(−.3 D tan θ)`). Spurs: the same with 41 lines at a steep angle, width `.1`, strength 6–8, only at `p` from .01 to .75; their phase sways with height, or a spur seen from its end is a straight dark line.
6. **Two sizes from before the arm** (1.200 and 600 pc), and a shift for a disc off its middle.

**Two rules against patterns.** Carry `wide`, the distance between the origins of neighbouring places. After the stirring, take it from differences on the grid; in the two outer layers only between these two, so that neighbours agree. From then on, multiply it by each event's own stretch: `q` for clouds and threads; the arm's and spur's `dp₀/dp` where above 1; for bubbles, `(r₂q₂ − r₁q₁)/(r₂ − r₁)` half a voxel to both sides. Differences taken after the events drew a net of dust along the borders of bricks. A push acts with `clamp(.18 s/wide − 1)`, and no wall is thinner than `1.6 wide`.

**Combine.** With `A, B, C` the mean half edges and `D, E, F` the mean twists (sums of the corners with signs xy, yz, xz, over 8), the true volume of the bent box is

`V = 8 [det(A,B,C) + (det(D,B,E) + det(A,D,F) + det(F,E,C))/3]`

and gas `g = |V|/h³ · disc(mean origin)`. With mean edges only, the total was up to 14 % wrong. Dust is `.0028 g` per pc (`.005` in the views from outside).

**Stories.** Clouds: lattice cells `s = 1.024·2⁻ᵒ` pc down to .5. One exists if `r < births · gas^1.4 · .6 · min(1,(s/512)^.8) · min(3, arm · family · local density^1.3)`, with `arm` 1,6 just behind the front and 0,1 elsewhere, and `family` from four coarse lattices. One explosion for each 512 pc cell and one dying star for each 256 pc cell. A story is a place, a reach, an age from 0 to 1, a seed, and a kind (40 bytes, 48 with a longer seed). It becomes 5–20 events:

- *Cloud:* `d ← d·cbrt(1 + 1.5(1−v)²/(v+c²))`, `v = r²/reach²`, `c ≈ .15`.
- *Thread* (3 to 6): `t ← t·sqrt(1 + 1.1 T²(1−v)²/sqrt(v+c²))` towards a bent line, `T = 1 − (length along it)²`.
- *Stars*, after about half its life, .06–.18 of the reach from the middle: a bubble with `R(direction) = R₀ exp(waves) × dents`, further away from the cloud and less far along each thread, which leaves pillars. The waves go on as finer ripples, each 1,6 times finer and lower, down to 7 voxels. Profile `q³ = 1 − .985 C`, `C = 1 − 2(1−e)t + (1−2e)t²`, `t = (u−a)/(1−a)`, `a ≈ .84`, `e = .15`.
- *Light:* hydrogen `L e^(−x)/(k r²)` in the skin `k` of the wall, where `x` is the depth from it; oxygen the same, 4,5 times as deep. Nothing shines without a star and a wall. A shock lights the outer half of its wall, `3(1−a)·3g·s` for hydrogen and `3(1−a)·3g/(1+.17g)` for oxygen, `s = .17g/(1+.17g)`: red where gas is dense, blue-green where it is thin. This goes with `g`, not `g²`, so that it adds up like mass. A lit wall is at least two voxels thick, and its light sits at half its depth (at most 2,8 skins); otherwise coarse bricks turn dark.

**From parent to child.** A child keeps the parent's stories that reach its box, and adds one new size (`4h ≤ s < 8h`). Clouds too small for a voxel add their expected light. For the lattices, a brick folds all sizes above `16w` into one quadratic map (30 numbers, plus 4 for `wide`), fitted through 27 places and checked at 64, as long as it is right to .02 `h`. This starts from the beginning in every brick; handing the map down doubled the error at each level.

**Memory per brick:** 1.000 places × 16 bytes and two light buffers while it is made; kept: 2–27 stories on average (measured; 153 at most).

**On the processor,** the same functions give the same cells. A star's place follows by undoing the stirring backwards, which is exact, because a turn keeps the distance to its middle.

## Cost

Compiled with the real compiler of the card, without a card (`cost/run.sh`), vector instructions per place: stirring lattice 108, push lattice 208, known ball 25–59, quadratic 36, star bubble 569 with six fine ripples, thread 48, cloud 21, eddy 70, arm with spurs 112, final step 504 per sample.

A brick meets only 7 stirring and 8 push lattices of about 30 (measured). With lookups for the two smallest sizes and a list of balls for the rest, *estimated* per sample: 3.300 in the disc, 5.500 inside a nebula, 5.000 for the few bricks wider than 500 pc.

Next savings, not built: keep the hashed numbers of the brick's cells in a small table (about −800), and test each star bubble's knots by brick (about −300).

## Weak points

1. **A voxel is not the mean of its eight.** New small pushes move gas by about half a voxel. Refinement may be visible as a change of texture. Starting each size one level later halves the shift and costs a level of detail.
2. **Cost,** as above.
3. **Folds.** Where small pushes meet the arm front, boxes turn inside out, which adds the 3,5–5,5 %.
4. **Numbers.** The largest pushes need 64-bit positions for the 91 places; with 32 bits, errors reach 4 × 10⁻⁵ pc.
5. **Seeds of 32 bits repeat.** The lattices do not, but stories and galaxies need 64 bits to never repeat. The prototype uses 32.
6. **Yes-or-no decisions** compare floats; whole numbers are needed for the same answer on both chips.
7. **Time:** a story can have any age, but the birth and death of stories over time is not built.
8. **The drawing** is not the game's: it samples between voxels, about one step per voxel.
9. **Dense dust at 1 pc.** Single bricks and voxels show. In one picture, a coarse brick next to fine ones was the cause (checked); in the cluster the cause is open. Weak point 1 is my first suspect.
10. The lit skin and shock strengths, colours, and exposure are set by eye.

## Pictures

All are in `/home/faye/.cache/jord/causes-opus/out/`, 1.280 × 720, one ray per pixel, with what is still wrong. All come from one program, `bin/final`; `final.sh` draws them again, and `tests.sh` repeats the tests.

| Picture `final-…` | Still wrong |
|---|---|
| `spiral-above` | Some lanes have hard brown edges, a bit like marble; blue-green dots (see below) |
| `spiral-inclined` | Old remnants show as small blue-green dots, too bright from this far; red regions too small |
| `spiral-other-seed` | Same |
| `spiral-edge` | The lane is grey-blue; real ones are darker brown, because their young stars sit deeper in the dust |
| `irregular`, `irregular-other-seed` | Too much dust in loose crumbs; the second has a dotted patch near its middle |
| `from-inside` | Speckled dust at the left; the remnant in front is rounder than most |
| `region-1000` | Too many small red spots of one kind; the large bubbles are hard to see |
| `cluster-100` | Little; fewer stars than a real cluster |
| `cluster-10` | Dust looks like pebbles near the voxel size; pillars too smooth; voxels visible, because the drawing ran out of its time at 0,016 pc per voxel |
| `cluster-1` | **Bad.** The voxel grid and single bricks show in dense dust, five pixels per voxel (limit of 2 GB) |
| `remnant-100` | Little; outline rounder than most |
| `remnant-10` | Little; background has too few stars |
| `remnant-1` | Smooth; hardly any detail below 0,1 pc (also five pixels per voxel) |
| `dark-100` | Background too evenly grey; the upper edge of the ribbon has small steps |
| `dark-10` | Steps of a coarse brick at the upper left edge |
| `dark-1` | A straight brick edge at the bottom; a woven texture in the lit dust |
| `age.30`, `.50`, `.70`, `.85` | The same cloud as `cluster-100`: dark, first hollow, wide open, scattered. The last is faint. `ages-small.png` shows them together |

`seeds-nebulae-small.png` shows eight clouds of different seeds, small and from an earlier version.

**Repetition and axes** (measured): the change of gas along x, y, and z has shares of 0,36/0,30/0,34 in bricks of 16 pc and 0,38/0,31/0,32 in bricks of 1 pc. Its fourth power is 0,597 and 0,611; 0,600 means no axis at all. That nothing repeats follows from the hash and was not searched for in pictures.
