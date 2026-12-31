# Drawing the gas on a Radeon RX 9070 XT: what the hardware allows

Written 24/12/2026 for the problem in [gas-drawing-brief.md](/home/faye/.cache/jord/research/gas-drawing-brief.md).
Nothing was run on the GPU for this report.

Every number has a mark:

- **[S1]**, **[M2]** and so on point to the source list at the end.
- **(compiled)** means counted in the code that the installed RADV 26.3.3 makes for this card
  ([how](#how-the-instruction-counts-were-made)). Instruction counts, not times.
- **(estimate)** means my own arithmetic from the numbers beside it.

## The result

1. **A compute pass over tiles stays the best structure**, but 1,2 ms is at the edge of what it can do, not
   comfortably inside. For 3,4 million (wave, cube) pairs my estimate is 0,9 to 1,3 ms with the loop below.
   A safe margin needs fewer pairs too, about 2,5 million.
2. **The present loop is most likely held back by its scalar instructions, not by its samples.** Each SIMD starts at
   most one scalar instruction per cycle. 280 of them for each pair take 2,5 to 3,0 ms (estimate), close to all of
   the measured 3,2 to 4,5 ms. The loop below needs about 6 for each cube (compiled).
3. **The budget for each pair is 134 cycles of a SIMD** if nothing is ever wasted, and 80 to 95 in practice
   (estimate). The loop below takes 53 issue cycles with one sample and 78 with two (compiled).
4. **Declare every buffer reference `readonly`.** Without it, RADV turns loads into vector loads whenever the shader
   also writes any image or buffer, even when the index is the same for the whole wave (compiled, and [M4]).
5. **Neither hardware blending nor ray queries win.** Blending needs 0,7 ms for the blend units alone in the best
   case and 2 to 3 ms in all. Ray queries need 2 to 3 ms only to find the cubes, which the tile lists do for 0,1 to
   0,2 ms (estimates).
6. **Going through every voxel exactly does not fit**, in either reading of the data: at least 4 ms for uniform voxels and
   5,5 ms for interpolated ones (estimates from compiled loops). What fits is one or two samples for each box, with
   the box split wherever a computed error bound says that this is not enough.

Point 6 is a decision about the picture, not about speed: see [the two readings](#what-the-two-readings-cost).

## 1. Rates

The card has 64 compute units (CU), each with two SIMDs of 32 lanes and 4 texture units, and 128 blend units (ROP)
[S13]. At 2,97 GHz that is 380 million SIMD cycles per millisecond (estimate).

### Samples and loads

| Operation | For each clock and CU | Whole card per ms | Source |
|---|---|---|---|
| Bilinear 2D sample, RGBA8, R8, RG16F, R11G11B10F, RGBA16F | 3,5 to 4,1 | 690 to 770 million | [S1], measured on this card, at L0 |
| Bilinear 2D sample, RGBA32F | 1,9 | 380 to 390 million | [S1] |
| `texelFetch` (no filter), 1 to 8 bytes | 6,2 to 7,5 | 1.240 to 1.430 million | [S1] |
| Trilinear sample of a 3D image | 2 | 380 million | estimate, see below |
| Bilinear sample of a 2D array | 4 | 760 million | estimate: same path as 2D |
| Buffer load from L0 | 128 bytes | | [S4], one wave alone |

- **3D images.** AMD's own advice for its older cards was that a bilinear sample of a 3D texture costs twice a 2D one
  [S11]. I found no published measurement of this for RDNA 4. The rate of 2 is therefore an assumption, and
  the first thing to measure.
- **sRGB against UNORM.** I found no source that reports a difference. Decoding happens before the filter. Treat
  "equal" as unverified.
- **BC formats.** AMD describes decompression and filtering as one path [S8], so BC1, BC4 and BC7 should sample at the
  full rate. No measured number was found. For bricks they are a poor fit: blocks are 4x4 texels in a slice, so 9x9
  grows to 12x12, they lose precision, and 200 to 1.000 bricks per frame would have to be encoded.
- **R16 formats.** Four half floats filter at the full rate on this card [S1]. They take twice the memory and cache.
- **Precision.** RADV reports 8 bits for the position between two texels [M9]. A sample is therefore off by up to
  1/512 of the difference between neighbouring texels on each axis (estimate).

### Caches

| Level | Size | Latency in cycles | Bandwidth |
|---|---|---|---|
| L0, vector | 32 KB for each CU | 81 | 128 bytes per cycle for one wave |
| Scalar cache | 16 KB for each pair of CUs [S6] | 26 to 36 [S3] | about 6 bytes per cycle for one wave [S3] |
| L2 | 8 MB | 230 to 255 | 7,4 to 9,5 TB/s |
| Infinity Cache | 64 MB | 360 to 390 in page order, 420 to 500 random | about 2,0 TB/s |
| GDDR6 | 16 GB | 485 to 545, 700 to 820 random | 633 GB/s |

Unmarked cells are from [S4].

**A brick of 9x9x9 texels at 4 bytes.** RADV stores 3D images in blocks where one cache line of 128 bytes holds 4x4x2
texels [M8]. In an atlas with bricks every 9 texels, each brick touches exactly 45 lines (computed over all positions
of a 576x288x288 atlas). That is 5,8 KB for 2,9 KB of data. Consequences (estimates):

- About 5 bricks fit in one L0. Neighbouring waves must draw the same bricks to reuse them, so dispatch in an order
  that keeps neighbouring tiles together.
- 28.000 bricks drawn in one frame are 160 MB of lines, or 0,25 ms of the memory's whole bandwidth, spread over the
  pass. Latency is hidden by other waves; bandwidth is not the first limit.
- RGBA16F would touch about 75 lines, twice as many bytes in nearly twice as many lines.
- Do not create the atlas so that it can also be a render target or a 2D view. Mesa's own note reports 63 frames per
  second for the 3D block layout against 19 to 26 for the others in a volume test [M7].

### Blending

| Target | Pixels per clock | Per second | Source |
|---|---|---|---|
| 32 bits, for example R11G11B10F | 128 | 380 billion | [S13], from units times clock |
| RGBA16F | 64 | 190 billion | estimate from [M6]: formats that are not narrowed on export run at the 64-bit rate |

No trustworthy measured blend rate for this card was found. The one public attempt marks its own fill rates as invalid [S5].

## 2. Waves

### What starts in one cycle

- **Wave64, one cycle for all 64 lanes:** `fma`, `mul`, `add`, `sub`, `min`, `max`, `mov` and `cndmask` on 32-bit
  floats [M1]. Measured: 0,81 instructions per cycle in one test [S5b] and 0,94 in another [S1].
- **Wave64, two cycles:** compares, all 32-bit integer and bit work, conversions, `floor`, `fract`, three-way
  minimum and maximum, packed 16-bit [M1].
- **`exp2`, `log2`, `1/x`, `sqrt`:** a quarter of the rate, so 8 cycles for a wave64 (estimate). Other
  instructions can run meanwhile: one `exp` with three `fma` took 4 cycles in wave32 [S2].
- **Wave32 with dual issue (VOPD):** two operations per cycle, only for a short list of float operations, with rules on which
  registers may pair [S7]. Every legal pair reached two per cycle [S2].
- **16-bit floats bring nothing here:** packed 16-bit `fma` reached 51 TFLOPS and 32-bit `fma` in wave64 50 TFLOPS [S1].

**Wave64 is the better choice for this loop.** For the same loop with two samples (compiled), 64 lanes need 78 issue
cycles and 6 scalar instructions as one wave64, but about 102 cycles and 12 scalar instructions as two wave32.

### Scalar work and branches

| Cost | Cycles | Source |
|---|---|---|
| Scalar instructions, independent | 1,19 each | [S2] |
| Scalar float add or multiply, when the next needs the result | 4 | [S2] |
| Branch, not taken / taken | 9 / 15 to 17 | [S2] |
| Jump back to the start of a loop | about 20 | [S2] |
| Switching lanes off and on again (`if` on a lane's value) | about 12 | [S2] |
| Value from one lane to scalar and back | 25 to 32 | [S2] |
| One more scalar load, 4 / 8 to 16 / 32 / 64 bytes | 1,2 / 1,9 / 2,1 / 4,3 | [S3] |
| Shared memory load | 32 latency, 128 bytes per cycle for each CU | [S3] |
| Barrier for a workgroup | 27 in CU mode, 94 in WGP mode | [S5b] |

A SIMD can start up to four instructions per cycle, but from different waves and of different kinds: one vector, one
scalar, one memory, one branch [S8]. **Vector, scalar and sample work therefore overlap, and the longest of the three
sets the time.** That is why 280 scalar instructions matter as much as 280 vector ones.

I found no measured latency for an image sample on this card. Plan with 300 to 500 cycles (estimate). At about 80 cycles
of work per cube, 5 to 7 waves on each SIMD hide it.

### Waves in flight

- Each SIMD has 16 wave slots and 1.536 registers of 32 lanes. All 16 run if a wave64 uses at most 48 registers
  [S5b], [S10]. The loop below uses exactly 48 (compiled).
- Dynamic register allocation exists only for wave32 compute [S7], and RADV's source calls it a future feature [M9].
  It is of no use here.
- Nine or more waves waiting for memory on the other SIMD of a CU made a wave with only L0 hits two to four times slower
  in one test [S4]. More waves are not always better.

## 3. How RADV and ACO treat the shader

**A buffer load is scalar when both of these hold** [M3]:

1. The address is the same for the whole wave. A loop counter qualifies, and so does an index from another scalar load.
   A value read from `shared` memory with a lane's own index does not, nor does a scan of a lane's own bits.
2. The compiler knows that nobody writes the memory. For buffer references it infers this only when the shader
   writes **no image and no buffer at all** [M4]. A shader that stores its result in an image never
   qualifies, so it must say `readonly`.

The same loop, once with and once without `readonly` on its buffer references (compiled): 3 vector memory instructions become 9, and ACO's estimated latency doubles from 4.855 to 9.765 cycles.

**Descriptors.** With a normal sampler the image and sampler descriptors are loaded again for every cube, with a few
scalar instructions of repair work. An immutable sampler and a `do … while` loop, which always runs once, removed that
(compiled).

**Address arithmetic.** With buffer references each cube costs 10 to 13 scalar instructions, mostly 64-bit
addresses. With storage buffers it costs 6 (compiled).

**Clauses.** ACO joins samples into one clause only when they follow each other directly and use the same image
descriptor. A clause holds at most 32 on this card [M2]. Write all coordinates first, then all samples. In the
compiled loop, four samples of two cubes landed in one clause.

**Unrolling.** Loops with a constant count unroll up to 32 times by default [M5]. `[[unroll]]` on an inner loop of four
cubes works (compiled). Neither RADV nor ACO in this version emits a data prefetch: `s_prefetch_data` exists in the
hardware [S7], but I found no use of it in the driver or compiler source.

**Subgroup size.** RADV uses wave64 for compute by default, wave32 for groups of 32 or fewer, and wave32 when the shader
has ray queries [M5], [M9]. It honours a required size of 32 or 64 (compiled both). Ask for 64 and full subgroups explicitly.

**Shared memory.** RADV switches a shader that uses `shared` variables to CU mode [M5]. The loop below uses none.

## 4. Drawing the cubes with the graphics pipeline

The idea is sound in principle: a proxy for each cube, a fragment shader that computes the way through it, and
blending of light plus coloured absorption. It loses on these points:

- **Blend rate.** 35 layers over 3.686.400 pixels are 129 million fragments, 96 to 184 million for 26 to 50 layers.
  At 190 billion per second that is 0,68 ms, from 0,50 to 0,97 ms, before anything else (estimate).
- **Dual-source blending** is needed for a separate absorption of red, green and blue. RADV turns the fast
  blend path off for it [M6], and each pixel exports two colours.
- **Shading costs the same or more.** The arithmetic and the samples for each pixel are those of the compute loop. The work
  that a wave shares for a whole tile becomes work for each pixel, and edge quads add 10 to 30 % (estimate).
- **Bandwidth.** Each blended RGBA16F pixel reads and writes 16 bytes: 2,1 GB per frame. The target is 29,5 MB and
  does not fit in the 8 MB of L2 (estimate).
- **Order stalls.** Blending in order can make pixel shaders wait before they export. AMD names this as a reason why
  compute can be faster, but only for cards before RDNA 3 [S9]. I found no statement for RDNA 4.
- **Precision.** RGBA16F keeps 11 significant bits. Over 50 layers the rounding adds up to 0,2 to 0,35 % typically and
  1,2 % at worst (estimate). R11G11B10F keeps 6 to 7 bits and would show bands.
- **No early end.** Pixels behind opaque dust still cost every layer.

Sorting is not the problem: an octree gives the order directly from the camera's position. The points could be large enough for any cube. I found
no published primitive or mesh shader rate for RDNA 4; with fewer than 65.536 cubes it would not decide the matter.

**Conservative total: 2 to 3 ms** (estimate).

## 5. Ray queries

- Each ray accelerator tests 8 boxes per clock, and nodes hold 8 children in 128 bytes. A Chips and Cheese test of the RX 9070 reached
  112 billion box tests per second, about 24 % of the peak [S12].
- Through RADV on this card, coherent rays to the closest hit ran at 48 billion per second with 8 triangles and at 17 to 20 billion with 32.768 or more. The clock was not steady [S5].
- That is closest hit, once. Here each ray needs all 26 to 50 cubes. At 25 to 40 nodes for each ray, 92 to 150
  million nodes take 0,5 to 0,8 ms at the peak and 2 to 3 ms at 24 % (estimate).
- **The order is not given.** Vulkan states that there is no ordering guarantee between operations on different
  candidates [S14]. The shader would have to sort 35 hits for each pixel.
- RADV runs the traversal as a loop in the shader and hands each box back to it [M10]. The acceleration structure
  would have to change with the bricks in every frame.

The tile list does the same job with a test of about 15 vector instructions for each pair: 0,1 to 0,2 ms for the frame
(estimate). Ray queries cannot beat it.

## 6. The budget

All rows are estimates from the rates above, for 3,4 million pairs and 129 million (pixel, cube) hits.

| | One sample | Two samples | 40 % with one |
|---|---|---|---|
| Vector issue cycles for each pair (compiled) | 53 | 78 | 68 |
| Scalar instructions for each cube (compiled) | 4 | 6 | 5 |
| Vector time, ideal | 0,47 ms | 0,69 ms | 0,61 ms |
| Vector time at the measured 0,81 per cycle | 0,59 ms | 0,86 ms | 0,75 ms |
| Sample time, if lanes that miss cost nothing | 0,34 ms | 0,68 ms | 0,54 ms |
| Sample time, if they cost as much as the others | 0,57 ms | 1,14 ms | 0,92 ms |

Vector and sample work overlap, but never perfectly. With the right column I expect **0,9 to 1,3 ms**.

**The minimum to aim for, for each pair:** at most 65 vector issue cycles, 10 scalar instructions, 2 scalar loads and 1,5 samples on
average.

The largest savings are outside the loop:

- **Fewer pairs.** About 40 % of the cubes on a ray change the pixel by less than 0,1 %. Merging those into their
  parent, where a bound allows it, removes both arithmetic and samples. One quarter fewer pairs brings the estimate to 0,7 to 1,0 ms.
- **Fuller waves.** 35 of 59 listed cubes hit the average pixel, so 41 % of the lanes are idle. A tighter test for each
  tile pays for itself up to about 50 cycles for each cube that it removes.

## 7. The shader

### Structure

1. The list pass writes, for each tile, the cubes from near to far in groups of four indices. The last group is filled up with a cube of no
   width.
2. A table holds 64 bytes for each cube: centre and half width as seen from the camera, the atlas position of the
   camera in that brick's scale, and the four channel scales. The scales already hold the factor for the number of samples.
3. **Quality comes from splitting, not from branching.** Where two samples are not exact enough, the list pass
   enters the eight octants of the cube, or their children, as boxes of their own with the same brick. Every box then
   runs the same instructions, and the order from near to far stays correct.
4. Each group of 8x8 pixels is one wave64 without `shared` memory and without barriers.
5. Boxes that need only one sample go in groups of their own. A group is one uniform branch, so this costs 9 to 17
   cycles for four cubes.

### The inner loop

It compiles with the installed RADV to 75 vector instructions, 6 scalar instructions, about 2 scalar loads and 2 samples for each cube, with
48 registers (compiled). It has not been run.

```glsl
struct Piece {            // 64 bytes
    vec3 centre;          // of the box, seen from the camera
    float half_width;
    vec3 origin;          // where the camera would be in the atlas, in this brick's scale
    float texel;          // atlas units for each unit of distance
    vec4 scale;           // red, green, blue, dust; halved, for two samples
    vec4 spare;
};
layout(scalar, binding = 2) readonly restrict buffer Pieces { Piece at[]; } pieces;
layout(scalar, binding = 3) readonly restrict buffer Lists { uvec4 at[]; } lists;

const vec3 K = vec3(0.75, 1.0, 1.3333333);   // dust in red, green, blue
vec3 light = vec3(0), through = vec3(1);
vec3 dir, inv, spread;                       // the ray, 1 / dir, abs(1 / dir)

void draw(Piece b) {
    // The way through the box. No branch, no compare, no integer.
    vec3 m = b.centre * inv;
    vec3 n = fma(vec3(-b.half_width), spread, m), f = fma(vec3(b.half_width), spread, m);
    float near = max(max(n.x, n.y), max(n.z, 0.0));
    float len = max(min(min(f.x, f.y), f.z) - near, 0.0);

    // Two Gauss points, both coordinates first, so that the samples form one clause.
    vec3 p0 = fma(dir, vec3(fma(len, 0.21132487, near) * b.texel), b.origin);
    vec3 p1 = fma(dir, vec3(fma(len, 0.78867513, near) * b.texel), b.origin);
    vec4 s0 = textureLod(bricks, p0, 0.0), s1 = textureLod(bricks, p1, 0.0);

    vec4 s = s0 + s1, d = s1 - s0;
    float wide = b.scale.w * len, x = s.w * wide, g = d.w * wide, xx = x * x;

    // One exp for three colours: 0,75 : 1 : 1,333 = 9 : 12 : 16.
    float v = exp2(x * -0.060112293);        // exp(-x / 24)
    float v2 = v * v, v4 = v2 * v2, v8 = v4 * v4;
    vec3 half_way = vec3(v8 * v, v8 * v4, v8 * v8);   // exp(-x K / 2)

    // Light and dust that both change along the box, to second order in x.
    vec3 bend = fma(vec3(xx), K * K / 24.0, fma(vec3(g), K * 0.28867513, vec3(1)));
    vec3 got = fma(s.rgb, bend, d.rgb * (x * (K * -0.28867513)));
    vec3 mid = through * half_way;
    light = fma(mid * (b.scale.rgb * len), got, light);
    through = mid * half_way;
}

// i and end are the same for the whole wave.
if (i != end) do {
    uvec4 four = lists.at[i];
    [[unroll]] for (uint j = 0; j < 4; j++) draw(pieces.at[four[j]]);
    i++;
} while (i < end);
```

Notes:

- **The channels.** The sketch assumes that the brick stores light as red, green and blue plus dust, which are fixed mixtures of
  old stars, young stars and hydrogen. Mixing three species in the loop costs up to 18 more vector instructions (estimate).
- **Lanes that miss** still sample here. Wrapping everything after `len` in `if (len > 0.0)` adds about 12 cycles for each cube
  and removes 41 % of the lanes from the sampler (compiled, and [S2]). Whether that makes the sampler faster is not known.
- **An early end** (`subgroupAll(through.r < limit)`) belongs after a group of four, never after each cube.
- **Stars** need the dust in front of them at their own distance. The same loop can write `through` at chosen depths; I have not costed that.

### When two samples are enough

Two Gauss points are exact for the sum of a cubic. A box across several voxels is not one cubic, because the slope
changes at each voxel border. For *n* equal intervals of *s* voxels with a sample in the middle of each, the error is at most

`length × D × (s² / 24 + s / 8 + 1 / 8)`

where *D* is the largest change of slope along the ray for each voxel of length (own derivation). If you store *D* for each brick
when it is made, the list pass can bound the error of each box in units of the display and split only where needed.

The absorption formula has its own limit. Its worst error over 75 combinations of rising and falling light and dust (own
calculation, compared with fine integration):

| Optical depth of the box | Worst error, share of that box's own light |
|---|---|
| 0,1 | 0,06 % |
| 0,25 | 0,4 % |
| 0,5 | 1,5 % |
| 1 | 5,6 % |

So split boxes above an optical depth of about 0,25, unless they add little to the pixel.

## What the two readings cost

| Way | Work for each pair | Estimate for the frame |
|---|---|---|
| (a) Uniform voxels, every voxel on the ray | about 55 issue cycles for each voxel, 8,2 voxels on average (simulated) | 4,0 ms if all lanes took the average, about 6 ms with 12 steps for the slowest lane |
| (b) Interpolated, two Gauss points in every voxel | about 58 issue cycles for each voxel, 16 samples | 5,6 ms for the samples alone |
| One or two samples for each box, split by a bound | 53 to 78 cycles, 1 to 2 samples | 0,9 to 1,3 ms |

- Loop (a) could be trimmed by leaving the `exp` out of each step. At a floor of 25 cycles for each voxel it would
  still take 1,8 to 2,7 ms.
- The third way does not read every voxel that the ray crosses. Its error can be proven smaller than the display shows, but a rule
  that demands **every voxel on the ray** forbids it, however small the error. If that rule is meant literally, the only way to 1,2 ms is far
  fewer, larger voxels for each ray.

## What to measure first

In this order. Each is a small test, and each could change the plan:

1. **The rate of trilinear samples from a 3D image at L0.** If it is 4 for each clock and CU instead of 2, samples stop mattering.
2. **Whether lanes that are switched off cost sampler time.** This decides between 0,68 and 1,14 ms.
3. **The present loop with `readonly` added and nothing else changed.** It tests the claim about scalar and vector loads directly.
4. **Vector instructions per cycle of the new loop.** The two published values, 0,81 and 0,94, differ by 16 %.

## What this report does not know

- Rates of 3D, BC and sRGB samples on RDNA 4: no measurement found.
- Blend rates and primitive rates of this card: no valid measurement found.
- Whether the 280 scalar instructions in the brief include waits and hints, which cost less. If they do, point 2 of the result is weaker.
- The study behind [S1] to [S5b] has one author and used a partly overclocked card with a clock that was not fixed. Its numbers for each cycle
  should carry over; its times and bandwidths may be a few per cent high.

## How the instruction counts were made

The installed RADV 26.3.3 compiled the shaders for `gfx1201`, which is this card. Mesa's own stand-in for the kernel driver
(`amdgpu_noop_drm_shim`) took the place of the GPU, in a sandbox without `/dev/dri`, so nothing could reach the real one. Counts are for
the loop body, divided by the four cubes in it. Three-way minimum and maximum are counted as two cycles.

The files are in
`/tmp/claude-1001/-home-faye-projects-programming-jord/088ea477-2d23-4495-b9e0-7b99748b5f83/scratchpad/probe`: `gass.comp` is the loop above,
`gask.comp` the one with `if (len > 0.0)`, `dda.comp` the two voxel by voxel loops, and `run.sh` starts the compiler. That folder does not survive a restart.

## Sources

Hardware and measurements:

- [S1] Study of this card, textures and arithmetic: <https://github.com/j0nsh1n/rdna4-study/blob/HEAD/measurements/round13-ffx-suite.md>
- [S2] The same study, instructions and branches: <https://github.com/j0nsh1n/rdna4-study/blob/HEAD/measurements/execution-core.md>
- [S3] The same study, shared memory and scalar loads: <https://github.com/j0nsh1n/rdna4-study/blob/HEAD/measurements/lds-and-special-loads.md>
- [S4] The same study, memory: <https://github.com/j0nsh1n/rdna4-study/blob/HEAD/measurements/memory-system.md>
- [S5] The same study, ray queries and fill rates: <https://github.com/j0nsh1n/rdna4-study/blob/HEAD/measurements/round11.md>
- [S5b] The same study, waves, registers and barriers: <https://github.com/j0nsh1n/rdna4-study/blob/HEAD/measurements/scheduling-and-clocks.md>
- [S6] Chips and Cheese, RDNA 4 at Hot Chips 2025: <https://old.chipsandcheese.com/2025/09/13/amds-rdna4-gpu-architecture-at-hot-chips-2025/>
- [S7] AMD, RDNA 4 instruction set (sections 3.3.3, 7.8 and 8.5): <https://docs.amd.com/v/u/en-US/rdna4-instruction-set-architecture>
- [S8] AMD, RDNA whitepaper: <https://web.archive.org/web/2023id_/https://www.amd.com/system/files/documents/rdna-whitepaper.pdf>. Describes the first RDNA.
- [S9] AMD, RDNA performance guide: <https://gpuopen.com/learn/rdna-performance-guide/>
- [S10] Chips and Cheese, dynamic register allocation: <https://chipsandcheese.com/p/dynamic-register-allocation-on-amds>
- [S11] Copy of AMD's GCN performance tips: <https://sites.google.com/site/doreturnend/hardware/hardware_gpu/hardware_gpu_amd>. Second-hand, and about cards before RDNA.
- [S12] Chips and Cheese, ray tracing on RDNA 4: <https://old.chipsandcheese.com/2025/04/14/rdna-4s-raytracing-improvements/>
- [S13] Data sheet of the card: <https://www.techpowerup.com/gpu-specs/radeon-rx-9070-xt.c4229>
- [S14] Vulkan specification, ray traversal: <https://docs.vulkan.org/spec/latest/chapters/raytraversal.html>

Mesa 26.3.3, the installed version. All paths are below <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/>:

- [M1] <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/src/amd/compiler/aco_statistics.cpp>, `is_dual_issue_capable`. This is the compiler's model of the hardware.
- [M2] <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/src/amd/compiler/aco_form_hard_clauses.cpp>
- [M3] <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/src/amd/common/nir/ac_nir_lower_mem_access_bit_sizes.c>, `set_smem_access_flags`
- [M4] <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/src/compiler/nir/nir_opt_access.c>, `update_access`
- [M5] <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/src/amd/vulkan/radv_shader.c>
- [M6] <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/src/amd/common/ac_formats.c> and <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/src/amd/vulkan/radv_cmd_buffer.c>, line 13801
- [M7] <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/src/amd/common/ac_surface.c>
- [M8] <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/src/amd/addrlib/src/gfx12/gfx12SwizzlePattern.h>. The 4x4x2 block is derived from these patterns.
- [M9] <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/src/amd/vulkan/radv_physical_device.c>, lines 1882 and 2837 to 2863
- [M10] <https://gitlab.freedesktop.org/mesa/mesa/-/blob/mesa-26.3.3/src/amd/vulkan/nir/radv_nir_lower_ray_queries.c>
