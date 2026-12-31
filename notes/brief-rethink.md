# Brief: rethink how Jord stores, generates and draws gas

You are asked to invent, not to tune. Read this file fully first. It is all the context you have, plus the files it names.

## Hard safety rule

Nothing may run on a graphics chip of this computer. A test did on 24/12/2026 and the whole machine froze. No Vulkan, OpenGL, ROCm, or OpenCL program, no window, no browser, unless the only driver it can see is the one that runs on the processor: `VK_DRIVER_FILES=/home/faye/.cache/jord/lavapipe/icd/lvp.json`, with `WAYLAND_DISPLAY`, `WAYLAND_SOCKET`, `DISPLAY` and `XAUTHORITY` unset and a private `XDG_RUNTIME_DIR`. You will hardly need even that: prototypes in C, C++ or Rust on the processor count operations just as well. Use only CPUs 24-31 (`taskset -c 24-31 nice -n 19`), at most 6 threads, single runs below a minute. Do not install packages. Do not touch the repository or its worktrees except to read. Work in `/home/faye/.cache/jord/rethink-<opus or neon>/`, never in `/tmp`, and commit nothing.

## The game

Jord is a voxel game in Rust and Vulkan compute (no triangles, no rasteriser: every pixel has a ray). The universe is generated from one seed: galaxies in their true sizes and distances, stars, planets. Real voxels are centimetres wide. What is far away is drawn from larger voxels that hold the average of what is inside. The present step is gas and unresolved starlight in galaxies and nebulae: thin, glowing, with dust that dims and reddens what is behind it. You see it from inside the galaxy, from outside, and from the ground at night.

Present design, for reference, not as a bound (branch `gas`, worktree `/home/faye/.cache/jord/work/ff`: `shaders/gas.glsl`, `layers.glsl`, `list_gas.comp`, `cut_gas.comp`, `join_gas.comp`, `draw_gas.comp`, `make_gas.comp`, `contents.glsl`, `docs/galaxies.md`):
- An octree of bricks for each galaxy, 8^3 voxels each (9^3 samples, four values: old stars, young stars, glowing hydrogen, dust), in a pool of 65.536 bricks. Bricks are made on the graphics card when the view needs them, from maps and noise, and kept.
- To meet the time, voxels are 8 to 64 pixels wide on the screen. That is far too coarse: detail should go down to the pixel.
- Each 8x8 tile has a list of cubes; each pixel's ray goes through all of them in order. In a hard view a ray meets 37 cubes (whole bricks or eighths) out of 51 listed and takes about 77 filtered samples. All of it costs 3 to 5 ms; the whole frame may cost 3,33.
- The next step was to be gas whose shape follows from what happened there: gas starts as a smooth disc, and events (star clusters blowing bubbles, supernovae, collapsing clouds, shear, spiral arms) push it around, each with an age, so that the state at any time follows from a formula, without simulating what came before. One form of it: each event is a map of space that keeps the mass, and the density at a place is found by going back through the events that covered it, newest first (`/home/faye/.cache/jord/research/gas-design.md`, `gas-anatomy.md`, `gas-voxels.md`).

## What the owner wants

- "stop fucking faking the visual data"; "NO guesswork, NO AI, NO temporal, NO denoising, only the real data". Forbidden: samples at steps along a ray instead of everything on it; drawing at a lower resolution and filling in the pixels between; anything taken from earlier images; light, colour or structure with no generated thing behind it.
- No visible difference between a large voxel and the real ones in it. Detail bound by the pixel or the real voxel, never by what generated it.
- Nothing in the universe repeats, at any scale.
- 99,5 % of frames below 3,33 ms in every place and while moving, at 2560x1440 on an RX 9070 XT (64 compute units, 4096 lanes at about 2,9 GHz, 256 bilinear samples per clock, 8 MB L2, 64 MB L3, about 640 GB/s), without slowing the desktop. Everything that is not gas already takes about 1 ms.
- The release binary below 1 MiB (it is at 0,94 MB). No loading, no galaxy that pops in or is coarse for a while, no matter how fast you fly.
- Later the whole universe gets time: any place at any age, at the cost of generating it once.
- Her latest words: "don't be afraid to go even more fundamental, say the voxels themselves, or even the rays themselves. Hell, you may even figure something out by first revolutionising the LOD rendering to then unlock or figure out something in the related areas surrounding the LODs like the voxels themselves, or something in the voxels revolutionising the LODs, and then that may revolutionise whatever the hell is blocking your performance work." And: "Proving something is impossible within a bounds only proves it's impossible with those bounds."

## The task

1. Restate the problem from the outcome: what does a pixel really need to know, what is the least information in such an image, and where does the present design do work that the image does not contain? Name every assumption that the present design makes (what a voxel is, what shape and place a large voxel has, that voxels are stored, that generating and drawing are separate, that a ray visits things in order, that each pixel starts from nothing) and ask of each what happens without it.
2. Develop at least three designs that differ in kind, not in parameters. For each: what is a voxel, what is an LOD, what does a ray do, how the picture comes about, why it breaks none of the owner's rules (or exactly which reading of a rule it needs), its complexity in named sizes, and an honest count of operations, samples and bytes for each pixel in a hard view, both standing still and flying fast.
3. Search the literature for work that is near, also outside of graphics (radio astronomy imaging, tomography, fast summation, computational geometry, signal processing, compression, particle methods). Open what you cite.
4. Take the most promising one and try to break it with a small prototype on the processor: a synthetic galaxy or nebula with detail at all scales, compared pixel by pixel with an exact sum, with operations counted in the program itself and not timed. Say which numbers are measured and which estimated.
5. Say plainly what would kill the design, and what you could not find out.

Write the report to `/home/faye/.cache/jord/research/rethink-<opus or neon>.md`: the result first, then the reasoning, at most about 2.500 words, with numbers. Your final message should be a summary of at most 400 words.
