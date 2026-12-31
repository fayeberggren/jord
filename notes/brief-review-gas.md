# Brief: independent review of the branch `gas`

First read `/home/faye/.cache/jord/research/brief-common.md`; all of it binds you. This is a review: change nothing in the
repository, commit nothing, and keep it light on the machine (reading, the shader compiler, small checks).

## What to review

`git diff master...gas` in `/home/faye/.cache/jord/work/ff` (worktree of the branch; another agent works in it, so read the
commits, not the working files: `git show gas:<path>`). It replaces how the gas of galaxies is drawn: voxels ("bricks" of
8x8x8 with 9x9x9 corner samples), one list for each area of 32x32 pixels, rays through every layer of voxels. The order of
the steps is place_gas, link_gas, blend_gas, (openness, beams, trace), list_gas, draw_gas, draw_dots, update_gas, plan_gas,
make_gas. `docs/galaxies.md` ("Voxels of gas") and `docs/rendering.md` describe it.

None of it has ever run on a real graphics card, only on Mesa's software renderer. The machine of the owner froze once
because of a test on her card, with other work open. So the most important question is the first one.

1. **Can anything in it hang, crash, or corrupt a real card (Radeon RX 9070 XT, RADV, waves of 32)?** Loops that may not
   end, also with NaN or infinity or with stale or half-written data; accesses outside of buffers, images, and shared
   memory; indices of -1; data races between invocations, subgroups, and dispatches that the software renderer does not
   show (it runs each subgroup to the end; a card interleaves them); missing barriers between dispatches in
   `src/renderer.rs`; barriers in control flow that is not uniform; `subgroup` assumptions (full subgroups, size 32,
   order of invocations); shared memory above 32 KiB; dispatches that could run for seconds.
2. Correctness of the image: where light or dust is lost, counted twice, or jumps between frames; what happens when lists
   are full (`most_in_area`, `listed`, `most_in_cell`, `most_requests`, whole-number overflow of `met_by`); at the edges of
   the image; for galaxies seen from inside and outside; for more than one galaxy; when the window changes its size.
3. The claims in the docs and comments that the code does not keep, big-O statements that are wrong.
4. Dead code, names, or parts that are more complicated than what they do.

A bug of this kind was found an hour ago: a group without any piece made `findLSB(0)` = -1 an index. Look for its
relatives.

Check each finding against the source before you report it. For each: file and line, how it happens with concrete values,
how bad it is, and the smallest fix. Order by severity, and say plainly which parts you read completely and which you did
not. Do not pad the list.
