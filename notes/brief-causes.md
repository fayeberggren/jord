# Brief: gas shaped by what happened to it

Read `/home/faye/.cache/jord/research/brief-common.md` first. Two agents get this brief and work apart from each other. Do not read the other one's folder.

## The owner's words

- "You should also fix up the actual gas […] they're still just ugly blobs that tell no story with no unique structure, and the galaxy gas itself looks very unrealistic and computer generated and ugly"
- "how nebulae form is very important to how it looks, as every nebula has a unique structure and formation causing these beautiful shapes and geometry from how the explosion happened and what elements from the explosion and where it's meeting other dust or if another nearby star exploded or if there's new stars forming there, etc etc, all accumulating to a beauty of a structure of just a single nebula"
- "the exact precise detail should also apply to all other gasseous structures too such as nebulae. Detail should be bound by the size of the voxel or the pixels on the screen, not by the generation creating it"; "actual gas […] would have fine detail with individual voxel precision"
- "there should be absolutely 0 repetition in the entire universe"
- "0 galaxy load time at all"
- "it's fine if you use real [nebulae and galaxies] as reference points on what looks and feels realistic, but only to get a realism gauge […], not as a means to match it or recreate it". She prefers researched anatomy over reference pictures: "it should just look realistic and good".
- "there's no glow that comes from no structure": light outside a star needs both a star and gas that is really there.
- No blur, no hard outer edge, no massive bright middle, no wobbling, no pattern.

## Where it stands

Voxels of gas hold four amounts: old stars, young stars, shining hydrogen, and dust. An octree of bricks of 8³ voxels (9³ samples) is made on the graphics card while you fly, each brick from its place alone (`shaders/make_gas.comp`, `contents.glsl`, `galaxy.glsl`). The contents come from flat maps of each galaxy, made on the processor (`src/anatomy.rs`, `src/groups.rs`, `src/textures.rs`), and two noise cubes that repeat (`src/swirls.rs`, `src/wisps.rs`). All of these are to go away: they take time to load, repeat, and look like blobs.

The facts of how gas in galaxies is built are in `/home/faye/.cache/jord/research/gas-anatomy.md`. Read it fully. Add what is missing from primary sources that you open.

## A direction to start from, not a bound

Gas begins as a smooth disc, and events push it around: star clusters blow bubbles, supernovae follow, bubbles run into each other and into dense clouds, clouds collapse, shear of the turning disc draws everything out, arms compress it, single stars blow small bubbles and shed shells, down to the smallest voxel. Each event comes from a random number for its cell of space and time (nothing is tiled), has an age, and is a map of space that keeps the mass, for example `q = c + cbrt(1 − h·C(r))·(p − c)` with the matching factor for the density. The density at a place follows by going back through all events that covered it, the newest first, to the place in the undisturbed disc that the gas came from. A child brick can start from what its parent knows: if a sample holds *where its gas came from* and how much it was squeezed, a brick only has to add the events of its own size, so its cost does not grow with the depth of the tree. `rethink-opus.md` and `gas-design.md` in the same folder say more. You may drop any of this for something better.

It has to be possible at a cost of at most about 3.000 instructions for each sample of a brick, with a fixed and small amount of memory for each brick, and without anything prepared on the processor beyond some hundred numbers for each galaxy. The game also places single stars on the processor, so the amount of stars and dust in a region has to be computable there too, with the same result.

## The task

1. Write down which causes shape gas at each size, from 30.000 parsecs to a hundredth of one, what each leaves behind and for how long, and which few of them together make a galaxy and a nebula look real. State what your generator leaves out.
2. Build a prototype on the processor (Rust or C, optimised, in your own folder), which generates voxels exactly as the game would (from parent to child, only from the place, the size and the seed) and draws them with one ray for each pixel, with dust in front of light. It must be able to draw any place at any size and any age.
3. Draw pictures of at least 1.280×720 pixels, look at each critically, name what looks computer generated, find the cause, and improve the generator until you cannot tell it is one: a spiral from above, inclined, and from its edge; an irregular one; from inside a disc towards its middle; a region of 1.000 parsecs with bubbles; three different nebulae (around a young cluster, the remains of a supernova, a dark cloud with stars being born) at 100, 10 and 1 parsec wide; and the same nebula at four ages. Show that different seeds give really different shapes, and that nothing repeats or lines up along the axes or with bricks.
4. Test it: the mass stays the same, a brick made from its parent equals the one made from the beginning (say how far off), a voxel equals the mean of the eight smaller ones in it (say how far off), and count the operations for each sample.
5. Report to `/home/faye/.cache/jord/research/causes-<opus or neon>.md`, at most 2.500 words: the result first, then the algorithm precisely enough to write the shader from it (formulas, constants with their sources, order of evaluation, memory layout), its cost, the weak points, and a list of the pictures with one line each on what is still wrong with them.

Work in `/home/faye/.cache/jord/causes-<opus or neon>/`. Commit nothing. Your final message: at most 300 words, with the paths of the best pictures.
