# Jord research archive

Design notes, unfinished patches, and standalone prototypes kept off `master` so the main branch
stays clean while the project sits untouched.

| Path | Contents |
| --- | --- |
| `notes/long-voxels.md` | Exact pickup notes for the `long` (long gas voxels) and `ground` (screen-space ground) branches |
| `notes/ground-design.md` | Design for screen-space ground voxel sizing (implemented on branch `ground`) |
| `notes/causes-opus.md`, `notes/causes-neon.md` | Reports for the two causal mass-conserving gas prototypes |
| `notes/gas-*.md`, `notes/rethink-*.md` | Gas anatomy, exact volume integration, RDNA 4 analysis, and rethink studies |
| `notes/brief-*.md` | Research and implementation briefs used for those studies |
| `notes/ideas-report.md` | Early algorithm tests (cave visibility, still water, distant edits, coarse-to-fine ground) |
| `notes/jord-post.md` | Short project summary draft |
| `patches/long-next-step.patch` | Half-written next step on top of branch `long` (96 one-way grids, camera slab, front-to-back sort; uncompiled) |
| `prototypes/causes-neon/` | C++ and GLSL prototype for causal gas (stronger nebulae and sub-parsec detail) |
| `prototypes/causes-opus/` | C and GLSL prototype for causal gas (stronger spiral galaxy structure) |
