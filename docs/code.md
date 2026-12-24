# Source code

## Files

| File | Responsibility |
| --- | --- |
| `src/main.rs`, `src/lib.rs` | Start, list of modules |
| `src/app.rs` | Frame loop |
| `src/clock.rs` | How long each frame moves the camera for |
| `src/window.rs`, `src/input.rs` | Window, showing images, keyboard and mouse |
| `src/wayland.rs`, `src/protocol.rs` | Messages to the compositor, the objects they are about |
| `src/offers.rs` | Which images the compositor takes, and with which card it draws |
| `src/system.rs` | Linux system calls |
| `src/camera.rs`, `src/pace.rs` | Position, direction, field of view, and how fast they change |
| `src/random.rs` | Random numbers that are the same for the same place |
| `src/web.rs`, `src/cosmos.rs` | Which galaxies exist and where, and how far and how long ago something is |
| `src/galaxy.rs` | The sizes and amounts of everything in a galaxy |
| `src/groups.rs`, `src/swirls.rs`, `src/anatomy.rs` | Arms and clouds, the ways in which clouds are ragged, and the map of a galaxy made of these |
| `src/wisps.rs` | How clouds split into smaller ones, down to any size |
| `src/stellar.rs` | How many stars there are of each kind, with their sizes, temperatures, and colours |
| `src/spread.rs`, `src/population.rs` | Where a galaxy's stars are, and which of them are close enough to be seen |
| `src/dots.rs`, `src/stars.rs`, `src/galaxies.rs` | Lists of what is seen as dots: those of stars and those of galaxies, with the maps of these |
| `src/universe.rs`, `src/traveller.rs` | A star and the bodies around it, the camera's way among them, to other stars, and to other galaxies |
| `src/start.rs` | Where a game starts |
| `src/globe.rs`, `src/placement.rs` | The planet's grid and the flat map of it, which ground each part of the map shows |
| `src/vector.rs` | Vectors in space, and complex numbers for points in a plane |
| `src/world.rs`, `src/terrain.rs` | Voxels, edits, generated heights |
| `src/sector.rs` | Sectors built from the world |
| `src/tree.rs`, `src/surface.rs` | The form in which they are stored, the planes in it |
| `src/view.rs` | What a camera needs loaded |
| `src/streaming.rs` | Which boxes to load, in how much memory, and what to build again after edits |
| `src/level.rs`, `src/torus.rs` | The sectors of one level, its box, and what the shaders know of them |
| `src/storage.rs` | Where sectors lie in memory |
| `src/workers.rs` | Building sectors in the background |
| `src/bits.rs`, `src/order.rs`, `src/vectorised.rs` | Masks of 64 bits, sorting, loops compiled for each kind of processor |
| `src/frame.rs`, `src/sky.rs` | What the shaders know about a frame, and about the balls in the sky |
| `src/starlight.rs`, `src/glow.rs`, `src/textures.rs` | What the shaders read of the dots, of each galaxy, and of the maps |
| `src/gas.rs` | The memory for voxels of gas, and which galaxies have any |
| `src/openness.rs` | Which parts of the openness cubes to measure |
| `src/renderer.rs`, `src/pass.rs` | The steps of a frame, their pipelines and bindings |
| `src/shaders.rs` | The list of shaders, unpacking them when the game starts |
| `src/presentation.rs` | Images that the graphics card draws and the window shows |
| `src/fences.rs` | The kernel's fences, by which Jord and the compositor take turns |
| `src/gpu.rs` | Device, memory |
| `src/glsl.rs` | Comparing the shaders with Rust in tests |
| `shaders/*.comp` | The [steps of a frame](rendering.md#the-steps-of-a-frame), and `inspect.comp` for the [other modes](building.md#render-without-a-window) |
| `shaders/world.glsl` | Looking up voxels |
| `shaders/rays.glsl`, `shaders/search.glsl`, `shaders/trace.glsl` | The way of a ray, searching a line for voxels, following a ray |
| `shaders/hit.glsl`, `shaders/beams.glsl`, `shaders/lists.glsl`, `shaders/image.glsl` | What the steps of a frame leave for each other |
| `shaders/borders.glsl` | What lies between the faces behind two neighbouring pixels |
| `shaders/material.glsl`, `shaders/lighting.glsl`, `shaders/openness.glsl` | Colour of voxels, light on their faces |
| `shaders/relief.glsl` | Light on ground whose hills are smaller than its voxels |
| `shaders/shading.glsl` | What a pixel sees of them |
| `shaders/sky.glsl` | What a pixel sees beyond all voxels |
| `shaders/galaxy.glsl`, `shaders/contents.glsl` | What there is at a place in a galaxy, and in a voxel of gas |
| `shaders/gas.glsl`, `shaders/glow.glsl`, `shaders/bricks.glsl` | The voxels of gas, how much light and dust get through to the camera, and the way of rays through the voxels |
| `examples/headless.rs` | Images and benchmarks without a window |
| `examples/headless/*.rs` | Its mode that [counts the work of a frame](building.md#count-the-work-of-a-frame): `count.rs` stands between the renderer and Vulkan, `counted.rs` adds counters to a shader, `spirv.rs` reads it, `varying.rs` finds what differs within a group, and `work.rs` has the costs |
| `build.rs`, `build.sh` | Compiling and [packing the shaders](#shaders-in-the-binary), [commands](building.md#commands) |

## How the parts depend on each other

```mermaid
flowchart LR
    globe --> terrain --> world --> sector --> workers --> level --> streaming
    terrain --> surface --> tree --> sector
    terrain --> frame
    tree --> storage
    storage --> workers
    streaming --> frame --> renderer
    level --> openness --> renderer
    wayland --> protocol --> input --> window --> presentation --> app
    renderer --> presentation
    protocol --> offers --> window
    fences --> window
    camera --> view --> streaming
    view --> universe --> traveller --> app
    camera --> traveller
    universe --> sky --> frame
    galaxy --> anatomy --> spread --> population --> stars --> traveller
    cosmos --> web --> galaxies --> traveller
    galaxy --> web --> population
    anatomy --> galaxies
    population --> start --> traveller
    stars --> starlight --> renderer
    galaxies --> starlight
    galaxies --> glow --> renderer
    galaxies --> textures --> renderer
    globe --> placement --> sector
    globe --> view
    globe --> frame
    level --> view
```

Each arrow leads from a part to one that builds on it. `app` also uses most of them directly.
Neither the world nor the loading knows about Vulkan: `storage` asks for memory, which comes from
[gpu.rs](../src/gpu.rs) in the game and from plain main memory in the tests.

## Shaders in the binary

`glslc` writes 1,4 megabytes for all shaders. `build.rs` packs them into 0,09, and
[shaders.rs](../src/shaders.rs) unpacks them when the game starts. `inspect.comp`, which only the
[other modes](building.md#render-without-a-window) need, is packed separately, and the game goes
without it.

Much of the code is in several shaders, or several times in one. It only looks different because
`glslc` numbers the results of all instructions in another way each time. `build.rs` therefore gives
them new numbers first: the same type or constant gets the same one in every shader, and all other
results are counted in the order in which they appear. That changes nothing about what a shader does.
Each word is then guessed from the ones before it, and only what the guesses get wrong takes up
room. The build fails if what is unpacked is not the same as what was packed.

For the new numbers, `ids` in `build.rs` has to know which words of an instruction are such numbers.
If a shader uses an instruction that is not listed there, the build stops and names it.

## Threads

| Thread | Work |
| --- | --- |
| The main one | Window, input, camera, moving the boxes, and telling the graphics card what to draw |
| `jord-world-0` and further | Building sectors, with lowered priority |
| `jord-stars` | Making lists of stars |
| `jord-galaxies` | Making lists and maps of galaxies. Large maps and the swirls take up to four more threads for a moment |

The main thread hands out jobs through a queue and gets finished sectors through a channel. It
never waits for a sector. Before a thread builds one, it takes a snapshot of the edits there, so
edits can go on meanwhile.

## Tests

`./build.sh test` runs them. They need no graphics card and no compositor, and open no window.

| What is tested | How |
| --- | --- |
| The planet's grid | The way to the grid and back. Rows of voxels run on across the edges between faces. Voxels are as large as documented, everywhere on the planet. The map shows what a straight way over the ground leads to, also around corners. The shaders' series against the exact function |
| Terrain | Against a second, plain version of the same function with more exact numbers, on every level, on all faces, and close to corners. The roughness of each level against the slopes that it shows |
| Sectors | Voxel by voxel against the world, with edits. The planes in the trees must never call air solid or solid air |
| Loading | A camera flies through the world while every visible box has to be complete and correct. Memory runs out on purpose. Every frame is drawn as late as possible, and still has to find all that it was made for |
| Stars | As many as in the real sky for each brightness. The same ones wherever a list begins. Flights to near and far ones, and on to their planets |
| Galaxies | As many of each kind and mass as were counted. Distances, times, and redshifts against published ones. Stars, gas, and light in the map, in the rings, and in the stars themselves have to agree with what the galaxy should have. A flight around the universe ends where it began |
| Openness cubes | Every block that claims to be measured has to hold the right place |
| Shaders | Their source is read, and each structure and number that Rust shares with them is compared. Their 16 slopes for hidden hills against 641.601 |
| Counting work | Every shader has to consist of instructions with a known cost. What is the same for a whole group, also after a loop, on a small shader |
| Window and input | The test plays the compositor over a pair of sockets |
| Fences | With the kernel's own. These tests are skipped where no graphics card offers them |

No test runs the shaders. `mode=reference` of the
[headless example](building.md#render-without-a-window) shows what their image has to look like.
