# Gas made of voxels at galaxy scale: research, 23/12/2026

**How to read this.** A number with a link was measured or stated by that source, which was opened. *Estimate* marks my own arithmetic. *Reasoned* marks a conclusion that I derived and nobody measured. Nothing was run on the graphics card. "Visit" means one voxel sampled on one ray.

## 1. What decides everything

**One-pixel voxels everywhere are impossible inside a gas-filled galaxy, on any hardware.** At 2.560 pixels across 90°, a pixel covers 1/1.280 of its distance. A ray therefore crosses 1.280 · ln 2 ≈ 890 pixel-sized voxels each time its distance doubles. Inside a disc like ours this adds up to about 27 billion voxels, or 200 GB at 8 bytes each (*estimate*).

**Most of those voxels cannot be seen.** Near the sun, dust dims light by about one magnitude for each kiloparsec (a value from general knowledge, not looked up). A pixel-sized voxel 100 parsecs away then changes its pixel by 0,01 %, far below one step of an 8-bit screen (0,4 %). Only dense clumps, sheets, and bright gas show at that size.

So the rule that fits both the owner's demand and the hardware is: **split a voxel while splitting it could change the picture visibly, and stop when its parts are smaller than a pixel.** I call this the *contrast rule*. Its threshold ε is the share of the light in a pixel that one voxel's unresolved detail may change.

I tested the rule with a small Monte Carlo model on the processor: 4.000 rays through a disc of dust with a scale height of 100 pc. Random clumping adds a variance of 0,3 to the logarithm of density with each halving of size. It looks at most three halvings ahead, and has no sheets, filaments, or glowing hydrogen, so counts may be off by a factor of three (*guess*).

| View | Smallest voxel | ε | Bricks of 8³ | Visits per ray | Without the rule |
| --- | --- | --- | --- | --- | --- |
| Inside a disc | 1 pixel | 0,004 | 12.000 | 87 | 52 million bricks |
| Inside a disc | 1 pixel | 0,002 | 60.000 | 166 | 52 million |
| Inside a disc | 1 pixel | 0,001 | 250.000 | 315 | 52 million |
| Galaxy fills the screen | 1 pixel | 0,004 | 138.000 | 30 | 660.000 |
| Galaxy fills the screen | 2 pixels | 0,004 | 36.000 | 24 | 82.000 |
| Cloud 14 pc wide, 20 pc away | 1 pixel | 0,004 | 82.000 | 85 | 12 million |
| Same cloud | 2 pixels | 0,004 | 30.000 | 81 | 1,5 million |

Three things follow:

1. Without the rule, no data structure helps.
2. Halving ε costs up to five times the bricks. Which ε the eye accepts is the most important unknown here. Errors of many voxels on a ray add up like a random walk, so only pictures can tell.
3. In views inside the disc, about 78 of 87 visits fall on voxels that look wider than 8 pixels. Section 4 uses this.

**The time target is far beyond published systems.** One millisecond for 3,69 million pixels is 0,27 ms per megapixel. Published renderers of detailed volumes need roughly 2 to 60 (section 4). Only doing less work closes such a gap: fewer voxels by the contrast rule, and fewer rays for wide voxels.

## 2. Data structures

| Structure | Cost to look up or cross | Cost to update | Fit here |
| --- | --- | --- | --- |
| Tree of bricks (GigaVoxels) | O(depth) to descend, then O(voxels) in each brick | O(voxels) for each new brick, O(1) for pointers | Best. Parents always exist, and depth is free |
| Hash table of bricks, key = level and place | O(1) expected | O(1) expected | Good as the index of such a tree |
| Nested boxes with sparse bricks (tree-shaped clipmap) | O(1), then O(voxels across · levels) | O(face of a box) for each step | Simple, but detail depends on distance only |
| Two-level brick map | O(1), then O(cells) | O(1) | One level only, since its index grows with volume |
| NanoVDB | O(1) to O(4) nodes, with a cached path | Read-only by design | For finished data |
| Voxel DAG | O(depth) | Costly, as copies must be found | Poor. It saves by merging identical parts, and gas has none (*reasoned*) |
| Sparse Vulkan images | O(1) in hardware | Slow and uneven | Poor, see below |

**GigaVoxels** ([paper](https://maverick.inria.fr/Publications/2009/CNLE09/CNLE09.pdf)) is the closest relative of what is wanted. It has a tree with bricks in one large 3D texture, rays report which bricks they miss, the card makes these, and coarser ones stand in meanwhile. The same paper gives 20 to 40 frames a second with smooth levels at 512×512 on a GeForce 8800 GTS 512, for a volume of 8.192³, with 430 MB of bricks and 4 MB of nodes. Making bricks from noise on the card also beat the processor.

**Brick size.** Crassin's [thesis](https://maverick.inria.fr/Publications/2011/Cra11/CCrassinThesis_EN_Web.pdf) measured the highest speed with 4³ bricks (141 frames a second on a GTX 480), falling with larger ones. That was for solid surfaces. For gas, 8³ is a fair middle (*reasoned*). Filtering across brick borders needs a copied rim, which makes a brick 10³ and nearly doubles its memory. At 16³ the rim costs 42 %, but more useless voxels come along.

**Hash tables** hold up well when they fill. A 3D scanner with [8³ blocks](https://niessnerlab.org/papers/2013/4hashing/niessner2013hashing.pdf) went from about 21 ms at 6,4 % occupancy to 25,6 ms at 81 %.

**NanoVDB** drew a cloud at 1.024×1.024 in [4,97 ms on an RTX 8000](https://developer.nvidia.com/blog/accelerating-openvdb-on-gpus-with-nanovdb). Its paper calls it a [read-only snapshot](https://research.nvidia.com/labs/prl/nanovdb/nanovdb2021.pdf). A later one rebuilds [567 million active voxels in 2,0 ms](https://arxiv.org/pdf/2611.08665) on a workstation card.

**DAGs.** [Aokana](https://arxiv.org/pdf/2505.02017) draws solid scenes of 64.000 voxels across in 6 ms on average on an RTX 3060 Ti. It keeps colours outside the DAG.

**Sparse images** should be avoided:

- Their page is 64 KB. For 32-bit voxels that is [32×32×16 voxels](https://docs.vulkan.org/spec/latest/chapters/sparsemem.html), as many as 32 bricks of 8³, so thin sheets waste most of it.
- Binding is slow. A developer measured [0,25 ms for one page and 30 ms for 730](https://forums.developer.nvidia.com/t/sparse-texture-binding-is-painfully-slow/259105) on NVIDIA, and under 10 µs for 10.000 pages when a compute shader wrote an index table instead.
- On AMD under Linux, a kernel change of 2026 raised the [jobs for each bind from about 2 to about 275](https://lkml.iu.edu/2606.2/08015.html), and a game fell from 90 to 4 frames a second on a debug kernel. [Fixes were posted](https://ratatoskr.run/amd-gfx/2026/06/17070804/t). I could not confirm which release has them.

**Conclusion.** Use a tree of 8³ bricks in one ordinary 3D image, found by a hash table or by pointers. Choosing nodes by their error on the screen instead of by distance is [an old and tested idea](https://download.hrz.tu-darmstadt.de/media/FB20/GCC/paper/Guthe-2004-CnG.pdf): split the block with the largest error until the block budget is used up. Those authors note that their error estimate is a lot larger than the real error, so it splits too much.

## 3. What a coarse voxel must hold

**A mean density hides too much.** Light passes through the gaps between clumps. For the same mass, a clumpy medium always lets through at least as much as an even one. Astronomers call the result *effective optical depth* and found it [smaller than that of the even medium](https://arxiv.org/pdf/astro-ph/9905291), in a way that is not proportional to mass. In computer graphics, averaging densities gives [wrong transparency in coarse voxels](https://diglib.eg.org:443/bitstream/handle/10.1111/cgf13346/v37i2pp111-121.pdf).

**A formula with one more number repairs most of it.** Let τ be the mean optical depth of a voxel, and v the variance of the optical depth between rays through it, divided by τ². If the depths follow a gamma distribution, the share of light that gets through is

> T = (1 + v·τ)^(−1/v), which becomes e^(−τ) as v goes to 0.

This is equation 20 of [Jarabo et al.](https://arxiv.org/pdf/1805.02651) in other letters. They found it much closer to the exact result than the plain exponential.

| Mean depth τ | Plain e^(−τ) | v = 0,5 | v = 1 | v = 3 |
| --- | --- | --- | --- | --- |
| 0,1 | 0,905 | 0,907 | 0,909 | 0,916 |
| 1 | 0,368 | 0,444 | 0,500 | 0,630 |
| 3 | 0,050 | 0,160 | 0,250 | 0,464 |

It also gives colours for free. Applied to red, green, and blue apart, clumpy dust reddens less than even dust of the same mass, as [calculated for turbulent screens](https://arxiv.org/pdf/astro-ph/0412567).

For separate round clouds in thin gas there is a stricter formula, the [mega-grains model](https://arxiv.org/pdf/astro-ph/9905029). The extinction is the clouds' number density times their cross-section times the chance that one absorbs a ray, and levels off once clouds are opaque.

**The contrast rule makes most of this unnecessary** (*reasoned*). The error of a plain mean is about v·τ²/2. It stays under 0,004 while τ·√v is under 0,09. The contrast rule splits long before that, at τ·√v ≈ ε. The better formula matters only for voxels that stopped at the pixel limit or at the memory limit, such as dense clouds in a far galaxy.

**What stays wrong:**

- *Independence.* Multiplying the transparency of successive voxels assumes that their clumps are unrelated. Crassin's [thesis](https://maverick.inria.fr/Publications/2011/Cra11/CCrassinThesis_EN_Web.pdf) states this as the hypothesis behind cone tracing. A column of gas along the ray breaks it.
- *Light and dust in one voxel.* Two walls of different colours average into a mix, the ["red and green walls" problem](https://research.nvidia.com/sites/default/files/publications/GIVoxels-pg2011-authors.pdf). In gas this is a bright rim in front of a dark cloud. Splitting until τ is small is the cure.
- *Thin sheets* are more opaque edge-on than face-on. One value of v cannot say so. Three, one for each axis, can, if a test shows the need.

**Sums.** Mean density, mean emission, and mean squared density are all exact means of the eight children. The last gives the variance of density. The v of a voxel is smaller, as clumps along a ray average out, and follows from it with an assumed clump size. Opacity is not a mean of anything, and must be computed when drawing.

**Pre-integration** tables serve renderers that [turn densities into colours by a curve](https://developer.nvidia.com/gpugems/gpugems/part-vi-beyond-triangles/chapter-39-volume-rendering-techniques). Here colours are stored directly, so none is needed. The exact integral over a step with constant contents is j·(1 − e^(−σd))/σ, with emission j, extinction σ, and length d.

## 4. Drawing

### Measured times

| System | Scene | Hardware and pixels | Time |
| --- | --- | --- | --- |
| [Nubis³](https://advances.realtimerendering.com/s2023/Nubis%20Cubed%20%28Advances%202023%29.pdf) | Voxel clouds, compressed distance field, jittered | 960×540, console not named in the text I read | 10 ms at first, 2,2 to 4 ms in the end |
| [NanoVDB](https://developer.nvidia.com/blog/accelerating-openvdb-on-gpus-with-nanovdb) | One cloud | RTX 8000, 1.024² | 4,97 ms |
| [Sparse Voxels Rasterization](https://arxiv.org/pdf/2412.04459) | Sorted voxels of mixed sizes, emission and absorption | RTX 3090 Ti, 1 to 1,6 megapixels | 121 frames/s, 258 in a fast variant |
| [EVER](https://arxiv.org/pdf/2410.01804) | Exact integral through ellipsoids | RTX 4090, 720p | 36 frames/s |
| [ExaBricks](https://arxiv.org/pdf/2009.03076) | Molecular cloud, 102 million adaptive cells | Two RTX 8000, 1.024² | 62,5 ms, with two occlusion rays |
| [Volumetric fog](https://bartwronski.files.wordpress.com/2014/08/bwronski_volumetric_fog_siggraph2014.pdf) | 160×90×64 cells fixed to the view | Console game, model not named in the text I read | about 1,1 ms |
| [Moment-based transparency](https://momentsingraphics.de/Media/I3D2018/Muenstermann2018-MBOIT.pdf) | 49 million transparent fragments | GTX 1080 Ti, 1.024² | 12 ms, against 123 ms when sorted exactly |

### What the card can do

- An RX 9070 XT filters at most [730 billion texels a second](https://www.storagereview.com/review/asus-prime-amd-radeon-rx-9070-xt-and-rx-9070-review) and moves 640 GB/s.
- Textures with four 16-bit channels have filtered at [full rate since the first RDNA](https://gpuopen.com/wp-content/uploads/2019/08/RDNA_Architecture_public.pdf), as [developer notes](https://interplayoflight.wordpress.com/2020/05/23/optimizing-for-the-rdna-architecture-presentation-notes/) confirm. I found no measurement for RDNA 4.
- A filtered sample of a 3D texture blends eight texels, not four, so I count it as two (*assumption*). The ceiling is then 365 million samples per millisecond. Brick marching will reach perhaps 20 to 35 % of that (*guess*), so 70 to 130 million.
- **One millisecond therefore buys 20 to 35 visits for each pixel.** The views in section 1 need 24 to 315.

**8 against 16 bits.** Both filter equally fast, so the choice is about memory. Reading 36.000 bricks of 1.000 voxels once takes 0,23 ms of bandwidth with 4 bytes for each voxel, and 0,45 ms with 8 (*estimate*). Use 8 bits for each channel, with a minimum and a range stored for each brick. A step is then 1/255 of the brick's own range, and voxels in the cut change a pixel by only about ε, so no banding follows (*reasoned*).

### Methods

**Marching the tree for each pixel** is simple, and costs O(pixels · visits). Early termination saves little here: only 2 or 3 visits of 87 lay behind gas that hides 99 % (*estimate*).

**Skipping empty space.** Compressed distance fields and adaptive steps took Nubis³ from [6,1 to 2,2 ms in one view and from 8 to 4 in two others](https://advances.realtimerendering.com/s2023/Nubis%20Cubed%20%28Advances%202023%29.pdf). Gas in a disc is faint rather than empty, and a tree skips it by staying coarse, so a distance field adds nothing.

**Splatting bricks.** Cells of an octree have an exact depth order for each of the eight sign combinations of a ray's direction, and sorting by a [Morton code turned to that direction](https://arxiv.org/pdf/2412.04459) finds it. The method has no popping from wrong order. Each screen tile then goes through its own sorted list, so no ray searches a tree. With one ray rate everywhere, its speed is still 10 to 30 times too low.

**Order-independent transparency** only approximates an order that is cheap to get exactly here.

**Fewer rays without earlier frames.** Rendering smoke at a quarter of the width and height, then again at full size where an edge detector fires, went from [25 to 51 frames a second](https://developer.nvidia.com/gpugems/gpugems3/part-iv-image-effects/chapter-23-high-speed-screen-particles) with nearly the same picture. Its flaw is that detail which the small image never sampled is missed. Here the tree *knows* where narrow voxels are, so nothing is guessed from pixels.

**The main idea for speed is therefore *rays by voxel width*:**

1. Voxels that look wider than 8 pixels are summed along one ray for every 4×4 pixels, those of 4 to 8 pixels for every 2×2. The light and transparency so far are stored for about 32 distances.
2. Narrower voxels are summed for every pixel, and read the stored values for what lies before and between them.

Within one of the 32 stretches, the two kinds are treated as evenly mixed. The error is at most about half the product of their optical depths, about 0,1 % when each hides 5 % in a stretch (*reasoned*). In the model, the work falls to:

| View | Smallest voxel, ε | Visits per ray | Samples per pixel with rays by width |
| --- | --- | --- | --- |
| Inside a disc | 1 pixel, 0,004 | 87 | 9 to 11 |
| Inside a disc | 1 pixel, 0,002 | 166 | 27 to 36 |
| Galaxy fills the screen | 2 pixels, 0,004 | 24 | 12 to 18 |
| Cloud fills the screen | 2 pixels, 0,004 | 81 | 17 to 26 |

The lower figure sums voxels of 2 to 4 pixels for every 2×2 as well.

The stretches form a grid fixed to the view, like the fog in the table, but hold only sums of world voxels for this frame. Gas that *lived* in such a grid would wobble with the camera.

**Not proposed:** keeping each brick's sum along one direction until the view has turned by a few degrees. It is an old picture reused, shapes would shift by up to half a pixel, and refreshing it would pop.

## 5. Should cubes show?

**What a ray sees** (*reasoned*). The length of a ray inside a cube changes evenly as the ray moves sideways. The picture of a cube of gas is therefore a soft tent, not a hard square. The exception is a view straight along an axis, where the length jumps from zero to full. There a grid would show, and cause moiré.

**The camera inside a voxel** is harmless. The ray simply starts inside. Under the contrast rule, a voxel around you is only as wide as a stretch of gas that changes nothing visible: about 4 parsecs of average dust (*estimate*).

**Recommendation:**

- Split until a voxel looks at most 1 to 2 pixels wide, or changes less than ε. Then the grid does not show because its steps are invisible, not hidden.
- Sample with the hardware's linear filter. It removes the jump along axes and costs one sample for each voxel. It blurs by about one voxel, so dark, sharp-edged clouds need one-pixel voxels.
- Blend levels by place, never by time: detail fades in between ε and 2ε, as a fixed function of where the camera is. GigaVoxels blends levels [in the same spirit](https://maverick.inria.fr/Publications/2011/Cra11/CCrassinThesis_EN_Web.pdf) to avoid popping. Request bricks at ε/2, so that they arrive before their weight leaves zero.
- Filtering keeps the total of all voxels, but shares a little of each with its neighbours. If a pixel may strictly sum only the voxels on its ray, the alternative is the exact length in each unfiltered cube. That needs no rim, but more visits, and lines along axes return where voxels are wider than a pixel.

Real gas also has a typical smallest width: dust filaments near us are [0,10 ± 0,03 pc wide](https://arxiv.org/pdf/1103.0201), one pixel at 130 parsecs. A generator that follows this has less to add below it, except in places such as shocks.

## 6. Generation on demand

**The conflict.** "Coarse voxels are exact sums of finer ones" and "refined down to any depth" cannot both be met from below, as there is no finest level. The sum has to be set *first*, and finer voxels share it out. That is a cascade: a parent shares its mass among eight children by random weights with a mean of exactly one.

- **It is a known construction.** The variant that conserves the sum at every split is called [microcanonical](https://arxiv.org/pdf/2608.24897). Cosmology does the same to add detail to a region: draw random children, then [replace their mean by the parent's value](https://arxiv.org/pdf/1103.6031).
- **It has a known flaw.** Splitting always by two leaves [traces of that ratio](https://arxiv.org/pdf/cond-mat/0102346) in the result, and correcting each group of eight apart puts a step at the faces of parents (*reasoned*): a visible grid. Midpoint displacement shares the flaw (*general knowledge*).
- **A working model of unlimited reach exists.** [Panphasia](https://arxiv.org/pdf/1306.5968) defines one random field for a whole universe on an octree of 50 levels, a range of 10^15 in size, any cell of which can be computed alone. It uses eight smooth functions for each cell instead of one constant, and shows that large scales then come out much more exactly. It needs about [2 µs for each cell](https://arxiv.org/pdf/1306.5968) on a processor of 2013.
- **Wavelet noise** (Cook and DeRose, 2005) is built so that a finer band averages to zero on the coarser grid, which is what is needed. *Unverified: the paper's link led to a general page.*

**Proposed rule for one brick:**

1. Start from the parent's values, interpolated smoothly.
2. Multiply by what the structures and one band of noise say at this size.
3. Divide by the mean over each parent voxel, with that correction itself interpolated smoothly, and repeat once. A last exact correction is then small, so its steps should be too. How small has to be measured.

**Structures, not noise, carry the shape.** Shells around burst stars, bubbles of ionised gas, sheets, and filaments are short formulas with a place, a size, and an age. Each cell of the tree seeds its own, about as large as itself, so detail continues to any depth, and a brick meets a few from each level above.

**Finding the few that touch a brick.** Every node keeps the list of its parent, shortened to those that reach it. A CAD renderer does this with whole expressions. One with 6.056 operations at 4.096² pixels takes [4,1 ms on a Tesla V100](https://www.mattkeeter.com/research/mpr/keeter_mpr20.pdf), and lists shrink by up to a hundred times. [Lipschitz pruning](https://diglib.eg.org/handle/10.1111/cgf70057) handles thousands of shapes in real time, with [one evaluation for each region](https://mattkeeter.com/blog/2025-05-14-gradients) plus its radius. A brick then costs O(structures in the parent's list) to choose and O(voxels · structures that touch it) to fill.

Structures also need a known total, so that a coarse voxel has the right mass before they are resolved.

**Processor or graphics card?** With 1.000 voxels in a brick and about 1.500 operations for each, a brick costs 1,5 million operations. The card makes 200 of them in about 0,03 ms (*estimate at 10 trillion operations a second, a fifth of its peak*). At 2 µs for a cell, one processor core needs 1 to 2 ms for a single brick. **The processor should choose galaxies and their large structures, and the card should do everything below that.**

**How many are needed?** Flying at a speed that covers the distance to the gas in two seconds renews 50 to 65 bricks a frame in the cloud view with 2-pixel voxels, and 130 to 180 with 1-pixel voxels (*estimate*). Arriving somewhere new needs 12.000 to 36.000: at 2.000 a frame, 6 to 18 frames, or under 0,1 seconds, coarse ones first.

## 7. Light

Light belongs in the voxels, computed when a brick is made. It changes only when the world does, so nothing depends on earlier frames.

| Kind | Method | Cost |
| --- | --- | --- |
| Glow of ionised gas | Each young group of stars has a small map over all directions (such as 6×32×32) of how far its ionising light reaches, found by marching outwards until it is used up. Gas inside glows with density squared | O(directions · steps) for each group, once |
| Shadows from bright stars | The same map also holds how much light is left at a few distances | O(groups that light a brick · voxels) |
| Light of all other stars | Each brick looks in some 48 directions through the tree, taking coarser nodes with distance | O(directions · log nodes) for each point |
| Light scattered more than once | Leave out at first | O(1) |

Astrophysics does the same. [TreeCol](https://www.arxiv.org/pdf/1109.3861) sums gas in all directions from a tree in O(N log N), on average to better than 10 %. [TreeRay](https://arxiv.org/pdf/2105.09644) adds ionising sources at a cost that does not depend on how many there are. Its tests show less exact shadows when nodes are too coarse, hence the maps for bright groups.

[Radiance cascades](https://raw.githubusercontent.com/Raikiri/RadianceCascadesPaper/main/out_latexmk2/RadianceCascades.pdf) do the third row with a fixed budget and explicitly without earlier frames. A 3D version for solid scenes needs [13,2 ms for a frame](https://arxiv.org/pdf/2607.20384) on an RTX 3080 Laptop. The tree walk fits bricks on demand better.

*Estimate:* 64 light points for each brick, 48 directions, and 30 nodes make 92.000 reads, or 18 million for 200 bricks, which takes about 0,1 ms. On arrival, 2.000 bricks a frame would cost 0,7 to 1,3 ms, so **light, not gas, limits how fast voxels load**. In Nubis³, stored light [cut render time by 40 %](https://advances.realtimerendering.com/s2023/Nubis%20Cubed%20%28Advances%202023%29.pdf).

## 8. What others do

| System | Documented | Guessed or not found |
| --- | --- | --- |
| SpaceEngine, 2019 | Galaxies and real nebulae are [sprites](https://spaceengine.org/news/blog190217/). Only invented nebulae are [ray-marched](https://spaceengine.org/news/blog190611/), by an adjustable shader, with bicubic enlargement | Nothing found about voxels. Times are not published |
| Gaia Sky 3.9 | The Milky Way became a [ray-marched 3D texture](https://gaiasky.space/news/2026/gaiasky_3.9.0/) with light and dust channels, since sprites gave a galaxy that "looks different from every distance". Empty bricks are skipped | Fixed resolution, so no detail on approach (*my reading*) |
| OpenSpace | A [volume plus points](https://docs.openspaceproject.com/latest/content/milky-way/galaxy/milky-way-volume/index.html), marched in fixed steps, with an option to [draw it smaller](https://raw.githubusercontent.com/OpenSpace/OpenSpace/master/modules/galaxy/rendering/renderablegalaxy.cpp) | Times not found |
| veRTIGE | A simulated galaxy in real time in a planetarium ([abstract only](https://api.archives-ouvertes.fr/search/?q=halId_s:hal-02461691&fl=title_s,abstract_s,files_s&wt=json)) | Said to use GigaVoxels with fractal detail. *Unverified* |
| Hayden Planetarium, 2000 | The Orion Nebula as [86 volumes of different resolution](https://www.cs.uaf.edu/~genetti/Research/Papers/EG00/Orion.html), under 2 GB instead of 2.791 TB. 31.000 images took over 900 processors 12 hours | None |
| Unreal Engine | [A page table plus tiles](https://dev.epicgames.com/documentation/en-us/unreal-engine/sparse-volume-textures-in-unreal-engine), two or three lookups for each sample. Its [light cache is dense](https://dev.epicgames.com/documentation/en-us/unreal-engine/heterogeneous-volumes-in-unreal-engine) | No times in these pages |

**None does what is asked for here**: generated voxels alone, to any depth, inside and outside, at this speed. The Orion project proves best that mixed resolution captures a nebula.

## 9. Three designs

All three share:

- **Voxel.** To draw: red, green, and blue light given off or scattered, and extinction, 4 bytes. To refine and light: dust, neutral and ionised gas, young and old starlight, and clumping, 8 bytes.
- **Brick.** 8³ voxels. The drawn part has a rim, so 10³ · 4 bytes + 8³ · 8 bytes ≈ 8 KB.
- **Pool.** 32.000 to 64.000 bricks, 260 to 520 MB. If a view wants more, ε rises evenly.
- **Making and lighting** as in sections 6 and 7.
- **Galaxies.** Each one is the root of a tree. One that looks smaller than a voxel is a single voxel, with sums from today's catalogue.
- **Places.** Nodes are named by level and whole numbers, and sent relative to the camera.

Names of sizes: P pixels, B bricks in the cut, R bricks made in a frame, n voxels in a brick, s structures that touch a brick, w visits to wide voxels for each ray, f visits to narrow ones, L levels, D light directions.

### Design 1: contrast tree, rays by voxel width

**How it works.** Each frame, the card walks the tree from coarse to fine and splits nodes by the contrast rule, using how much shows through the gas in front. Wide voxels are summed for 4×4 and 2×2 pixels into 32 stretches. Narrow bricks are sorted by direction-turned Morton code and put into lists for screen tiles, and each pixel sums only its own.

| | |
| --- | --- |
| Choosing | O(B) |
| Sorting and lists | O(B + entries in tile lists), with a radix sort |
| Drawing | O(P·w/16 + P·f) |
| Making | O(R · n · (s + D · log B / 8)) |
| Bricks, memory | 12.000 to 36.000, 100 to 290 MB, plus about 60 MB for the stretches |

**Estimated time**, at 20 to 35 % of the filter rate and full clock:

| View | Samples | Drawing | All, with choosing, making, and light (0,3 to 0,5 ms) |
| --- | --- | --- | --- |
| Inside a disc | 9 to 11 | 0,3 to 0,6 ms | 0,6 to 1,1 ms |
| Galaxy fills the screen, 2-pixel voxels | 12 to 18 | 0,35 to 0,9 ms | 0,7 to 1,4 ms |
| Cloud fills the screen, 2-pixel voxels | 17 to 26 | 0,5 to 1,3 ms | 0,8 to 1,8 ms |

"Well under 1 ms" is thus likely only in the first view, and only if ε = 0,004 looks right.

**Main risk.** The eye may need a smaller ε, which multiplies bricks and time. Second come seams where wide and narrow voxels meet.

**Smallest experiment.** On the processor alone: fill a cube with a few shells, filaments, and noise. Draw 320×180 pixels once with one-pixel voxels throughout, and again with cuts at ε = 0,001 to 0,01, with and without rays by width. Count bricks and visits, and compare the pictures. *The design is refuted if the largest ε without visible difference needs over 64.000 bricks or 25 samples for each pixel, scaled up to full size.* A second, short test on the card: one frame with 10 brick samples for each pixel. *It is refuted if that takes over 0,6 ms.*

### Design 2: contrast tree, one marched ray

**How it works.** This is GigaVoxels with the contrast rule. A single loop follows each ray through the same tree. It starts with one ray for every 4×4 pixels, and adds more wherever the tree reports narrow voxels in that tile. It needs no lists, sorting, or stretches.

| | |
| --- | --- |
| Choosing | O(B), or rays report what they miss |
| Drawing | O(P · share of pixels refined · (w + f + bricks crossed · L)) |
| Making | As in design 1 |
| Bricks, memory | 12.000 to 36.000, 100 to 290 MB |

**Estimated time.** A refined pixel pays for all visits again, wide ones too. With a tenth of the pixels refined, inside a disc costs about 14 samples and 0,4 to 0,7 ms. With half of them, about 49 samples and 1,4 to 2,5 ms. Where nearly everything is refined, a galaxy takes 0,7 to 1,3 ms, little more than in design 1, and a cloud 2,5 to 4,3 ms.

**Main risk.** Dust lanes put narrow voxels into most tiles.

**Smallest experiment.** In the same processor test, count the 4×4 tiles that hold a voxel narrower than 4 pixels. *It is refuted if visits times refined share exceeds 20 for each pixel in usual views.*

### Design 3: sparse nested boxes, like the ground

**How it works.** Boxes around the camera, each twice as coarse, as the ground already has. Only bricks with visible contents are stored, found through an index of 128³ entries for each level. A box is 1.024 voxels wide. Rays go through the boxes from the inside out. Galaxies outside the boxes get a small box each.

| | |
| --- | --- |
| Choosing | O(bricks in the slices that enter a box) |
| Drawing | O(P · (visits + L)) |
| Making | As in design 1, plus O(slices) when moving |
| Bricks, memory | 30.000 to 60.000 (*guess*), 240 to 480 MB, plus 8 MB of index for each level: over 100 MB for 14 levels |

**Estimated time.** 1,5 to 4 ms with one ray for each pixel, or as design 1 if its rays by width are added.

**Main risk.** Voxels look 2,5 to 5 pixels wide, whatever they hold. That breaks the rule that detail is bound only by the pixel. Boxes of 2.560 voxels would meet it, but their index alone would take 130 MB for each level.

**Smallest experiment.** A dusty cloud with 5-pixel voxels beside one with 1-pixel voxels, as still pictures. *It is refuted if the difference shows, as I expect.*

### Ranking

1. **Design 1.** It is the only one whose estimate comes near the time limit with full detail.
2. **Design 2.** It has the same data and generator, and less code. Build it first, as the reference picture for design 1: only the drawing step differs.
3. **Design 3.** Its parts are familiar, but it misses the detail rule by construction.

## 10. Open questions

**For the owner:**

1. May a voxel stay wider than a pixel when splitting it would change nothing visible? Without a yes, no design fits into memory.
2. May wide, smooth voxels be summed along one ray for 4×4 pixels? The glow drawn now already starts that way.
3. Is the linear filter between voxels acceptable, or must a pixel use unfiltered cubes?
4. A galaxy or a cloud that fills the screen will probably cost 0,7 to 1,8 ms, and then has 2-pixel voxels. Is that acceptable in such views, or should detail give way to speed there?

**To be measured:**

5. Which ε the eye accepts, with the brightness curve that is really used. Raising exposure on dim gas raises contrast too.
6. The real rate of filtered samples from bricks on RDNA 4. My 20 to 35 % is a guess.
7. Whether normalising leaves visible steps at parents' faces after two rounds of correction.
8. How bright, sharp ionised rims change the brick counts, as the model had dust only.
