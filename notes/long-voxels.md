# Long voxels of gas: where the work stands (24/12/2026, about 11:40)

Branch `long`, commit b4930c5, worktree `/home/faye/.cache/jord/work/lo`, based on `joined` (34da671). Not pushed. It has to
be rebased onto master (a55fd9f), where its commits replace the part of `joined` that shares rays.

## Measured, all on the software renderer

- View ab, 2560x1440, strictness 10, against cubes with a ray for every pixel: rms 0,996, largest difference 15 of 255. The
  largest ones are at the right edge, where the reference is further from its own limit (strictness 1) than the new image.
- Drawing: 32 pieces and 112 slabs for each tile, 116.088 vector instructions for each area of 32x32: about 1,17 ms by the
  driver's machine code. Cubes with own rays: 3,07 ms. Shared rays: 0,74 ms.
- Bricks: 31.500 of 32.768 are used there, so either fewer have to be needed or there has to be room for 65.536.
- Voxels 16 times as long as wide save nothing: the slab that holds the camera makes everything near it finer.

## Next step, half written

`work/next_shaders` and `work/next_step.patch` (against b4930c5; not compiled). Done there: gas.glsl, glow.glsl, make_gas.comp.
To do: bricks.glsl, list_gas.comp, draw_gas.comp, draw_dots, blend_gas, src/gas.rs.

1. 96 grids that each lead one way (6 directions x 16 leans). All code for `against` goes. `most_roots` 1024.
2. A voxel in the slab that holds the camera has the mean of only the part in front of it (`part_of_slab`). About 40 of the 102
   slabs of a ray are smooth voxels near the camera, which can then be larger.
3. Pieces sorted exactly from front to back instead of groups. Key for each edge: c = cell of the brick, q = cell of the camera
   at that level, h = highest bit that differs; the camera's own cell 0, else 1<<h | the lower bits of c (of ~c where q > c).
   The bits of the three edges are interleaved from the root down, z first, then x, then y. Within half of a brick, split by x
   first, then y; near and far half are one piece only where all of the brick is drawn. A galaxy within the one that the camera
   is in takes the key of its middle in that one, and then its own. Each ray adds light and dust until the dust is more than
   about 0,1, and then puts that behind what it has. `light_before`, `within`, `met_along`, and groups go.

After that: other views (h1, ed, f5, n3, st, h5), flight (bricks point at the camera and are made again after 1/8 of their
distance), `most_drawn`, docs, second opinion, rebase.

## Tools

`work/crops.sh`, `cmpl.sh`, `ray.sh`, `hist.py`, `lst3.py`, `unmet.py`, `warp.py`; references in `work/look/ref`.

# Ground that follows the screen

Branch `ground`, 453eac3 and 55bb270, everything committed, not pushed, not reviewed. By its delegate: 167 tests, clippy and
fmt pass; only run on the software renderer. Vector instructions per 8x4 pixels at 1440p before 55bb270, old to new: standing
2.870 to 1.172, 150 m up 3.955 to 1.940, 100 km up 5.125 to 2.922, underground 3.667 to 2.920, corner 4.981 to 2.610, corner
underground 9.367 to 5.386.

Open: when a square swaps its size, 3,1 % of its pixels jump visibly from 100 km up and 6,7 % from 20 km; light beside grid
corners takes up to 56 frames to refresh; 55bb270 is not recounted; ground-design.md has outdated estimates. Next: review it,
then rebase it onto master, which already has the small binary.
