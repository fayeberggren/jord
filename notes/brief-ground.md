# Brief: ground that follows the screen, in less time

Read `/home/faye/.cache/jord/research/brief-common.md` first.

## The owner's words

- "I feel like we could improve on the LODs, by instead having certain nested LOD levels, instead having it be fully dynamic based on the screen resolution and where the screen is facing (alongside other things like FOV or whatever with zooming and stuff)"
- "LODs should be visually lossless […] zero noticeable different to the user between full rendering and LODs, and it should also update for things like window size changes, zooming in/out, fov changes, etc etc"
- "I can see the square where it stops rendering actual voxels. They're supposed to be seemless"; "the LODs really aren't seemless with the screenspace rendering, up close at least"
- World generation has to be fast, smooth and constant, without bursts, pauses or a hole while flying at any speed. Being underground costs no more than being above ground. The game must not make the computer lag.
- No fake terrain, no fog, no fade, no tint, black sky, one fixed brightness for each face, materials exact to the voxel.
- Caves, building and breaking come later, so nothing may rely on the ground being a height field.

## Where it stands

Fourteen nested boxes of sectors around the camera (`src/level.rs`, `src/workers.rs`, `src/sector.rs`, `src/tree.rs`, `src/streamer.rs`, `shaders/trace*.glsl`, `shaders/search.glsl`, `docs/loading.md`, `docs/rendering.md`, `docs/world.md`). On the real card a frame on the ground takes 3,4 to 3,8 ms, up to 6,8 ms near the corners of the grid, of which rays take 1,8 to 5 ms (`docs/performance.md`). The goal is 3,33 ms in every place, with as much room below that as you can get, since far more is to come (shadows, water, plants, many materials).

## The task

1. Restate the problem from the outcome: what is the least that the image needs to know of the ground, and where does the present design do work, or hold memory, that the image does not contain? Name the assumptions (boxes, sectors of fixed size, levels by distance, sparse trees of 4³, planes for each node, rays that start from nothing for each tile) and ask of each what happens without it. Research recent and little-known work, and open what you cite.
2. Write the design to `/home/faye/.cache/jord/research/ground-design.md` (result first, at most 2.000 words): what decides how large a voxel is at a place (its size in pixels, the direction of view, field of view, window size, what hides it), how the change between sizes stays invisible, what happens when the camera turns fast, how it loads evenly at any speed, memory, complexity in named sizes, and what it costs by count. Compare at least two designs that differ in kind.
3. Then build the best one completely, without waiting for an answer, in your own worktree on the branch `ground`, replacing the old path. Keep every test that still makes sense, and change those that describe the old design. Update the docs and `TODO.md` in the same commits as the behaviour.
4. Prove it: counts of machine instructions and memory reads before and after for the views in `docs/performance.md` (standing, 150 m up, 100 km up, underground, at a corner of the grid), pictures before and after compared pixel by pixel, a flight without a hole or a jump, `cargo test`, `cargo clippy`, `cargo fmt`.

Another agent is changing how gas is drawn on the branch `gas` (`shaders/*gas*`, `bricks.glsl`, `glow.glsl`, `src/gas.rs`, the gas part of `src/renderer.rs`), and the branch `small` has made the binary smaller (its shaders are listed in `src/shaders.rs`). Stay out of the gas files, and keep changes to `src/renderer.rs`, `src/gpu.rs` and `src/pass.rs` small, so that all of it can be joined later.

Your final message: at most 400 words, with the branch, what works, the counts before and after, what is not finished, and what only a real card can show.
