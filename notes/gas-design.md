# Design: gas and unresolved starlight made of voxels (step one)

Step one changes what is drawn from, not what is generated: today's contents of a galaxy (map, swirls,
wisps) are evaluated into voxels, and rays read nothing but voxels. Step two, later and apart, replaces
the generator by one that follows from causes, and removes the maps with their loading time.

## Requirements (the owner's)
- "actual physical voxels being what makes up the visuals of gas structures, no faking any of the data"
- "voxels should still be [as wide as the ground's, 1/16 m], I'd just expect that they'd be LODs 99,999% of
  the time"; "0 galaxy load time at all past loading the LODs"
- Detail bound only by the size of the voxel or of the pixel. No wobble, popping, grid, banding, blur.
- Nothing temporal, no AI. P99,5 above 300 frames/s at 2560x1440 on an RX 9070 XT.
- Lowest algorithmic complexity first. No parallel old path: the old marches go away.

## Voxels
A galaxy is an octree of cubes along its own axes, around its middle. Every width is 2^n times 1/16 m, the
finest level is n = 0, the root is the smallest that covers the galaxy (n about 71 for 65.000 pc). A node is a
brick of 8^3 voxels, stored as 9^3 samples at voxel corners, so neighbours of one level share samples and a
trilinear lookup needs no other brick. A sample holds what a cubic parsec there has: old stars, young stars,
shining hydrogen, dust. 8 bits each, square-root coded relative to the brick's largest (4 floats a node).
The same place gives the same numbers whenever it is made: contents depend on place and width only.

## Which bricks exist (a pure function of camera and contents)
For each octant of a node, two numbers are stored when it is made: by how much its samples bend, that is the
most that a sample differs from the mean of its two neighbours, times width, for dust (optical depth) and for light (relative
to the light there). A child brick has the weight
  w = smoothstep(bend / limit) * smoothstep(voxel width / (pixel * distance))
and exists while w > 0 (plus frustum with a margin; and always while voxels are wider than ~100 pc where
there is any dust, because contents may hide smaller clouds). What is drawn is mix(parent, child, w): continuous
in camera position, so nothing pops except bricks not made yet. If the pool runs short, the limit rises evenly.

## On the graphics card, each frame (no processor work, no read-back)
1. `update`: over all pool slots (65.536): computes w for each octant, writes `wanted` into children, lists children to be made,
   frees children that are unwanted and childless. O(bricks).
2. `make` (indirect, at most ~1.000 to 2.000 bricks a frame): takes a slot, evaluates 9^3 samples, their largest, their
   bends, writes the brick. O(new voxels). A whole new view of 28.000 bricks is there after 14 to 28 frames, coarse first.
3. `gather`, one invocation for each tile of 8x8 pixels that shows sky: walks the tree front to back (octants in the
   order given by the camera's side of each middle plane). Large voxels (projected > 4 to 8 pixels) are added up along
   4 rays per tile into a cumulative volume of 640x360x16 distances: light so far and dust so far. Small ones are appended to the
   tile's ordered list (up to 64 octants).
4. `draw`: each sky pixel goes through its tile's list only, steps of one voxel, and joins it with the cumulative
   volume: sum over fine segments i of T_fine * (C(t_i+1) - C(t_i)) + own light * T_coarse(t_i) * T_fine.
5. Dots (stars) take the dust in front of them from the same two: volume at their distance plus their tile's list.
Positions: a node keeps its cell modulo 2^32; the frame gives the camera's cell and fraction for each level, so the
difference is exact at every level down to 1/16 m.

Total: O(bricks + new voxels + tiles * nodes on the way + voxels in view), where each voxel is read about as often as pixels it covers,
or once per 4x4 pixels when large.

## Measured with a processor-side prototype (existing contents, 85 degrees, 1440 lines)
| View | Bricks | voxels per pixel < 4 px | 4 to 8 px | > 8 px |
| in the plane, to the middle | 19.045 | 7,4 | 15,3 | 118 |
| above the disc | 18.830 | 9,7 | 20 | 108 |
| in the plane, sideways | 9.686 | 5,5 | 14,4 | 125 |
| from outside | 27.744 | 12 | 13,9 | 48 |
Against a reference with a five times stricter limit and 125.000 bricks: mean difference 0,9 to 1,3 of 255 steps, 99th percentile 4.
Estimate: 27 to 45 million lookups for small voxels, 30 to 60 million for large ones at 4x4 pixels: about 1 ms on the RX 9070 XT. Memory: 65.536
bricks * 729 * 4 bytes = 191 MB, volume 29 MB, lists 15 MB.

## Known weak points, to be attacked
- Old starlight is multiplied by a factor for distance (stars bright enough are drawn one by one), at the time of drawing.
- Clumps smaller than a voxel: mean dust takes more light than clumps would.
- Contents that a coarse voxel does not show at all are never found (hence the forced split; step two must return a bound).
- Discontinuity between octants with different w; a step at the 4-to-8-pixel border between the two rates.
- Up to 128 other galaxies as trees of their own in the same pool.
- Free list with atomics, no races: frees in pass 1, takes in pass 2.
