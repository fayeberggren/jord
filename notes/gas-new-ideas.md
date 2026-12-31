# New ideas for drawing gas exactly

Worked out from first principles on 24/12/2026, and checked with small programs on the processor. Nothing ran on the graphics
card, and no time in milliseconds below is a measurement.

- *Measured* means counted in a program of mine or in the real tree of gas.
- *Compiled* means counted in machine code for the card (gfx1201, waves of 64) that never ran.
- *Estimate* means my own arithmetic.
- One *code* is one step of the 8-bit image. Half a code is the error allowed.

## 1. Result

1. **Exact drawing of today's cubes one pixel at a time cannot reach 1,2 ms.** A ray crosses 250 to 290 voxels (*measured* in two
   dumped trees). Reading (b) needs two filtered samples in each, which takes 6 to 7 ms for the texture units alone (*estimate*).
   Either pixels share work exactly, or voxels have another shape.
2. **With cubes, sharing is exact but wins little.** All rays that cross the same faces share 3 numbers in reading (a) and 12 in
   reading (b), whatever the number of voxels. In the real tree only about a quarter of all face crossings are common to a whole
   tile, so the gain is at most about 1,4 times.
3. **With soft round voxels, sharing wins a lot.** A voxel of density `(1 - r²/R²)^1,5` has the exact integral
   `(3π/8)·R·(1 - q²/R²)²`, where `q` is the distance between the ray and its middle. Inside its circle that is one polynomial of the
   pixel's place, so all voxels that cover a tile add up to a few numbers. At a quality equal to today's rule, a tile lists 290 to 770
   voxels, and 90 to 230 of them have an edge there that counts and need work for each pixel (*measured* in a synthetic galaxy).
4. **Order needs little.** With 10 to 16 groups of depth in each tile, the error was at most 0,1 codes.
5. **It may fit into 1,2 ms, but that is not certain.** Drawing: 0,4 to 1,6 ms, plus 0,1 to 0,3 ms to prepare (*estimate*).
6. **It changes what a voxel is**, and its large voxels use a formula worked out once for a tile. Both are decisions for the owner
   (section 5.6).

**One finding does not depend on any of this.** The present loop spends 280 scalar instructions on each (wave, cube) pair. A SIMD
has one scalar unit, so this alone takes 2,5 ms (*estimate*), more than the whole budget. Most of it should be work that is the same
for all tiles, which could be done once for each cube.

## 2. What the real tree looks like

Counted along 3.000 random rays through dumps of real trees. A piece is an eighth of a brick, 4³ voxels.

| Dump | Pieces on a ray, median (99 %) | Voxels crossed, median (99 %) | Width of a voxel in pixels: 10, 25, 50, 75, 90 % |
| --- | --- | --- | --- |
| `dump.bin`, own galaxy | 59 (82) | 292 (405) | 4,9 / 6,3 / 13 / 46 / 86 |
| `f4.5.bin`, own galaxy | 51 (77) | 252 (381) | 7,5 / 9,7 / 17 / 54 / 91 |
| `dump.bin`, four other galaxies | 13 to 32 | 68 to 160 | median 9 to 26 |

The dumps hold the tree but not the densities. Everything about contents therefore comes from a synthetic galaxy: a disc of dust with
clouds of all sizes from 1.024 to 0,5 pc, log-normal with a spread σ for each halving. The real tree lies between two of these:

| | Voxels crossed at a limit of 1 code | Width in pixels: 10, 25, 50, 75, 90 % |
| --- | --- | --- |
| σ = 0,8 | 281 to 388 | 3 / 8 to 13 / 24 to 43 / 46 to 82 / 77 to 129 |
| σ = 1,1 | 480 to 566 | 2 / 3 / 11 / 30 to 47 / 62 to 93 |

## 3. The lower bound

The budget is 128 SIMDs · 2,97 GHz · 1,2 ms / 57.600 tiles = **7.900 cycles for each tile**. A vector instruction for 64 pixels takes one
or two of these, depending on whether the card can issue both halves together.

**One ray alone.** Each voxel on it holds numbers that nothing else knows, so each has to be read.

| Way | Cost for each tile | Time (*estimate*) |
| --- | --- | --- |
| (b), 2 samples in each voxel | 250 to 292 · 1,2 · 128 samples | 5,8 to 6,8 ms, at half rate for 3D textures (*assumed*) |
| (a), the wave goes through all voxels that its tile touches | 59 pieces · 15 voxels · 10 instructions | 1,4 to 2,8 ms |
| Today's 3 samples in each cube, not exact | 59 · 192 samples | 1,7 ms |

**Pixels that share.** The integral is a smooth formula between projected edges. Any method pays for each edge that crosses a tile, plus one
formula for the tile. So the bound is not the number of voxels but the number of **edges in the tile**:

- A cube has 12 edges, and rays near them change formula. In a tile with voxels 4 pixels wide, a piece shows 50 formulas for 64 pixels. At 15
  pixels it is 12, and at 46 pixels 3,6 (*measured*).
- A round voxel has one edge, its circle, and its light goes to zero there with the square of the distance. No shape has fewer edges.

**Numbers stored with a brick.** No sums can make the cost independent of the number of voxels for all directions.

- For one camera, the integral over n³ voxels still depends on about n³ independent numbers. A fixed table would have to hold sums for every
  sequence of voxels that a line can take. Sums over pairs of layers, for example, take 9 times the memory to halve the reads.
- Chazelle proved for the related problem of sums over simplices in the plane that m stored sums leave
  [Ω(n/√m) operations for each question](https://www.cs.princeton.edu/research/techreps/694), if sums are only added. That is a related
  problem and not a proof for this one.
- The exceptions are densities with a closed formula: polynomials over the whole cube, functions of one coordinate (prefix sums, exact for slanted
  rays too, as `[G(x)]/dx`), and round voxels. Only the last describes arbitrary contents locally.

## 4. The questions, answered

### 4.1 Work shared by the 64 pixels of a tile, exactly

Let `d` be the ray's direction with length one, and `X` the place of a face from the camera. The ray meets the face at `X/dx`.

**Reading (a).** Summing by parts, each face adds (density before - density after) · X/dx. For all rays that cross the same faces,

    integral = A/dx + B/dy + C/dz,    A = sum over crossed x-faces of (jump · X), and so on

**Reading (b).** The density in a voxel is a sum of `x^l y^m z^n` with exponents 0 or 1. Integrating and adding by faces gives, for each axis, `1/dx`
times {1, dy/dx, dz/dx, dy·dz/dx²}. That makes **12 numbers for each amount**, for any number of voxels.

Both are identities. 206 rays through 15 voxels agreed to 2·10^-15 for (a), and 256 rays through 11 voxels to 5·10^-15 for (b).

What breaks it is the edges (pieces of 4³ voxels, *measured*):

| Width of a voxel in pixels | 4 | 8 | 15 | 24 | 46 | 86 | 150 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Voxels that a ray crosses | 5,9 | 5,9 | 6,1 | 6,0 | 6,1 | 6,0 | 6,1 |
| Different voxels in the tile | 33 | 18 | 12 | 9,6 | 7,8 | 7,1 | 6,6 |
| Face crossings common to all 64 rays | 0 % | 0 % | 10 % | 31 % | 57 % | 73 % | 85 % |

Weighted with the widths of the real tree, 26 % are common. This confirms that idea (1) of the brief wins less than twice.

The 12 numbers also lose precision when taken from the camera, as they grow with (distance/width)³. They need a point near the tile as their origin.

### 4.2 Absorption in groups, with a proven bound

Let a group have light E, dust δ (times the factor of the colour), and dust τ(t) in front of each place inside the group. With
`S = integral of e·(τ - δ/2)`,

    light that gets out = e^(-δ/2) · (E·(1 + δ²/24) - S),    relative error at most δ²/12 (to leading order)

*Proof:* `e^-x = 1 - x + R` with `0 ≤ R ≤ δ²/8` to leading order for |x| ≤ δ/2. The term δ²/24 is the value of R for evenly mixed gas, and the farthest
from it that R can be is δ²/12. This needs dust that is nowhere negative. The worst of 4.000 random groups reached 0,32 % at δ = 0,2, and the bound is 0,33 %.

- **Without S**, the error is up to δ/2, so groups would need δ < 0,01. Order does matter to first order, but only through the single number S.
- **With S**, δ up to 0,17 keeps the error under 0,25 %. Half a code is 0,43 % of the light at white and more in darker pixels.
- **Exponentials** are then needed once for each group instead of once for each cube.
- **Colours**: E and S are kept for the three kinds of light. Dust enters as one number, times 0,75, 1, and 1,33.

### 4.3 Shape of bricks, and which exist

Limit 1 code, σ = 0,8, voxels crossed by a ray and pieces in the list of a tile (*measured*):

| Unit that is split | From outside | Above the disc |
| --- | --- | --- |
| 4³ voxels, as now | 109 voxels, 41 pieces | 217 voxels, 89 pieces |
| 2³ voxels | 93 voxels, 74 pieces | 148 voxels, 128 pieces |
| 1 voxel | 102 voxels, 182 pieces | not finished in a minute |

Smaller units save up to a third of the voxels and add 1,4 to 1,8 times the pieces. **That is no way out.**

**Additive levels in blocks** (idea 4) change little: from 27 % fewer to 15 % more voxels than now, depending on the view, as most blocks have one voxel that
counts. They remove the borders between sizes. They only save work when single voxels are left out, which needs voxels that are cheap one by one, as in
section 5.

**Merging in depth** by averaging voxels along the axis closest to the view, or along one of a fixed set of directions, moves clouds sideways by up to a
quarter of a voxel, and they would jump when the direction switches. *Refuted.*

## 5. The idea that survives: soft voxels

### 5.1 The maths

Each stored number sits at the middle of its voxel, as now, but its amount spreads in a ball of R = 1,55 voxels instead of a cube:

    density at r from the middle:   (1 - r²/R²)^1,5
    integral along a whole ray:     (3π/8) · R · (1 - q²/R²)²

With the ray `(u, v, 1)` in the axes of the tile, `q²·(1 + u² + v²)` is a polynomial of second degree in u and v. So after taking out the factor
`(1 + u² + v²)^-2`, which all voxels share, **the footprint is exactly a polynomial of fourth degree: 15 numbers**. Polynomials add, so any
number of voxels that cover the tile become 15 numbers for each amount. 300 random balls agreed with their 15 numbers to 9·10^-12, or 3·10^-6 with 32-bit
numbers, out of 15.

The exponent 1,5 is the special choice. Half-integer powers give polynomial footprints without a root. The lowest one, 0,5, leaves a visible kink at the edge.

### 5.2 Which voxels exist

The tree stays, but levels add up. When a voxel is split, its eight smaller ones hold **differences whose sum is zero**. It follows that:

- Leaving a group of eight out never changes the total light or dust.
- Any choice of groups gives a density without borders, so nothing has to be blended between sizes.
- Each group fades in by one factor that depends on its need.
- The need is decided for eight voxels, not for 512.

Without the zero sum, leaving out faint differences made whole clouds 5 to 20 % too bright, because dense clumps are few and thin gas is common.

### 5.3 Depth

The dust of a tile is cut into 10 to 16 groups by planes across the ray. A ball that reaches through a plane is cut there, by

    share in front of z:  1/2 + (z(5 - 2z²)·√(1 - z²) + 3·asin z)/(3π),   z in half chords

A cut ball is not a polynomial, but it is smooth. Its value, slopes, and curvature at the middle of the tile describe it.

| Largest error of any pixel, in codes | Balls sorted by their middles | 6 groups | 10 groups | 16 groups |
| --- | --- | --- | --- | --- |
| In the disc | **1,7** | 0,16 | 0,09 | 0,08 |
| Above the disc | 0,23 | 0,13 | 0,08 | 0,02 |
| From outside | 0,12 | 0,15 | 0,07 | 0,03 |

These compare with the full integral of all balls as they overlap. Sorting whole balls is not enough around the camera.

### 5.4 What is left for each pixel (*measured*)

| View | Limit in codes | Balls in the list of a tile | Of these, edges that count (most in one tile) |
| --- | --- | --- | --- |
| In the disc, σ = 0,8 | 1 | 412 to 458 | 46 to 57 (111) |
| | 0,6 | 638 to 766 | 146 to 172 (322) |
| In the disc, σ = 1,1 | 1 | 689 to 727 | 176 to 300 (563) |
| | 2 | 336 to 360 | 60 to 66 (129) |
| Above, σ = 0,8 | 1 | 196 to 278 | 40 to 89 (231) |
| | 0,6 | 291 to 426 | 93 to 190 (486) |
| | 0,5 | 337 to 505 | 116 to 234 (597) |
| From outside, σ = 0,8 | 1 | 226 to 245 | 59 to 75 (100) |
| | 0,6 | 293 to 337 | 110 to 146 (207) |
| | 0,5 | 322 to 376 | 133 to 180 (239) |

- An edge counts if leaving it out could change more than 0,02 codes.
- For all but 0 to 8 balls that cover a tile, 6 numbers instead of 15 miss by less than 0,02 codes. Those few go with the edges.

### 5.5 Cost

| Part | Work | Source |
| --- | --- | --- |
| Ball with an edge in the tile | 18 vector and 9 scalar instructions, 2 scalar loads, no texture | *compiled* |
| Group of depth | 74 vector and 23 scalar instructions | *compiled* |
| Sorting out the tile's list | about 45 instructions for each 64 balls | *estimate* |

With E edges, G groups, and B balls in a list, a tile costs O(E + G + B/64) instructions of 64 pixels each. How many voxels lie behind a ball that covers the
tile no longer matters.

| Edges in a tile | Instructions | Time at 1 or 2 cycles each (*estimate*) |
| --- | --- | --- |
| 53 | 2.160 | 0,33 or 0,65 ms |
| 100 | 3.000 | 0,46 or 0,91 ms |
| 176 | 4.370 | 0,66 or 1,33 ms |
| 234 | 5.420 | 0,82 or 1,64 ms |
| 300 | 6.600 | 1,0 or 2,0 ms |

Not in that table, all *estimates*:

- **Making the numbers of the groups: 0,1 to 0,3 ms.** That holds only if balls covering 32×32 pixels are added up once for that area and handed down. Done for
  each tile alone it is about 0,5 ms.
- **Dust in front of stars: 0,1 to 0,2 ms**, from the same groups.
- **Memory** stays the same: four signed 8-bit numbers for each voxel.

### 5.6 What speaks against it

1. **The voxel is a soft ball on a grid, not a cube.** Reading (b) also spreads each number over its neighbours, only in another shape. Still, it changes what
   "the stored voxels" means.
2. **Six numbers for a tile are not a formula for each ray in the strictest sense.** With 15 numbers, balls that are not cut are an identity. For cut balls,
   and with 6 numbers, it is a series with a known remainder. No pixel takes anything from another pixel, but the numbers do belong to the tile. Rule 2 can
   be read either way.
3. **It is softer.** Waves of 3 voxels keep 49 % of their strength, against 68 % with trilinear cubes along an axis. Fitting the numbers so that the balls pass
   through the stored values repairs most of it (2,9 % of the spread remained).
4. **At the same limit, soft voxels are less exact** inside tiles, by 1,5 times in the mean (0,8 to 1,9). Over five runs at σ = 0,8, today's rule at 1 code was off by 0,22 codes in the
   mean. Soft voxels were off by 0,34 at 1 code, 0,25 at 0,7, and 0,20 at 0,5. Equal quality therefore needs a limit of 0,5 to 0,6, so 90 to 230 edges and
   0,4 to 1,6 ms.
5. **An even fog of balls is not quite even.** It ripples by 1,1 %, or 0,6 % seen straight along an axis, which is about 0,3 codes. For the largest voxels
   R = 2,07 lowers that to 0,24 %. They cover their tiles anyway, so this costs next to nothing.
6. **Density can fall below zero** where groups are left out: 0 to 2 % of the dust on a ray at σ = 0,8, and 18 % in one of two tiles at σ = 1,1. The bound of 4.2
   does not hold there. The generator has to limit this.
7. **Dense clouds are the worst case.** In a cloud where everything counts, 313 to 382 balls lie on a ray. Such tiles take several times the mean.
8. **The synthetic galaxy decides these numbers**, with only 2 or 3 tiles for each run. Real contents may differ by a factor of two.

## 6. Other ideas

| Idea | Exact | Work for each (pixel, cube) | Verdict |
| --- | --- | --- | --- |
| Two samples at (1 ± 1/√3)/2 of each voxel | (b), yes | 2 samples for each voxel, about 10 for a piece | Right for a reference image. Five times too slow |
| Faces summed by parts, 3 or 12 numbers | (a) and (b), yes | 3 or 12 multiplications for each group of common faces | At most 1,4 times. Good only for voxels over about 40 pixels |
| Sum over corners: `jump · max(0, s - max(X/dx, Y/dy, Z/dz))` | (a), yes | about 10 instructions for each corner with a jump | Elegant, but every corner in front counts. No gain |
| Loop over all voxels of a tile, data in scalar registers | (a), yes | about 10 instructions for each voxel of the tile | 1,4 to 2,8 ms, and lines where the view runs along the grid |
| Gradient inside each voxel instead of eight corners | its own reading | about 20 instructions, no texture | Cheap, but steps at every face |
| Polynomials or waves over a whole brick | yes | as many terms as contents, 6 instructions each | Too many terms for clouds |
| Sums along fixed directions stored with bricks | only on those directions | 1 sample | Clouds jump when the direction switches |
| Light of each cube as a small picture for this image | no | 1 sample | Cheapest of all, about 0,3 ms. Fills in between rays, so forbidden |
| Leaving out the 40 % of cubes that add under 0,1 % | no | 0 | Together they are up to 2 % of the light. Replace them by coarser voxels |

## 7. Ranking

1. **Move the scalar work out of the loop.** Certain, small, and useful whatever comes next. It cannot reach 1,2 ms alone, since vector instructions
   (0,9 to 1,9 ms) and samples (1,7 ms) remain.
2. **Groups of depth with E, S, and δ** (4.2). Proven, works with any voxels, and removes three exponentials for each cube.
3. **Soft voxels with numbers for a tile** (5). The only idea here that gets near the target while each pixel keeps its own integral. It needs the
   owner's yes to 5.6, points 1 and 2.
4. **Splitting by eight voxels with differences that add up to zero** (5.2). It removes borders between sizes by construction. Worth little without 3.
5. **Faces shared by a tile** (4.1), only for voxels wider than about 40 pixels, if cubes have to stay.

**If cubes with reading (b) have to stay, I found no exact way under 1,2 ms.** The number of voxels on a ray would have to fall by five times.

### The next test

Before any shader: take the real densities of one view, turn them into soft voxels on the processor, and compare the image with an exact one of today's voxels.
The idea fails if the mean number of edges that count is over about 150 in a tile at equal quality, or if the image looks softer. After that, one frame on the card with
100 edge balls and 10 groups in each tile, filled with random numbers, shows whether an instruction takes one cycle or two.

## 8. How far to trust this

- **Proven or checked to rounding:** 3 and 12 numbers for faces, 15 for balls, the footprint, and the bound for groups.
- **Measured on synthetic gas:** all counts of balls and all errors in codes.
- **Not tested together:** I tested the numbers for a tile and the cut groups apart. No program yet draws a whole image with both.
- **Estimated:** all times. I assumed half rate for 3D textures and found no source for this card.
- **Mistakes found on the way:** my first synthetic galaxy had voxels five times too wide on the screen, and my first soft voxels held almost no dust at the largest
  size. All tables above come from runs after both were fixed, except the dense cloud in 5.6, a separate test.
- **Bias in the comparison:** the generator for cubes does not keep the mean when it splits, so errors in the mean brightness favour soft voxels. I therefore compare only structure inside tiles.

Sources opened: AMD's [slides on RDNA](https://gpuopen.com/wp-content/uploads/2019/08/RDNA_Architecture_public.pdf) (a scalar unit beside each SIMD, and waves of 64 by
issuing twice; they describe the first RDNA, not this card), Chazelle's
[abstract](https://www.cs.princeton.edu/research/techreps/694), and Matej and Lewitt on
[round volume elements](https://www.osti.gov/biblio/207910) in medical imaging (1996), where such voxels have long been used instead of cubes. I found the shared
polynomials in none of these, but did not search for them thoroughly.

Programs, all in `/home/faye/.cache/jord/gas-ideas`: `rays.py` (real trees), `closed.py` (faces), `check.py` (15 numbers and the bound), `ball.py` and `sharp.py`
(shape of the ball), `cut.py` (rules for cubes), `soft.py` and `depth.py` (soft voxels), `balls3d.py` (dense cloud), `neg.py` (density below zero),
`kern2.cl` (compiled loops). `share.py` and everything in `old` are superseded.
