# New algorithms for Jord: what survived

Five ideas were tested with small programs in `tests/`; seventeen more died on paper. Two survive in full (2 and 3), one holds near the camera
but not yet far away (1), one survives as an enabler with a modest factor (4), one only in part (5). "Measured" is a count from a program here; "derived" is arithmetic on such counts.
Nothing ran on the graphics card, nothing was tested in the game, and all cave worlds are ones I made up.

## Survivors, best first

### 1. Load only the caves that could be seen
**You would notice:** the ground can be full of caves, and from inside a cave the near ground takes about as much memory as hills do. Seen from
outside, a world full of caves still costs clearly more than hills. A second test, [below](#the-test-that-could-kill-it), measured how much.

Today every sector the ground passes through is built and stored. With caves everywhere that breaks: a sector with caves takes
138 to 200 kB at level 0 and 1,2 to 1,8 MB at level 4 (measured). Half a cube of 28 sectors is underground, so level 0 alone would
take 1,5 to 2,2 GB and level 4 alone 13 to 20 GB (derived).
The idea: start in the 4 m cell around the camera and flood outwards through air in 384 narrow cones of direction. A chunk is made
only when the flood reaches it. A cave nobody could see is never computed: it counts as solid until digging opens it.

| Within 224 m of a camera in a cave (measured, 4 places each) | Chunks with a surface | Could be seen | Surface to store |
| --- | --- | --- | --- |
| Tunnels a few metres wide | 634.000 to 693.000 | 719 to 2.013 | 1/281 to 1/775 |
| Wide caverns | 240.000 to 290.000 | 2.632 to 11.406 | 1/23 to 1/114 |
| Very open caverns, joined everywhere | 279.000 to 339.000 | 28.909 to 54.401 | 1/6 to 1/11 |

On the ground and 40 m above it, within 96 m, 3.593 and 3.984 chunks remain of 27.316 and 18.524 (run before the fix below).
Check: 1,2 million straight lines from the camera cells, and none ended in a chunk that the flood had left out. An earlier run missed 79
chunks through a mistake in the test (it stopped where one side of the camera cell was rock); it is fixed and all 12 cases were run again.
- **Grows with** what can be seen, not with the volume of ground.
- **Known?** Known elsewhere. Working out what a region can see through voxels: [Schaufler and others, 2000](https://www.cs.princeton.edu/courses/archive/spr01/cs598b/papers/schaufler00.pdf).
  Minecraft [skips drawing hidden caves](https://tomcc.github.io/2014/08/31/visibility-1.html) with a coarser flood (50 to 99 % less). [Aokana](https://arxiv.org/abs/2505.02017)
  streams what is visible. Using it to decide which caves are *computed at all*: not found.
- **Weakest point:** far ground full of caves, see below.

#### The test that could kill it
**Verdict: it lives out to about 900 m (levels 0 to 2). From level 3 on it does not hold for narrow tunnels.** The flood is no longer the problem.

Two changes made the flood cheap. It crosses an empty chunk or an empty sector in one step: 0,16 million steps reach 224 m from 40 m up, where the
first version needed 50 million to reach 96 m. And inside a chunk, light may move at most one cell sideways for each layer forward. A looser rule that let light
turn corners leaked into 75.000 to 200.000 chunks at level 0 where this one needs about 30.000.

Each level has its own flood, from its own box around the camera, out to the edge of its cube.
Surface to store, in MB, in my test's format (hills without caves: 780 to 807 MB for all 12 levels, where Jord itself uses 1.006). Measured, 96 cones:

| World, camera | Level 0 | 1 | 2 | 3 | 4 |
| --- | --- | --- | --- | --- | --- |
| Hills, 1,7 / 40 / 150 m up | 64 / 65 / 65 | 62 / 65 / 65 | 58 / 61 / 69 | 46 / 52 / 67 | 45 / 53 / 66 |
| Tunnels, 1,7 m | 203 | 298 | 365 | 1.100 | not finished |
| Tunnels, 40 m | 314 | 432 | 453 | 1.562 | not finished |
| Tunnels, 150 m | 373 | 555 | 798 | 2.200 | not finished |
| Tunnels, inside, 2 places | 70, 53 | 47, 65 | 17, 17 | 180, 148 | not finished |
| Wide, 1,7 m | 168 | 191 | 149 | 220 | 469 |
| Wide, 40 m | 282 | 264 | 189 | 285 | 605 |
| Wide, 150 m | 197 | 274 | 280 | 386 | 773 |
| Wide, inside, 2 places | 92, 49 | 41, 70 | 10, 12 | 6, 15 | 35, 43 |
| Open, 1,7 / 40 / 150 m | 574 / 613 / 308 | not finished | | | |

Box around the camera: 16 m at level 0, 32 m at level 1, then 4 m doubled for each level (16 m at level 2). Open caverns from inside were not finished here; the first
test had them at 1/6 to 1/11 of everything. My tunnels exist up to level 6 and my wide caves up to level 8; those levels above the table were not run and are not guessed.

**What a whole world would take** (derived: levels 0 to 2 with caves, levels 3 to 11 as plain hills): 1,5 / 1,8 / 2,3 GB with tunnels and 1,1 / 1,3 / 1,4 GB
with wide caves, from 1,7 / 40 / 150 m. That is 1,4 to 2,9 times hills. With caves on all levels, tunnels need 2,0 to 3,9 GB for levels 0 to 3 alone.
Without the idea, level 0 alone takes 1,5 to 2,2 GB.

Instructions for the flood, in millions (measured unless noted):

| | Hills | Tunnels | Wide | Open |
| --- | --- | --- | --- | --- |
| Level 0, first view, box of 4 m, from outside | 74 to 78 | 108 to 173 | 109 to 165 | 222 to 383 |
| The same, box of 16 m | 99 to 194 | 202 to 316 | 201 to 336 | 330 to 725 |
| All 12 levels, first view, box of 4 m doubled | 1.418 to 1.470 | not finished | not finished | not finished |
| All levels, for each 4 m moved, box of 4 m doubled | 147 to 153 | 220 to 350 (derived) | 210 to 300 (derived) | not known |

The ranges for the 16 m box include runs that also had to prepare the chunks they met.
**Moving.** A flood with directions cannot be patched from its last result. It does not have to be: a level is only flooded again when the camera leaves that
level's box, and boxes double, so all levels together cost about twice level 0.
With the boxes above that is up to about 800 million for each 16 m moved (derived; straight along one axis, up to 1,7 times as much diagonally):

| Speed | Flood, tunnels or wide | Making new chunks, hills | Tunnels | Wide |
| --- | --- | --- | --- | --- |
| 6 m/s | up to 0,3 billion a second | 0,1 | 1,7 to 2,2 | 3 to 8 |
| 60 m/s | up to 3 | 0,9 to 1,4 | 17 to 22 | 33 to 78 |
| 600 m/s | up to 30; 2 to 4 without levels 0 to 2 and with 16 m boxes doubled | 9 to 14 | does not fit | does not fit |

All derived, from level 0 counts of a camera moved by 16 m twice, times two for the other levels. One core is 5 billion a second. So the flood fits, except
at 600 m/s, where near levels must be left out, and probably in open caverns at 60 m/s. **Making the cave chunks** is dearer than finding them: 3,5 to 16 cores at 60 m/s with my generator, which
is not tuned (about 500.000 to 730.000 instructions for a cave chunk).

**Is anything missed?** In every run that finished, no straight line met a chunk that was left out: hills on all 12 levels (10.050 lines), and tunnels and wide caves at
level 0 from all five places, with both boxes (76.479 lines), and after moving with the 16 m box. Not checked: lines across several levels with caves, open caverns, and the bending of rays by the planet.

**The simplest version.** Level 0 from 1,7 m, chunks / MB / million instructions, box of 4 m:

| Flood | Tunnels | Wide |
| --- | --- | --- |
| No camera, everything the sky's air reaches, 8 directions | over 270.000 chunks, stopped | not run |
| 8 directions, loose rule | 199.652 / 1.217 / 1.631 | not run |
| 24 cones, strict rule | 30.733 / 175 / 205 | 37.307 / 155 / 236 |
| **96 cones, strict rule** | **30.506 / 174 / 108** | **30.020 / 124 / 109** |
| 384 cones, strict rule | 28.478 / 160 / 160 | 25.155 / 103 / 152 |
| 1.536 cones, strict rule | 26.368 / 146 / 322 | 22.417 / 91 / 303 |

No directions and 8 directions are not good enough. From 24 on, the number of cones is one constant in the same code, and 96 is the cheapest to run.
So the version to build: **96 cones, strict rule, one flood for each level, boxes as above, new chunks added before old ones are dropped, chunks not reached count as solid, caves
only on levels 0 to 2 at first.** Storing only the leaves that were reached, not whole chunks, would save a further 16 to 20 % (wide) or 33 to 52 % (tunnels) of the leaves; leave it for later.

**Openness beside hidden caves.** Nothing needs to be known about chunks not reached: solid is the better answer. Average openness at 60 places each (measured; plain hills 0,96):

| | Every cave counted | No cave counted | Caves only in cells up to 4 m |
| --- | --- | --- | --- |
| Ground outside: tunnels / wide / open | 1,14 / 1,12 / 1,25 | 0,99 / 0,98 / 0,95 | 1,08 / 1,00 / 1,01 |
| Cave floors: tunnels / wide / open | 0,25 / 0,34 / 0,66 | 0,25 / 0,25 / 0,25 | 0,25 / 0,25 / 0,25 |

Counting hidden caves *brightens* the ground above them by 14 to 32 %, as if light passed through rock. The unsolved case is a big cavern: its own air must count, so
its brightness can shift as the camera moves and chunks arrive. Averages shift at most as far as the table shows; single places can shift by 1,05 in open caverns (9 of 10 stay within that). I would leave it to the new light.

**View from inside rock** (reasoned, not tested). A ray that starts in rock ignores solid until it meets air, so caves that count as solid are looked through and you see the
surface from below, as today. A flood from a box without air reaches nothing, so there the rule is: load what is open to the sky, as for hills. Caves
appear only once the camera's box holds some of their air, and a half-loaded cave shows flat cut ends.

**Weakest points, worst first**
1. Far caves. At level 3 a voxel is 0,5 m, a tunnel is a few voxels wide, and the ground turns into a sponge that is mostly surface. Stopping caves at 900 m avoids it, but then a cave
   mouth opens as you come near: about 3 pixels for a tunnel, some 30 for a 30 m cavern (rough estimate at 1 mm per metre and pixel). What far caves should look like is not solved.
2. Making cave chunks at sprinting speed, see above.
3. Handing over between levels. Each level floods from its own box; a tunnel that is closed in coarse voxels but open in fine ones hides what lies behind it.
4. A hole dug into a hidden cave needs its chunks at once, so what lies within reach of the hand has to be made ahead.
5. The caves are my own and dense (7 to 19 % of all ground). Fewer caves cost less.

### 2. Water as flat pieces instead of voxels
**You would notice:** lakes and flooded caves that hold exactly the water that is there, rise, spill over and level out, at any size.

In water at rest, all connected air in one layer of voxels fills together. So one connected flat piece of one layer in one chunk is one number.
Water becomes a small graph of such pieces: it falls to the lowest piece, fills, spills, and pools that meet rise as one.

| World (measured) | Voxels per piece | Pieces per chunk: median, most | Placing 4 million voxels of water |
| --- | --- | --- | --- |
| Hills | 3.570 | 64, 66 | 10.069 pieces looked at, 2,5 M instructions |
| Very rough ground | 3.293 | 64, 87 | 11.056 pieces, 2,7 M instructions |
| Caves | 1.159 | 64, 140 | 21.687 pieces, 5,3 M instructions |
| Caves in rough rock | 1.234 | 64, 140 | 21.480 pieces, 5,3 M instructions |

That is about one instruction for each voxel of water; any method that visits voxels needs many for each voxel at every step of time. No water was lost.
Checked voxel by voxel against the air: in caves nothing was out of place up to 1 million voxels; at 4 million, 0 and 2 voxels stood beside
lower dry air. I did not find the reason for those 2. (Voxels at the lip where a pool is just spilling over are not counted.)
After a dig, naming the pieces of one layer anew takes 6.000 to 21.000 instructions.
- **Grows with** the pieces the water touches: roughly its depth times the chunks it covers, not its volume.
- **Known?** For height maps, yes: [Fill-Spill-Merge](https://esurf.copernicus.org/articles/9/105/2021/). For a voxel world with caves and digging: not found.
  Games usually move water [cell by cell](https://gamedeveloper.com/programming/how-water-works-in-dwarfcorp).
- **Weakest point:** it knows where water comes to rest, not how it moves. Flow has to be shown by letting a limited amount through each second;
  waves and currents are another subject. A lake that rises by one voxel still changes its whole surface for the renderer. Draining, and a dig that joins two lakes, are not built or tested.

### 3. News travels only as far as it can be seen
**You would notice:** thousands of people can dig and build in one world, and your connection carries about as much as if only those near you existed.

Far ground is shown in coarser voxels. A player far away needs a message only when a coarse voxel of the level *they* see there really flips.
Of 1.000 changed voxels, this many flip per level (measured with Jord's rule, solid from 4 of 8):

| Work | Level 1 | 2 | 3 | 4 | 5 |
| --- | --- | --- | --- | --- | --- |
| Tunnel, 2 m wide | 117 | 14 | 1,1 | 0,06 | 0 |
| Houses, walls of 25 cm | 125 | 16 | 3,7 | 0,8 | 0,1 |
| Pit, 20 m wide | 125 | 16 | 2,0 | 0,2 | 0 |

Each level is seen by about four times as many people, and carries an eighth of the news. So the sum stays near twice what the nearest cube costs.
Derived for one busy player on every 100 m × 100 m (82.208 within 14 km, 1.000 voxels a second each): 82 million changes a second if all are sent,
0,03 to 0,05 million this way, of which 0,02 come from the nearest 448 m.
- **Grows with** the people near you, not with the people in the world.
- **Known?** Sending only what matters to each player is [old](https://mikezyda.com/resources/pubs/VRST98.pdf), and sending
  [only edits because the seed gives the rest](https://github.com/CometWorks/cluster/pull/409) is done. Letting the flip of a coarse voxel decide: not found.
- **Weakest point:** it does not help a crowd in one place. It also leans on a rule that makes thin walls vanish with distance: 25 cm walls are gone from about 900 m.
  If far edits should stay visible (solid from 1 of 8), houses still cost 0,05 million, but single voxels strewn about cost 5,2 million, only 16 times less than sending all.
  When you travel, the finer edits there have to be fetched; that cost was not measured.

### 4. Ground that is refined instead of sampled (an enabler)
**You would notice:** overhangs, arches and jagged rock everywhere, with a world that loads about as fast as today's smooth hills.

Any world that is no height map must be asked in three dimensions: 16,8 million places per sector instead of 65.536. Here the ground is a coarse grid of
numbers, and each finer grid is a weighted mean of the coarser one plus a little randomness. A mean never leaves the range of what it was made from, so one look at a coarse
piece proves that everything inside is air or rock, and only pieces near the surface are refined.

| Cost for one sector (measured unless noted) | Million instructions |
| --- | --- |
| Jord today, height map, whole sector build | 1,8 to 2,2 (levels 0 to 3) |
| Refined 3D ground: smooth, rough, wildly rough with overhangs | 2,7, 3,0, 5,5 |
| The same with caves (3 to 4 times the surface) | 13 to 20 |
| Ordinary 3D noise in 13 layers, at every 4th voxel (derived from 11,3 instructions a point in my own version) | 40 |
| Ordinary 3D noise in 13 layers, at every voxel (derived) | 2.467 |

Skipping changed no voxel (0 of 4,2 million differ from refining everything). More layers of detail cost almost nothing. Coarse levels lie on the fine
ground within a tenth of their own voxel on average, because a level is simply where refining stops.
- **Grows with** the surface, not the volume, and not with the number of layers of noise.
- **Known?** The parts are: noise built from refinable curves ([Wavelet Noise](https://graphics.pixar.com/library/WaveletNoise/)), skipping by bounds
  ([Keeter](https://www.mattkeeter.com/research/mpr/), [Lipschitz Pruning](https://diglib.eg.org/handle/10.1111/cgf70057)). Together as a generator of voxel ground: not found.
- **Weakest point:** the honest gain. Against ordinary noise it is about 13 times, but against a carefully tuned mix of known tricks I expect only about 2 times. My
  measurement leaves out the slabs that rays need, so the real cost will be somewhat higher. It also means new-looking terrain. Coarse levels full of caves cost 64 million instructions, so it needs idea 1.

## Survives only in part

### 5. Weight as a flow to the ground
**You would notice:** buildings collapse because of what they carry, and break where they are weakest.

Each voxel's weight flows through faces of limited strength into the ground. If it cannot, the narrowest place is exactly where it breaks, and what stays is
certain to stand. After a dig only the flow that ran through the hole is led around it.
Measured: a typical dig looks at 154, 177 and 181 voxels in buildings of 17.000, 66.000 and 250.000 voxels, so it does not grow. But the worst of 1.500 digs grew from
6.300 to 246.000, and cutting a whole pillar cost 0,2 to 7 million. The largest building (128 voxels wide, 8 floors) did not finish in its time.
- **Known?** The link between breaking and this kind of flow is known in physics ([example](https://arxiv.org/abs/cond-mat/9801163)), and so is repairing a flow
  ([example](https://www.arxiv.org/abs/1512.00101)). In a voxel game: not found. Valheim uses [support that fades with distance](https://gamever.io/knowledge-base/why-your-valheim-build-collapsed-stability-support-and-the-numbers-behind-it).
- **Weakest point:** it knows weight but not leverage. A beam holds up to 48 voxels whether it is 1 or 16 thick; a real thick beam reaches further. A crooked tower never tips. Only 5 voxels ever fell in all tests, so breaking itself is hardly tested.

## Died on paper

| Idea | Why |
| --- | --- |
| Storing a formula for each brick instead of its voxels | Levels 6 and up are too rough for it, and they are half of the sectors: at best 2 times smaller |
| Leaving out a leaf's 64 bits where its plane implies them | At most 2 times smaller, less at coarse levels |
| Material table without stored positions (may answer nonsense where nobody can ask) | Only shaves bits against a small palette; generated materials need no storage anyway |
| Ores handed down from coarse to fine so that averages are exact | Exact for a volume, but a pixel shows a surface |
| Sharing equal parts of the tree | Known, and every voxel's own material destroys the sharing |
| Memorising whole pieces of simulation (Hashlife) | Needs repetition, and natural ground does not repeat |
| Images by sliding whole layers of bits | Billions of word operations a frame, and curved rays do not fit |
| Remembering for each camera cell where rays may start | The beams already find that in every frame |
| Finding cut-off pieces by looking at the 26 neighbours first | Right and cheap, but known; use it as the first step of idea 5 |
| Weight and balance of a broken piece from sums in the tree | Known, and small |
| Growing the ground by the player's size so that collision is one ray | Collision costs about 100 words already |
| Big explosions as operations on whole tree nodes | Known; do it, but it is not new |
| Echo from how solid the surroundings are | Nearly free since openness measures it, but no massive gain |
| One flood from your ear that serves every sound | Good growth, but there are too few sounds yet for it to matter |
| Saving the strokes of a tool instead of voxels | Known; edits are small already |
| Stars found brightest first without storing them | Close to what the plans already say |
| Rivers that know their way to the sea from the seed alone | Known research, and it assumes a height map |

## What I would do with it
Ideas 4 and 1 belong together: 4 makes caves cheap to compute, 1 makes them possible to hold, out to about 900 m. The next question for idea 1 is what a
cave should become on level 3 and beyond, for example closed unless its mouth is several voxels wide; count the surface again with that rule. Idea 2 can wait for water, idea 3 for players, and neither blocks anything.

## Programs
In [tests](tests): `see2.rs`, `flood2.rs` (loose rule), `flood4.rs` (strict rule), `move.rs`, `brick.rs` and `open.rs` (1), `water.rs` (2), `news.rs` (3), `field.rs` with `a.rs` and `a2.rs` (4), `hold.rs` (5), `base.rs` (Jord today). Each builds with
`rustc --edition 2024 -O -C target-cpu=native`. `jord` is a copy of the repository that `base.rs` reads. In `a2.rs`, the printed heights of coarse levels compare tops of
voxels; add 0,5 to 0,98 (one minus the size ratio) to compare the ground itself.
The flood's raw output is in `n12.txt` (hills), `n_*.txt`, `m_*.txt` (moved), `v_*.txt` and `vg_*.txt` (line check), `h1_*.txt` and `b_*.txt`. In it, ignore missed lines for a variant that has no
column in that run, and read "for each 4 m" as "for each 16 m" where the box is 16 m.
