# Instructions for agents

These rules hold for every change to Jord. They cannot be traded against each other: a change that
breaks one of them is not finished.

## Rules

1. **No loss in how it looks.** An optimisation shows exactly what was there before. Coarser voxels
   further away are allowed only where nobody can see a difference.
2. **Only real data in the image.** Every pixel comes from its own ray through the voxels that are
   there. These are forbidden:
   - ray marching: taking samples at steps along a ray instead of going through every voxel on it
   - drawing at a lower resolution and filling in the pixels between
   - anything temporal, which means anything taken from earlier images
   - neural networks, upscaling, denoising, and any other guess
   - light, colour, or structure that has no generated thing behind it
3. **300 frames per second.** 99,5 % of all frames take less than 3,33 milliseconds, in every place
   and while moving. The reference is in [Performance](docs/performance.md#goals).
4. **5 MiB.** The release binary, `target/release/jord`, is always smaller than 5 MiB.
5. **No repetition.** Nothing in the universe is a copy of something else, at any scale.

## Work

- [TODO.md](TODO.md) says what is being done, what comes next, and what is known to break the rules
  above. Update it in the commit that changes any of that.
- Look for the algorithm with the lowest complexity before making one faster. Research new and
  little-known ones.
