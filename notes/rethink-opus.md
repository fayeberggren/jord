# Rethinking gas: voxels that know where their gas came from

Research of 24/12/2026 for `brief-rethink.md`, by the "opus" agent.

*[measured]* comes from my programs in `/home/faye/.cache/jord/rethink-opus/`, which ran on the processor and count their own work. *[estimate]* is my arithmetic. Every linked source was opened. "Steps" are the 255 steps of a display, and "off by" is the root of the mean square. **Nothing ran on a graphics chip, so every time is an estimate.**

## 1. Result

1. **The gas itself is the problem, more than the drawing.** I found no way to draw clouds made of ever smaller random clouds, as now, truthfully in the time. On a view through the disc, 25 voxels made for each pixel still left the picture 1,8 steps off *[measured]*.
2. **The way out is another kind of voxel.** Today a voxel holds how much gas there is. It should hold *where its gas came from*: its place in the undisturbed gas, before anything pushed it. How dense that gas was follows from lines of numbers, and a **running sum** along each line gives the exact amount between any two places in one subtraction, however much detail lies between them.
3. **Such voxels can be wide and still show detail one pixel wide.** In a nebula with strong contrast, voxels 8 pixels wide and 16 long were off by 1,1 steps *[measured]*, at about 1 ms *[estimate]*. Ordinary voxels, which hold the mean, were off by 16,5 *[measured]*.
4. **It fits the planned step.** "Each event is a map that keeps the mass" is exactly what such a voxel stores. Wide voxels are so few that they could be made anew for every image, with nothing stored, loaded, or popping in.
5. **It does not solve the hardest view alone.** Along the disc of a galaxy, a ray met 470 to 660 of these voxels, and the picture was still 1,6 steps off *[measured]*. That is several times over budget. A second idea, adding rays up by *size* instead of by distance, would bring it to the edge of the budget *[estimate]*. It needs a decision from the owner (section 3, B).

**Next step:** put one real event (a bubble) into such voxels on the processor, and show the owner a picture. The look is the largest open question.

## 2. The problem, from the outcome

A pixel needs three numbers: the light along its ray, dimmed by the dust in front of it. It does not need to know where along the ray anything is, except which dust is in front of which light.

### What a ray has to know

If a ray adds up many unrelated clumps and leaves out the unevenness inside each voxel, the errors add like a random walk. To be off by no more than a share ε, it has to visit about **(a/ε)²** voxels, where a is how uneven the gas is inside a voxel. With a = 0,5, that is 280 voxels for 3 %, 2.500 for 1 %, and 13.500 for half a step (0,43 %) *[estimate]*. The law ignores that nothing is smaller than a pixel, so the last number is an upper end. Measured errors fell somewhat faster (548, 699, and 966 voxels on a ray left 3,2, 2,5, and 1,8 steps), since narrower voxels also leave out less. None of this depends on how voxels are stored, sorted, or drawn. Only three things escape it: sums that are known without a visit, visits that many pixels share, and gas without unrelated clumps.

Real gas offers no discount. Diffuse gas is about equally uneven at every size [from 50 parsecs down to 0,01](https://arxiv.org/pdf/1605.08360). I had hoped that lumpy gas would be cheaper, since the mass of real clouds sits on a set of [dimension 2,2 to 2,4](https://arxiv.org/pdf/2012.02230). **Refuted:** gas of dimension 2,4 needed 360 voxels for each pixel and was still 3,8 steps off *[measured]*.

### Why a ray meets 37 cubes

That number is geometry, and tuning cannot get far below it. I counted the cubes of a tree that is fixed in the world *[measured]*:

| Cubes look at most | For each doubling of distance | From 10 to 20.000 parsecs |
| --- | --- | --- |
| 517 pixels wide | 5,2 | 57 |
| 1.020 | 3,2 | 35 |
| 2.793 | 1,8 | 19 |

### Assumptions, and what happens without them

| Assumption | Without it |
| --- | --- |
| A voxel holds an amount | It holds a place of origin, and detail costs nothing (A) |
| A large voxel is a cube fixed in the world | Its side walls point at the eye. A ray stays in one column, and no cube has to be found, cut, or sorted (A, B) |
| Voxels are stored | Few enough can be made for each image. No pool, no loading (A, partly B) |
| Generating and drawing are separate | The generator answers for a stretch of a ray instead of for a place (A, C) |
| A ray visits things in order | Putting pieces behind each other can be grouped freely, so runs of wide voxels can be joined first (B) |
| Each pixel starts from nothing | A voxel 32 pixels wide is worked out once, not 1.024 times (B). This touches rule 2 |

## 3. Designs

One millisecond of the card is about 3.300 instructions or 200 flat samples for each pixel *[estimate, from the rates in `gas-exact-algorithms.md`]*. Gas has 2,3 ms. At the 55 to 78 % that the present pass reaches, that leaves 1,3 to 1,8 ms of ideal time.

### A. Voxels that know where their gas came from (recommended)

- **Generated:** the undisturbed gas is a smooth disc times a few stacks of layers in different directions. A line of random numbers says how dense each layer is, with all sizes of detail down to the smallest. The stacks are added, not multiplied, as a product has no running sum. Events and shear then move and bend everything.
- **Voxel:** three numbers for the place of origin, one for how much the gas was squeezed, and the smooth amounts of starlight.
- **Large voxel:** the same numbers, further apart. Nothing is averaged away. How narrow voxels must be follows from how sharply the gas is *bent*, not from its detail.
- **Ray:** in each voxel it knows its place in a stack where it enters (p) and leaves (q). The gas between them is (S(q) − S(p)) / (q − p) times the length, where S is the running sum. The mean over the width of a pixel is exact in the same way, with the sum of S.
- **Why it looks like gas:** where a ray runs along a bent layer, a thin thread appears. Real threads arise the same way: cold gas is [mostly in sheets that look like filaments from the side](https://arxiv.org/pdf/1602.07604), and those of the Cygnus Loop are [wavy sheets seen edge-on](https://arxiv.org/pdf/astro-ph/0106378).
- **Rules:** each pixel has its own ray, and everything on it counts, including what is smaller than a pixel. Nothing is sampled, filled in, or taken from earlier images. It needs one reading: a voxel may say *which* gas is there instead of *how much*. For the disc it also needs B's.
- **Complexity:** O(corners · events there + pixels · voxels on a ray · stacks).

### B. Voxels that point at the eye, added up by size

- **Voxel:** a cell between four rays, with values at its corners, cut into eight where hidden detail would show. Made for each image from the larger ones.
- **Large voxel:** the same, wider. Since rays run along its walls, columns of voxels line up with the image.
- **Ray:** none for wide voxels alone. Each square of the image joins runs of voxels between two narrower ones at the corners of the voxels, then hands the result to its four quarters. A pixel gets a few joined pieces instead of all voxels.
- **Rules:** this gives the same number as each pixel going through the same voxels alone, within 0,02 steps *[measured]*. But it does work out wide voxels at fewer places than there are pixels, and spreads the result as the voxel itself is spread. **Rule 2 can be read as forbidding that,** as it did for the 4×4 squares. The difference is that there is a check in the middle between corners, which makes the lattice finer wherever the sum is off. Only the owner can allow it. Without it, B costs hundreds of samples for each pixel.
- **Complexity:** O(voxels + squares · joined pieces), not O(pixels · voxels on a ray).

### C. Gas made of waves

- **Voxel:** a large cell of space with a list of waves. **Large voxel:** the same list without waves shorter than a pixel.
- **Ray:** the sum of a wave along a line has a formula, and is nearly zero unless the wave stands across the ray. So a ray passes 256 pixels of depth at the cost of some 32 waves, instead of 256 voxels. The idea comes from [volume rendering in the frequency domain](https://graphics.stanford.edu/papers/fvr) (abstract read).
- **Rules:** none broken, and every voxel counts exactly.
- **What kills it:** sums of waves look like fog, without sharp edges, and cannot express dust in front of light inside a cell. I estimate 2.000 to 8.000 instructions for each pixel.

### D. Gas made of bodies with exact shadows

- **Voxel:** a soft ellipsoid, whose sum along any ray has a formula. **Large voxel:** one ellipsoid with the mass, middle, and spread of its parts. **Ray:** the sum over all bodies it meets.
- **What kills it:** to look smooth, bodies must overlap, so a ray meets about 7 where a grid needs one sample *[estimate]*, and they have to be sorted. Good for a few separate things, too dear for a disc.

### Cost for each pixel in a hard view

Flying costs the same as standing still for A and B, as nothing is kept.

| | On a ray | Corners made | Reads or additions | Ideal time *[estimate]* | Off by *[measured]* |
| --- | --- | --- | --- | --- | --- |
| A, nebula alone, without the disc behind it | 64 | about 1 | 192 reads | 1,0 ms, and 0,1 for making | 1,1 steps |
| A, along the disc, all sheets | 664 | 17,7 | 1.992 reads | 10 ms | 1,6 |
| A and B, along the disc | 664 | 17,7 | 293 reads, the rest by size | 1,5 ms, and 1,6 for making | 1,6 to 2,0 |
| The same, no bends below 100 parsecs | 472 | 3,8 | 235 reads, the rest by size | 1,2 ms, and 0,3 for making | 1,6 to 1,9 |
| B, along the disc | 699 | 11,5 | 26 additions | 1,0 to 2,2 ms | 2,5 |

- **A and B together** were not built. Detail under 8 pixels is read only where a ray runs nearly along a layer, since it cancels out elsewhere. The rest would be added by size. The errors are those of the two parts, combined by me.
- **Making a corner** is counted as 300 instructions (A) or as 3 values of noise at 70 to 200 each (B). Real events may cost ten times that, which a nebula could pay and a disc could not.
- **Bytes:** B writes about 340 MB for each image and has to work tile by tile to stay in the cache. A needs about 60 MB in the nebula, and 38 MB for its lines.
- **The errors of A and B along the disc cannot be compared,** as their gas differs. In A's two disc scenes, ordinary voxels would be off by 4,9 and 7,1.

## 4. How I tried to break them

All references are sums in small steps, of an eighth of a pixel to one pixel. Halving the step of B's changed nothing (1,821 steps off either way).

**A, nebula** (`sheets2.cpp`). 1.024 pixels deep, mean optical depth 1,2, three stacks, detail from 128 pixels to one. Ordinary voxels were off by 16,5 at every width:

| Voxels | On a ray | Off by / 99 % below / most |
| --- | --- | --- |
| 32 pixels wide | 32 | 3,6 / 10,8 / 26 |
| 16 | 64 | 1,7 / 6,3 / 14 |
| 16, cubic between corners (768 reads, about 4 ms) | 64, each in 4 parts | 0,35 / 1,3 / 2,9 |
| 8 wide, 16 long | 64 | 1,1 / 3,7 / 10 |
| 8 | 128 | 0,5 / 1,8 / 4,9 |

- **What broke it: small bends.** With bends down to 25 pixels instead of 100, voxels 8 pixels wide were off by 1,7 instead of 0,5, and those 4 wide by 0,6. For an error of half a step, a voxel may be a sixth to a twelfth as wide as the smallest strong bend.
- **Errors are mostly shifts, not losses.** A thread stays sharp but sits slightly aside. With voxels 16 pixels wide and cubic, I could not tell the picture from the exact one (`sheets.png`).

**A, along the disc** (`deep2.cpp`). Bends from 800 down to 50 or 100 parsecs, 10 to 20.000 parsecs deep, 5° above the plane. Far bends look small, so voxels there have to be narrow, and much of the gain is gone. Leaving out detail under 8 pixels everywhere cost another 1,1 steps, and leaving it out only for layers that the ray crosses steeply cost 0,3 to 0,4.

**B** (`eye.cpp`). Clouds as unevenly spread as in `contents.glsl`:

| View | Voxels made for each pixel | On a ray | Additions | Off by |
| --- | --- | --- | --- | --- |
| Along the disc | 3,0 | 548 | 15 | 3,2 |
| | 8,1 | 699 | 26 | 2,5 |
| | 25 | 966 | 62 | 1,8 |
| From outside | 42 | 172 | 64 | 0,8 |
| Nebula with a thin shell | 92 | 399 | 148 | 2,6 |

- **Adding by size works.** Along the disc it took 3 to 6 % as many additions as a pixel on its own has voxels, and in the other views 37 %.
- **It does not flicker by itself.** Moving the camera 0,05 parsecs sideways changed the exact picture by 0,18 steps and the drawn one by 0,09. This is one small step, not a flight.
- **What broke it:** making the voxels is now nearly all of the cost, and grows steeply with accuracy.
- **A visible fault:** where a wide voxel met narrower ones, a line showed in one picture (`l06.png`). Fading detail in might cure it. I did not test that.

## 5. What would kill A, and what I could not find out

1. **The look.** Gas in layers may look like wood grain or agate. Small dense clumps are no layers, and would have to come from events.
2. **The bends of real events.** A bubble is a sharp bend. If a disc has many small ones, voxels get narrow and B's costs return. This is the first thing to test, with real maps instead of my noise.
3. **Repetition.** The same layer has the same density all along itself. Amounts and bends vary along it, but over long distances one could notice.
4. **Precision.** The running sum needs whole numbers of 32 bits or blocks, not plain floats.
5. **Light and dust inside one voxel** are treated as evenly mixed, which is exact only when they follow the same line.
6. **Not tested:** time on a graphics card, colour, far galaxies, a real flight, a whole image (I compared squares of 48 to 96 pixels), borders between widths of voxels in A, and maps that turn gas over.

## 6. Related work

| Source | What it shows |
| --- | --- |
| [Engel, Kraus, and Ertl 2001](https://www3.cs.stonybrook.edu/~mueller/teaching/cse616/engel.pdf) | Running sums over a line of numbers, for medical images. New here is using them as the detail of the world itself |
| [Turning bands, 1981](https://dspace.mit.edu/handle/1721.1/143010) | Random fields in space from lines of random numbers. I opened only the record |
| [Dark matter as a bent sheet](https://arxiv.org/pdf/1111.3944), and [drawing it](https://arxiv.org/pdf/1208.3206) | Matter followed by its place of origin, which keeps sharp folds |
| [Fast reprojection for tomography](https://patents.google.com/patent/US6263096) | Sums along rays, built from parts of the image, each at its own resolution: B without dust |
| [Radiance cascades](https://arxiv.org/pdf/2408.14425) | Joining stretches of rays with dust between them |

## 7. Compared with the other reports

I read these only after writing the above, and then only corrected and shortened it. `rethink-neon.md` also wants nothing stored between images, and also gets its detail from thin layers. It recommends D with C on top: bodies with exact sums, and short waves as their detail. Its errors are far below mine, but its galaxy has some 20.000 bodies, of which a ray meets 3 on average, while mine has detail everywhere. With 6.000 round clumps, its estimate rose from 1,1 to 6,1 ms: the same wall as in section 2. Its second design is my B, with the same conflict with rule 2. `gas-new-ideas.md` already names running sums along one coordinate as exact, but sets them aside because they cannot describe arbitrary contents. A chooses the contents so that they can. **The two may fit together:** neon's events could supply the maps, and running sums their detail, which can never push gas below zero as its waves did.
