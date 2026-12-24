# Problems

Open development problems and known faults for Jord (see also [TODO.md](TODO.md)). Entries keep permanent `#N` reference numbers and are ordered highest severity first. Delete an entry only when the underlying issue is completely fixed, never on a technicality.

## Open

### #177 — Jord: edits far away vanish or look rougher, and each edit costs too much light
- **Severity:** 3/10 (Low — there is no building in the game yet)
- **Where:** `MAXIMUM_EDIT_LEVEL` in `src/world.rs`, `src/sector.rs`, `src/openness.rs`, `shaders/shading.glsl`
- **Problem:** (1) edited voxels exist up to level 6 only, so a changed place disappears beyond about 14 km. (2) Edited leaves store no surface plane, so far away they are not averaged: they shimmer more than generated ground and get a slightly different patch of openness. (3) One edit refills the openness of whole sectors at seven levels, which takes six to seven frames of its budget. (4) Columns are generated in full for boxes that hold only air, which wastes processor time while flying high.
- **Fix:** suggested: with the building feature, reduce edits for every level, fit planes to edited leaves, and refill only the openness cubes that the edited voxel touches; take "only air here" from the next coarser level.
- **Check:** `grep -n 'MAXIMUM_EDIT_LEVEL: ' ~/projects/programming/jord/src/world.rs`
- **Found:** 21/12/2026

### #341 — Jord: gas near a galaxy never comes to rest while the camera stands still
- **Severity:** 2/10 (Low — hard to see: up to 5 of 255 in brightness)
- **Where:** `~/projects/programming/jord`: probably `need` and `settling` in `shaders/update_gas.comp` (cause not looked into)
- **Problem:** in two views near the galaxy of `seed=4`, about 165 to 2.000 of 3.686.400 pixels change with every frame, still after 55 frames. At 1280×720 the image goes round in a cycle of 5 frames. `docs/rendering.md` promises a still image for a still camera. On the branch `gas` (121074e) the same view came to rest at 640×360, so merging it may already fix this.
- **Fix:** suggested: only let a brick of gas change its size when the need leaves a range, not at one limit.
- **Check:** with the environment for the processor (`~/.cache/jord/work/env.sh`) and the branch `count`: `headless count seed=4 latitude=9.322745 longitude=94.399145 above=7.176569e20 yaw=-19.0912 pitch=-75.2897 width=640 height=360` ("pixels change by themselves" = still true; 11 on 24/12/2026)
- **Found:** 24/12/2026

### #324 — Jord: the release binary contains paths of the home folder
- **Severity:** 1/10 (Low — metadata leak; only matters if a built binary is given to someone)
- **Where:** `~/projects/programming/jord`: every release build
- **Problem:** places of panics in the standard library and in `ash` are stored with the full path of their source, which begins with `$HOME/.local/share/`. Whoever gets the binary can read the account's name.
- **Fix:** suggested: `--remap-path-prefix` for both folders in the flags of the build that is given away, or `trim-paths` in the release profile once the oldest supported Rust has it.
- **Check:** `strings target/release/jord | grep -c "$HOME/"` (above 0 = still true)
- **Found:** 24/12/2026

### #339 — Jord: three places name three different numbers of storage images that a graphics card needs
- **Severity:** 1/10 (Low — wrong text only; the check itself is right)
- **Where:** `~/projects/programming/jord`: `docs/building.md` (25), the error message in `src/gpu.rs` (24)
- **Problem:** the code needs 26 (`STORAGE_IMAGES`), and turns away cards with fewer. Whoever reads the page or the message is told a smaller number.
- **Fix:** suggested: write 26 in the page, and build the message from the constant.
- **Check:** `grep -rnE '[0-9]+ storage images|STORAGE_IMAGES: u32' ~/projects/programming/jord/docs/building.md ~/projects/programming/jord/src/gpu.rs`
- **Found:** 24/12/2026
