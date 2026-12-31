# The ground comes to the pixels

## 1. Result

Today every ray looks for the ground: it follows a bent path through 14 boxes, one inside the other, and asks in
each place whether something is there. The recommended design turns this around. The processor already knows which
pieces of ground there are, how large they look, and which are closest. So it hands the graphics card a sorted list of
pieces, each of which knows where it lies in space. The card works out which pieces lie in front of each 8×8 pixels,
and each pixel's ray then goes, from voxel to voxel, through those few pieces only.

What falls away: the boxes, their edges, the bent path, the beams, the table of 59 MB, and the extra cost at corners
of the grid. What stays: every pixel has its own ray, and that ray ends at a voxel that is there.

All costs below that are marked as estimates still have to be counted.

## 2. The least that the image needs

A pixel needs one thing of the ground: the first voxel on its straight line, and the light there. For that, only the
surface that faces the pixel matters, in voxels just too small to be seen, and nothing that lies behind it.

| Assumption today | Is it needed? | Without it |
| --- | --- | --- |
| Rays start from nothing and search | No. Each frame, all rays of 64 pixels meet the same 1 to 5 pieces | Pieces are put in order once for each tile |
| The planet is rolled out flat | Only for light from all around | Pieces lie at their true place in space, so rays are straight and corners of the grid are ordinary places |
| Levels are nested boxes | No | Each piece has the size that it needs, on its own |
| Sectors have a fixed window of rows | No | A column stores the rows with a surface, and says that all is solid below and air above |
| One table entry for each possible sector | No. 3.7 million entries for some 20.000 sectors | A list of what is there |
| Sparse tree of 4×4×4 | Yes, below a piece of 64³ voxels | Kept: 8 bytes for 64 voxels is close to the least there is |
| Two parallel planes around each node | Yes | Kept: they let a ray skip nearly everything that it does not hit |

## 3. The design

### What decides how large a voxel is

Each of the cube's six faces is a tree of squares. A square is a column of ground 256 voxels wide, of any height, and
has four squares with voxels half as wide below it. A square is divided if one of these is true:

- its voxels look wider than 0,45 pixels, going by their real distance. This holds all around the camera, so that
  nothing has to load when you turn
- it is in view, and its voxels look wider than 0,8 pixels, going by their depth, which counts more at the sides of a wide image.
  From 0,8 pixels on, light on single voxels can be told apart
- it is so close that the light from all around needs it

A pixel's size follows from the window's height and the field of view of this very frame. While you zoom in, pixels
are smaller only in view, so only what is in view is divided further. Squares behind the horizon are left out.

### Why the change cannot be seen

Voxels change their size only while they are narrower than half a pixel. There, light does not depend on the size of voxels but
on the slope that they stand for, which is stored with them. As sizes follow the distance and not a box, there is no square in which
they end. Pieces reach a little below their neighbours' surface at their sides, so nothing shows between two sizes.

### No holes, and turning fast

A square stays loaded for as long as any of its parts is, and is shown until all four parts are there. Something is
therefore always shown: at worst with larger voxels for a moment, never nothing. As all directions are loaded at normal zoom,
turning loads next to nothing. Zoomed in, a fast turn shows voxels of the size without zoom for as long as the finer ones take.

### Loading evenly

Work is ordered by how wrong the picture is now: by how large the voxels look that are shown in its place. Each job is one
column and takes about the same time. Squares cross their limit one after the other, in groups of four, as you move. A size whose
squares would pass faster than 32 each second is not loaded at all: at that speed, it would be gone before it shows.

### Pieces in space

A piece has 64³ voxels, or a part of them, and stores a matrix that leads from space to its voxels, made from the exact
grid. On a planet like Earth, a piece bends by less than a tenth of a voxel, and only where voxels are far below a pixel; close up it is a
hundred-thousandth. Where the grid bends more, near the cube's corners and on small moons, pieces also store ten numbers for the
bend, and are divided until less than a hundredth of a voxel is left.

Pieces are placed with whole numbers, in steps of 1/16.777.216 metre, so nothing trembles far from the planet's middle.

### Steps for each image

1. **Place** (processor): choose the squares to show, sort them by distance, and write the list. There are 1.500 to 2.500.
2. **Place** (card): for each piece of these, work out what the eye and the pixels are in its own voxels. O(pieces in view).
3. **List**: for each 32×32 pixels, list the pieces in front of it, closest first. O(squares in view + pieces in the area).
4. **Trace**: for each 8×8 pixels, test 64 listed pieces at once, sort those that remain, and let all pixels go through them.
   It ends once every pixel has met something closer than the next piece.
5. **Edges** use the tile's sorted pieces for their extra rays.

Everything that steps 3 and 4 look up about a piece is the same for all 32 pixels that the card computes together. It is
read once and not 32 times.

### Inside solid ground, caves, and building

Nothing here needs the ground to be a field of heights: a piece holds any voxels. Pieces that are solid all through are only listed
where something next to them was changed. Inside solid ground, each piece finds by itself where a ray comes out and where it meets
ground again, so their order does not matter.

## 4. Memory and complexity

Let *S* be the squares shown, *C* the pieces in view, *A* the areas of 32×32 pixels, *T* the tiles, *P* the pixels, *k* the
pieces in a tile that its rays enter, and *v* the voxels that a ray passes inside a piece.

| Step | Complexity | Number at 2560×1440, standing (estimate) |
| --- | --- | --- |
| Choose squares | O(S) | 2.500 |
| Place | O(C) | 25.000 |
| List | O(A · S / 32 + pieces listed) | 3.600 areas, 30 to 300 pieces each |
| Trace | O(T · pieces listed / 32 + P · (k + log v)) | k is 2 to 5 |

A square needs its surface only, so memory is O(surface voxels / 64). As sizes follow distance, each size has about 110 squares
around you instead of 784 for each box, with a third more for the squares that stay loaded behind their parts. The table shrinks from 59 MB to 0,2 MB for each frame.

### Cost by count

The card computes 32 pixels at once, called a wave. One millisecond is about 3.100 instructions for each wave of the image.

| | Now | This design (estimate) |
| --- | --- | --- |
| Beams, or place and list | about 400 | about 60 |
| Rays | about 5.000 | 600 to 1.000 |
| Time for both | 1,75 ms | 0,2 to 0,35 ms |
| At a corner of the grid | 3,77 ms | as anywhere |

## 5. Designs of a different kind

**A. The ground comes to the pixels** (recommended), as above.

**B. Rays search, but share their way.** Keep the boxes. All rays of a tile share one bent path and the smallest node that holds
all of them, and each ray only searches below it. This is what Laine and Karras call beam optimisation [1], taken further. It is the smaller change
and would save perhaps half. But its cost still grows with the bend of the grid and with the way that rays pass over empty
ground, the edges of boxes stay, and so does the table. They suspected that beams already
save what drawing piece by piece could save [1]. That holds for one tree that rays enter at its root. Here rays pass up to 14 boxes on a bent
path, and that part is what beams do not save.

**C. Draw surfaces as triangles or as single voxels.** Aokana draws pieces of voxels into the image and then finds the voxel for each pixel [2].
Sparse Voxels Rasterization sorts voxels and draws them in order [3]. At 0,45 pixels there are several voxels for each pixel, so work
goes into voxels that no pixel's ray meets, and thin things can be lost between pixels. Large pieces that a
ray then goes through exactly have neither problem.

**D. Divide the ground on the card**, as concurrent binary trees do [4]. This is fast for triangles made from a height
map. Voxels have to be made by the processor here, so the card would only repeat a choice that takes 2.500 steps.

| | A | B | C | D |
| --- | --- | --- | --- | --- |
| Own ray for each pixel | Yes | Yes | Not in general | Yes, with triangles |
| Edges of boxes | None | Stay | None | None |
| Cost at corners of the grid | None | Stays | None | None |
| Caves and building | Yes | Yes | Yes | No |
| Size by direction and zoom | Yes | No | Yes | Yes |

## 6. What could go wrong

- **Flat views.** Near the horizon, up to some hundred pieces lie behind each other in a tile. They are tested 64 at a time, and
  the two planes rule out most. If the count shows that this is too slow, pieces of 256³ voxels are tested first.
- **Reads that wait.** Counts of instructions do not show how long the card waits for memory. Each ray still reads
  about 3 things one after the other: brick, leaf, plane. Today it is 20 to 40. Only the real card shows the time.
- **The first image after a jump** is black or shows the smooth ball until the coarsest squares are there, as today.

## 7. Sources

All were opened on 24/12/2026.

1. S. Laine, T. Karras, *Efficient Sparse Voxel Octrees: Analysis, Extensions, and Implementation*, 2010.
   <https://research.nvidia.com/sites/default/files/publications/laine2010tr1_paper.pdf>. Planes for each voxel, and beams.
2. *Aokana: A GPU-Driven Voxel Rendering Framework for Open World Games*, 2025. <https://arxiv.org/html/2505.02017v1>
3. *Sparse Voxels Rasterization*, CVPR 2025. <https://arxiv.org/abs/2412.04459> (summary only)
4. *Concurrent Binary Trees for Large-Scale Game Components*, 2024. <https://arxiv.org/abs/2407.02215> (summary only)
