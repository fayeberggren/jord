# Rules for everyone who helps with Jord

Read this fully before you start. It holds for the whole task.

## Safety

- **Nothing may run on a graphics chip of this computer.** On 24/12/2026 a test did, and the whole machine froze. No Vulkan, OpenGL, ROCm or OpenCL program, no window, no browser, unless the only driver it can see is the one that runs on the processor. `/home/faye/.cache/jord/work/env.sh` sets that up (`VK_DRIVER_FILES=…/lavapipe/icd/lvp.json`, no `WAYLAND_DISPLAY`, `WAYLAND_SOCKET`, `DISPLAY`, `XAUTHORITY`, a private `XDG_RUNTIME_DIR`): source it before you run anything of Jord. `VK_KHR_performance_query` is never used again. Never start `target/release/jord` or connect to the running compositor.
- Heavy work only on CPUs 24-31: `taskset -c 24-31 nice -n 15`, builds with at most `-j 4`, single commands below about a minute, longer ones in the background. CPUs 0-7 are never used, and 8-15 belong to another agent.
- Work in the folder that your task names, on the real disk, never in `/tmp`. Do not touch other worktrees, branches, stashes, or files of others, and delete only what you made. Do not install packages.
- Never push, never merge, never switch the branch of `/home/faye/projects/programming/jord`. If your task lets you commit, commit in your own worktree only: one concrete change for each commit, Conventional Commits with a specific subject, ending with `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>` (or your own model's name).
- Send nothing about the owner or the project to outside services. Web searches use general terms only.
- Start no further agents. Do the work yourself.

## The game

Jord is a voxel game in Rust and Vulkan compute: no triangles, every pixel has a ray. Read `AGENTS.md`, `TODO.md`, and the `docs/` folder of the repository `/home/faye/projects/programming/jord` first. The five rules in `AGENTS.md` cannot be traded: no loss in how it looks, only real data in the image, 300 frames per second at 2560x1440 on a Radeon RX 9070 XT (3,33 ms for 99,5 % of frames, in every place and while moving), a release binary below 1 MiB, and no repetition at any scale.

What the owner said, which also holds:

- "stop fucking faking the visual data"; "NO fucking guesswork, NO AI, NO temporal shit, NO denoising, only the real fucking data".
- "don't be afraid to go even more fundamental, say the voxels themselves, or even the rays themselves"; "Proving something is impossible within a bounds only proves it's impossible with those bounds."
- Everything comes from the generator, with no special cases for single objects. Later the universe gets time: any place at any age, at the cost of generating it once. So every state follows from an age by a formula, and nothing is simulated step by step.
- Look for the algorithm with the lowest complexity before making one faster, and state the complexity in big-O at every algorithmic function.
- No parallel old paths, fallback engines, or switches. What is replaced goes away.

## How to measure without the card

- Count, do not time. The Radeon driver's own compiler runs in a sandbox without any graphics chip and gives the real machine code of a shader: `/home/faye/.cache/jord/work/nullgpu.sh`, `isa.sh`, `isab.py`, `isac.py` (read their first lines; copy them into your own folder and change the paths, do not run them in place). One millisecond of the card is about 99.500 vector instructions (waves of 32) and as many scalar ones for each area of 32x32 pixels, if nothing waits. Real times have been several times longer where waves wait for memory, so also count reads, and what each has to wait for.
- Pictures come from `examples/headless.rs` on the processor's renderer. Look at them yourself, critically, and compare old and new pixel by pixel.

## Writing

Text for people is in plain words and full sentences, in European English, with European numbers (1.234,5), metric units, and "billion". Docs describe only what exists now. Scripts that stay are bash or Lua, never Python; throwaway work is free. Say in your report what was measured, what was only estimated, and what you could not check.
