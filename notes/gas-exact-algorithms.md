# Drawing gas exactly: which algorithms are fast enough

Research of 24/12/2026 for `gas-drawing-brief.md`.

**How to read this.** *[opened]* marks a claim whose source I opened. *[abstract]* means that I read only its abstract. *[estimate]* is my own arithmetic, *[derived]* my own mathematics, and *[tested]* a small processor test of mine on **invented** voxels (section 6). Nothing ran on the graphics card.

## 1. Result

1. **I found no published method that is exact, gives each pixel its own ray, and draws this scene in 1,2 ms.** The exact ones (EVER, Radiant Foam, Radiance Meshes) still visit every cube on every ray. They gain speed from fewer cubes and fewer pixels, not from a cheaper sum.
2. **Rays cannot share sums exactly.** Two rays from one camera meet only at the camera, so no stretch of one is a stretch of the other. Fast Radon and beamlet methods share sums by bending lines onto a grid.
3. **The present pass is probably held back by scalar work, not by gas.** 280 scalar instructions for each (wave, cube) pair need 2,5 ms by themselves *[estimate]*. Most of that work is the same for all tiles and can be done once for each cube.
4. **The present sampling is probably not exact either.** One sample for two voxels was wrong by 0,7 to 7 % per stack of 24 voxels *[tested]*, where about 0,4 to 1 % is allowed.
5. **Build first: the same loop, made lean (candidate A).** It keeps every rule of the brief. I expect 0,9 to 2,2 ms, so it may miss 1,2 ms in the heaviest views.
6. **The only clearly cheaper idea breaks rule 2 as written (candidate B):** exact rays at 16 places of a square, joined by a polynomial with a checked error. I expect 0,7 to 1,4 ms. Only the owner can allow it.

## 2. The numbers used

### The scene

| Name | Meaning | Value |
| --- | --- | --- |
| P | Pixels | 3,69 million |
| C | Cubes on a ray | 26 to 50 (brief) |
| M | (Tile, cube) pairs | 3,4 million (brief), so 218 million lanes |
| S | Layers of voxels on a ray, along its main axis | 74 to 145 |
| w | How many pixels wide a voxel looks | mostly 4 to 60 (brief) |

S comes from the table in `gas-design.md`, measured with an earlier prototype. There, 65 to 87 % of the voxels on a ray look wider than 8 pixels. S/C is about 3 rather than 8, because many entries in the lists are eighths of a brick, 4 voxels wide.

A ray crosses about 1,8 voxels for each layer, on average over all directions *[derived]*: 133 to 261 voxels.

### The card, for each millisecond

| Resource | Rate | From |
| --- | --- | --- |
| Vector instructions, for one lane | 12,2 billion | 4.096 lanes × 2,97 GHz. Two at once are possible, but not counted |
| Scalar instructions | 0,38 billion | 128 scalar units. Two for each compute unit: [AMD, Hot Chips 2025](https://hc2025.hotchips.org/assets/program/conference/day1/8_amd_pomianowski_final.pdf) *[opened]* |
| Bilinear samples, 2D | 0,73 billion | [730,3 GTexel/s, 256 units](https://www.storagereview.com/review/asus-prime-amd-radeon-rx-9070-xt-and-rx-9070-review) *[opened]* |
| Linear samples, 3D | 0,365 billion | Half of 2D, by [a developer's notes](https://sites.google.com/site/doreturnend/hardware/hardware_gpu/hardware_gpu_amd) that name no generation *[opened]*. **Not confirmed for RDNA 4** |
| Loads of 32 bits | 6,1 billion | 32 for each clock and unit on [RDNA 1](https://gpuopen.com/wp-content/uploads/2019/08/RDNA_Architecture_public.pdf) *[opened]*. Assumed the same here |
| Pixels written by the rasteriser | 0,19 billion | [190,1 GPixel/s](https://www.storagereview.com/review/asus-prime-amd-radeon-rx-9070-xt-and-rx-9070-review) *[opened]*. Blending 16-bit floats may be slower |

`exp`, `rcp`, and `log` [run at a quarter of the rate](https://gpuopen.com/learn/rdna-performance-guide/) *[opened]*.

### Checking these rates against the present pass

| Resource | Arithmetic | Time alone |
| --- | --- | --- |
| Scalar | 3,4 M × 280 / 0,38 G | **2,5 ms** |
| Vector | 3,4 M × 105 × 64 / 12,2 G | 1,9 ms |
| Texture | 3,4 M × 64 × (2 to 4) / 0,365 G | 1,2 to 2,4 ms |

They overlap in time, so 2,5 ms is the floor. Measured are 3,2 to 4,5 ms, which is 55 to 78 % efficiency. **Below, "ideal" is the slowest resource alone, and "expected" is that divided by 0,78 to 0,55.** Texture is close behind, so relieving the scalar units alone helps only until that limit.

**The budget.** 1,2 ms at 65 % efficiency leaves, for each (tile, cube) pair: 44 vector instructions, 87 scalar ones, and 1,3 samples in 3D or 2,6 in 2D for each pixel. Any method that treats all pairs has to fit that.

### The allowed error

Half a step of 8 bits is about 0,43 % of the light of a bright pixel, and more in dark ones, for a display curve with power 2,2 *[derived]*. My test stacks are 24 voxels deep, so a ray has 3 to 6 of them. One stack may then be wrong by about 0,75 to 1 % if the errors of stacks are independent, and by 0,43 % if they all add up.

## 3. Two facts that decide between methods

### Reading (b) is very smooth on the screen, reading (a) is not

Projecting box splines gives box splines again. For voxels with linear interpolation (reading b), the picture is one with three directions, each counted twice: [Entezari, Nilchian, and Unser 2012](https://cibm.ch/wp-content/uploads/06172241.pdf) *[opened]*. It therefore consists of polynomials of degree 4 whose first two derivatives have no jumps *[derived from their continuity formula, for parallel rays]*. Reading (a) has each direction once: flat facets with creases along every edge of a voxel. These creases are the visible cubes.

There is one weak spot. When a ray is square to an axis of the grid, two of the directions fall together, and creases return. This happens on three great circles across the sky. The test shows it: for smooth voxels, the polynomial of candidate B errs 4 to 15 times as much along an axis as in other directions.

### Dust can be handled once for each cube

*[tested]* 40 cubes on a ray with random light and dust, error of the pixel as median / 99th percentile:

| Optical depth of the ray | Even mix in each cube | Plus one correction term | Even mix in groups of 5 cubes |
| --- | --- | --- | --- |
| 0,5 | 0,02 / 0,10 % | 0,000 / 0,004 % | 0,33 / 1,3 % |
| 2 | 0,10 / 0,50 % | 0,009 / 0,08 % | 1,6 / 6,8 % |
| 5 | 0,29 / 1,8 % | 0,08 / 1,2 % | 5,1 / 24 % |

The correction is light minus the sum of e · (dust before it inside the cube). Cubes with an optical depth above about 0,3 need absorption for each layer. **Grouping several cubes without order is not exact**, even for moderately thin dust.

## 4. Serious candidates, ranked

| | Method | Exact for (a) | Exact for (b) | Ideal | Expected | Within the rules |
| --- | --- | --- | --- | --- | --- | --- |
| A | Lean loop, one 2D sample per layer, bounds | no | within a bound | 0,7 to 1,2 ms | 0,9 to 2,2 ms | yes |
| B | Exact rays at 4×4 nodes, polynomial between | no, creases | within a checked error | 0,6 to 0,8 ms | 0,7 to 1,4 ms | **not rule 2** |
| C | A with the rasteriser and blending | no | within a bound | 0,5 to 1,1 ms | 0,7 to 1,9 ms | yes |
| D | Every voxel on every ray, uniform cubes | **yes** | no | 0,9 to 1,6 ms | 1,2 to 3,0 ms | rule 3 at risk |
| E | Every voxel on every ray, two Gauss points | no | **yes** | 2,7 to 5,3 ms | 3,4 to 9,6 ms | too slow, but the reference |

All times are *[estimate]*. They leave out making the lists. They also leave out the second lookup where a cube blends with the larger one around it, which adds samples in proportion to the share of such cubes.

### A. Lean loop with one sample per layer

**How it works.**

1. Once for each frame, a pass writes 64 bytes for each visible cube: its planes relative to the camera, where its samples are, its factors for light and dust, and how it is to be sampled.
2. Each tile goes through its ordered list as now, but reads only that record.
3. Inside a cube, a ray takes one *bilinear* sample where it crosses each plane of voxel corners along its main axis, with the trapezoid rule. The first and last partial layers get their exact length.
4. For this, bricks lie in 2D array images, one for each of the three axes. The idea of rays through pixel centres with samples on slices is [shear-image order](https://www.sciweavers.org/node/143867) *[abstract]*, 2003.
5. Dust is applied once for each cube, with the correction term above and polynomials instead of `exp`.
6. A bound chooses the sampling: every second layer for cubes too faint to matter, every layer normally, and exact Gauss points where the bound is broken.

**The bound** *[derived, and tested on 200.000 random layers without a violation]*. With slopes a and b of the ray for each layer, the error of one layer is at most

> (|ab|·Dxy + |a|·Dxz + |b|·Dyz)/6 + (|a|·Dxx + |b|·Dyy)/8 + |ab|·Dxyz/12

where D are the largest second and third differences of the samples nearby. A brick can store these when it is made. The typical error is a tenth of the bound, so a strict bound will choose Gauss points too often.

**Exact?** For (b) within that bound. For (a) no.

**Complexity.** O(cubes + M + P·C + P·S).

**Arithmetic.**

- Vector: 218 M × 9 to find which cubes are met, P·C × 46 for each cube, P·S × 8 for each layer: 2,0 + (4,4 to 8,5) + (2,2 to 4,3) = 8,5 to 14,7 billion, or 0,70 to 1,21 ms.
- Texture: P·S = 273 to 535 million bilinear samples, or 0,37 to 0,73 ms. The same samples in the present 3D image would take 0,75 to 1,47 ms and become the limit.
- Scalar: 3,4 M × 40, or 0,36 ms.

**Needs.** The table for cubes, three 2D arrays (573 MB instead of 191 MB), three times the writes for new bricks, and stored bounds.

**What kills it.**

- 46 and 8 instructions are my guesses. The heaviest view stays above 1,2 ms unless the compiler issues two instructions at once.
- Too many cubes may need Gauss points.
- Where the main axis changes, the two samplings differ slightly along a line. It stays invisible only while each is within its bound.

### B. Exact rays at nodes, with a polynomial between them

**How it works.**

1. Cubes whose voxels look at least 8 pixels wide are drawn for squares of 8, 16, or 32 pixels, at most as wide as a voxel.
2. In each square, 4×4 rays at Chebyshev points are integrated exactly, with two Gauss points for each voxel crossed.
3. The integral on the screen is a smooth function (section 3), so a polynomial through these 16 values gives it at every pixel.
4. Narrower voxels are drawn for each pixel as in A. Wide cubes between two narrow ones form a group with its own polynomials, so the order stays right.
5. Squares whose bound is broken, mainly near the three great circles, are drawn for each pixel.

**Exact?** For (b) only within the checked error, for (a) no. *[tested]*, largest error among 64 pixels of a tile, for one stack:

| Voxel width against the square | Smooth voxels, median / 95th percentile | Rough voxels |
| --- | --- | --- |
| Same | 0,13 to 0,51 / 0,64 to 0,95 % | 0,34 to 0,68 / 0,88 to 1,5 % |
| Twice | 0,01 to 0,12 / 0,10 to 0,45 % | 0,04 to 0,19 / 0,16 to 0,62 % |

**Complexity.** O(cubes · nodes + tiles · C + P · groups) for wide voxels, plus A for narrow ones.

**Arithmetic**, for w spread evenly on a logarithmic scale from 8 to 60:

- 11 % as many rays as pixels remain for wide voxels.
- Seen from inside the disc, that makes 175 million 3D samples (0,48 ms) and 84 million 2D ones (0,11 ms).
- Vector: 2,6 billion for nodes, 2,3 for narrow voxels, 2,3 to join cubes at nodes, and 2,1 for 8 groups in each pixel: 9,3 billion, or 0,76 ms. From outside it is 7,0 billion, or 0,57 ms.

**What kills it.**

- **Rule 2 forbids "drawing at a lower resolution and filling in between", and this is that.** The difference to the forbidden version is a checked error, not a different principle.
- It gains only a factor of 1,2 to 1,6 over A, because narrow voxels still need every pixel.
- It is by far the most code.

**Why the 4×4 version showed lines** *(from reading `glow.glsl` and `gather_gas.comp`, not tested)*. The light of large voxels *alone* ends sharply where small ones begin. Interpolating smears this edge, while the small voxels beside it stay sharp, so the two no longer add up. Even mixing within 16 distances adds the errors of section 3. B avoids both only if the change from wide to narrow is itself smooth.

### C. Rasteriser with blending

**How it works.** Each cube is drawn as a box, front to back, by a mesh shader or by instances. The fragment shader finds entry and exit, integrates as in A, and blends. The octree order from the camera's place holds for all pixels, so one order serves the whole image. Coloured dust needs the second source of dual-source blending. [Radiance Meshes](https://arxiv.org/pdf/2512.04076) *[opened]* do this for tetrahedra of constant density and found hardware clearly faster than tiles in software. [SVRaster](https://arxiv.org/pdf/2412.04459) *[opened]* does it in tiles for sparse voxels.

**Exact?** As A.

**Arithmetic.** P·C = 96 to 184 million fragments / 0,19 G = 0,5 to 1,0 ms in the blending units at their peak. The vector work is that of A without the search for cubes, 0,54 to 1,05 ms.

**What kills it.**

- Blending is the known bottleneck: [VR-Pipe](https://arxiv.org/pdf/2502.17078) *[opened]* measured it for volumes.
- Mesa [turns off an optimisation of the blending units, RB+,](https://lists.freedesktop.org/archives/mesa-dev/2016-November/136648.html) for dual-source blending *[opened, from 2016; I did not check today's source]*. The [Vulkan specification](https://docs.vulkan.org/spec/latest/chapters/framebuffer.html) allows fewer attachments with it *[opened]*. This card has one, by `vulkaninfo`.
- 16-bit floats round at each of 50 blends.
- It needs a graphics pipeline, which the engine does not have, and stars still need their dust from another pass.

### D. Every voxel on every ray, uniform cubes

**How it works.** Within each cube, the ray steps from voxel face to voxel face, reads 32 bits, and adds density × length.

**Exact?** Yes for (a), to float rounding.

**Arithmetic.** 490 to 962 million voxels × 10 instructions, plus 6,4 to 10,5 billion for cubes: 0,92 to 1,65 ms. Loads take 0,08 to 0,16 ms, if they hit the cache. That is surprisingly close to A.

**What kills it.** Rule 3. The creases of section 3 stay for voxels of 4 to 60 pixels. Density steps themselves show only when looking along an axis.

### E. Every voxel on every ray, linear densities

**How it works.** A trilinear voxel is a cubic polynomial along a ray, and two Gauss points integrate it exactly. [Miranda and Celes](https://www.maxwell.vrac.puc-rio.br/28921/28921_4.PDF) *[opened]* use this in hexahedra. Simpson's rule needs as many, as neighbours share a point.

**Exact?** Yes for (b), up to the card's 8 bits of fraction in sample places (`vulkaninfo`).

**Arithmetic.** 0,98 to 1,93 billion 3D samples / 0,365 G = 2,7 to 5,3 ms.

**Use.** It is the reference picture for every other method.

## 5. What does not work here

| Method | Why not |
| --- | --- |
| [EVER](https://arxiv.org/pdf/2410.01804) *[opened]* | Exact for uniform ellipsoids, but 36 frames/s at 720p on an RTX 4090. Its difficulty is overlapping shapes, which a grid does not have |
| [4EVER](https://arxiv.org/pdf/2611.37956v1) *[opened]* | The same in tiles, 252 frames/s on an RTX 4090. Exact only for the nearest fragments |
| [Radiant Foam](https://arxiv.org/pdf/2502.01157) *[opened]* | Exact for uniform cells, over 300 frames/s in some scenes on an RTX 4090. For a grid it becomes D |
| SVRaster's own integration | Evenly spaced samples in each voxel, so not exact. 121 frames/s on an RTX 3090 Ti at 1 to 1,6 megapixels. Its ordering is what `list_gas.comp` already does |
| Projected cells, [coherent projection](https://sciweavers.org/node/196592) *[abstract]* | All cells look alike only for parallel rays. In perspective each voxel has its own outline: millions of small polygons |
| Shear-warp | Resamples twice, so no pixel has its own ray. The paper's file would not open |
| Splatting by differences and prefix sums: [polygon kernels](https://cs.uwaterloo.ca/~thachisu/dkdps.pdf), [Laplacian splatting](https://laplaciansplatting.mpi-inf.mpg.de/laplacian_splatting.pdf) *[both opened]* | Adds, but cannot absorb in order: one prefix sum for each thin group of depths. Creases number about 16/w for each pixel and cube *[derived]*, so some 130 to 250 million scattered writes. Laplacian splatting is also approximate |
| [Branchless distance-driven projection](https://pmc.ncbi.nlm.nih.gov/articles/PMC5761753) *[opened]* | Averages over a pixel's area instead of following its ray, one slab at a time. Loses precision in running sums and in 8-bit sample places |
| Fast [John transform](https://arxiv.org/pdf/2501.13664), [beamlets](https://library.slmath.org/books/Book46/files/03donoho.pdf) *[both opened]* | Lines are replaced by chains on the grid, up to about a voxel away. At w = 60 that is 60 pixels |
| Sums along the three axes | Exact for (a), at two loads for each column of voxels that a ray passes. Costs less than D only when the ray moves aside by under about 0,75 voxels for each layer *[derived]*. No gain on average |
| Voxel order of the tile's middle ray, with each pixel's own distances to the planes | My own idea, exact on paper wherever the order is the same. **Refuted** *[tested]*: errors of several hundred percent and more in one tile of twenty, as places far outside a voxel are used where a ray runs nearly along a face |
| Pre-integration tables | They are for curves from density to colour. Here light and dust are stored directly, and short formulas exist |
| [Adaptive Simpson](https://www.impa.br/~lhf/ftp/papers/sib2015.pdf), [analytic ray splitting](https://www.cs.cit.tum.de/fileadmin/w00cfj/cg/Research/Publications/2021/Analytic_DVR/AnalyticDvr-ExtendedVersion.pdf) *[both opened]* | Right idea, but the first estimates its error from samples and so can miss, and the second took 156 ms at 1920×1080. A stored bound (A) replaces both |
| Dropping faint cubes | 40 % of 40 cubes at up to 0,1 % each can add up to 1,6 %, above the allowed 0,43 %. They may be sampled more coarsely, not dropped |
| Order-independent transparency | Approximate by design. Section 3 shows the error of ignoring order |
| Ray tracing hardware | Finds cubes, which the lists already do, and adds nothing to the integral. [Eight box tests per clock and unit](https://old.chipsandcheese.com/?p=35892) *[opened]*. At some 50 nodes for each ray it takes about 1 ms *[estimate]*, plus rebuilding its tree every frame |

**Seams between sizes** are a question of what the data mean, not of drawing. [TB-AMR](https://www.sci.utah.edu/~feng/assets/papers/TBAMR-Eurovis.pdf) *[opened]* interpolates across levels without cracks for neighbours that differ by one level, as they do here. Every method above can draw such a field, or the present blend with the larger cube.

## 6. My tests

Processor only, one thread for each test, under a minute each. The field has 24³ voxels with random corner values that vary by 30 %, once raw ("rough") and once smoothed ("smooth"), fading to zero at the outside. An exact integral is the reference. The table has the largest error among the 64 pixels of a tile, as median / 95th percentile over tiles, for w from 4 to 60:

| Sampling along the ray | Samples per layer | Smooth | Rough |
| --- | --- | --- | --- |
| One for two voxels, as now | 0,5 | 0,7 to 2,1 / 2,4 to 4,7 % | 2,8 to 7,2 / 6,9 to 11 % |
| One in the middle of each | 1 | 0,2 to 0,6 / 0,6 to 1,2 % | 0,6 to 1,4 / 1,5 to 2,8 % |
| Bilinear at each plane (A) | 1 | 0,35 to 0,75 / 0,9 to 1,9 % | 0,8 to 1,8 / 2,0 to 5,1 % |

About 0,75 to 1 % is allowed for a stack. So A passes typically for smooth voxels and fails for rough ones without its Gauss points.

**What these tests cannot say.** Real bricks may be smoother or rougher than both fields. They are cut where detail would show, which should favour smooth ones. That is the first thing to measure.

## 7. What to build first, and how it could fail

### First: A, in three steps that each can refute it

1. **On the processor, with real bricks.** Save the bricks of the four usual views once. Integrate some thousand rays exactly (E) and with A. *Refuted if, with at most 20 % of the cubes on Gauss points, the 99th percentile of the difference is above half a display step.* The same data judge the present sampling.
2. **On the card, one small change.** Move the work that depends only on the cube into a table written once for each frame, and change nothing else. My arithmetic predicts a floor of about 1,9 instead of 2,5 ms, so about a quarter less time. *Refuted if it saves less than a tenth. Then scalar work is not the limit.*
3. **On the card, one dispatch.** Time bilinear samples from a 2D array against linear ones from the present 3D image, with the same places. *Refuted if 2D is less than 1,5 times as fast. Then three copies of all bricks are not worth their memory.*

Single frames are enough for steps 2 and 3.

### Second: B, only if the owner allows it

The question for the owner: may a pixel be computed from 16 exact rays around it, if the result is provably within half a display step of its own ray?

**Smallest test.** The bricks saved for step 1, on the processor. *Refuted if more than a quarter of the squares with wide voxels break the bound, or if any line shows in the difference to the exact picture, amplified 50 times.*

If neither reaches 1,2 ms, what remains is fewer cubes on each ray, which is a question for the rule that cuts them, not for drawing.

## 8. What I could not verify

- The speed of 3D and 2D filtering, blending of 16-bit floats, and loads on RDNA 4. No measurement found, and AMD's RDNA 4 manual did not open as a file.
- Novins and Arvo, *Controlled precision volume integration* (1992): known only through [Weiss and Westermann](https://www.cs.cit.tum.de/fileadmin/w00cfj/cg/Research/Publications/2021/Analytic_DVR/AnalyticDvr-ExtendedVersion.pdf), who say that it derives error bounds for trilinear data without a colour curve. That is this case, so the paper is worth finding.
- Marchesin and de Verdière, on exact rays through data of mixed resolution (2009): the file did not open.
- How w is spread. I assumed an even spread on a logarithmic scale for B.
