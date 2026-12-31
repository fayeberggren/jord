# Brief: counted work instead of frame times

First read `/home/faye/.cache/jord/research/brief-common.md`; all of it binds you.

## Goal

The owner asked for "something other than frame timings, something more objective". Give the headless tool of Jord
(`examples/headless.rs`) a mode that counts the work of one frame, per step of the frame and per pixel, so that the same
code always gives the same numbers on any machine and at any load, without a graphics chip. Then write the present
numbers and the budget into the docs.

A working prototype exists, as scratch in Python: `/home/faye/.cache/jord/work/count_spv.py` (adds counters to compiled
SPIR-V: each block of code adds what it executes to private counters, which the invocation adds to a buffer when it
ends), `/home/faye/.cache/jord/work/work.py` (prints them), `cnt.sh` beside them (runs both). Read them for the method and
its cost table. Python may not stay on disk in the project, so write it in Rust, and only into the example (or a module
that only the example compiles): the release binary `target/release/jord` may not grow by one byte.

## What it has to do

- `cargo run --release --example headless -- <the tool's own way of naming a mode, see docs/building.md>` renders a view
  on the software renderer (or whatever Vulkan device it gets) with counting shaders, and prints for each step of the
  frame, per pixel: arithmetic operations, filtered image reads, bytes read and written, unfiltered image reads, atomics
  and shared-memory accesses. Work whose result is the same for a whole subgroup is a separate column, as in the
  prototype. Subgroup instructions and everything else the shaders use have to be known to it; anything unknown is an
  error, never a silent zero.
- The image that counting shaders draw has to be byte-identical to that of the normal ones. Test that for a view on the
  ground and one in space.
- Where the counters live: the prototype abuses an offset of 64 MiB in a buffer that all shaders reach by push constant.
  Find something clean.
- Two runs of the same view have to give the same numbers. If some step is not deterministic (order of atomics), say
  which, by how much, and why.
- Think about how honest it is as a measure: it knows nothing of waits, caches, or of what the real compiler merges.
  Compare its operations per step with the machine code that the real driver makes, which `/home/faye/.cache/jord/work/isa.sh`
  gets inside a sandbox without any graphics chip (`nullgpu.sh`; use it only through these scripts), and state how far they
  are apart for three steps.
- The budget: 64 compute units with 2 units of 32 lanes each at about 2,8 GHz do about 38 billion single operations in
  3,33 ms, which is about 10.000 for each of the 3.686.400 pixels at 2560x1440. Check these numbers against AMD's own
  sources, and correct them.
- Docs: `docs/building.md` (how to run it), `docs/performance.md` (goal as counted work; a table of counted work for the
  views of the existing time table). Another branch, `gas`, rewrites how gas is drawn and has changed neighbouring
  sections of `docs/performance.md`, so keep your edits compact and in one place.
- Commit on a branch named `count` in your own worktree, in small commits as the rules say. Do not push, do not merge.

Your last message: what you built, the table of numbers, what is not exact about it, and the commits.
