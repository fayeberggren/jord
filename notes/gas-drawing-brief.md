# The problem: drawing gas exactly

## What there is

A voxel game (Rust, Vulkan compute shaders only, Linux) draws galaxies from voxels of gas.

- Image: 2560x1440. Graphics card: Radeon RX 9070 XT (RDNA 4, Mesa RADV): 64 compute units, 4096 lanes at about 2,97 GHz,
  256 texture units, 16 GB. An 85 degree field of view, so one pixel is about 0,7 mrad.
- Data: a sparse octree of cubes ("bricks") of 8x8x8 voxels, aligned to one grid. Each voxel holds four densities:
  light of old stars, of young stars, of hydrogen, and dust (8 bits each, times a scale for each brick).
  At most 65.536 bricks live in a pool. Which ones exist follows from the camera: a cube is cut into eight where the image would
  visibly change without that. Neighbouring cubes differ by at most one size. Bricks are made on the card, about 200-1000
  for each frame while the camera flies.
- Picture: L = integral of e(t) * exp(-integral of k) dt along each pixel's ray, front to back. Dust takes 0,75 / 1 / 1,33
  times its density from red, green, and blue. Order matters, since dust in front darkens what is behind.
- Typical views: 26-50 cubes on each ray (99th percentile 45-100), 59 cubes in the list of each 8x8 pixel tile. Most of them
  have voxels that look 4 to 60 pixels wide. About 40 % of the cubes on a ray add less than 0,1 % to the pixel.
- Stars are drawn separately as dots (100.000 to 300.000 in the image). Each needs the dust between it and the camera.

## What is demanded

1. Exact: each pixel's own ray through the stored voxels, with the exact length of its way in each. The difference to the
   exact integral must stay below half a step of an 8-bit display.
2. Forbidden: ray marching with sample steps that miss or smear voxels, drawing at a lower resolution and filling in between,
   anything temporal (reuse of earlier frames), denoising, neural networks, noise that hides errors.
3. No visible cubes, grid lines, or seams between cube sizes.
4. Less than about 1,2 ms for all gas in the image, on every frame while the camera flies. The whole frame has 3,33 ms.

## Measured so far

- One compute pass over 8x8 tiles, each wave looping over its tile's cubes, 2-4 trilinear samples for each cube, blend with
  the next larger cube near borders between sizes: 3,2-4,5 ms. Its loop takes about 105 vector and 280 scalar instructions
  for each cube, 3,4 million (wave, cube) pairs for each frame.
- Drawing large voxels once for 4x4 pixels and interpolating: 1,2-1,5 ms, but it shows as faint lines, so it is forbidden.

## Two readings of "the stored data"

(a) each voxel is a cube with one uniform density. Then the integral is a sum of density times length, but edges of voxels show
    unless voxels are small or alike enough.
(b) densities are stored at the corners of voxels and change (tri)linearly between them. Then the integral over a voxel is that of
    a cubic polynomial, which Simpson's rule gives exactly.
Both are allowed to be discussed. Say what each would cost.
