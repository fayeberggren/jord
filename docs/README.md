# Jord wiki

These pages describe what Jord is and how it works. Each covers one subject.

| Page | What it covers |
| --- | --- |
| [World](world.md) | The planet, its voxels, coordinates, terrain, and edits |
| [Space](space.md) | Where a game starts, stars and the bodies around them, their distances, and how they look from afar |
| [Galaxies](galaxies.md) | The universe, how far you can see in it, what galaxies are made of, and where their light comes from |
| [Levels and loading](loading.md) | How large voxels are where, what is loaded in which order, and how it is stored |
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
| Voxel | A cube of the world, about 1/16 metre wide unless a level is named |
| Face | One of the six sides of the cube from which the planet's [grid](world.md#the-grid) comes. Elsewhere, one side of a voxel |
| Map | The grid around the camera or a face, rolled out flat |
| Body | A solid ball of voxels: a planet, a moon, or an asteroid |
| Galaxy | Up to a trillion stars that belong together, with their gas and dust |
| Light-year | How far light gets in a year: 9,5 trillion kilometres |
| Parsec | 3,26 light-years, about as far as from one star to the next. A megaparsec is a million of them |
| Magnitude | How bright something looks. Each step up is 2,5 times fainter, and the brightest stars have about 0 |
| Dot | A star or a galaxy too far away to be more than a point of light |
| Glow | The light of all the stars of a galaxy that are too faint for a dot, and of its hydrogen |
| Seed | A number from which other things follow, such as all terrain of a planet |
| Edit | A change to a voxel, kept apart from the generated ground |
| Level | A copy of the world in voxels of one size. Level 0 is full size, and each further level doubles it |
| Sector | 256³ voxels of one level |
| Chunk | 64³ voxels |
| Brick | 16³ voxels |
| Leaf | 4³ voxels, the smallest group with its own storage |
| Column | All voxels, or all sectors, above and below one place. Columns of sectors are the unit that is generated, stored, and shown |
| Square | A column of sectors, seen from above |
| Piece | A chunk with a surface, or a part of one, as rays see it |
| Pose | How a piece lies in space |
| Slab | Two parallel planes that enclose the ground in a part of the tree |
| Plane | The smooth surface that the voxels of a leaf round off |
| Frame | One image of the game, and the work it takes |
| Ray | The line of sight through one point of the image |
| Edge | A line in the image where one face ends and another begins |
| Openness | The share of the light from all around that reaches a place |
| Grain | The small random difference in brightness between voxels |
| Shader | A program that runs on the graphics card |
| Compositor | The program that draws the desktop and gives each window its place |
| Fence | A sign from the kernel that a graphics card has finished |
