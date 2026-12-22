# Jord wiki

These pages describe what Jord is and how it works. Each covers one subject.

| Page | What it covers |
| --- | --- |
| [World](world.md) | Voxels, coordinates, the planet's curve, terrain, and edits |
| [Levels and loading](loading.md) | What is loaded around the camera, in which order, and where it is stored |
| [Rendering](rendering.md) | How a frame is drawn, from the first ray to the finished image |
| [Light](light.md) | Where the brightness of a pixel comes from |
| [Movement](movement.md) | Controls, speeds, and smooth motion |
| [Window](window.md) | When a frame starts, how it reaches the display, and what the compositor needs |
| [Performance](performance.md) | Goals, measured times, memory, and the cost of every algorithm |
| [Limits](limits.md) | How far the present game goes, and what it does not have |
| [Building](building.md) | Requirements, commands, images without a window, and the benchmark |
| [Source code](code.md) | Files, how they depend on each other, threads, and tests |
| [Plans](plans.md) | What is planned, and what is still undecided |

## Words used here

| Word | Meaning |
| --- | --- |
| Voxel | A cube of the world, 1/16 metre wide unless a level is named |
| Level | A copy of the world in voxels of one size. Level 0 is full size, and each further level doubles it |
| Sector | 256³ voxels of one level, the unit that is generated and stored |
| Chunk | 64³ voxels |
| Brick | 16³ voxels |
| Leaf | 4³ voxels, the smallest group with its own storage |
| Ray | The line of sight through one point of the image |
| Beam | A ray that stands for all rays near it |
| Openness | The share of the light from all around that reaches a place |
