# Rethinking Gas Storage, Generation, and Rendering in Jord

**Result first.** Drop the persistent 3D cubic-voxel cache. At 2560×1440, the RX 9070 XT offers ~6.400–12.800 peak FP32 FLOPs/px/ms versus 173 B/px/ms DRAM bandwidth (~60:1), yet `work/ff` streams >500 MB through VRAM to draw 8–64 px cubes in 3–5 ms with 14–28 frames of pop-in. Storing a dense isotropic 3D Cartesian grid fights a sparse, anisotropic, causal 2D line-integral problem.

**Recommended — Design 1 (Causal-Chord + Microlocal Gabor Atoms):** Replace stored 3D voxel grids with an L3-resident (<16 MB), seed-generated hierarchy of analytically integrable structures (smooth disc/bulge, sheared swept shells with thin glowing inner skins, dark clouds, filaments), textured to 1/16 m by zero-mean, orientation-selective Gabor sheetlets ([Condor et al. 2026](https://arxiv.org/abs/2602.05081)). Every pixel casts its own exact ray: zero ray marching, zero low-res upscaling, zero temporal state, identical cost standing still or flying at $10^6\,c$, and $O(1)$ arbitrary age $t$.

Instrumented CPU prototype ([proto.c](file:///home/faye/.cache/jord/rethink-neon/proto.c), true 2560×1440 pitch, exact unpruned reference):
- **Inside disc → centre** (20.801 prims, 1,27 MB): **3.424 FLOPs/px**, **0 tex samples/px**, **121 B/px L3** (est. **1,06 ms** ALU at 50 % 1-issue, **0,22 ms** L3), max err **0,151/255 sRGB**, star $\tau$ err **0,0002**.
- **Full-screen 5-octave nebula** (to 0,04 pc = 1 px): tile-level microlocal pruning culls **72,5 %** of fine sheetlets pre-intersection, cutting work **3,0×** to **1.901 FLOPs/px** (est. **0,59 ms** ALU), max err **0,031/255 sRGB**.
- **Confirmed killers:** (1) dense *isotropic* 3D clumpy turbulence (6.000 blobs) defeats microlocal pruning (5,3 % culled), hits 82–169 prims/ray, and hits **19.624 FLOPs/px** (est. **6,08 ms**); (2) over-modulating Gabor residuals past the parent base triggers zero-clamping rectification, inflating error **155×** (0,031 → 4,82/255; 85,9/255 in thin zones). If dense non-sheetlike 3D volumes or literal cubes are mandatory, **Design 3** (anisotropic octree + fused LDS Semigroup 3D Discrete John collapse) is the best compliant alternative.

---

## 1. The problem from the outcome

Each pixel ray $\hat{d}_p$ ($\theta_{\text{px}}\approx 1/1280\text{ rad}$ at 2560×1440, 85° FOV) needs three numbers:
$$I_\lambda(\hat{d}_p)=\int_0^\infty j_\lambda(o+t\hat{d}_p)\exp\!\left(-k_\lambda\int_0^t\sigma(o+s\hat{d}_p)\,ds\right)dt,$$
plus scalar optical depth $\tau(\hat{d}_*,t_*)=\int_0^{t_*}\sigma(o+s\hat{d}_*)\,ds$ per resolved star.

**Least information in the image.** Two exact reductions collapse the 3D problem:
1. **Microlocal nullspace of the X-ray transform.** Integrating along $\hat{d}$ annihilates every 3D wavevector $\xi$ with $|\xi\cdot\hat{d}|\gg\max(\sigma,1/L)$; only gradients nearly perpendicular to $\hat{d}$ (edge-on sheets, sideways filaments, shell limbs, silhouettes) survive with high angular frequency. Under Beer–Lambert absorption, any ray interval $[a,b]$ collapses *exactly* to four numbers $(L_{[a,b]}\in\mathbb{R}^3,\tau_{[a,b]})$ under an **associative semigroup**:
   $$(L_1,\tau_1)\circ(L_2,\tau_2)=(L_1+e^{-\mathbf{k}\tau_1}L_2,\;\tau_1+\tau_2).$$
   Across a galaxy ($\tau\sim 0,1\text{–}10$), at most ~10–60 optically distinct intervals exist per ray—not ~890 isotropic voxels/octave (~27 billion total).
2. **Physical sparsity.** Cold gas occupies ~2 % of disc volume ([gas-anatomy.md](file:///home/faye/.cache/jord/research/gas-anatomy.md)); a Milky Way holds only ~20.000 macro-events (~1.700 bubbles, ~8.100 clouds, ~8.000 HII regions, ~300 remnants, ~3.500 planetary nebulae), mostly codimension-1 shells/sheets and codimension-2 filaments.

**Wasted work in `work/ff`:**
- Isotropic $8^3$ cubes force $O(1/\theta_{\text{px}})$ radial splits; even at 8–64 px, a hard ray tests 51 pieces, hits 37, and takes 77 filtered samples (~284 M/frame).
- Four VRAM round-trips (`make_gas` → 191 MB bricks → `cut_gas` → 111 MB `rgba16f` `layers_image` → `join_gas` 2.312 samples/piece → `draw_gas`) exceed 64 MB L3 by >8×.
- `join_gas` folds 1 brick (8 layers → 1), never collapsing stacks of 37 bricks along a ray.
- `update_gas.comp` feeds back last frame's tile light/dust and splits 1 level/frame: hidden temporal coupling plus 14–28 frames of pop-in.
- Every pixel restarts from zero, sampling smooth 64 px bricks up to 4.096×.

### Dropping every assumption in `work/ff`

| Assumption | Without it |
|---|---|
| **1. Voxel = Cartesian cube** | Bounded physical elements (sheared shells, clouds, filaments, Gabor sheetlets) with exact closed-form integrals—or anisotropic/conformal slabs. |
| **2. LOD = isotropic $2^k$ mean** | **Anisotropic** (coarse radially where $\Delta\tau$ is small), **orientation-selective** (culling $\xi\parallel\hat{d}$), or **event multipoles** conserving mass, light, and variance. |
| **3. Voxels stored across frames** | On-the-fly expansion from seed + age $t$ stays in 64 MB L3, kills 216 MB VRAM churn and pop-in at any speed, and makes time $t$ free. |
| **4. Generation & draw separate** | Fusing generation into ray integration or LDS-folded 2D slabs deletes 3D intermediates so every FLOP feeds visible pixels. |
| **5. Strict element-by-element order** | Semigroup associativity allows hierarchical depth folding (Discrete John Transform) or per-shell integration; overlapping primitives need only a sparse endpoint sort. |
| **6. Pixels start from nothing** | Ray quadtrees split/rejoin per depth shell via associativity ([Abel & Wandelt 2002](https://arxiv.org/abs/astro-ph/0111033)), or coarse brick stacks fold bottom-up into shared slabs. |

---

## 2. Three fundamentally different designs

**Sizes:** $P=3,69\times 10^6$ px; $T=P/64=57.600$ tiles ($8\times 8$); $E$ active frustum events; $C_t$ tile candidates; $M$ hits/ray ($M_{\text{vis}}$ post-prune); $K$ depth shells; $q_k$ refined share in shell $k$; $B$ visible anisotropic bricks ($n=8^3$); $S$ stars; $S_{\text{fold}}$ folded slabs/ray.

### Design 1: Causal-Chord + Microlocal Gabor Atoms *(reinvents voxels & storage)*

- **Voxel:** No Cartesian grid. Each volume element is a bounded, analytically integrable primitive: sheared ellipsoidal shells (dust wall, thin glowing HII inner skin, evacuated cavity; 3 shared quadratics = ~30 FLOPs), core-envelope clouds/filaments, analytic smooth disc/bulge, and zero-mean Gaussian Gabor sheetlets ([Condor et al. 2026](https://arxiv.org/abs/2602.05081), Eq. 52) aligned to shell tangents and magnetic fields down to 1/16 m.
- **LOD:** Deterministic event + spectral-atom hierarchy expanded on GPU each frame from seed + age $t$ (0 persistent voxel cache; 1–16 MB in L3). Far subtrees merge into mass/light/variance multipoles. Each Gabor sheetlet's ray integral carries $\exp(-\eta^2)$ with $\eta=\frac{\beta}{\sqrt{2}}|\vec{\omega}\cdot v|/|v|$ ($v=M\hat{d}$). For a 10:1 sheetlet, $|\theta|>10^\circ$ from edge-on gives $\eta>2,5\implies e^{-\eta^2}<0,002$. Because an $8\times 8$ tile spans $\pm 0,3^\circ$, **invisible ripples are culled once per tile before any pixel ray touches them**.
- **Ray:** No ray marching. Intersects tile LDS primitives in closed form, emits exact entry/exit endpoints $(t_{\text{in}},t_{\text{out}})$ and analytic Gabor chords, sorts $2M_{\text{vis}}$ endpoints via bitonic sort ([EVER, Mai et al. 2024](https://arxiv.org/abs/2410.01804)), and sweeps exact piecewise-constant segments. Stars clip the same intervals at $t_*$.
- **Picture:** (1) GPU frustum-expands events at age $t$ + LBVH (<0,15 ms); (2) $32\times 32\to 8\times 8$ tile cone cull + microlocal prune; (3) per-pixel chord sweep.
- **Rules:** Zero marching, zero upscaling, zero temporal state, zero repetition, zero pop-in, <25 KB shaders, $O(1)$ age $t$. **Reading needed:** "voxel" means real 3D physical volume element, not strictly a cube (at cm scale, the same field evaluates onto 1/16 m cubes).
- **Complexity:** Expand $O(E)$; cull $O(T(\log E+C_t))$; draw $O(P(C_t+M_{\text{vis}}\log M_{\text{vis}}))$; stars $O(S\cdot C_t)$.

### Design 2: Conformal Semigroup Shell Pyramid *(reinvents rays & LODs)*

- **Voxel:** World-space gas integrated into $K\approx 32\text{–}64$ camera-centred logarithmic spherical shells $S_k=[r_k,r_{k+1}]$, split radially where $\Delta\tau>0,1$. Thickness follows optical depth, not pixel width; constant path length in $S_k$, zero cube silhouettes or sorting.
- **LOD:** Per-shell 2D quadtree of associative semigroup pairs $(L_k,\tau_k)$, refining $32\times 32\to 1\times 1$ where shell $k$'s world error bound exceeds $\varepsilon$. Unlike forward-only ray merging ([Abel & Wandelt 2002](https://arxiv.org/abs/astro-ph/0111033), §2.4, which blurs shadows), independent shell factors let a sharp near cloud refine $S_3$ to $1\times 1$ while smooth far shells $S_4\dots S_{60}$ stay $16\times 16$.
- **Ray:** Smooth shells evaluate at coarse quad vertices; detailed shells trace $1\times 1$ pixels; a final associative scan computes $\bigodot_k(L_k,\tau_k)$ and yields star $\tau$ in $O(1)$.
- **Rules:** Zero temporal state, zero guessing. **Reading needed (major tension):** Interpolating $(L_k,\tau_k)$ across coarse quad corners breaks a strict literal reading of *"drawing at a lower resolution and filling in the pixels between"*, and shells still need Design 1 or 3 internally to avoid marching.
- **Complexity:** Shells $O(P\sum_k q_k V_k)$; scan $O(P\cdot K)$; stars $O(S)$.

### Design 3: Anisotropic Octree + Fused Semigroup 3D Discrete John Collapse *(keeps world-space cubic voxels)*

- **Voxel:** World-space Cartesian bricks (down to 1/16 m cubes) with **axis-selective anisotropic splitting** ($X,Y,Z$ split independently into 2, 4, or 8 children, cutting 200:1 disc/sheet brick counts 4–16×).
- **LOD:** Single-frame top-down analytical cut breaks `work/ff`'s 1-level/frame feedback. Fuses `make_gas`+`cut_gas`+`join_gas` into one **LDS Semigroup 3D Discrete John Transform (DJT)**: [Marichal-Hernández et al. (2020/2025)](https://arxiv.org/abs/2501.13664) Eq. 15 folds an $N^3$ cube in $\log_2 N$ butterfly stages that *never commute* (front half always precedes back half), so substituting $(L_{\text{front}},\tau_{\text{front}})\circ(L_{\text{back}},\tau_{\text{back}})$ for `+` is **exact for arbitrary dust opacity**. Restricted to the $K_b=\max(1,\lceil 8w_b/r_b\rceil)\in\{1,2\}$ camera slopes, folding $8\to 4\to 2\to 1$ takes ~500 LDS ops and outputs one $8\times 8$ angular slab (512 B vs 2.916 B; 8.000 bricks = 4 MB, L2-resident, deleting the 191 MB brick pool). Coarse depth stacks merge bottom-up whenever merged texels $<$ screen pixels, collapsing 37 bricks into $S_{\text{fold}}\approx 6\text{–}12$ slabs.
- **Ray:** Every pixel traces its own ray through $S_{\text{fold}}$ perspective-indexed semigroup slabs (exact for dense dust where `join_gas` failed).
- **Rules:** World-space voxels, per-pixel rays, zero temporal coupling. **Reading needed:** Same continuous bilinear filtering of collapsed smooth slabs already used in `work/ff`'s `join_gas.comp`.
- **Complexity:** Cut $O(B)$; fused generate+DJT $O(B\cdot n\cdot(s+K_b^2/8))$; merge $O(B_{\text{coarse}}\cdot 64)$; draw $O(P\cdot S_{\text{fold}})$.

### Honest per-pixel cost comparison (2560×1440, RX 9070 XT, hard views)

| Design | View & motion | FLOPs/px | Samples/px | Global/L3 B/px | Est. 9070 XT | Provenance |
|---|---|---:|---:|---:|---:|---|
| Present (`work/ff`) | Inside disc, still (8–64 px) | ~1.800 | 77 | >350 (VRAM) | 3,0–5,0 ms | Brief & shaders |
| **Design 1** | Inside disc, still/$10^6 c$ | **3.424** (~1.800*) | **0** | **121** (1,3 MB L3) | **0,6–1,1 ms** | **Measured ops**, est. ms |
| **Design 1** | 100 % 5-oct nebula, still/$10^6 c$ | **1.901** | **0** | **164** (0,25 MB L3) | **0,6–0,9 ms** | **Measured ops**, est. ms |
| **Design 1** | Adversarial 6k 3D clumps | **19.624** | **0** | **441** (0,37 MB L3) | **6,1 ms (FAILS)** | **Measured ops**, est. ms |
| **Design 2** | Inside disc, still (9,3 % fine) | ~1.200 | ~39 | ~200 (L3) | ~0,7–1,1 ms | Measured fine %, est. |
| **Design 2** | 100 % nebula (38–74 % fine) | ~2.500–5.000 | ~50–90 | ~300–500 | ~1,5–2,8 ms | Measured fine %, est. |
| **Design 3** | Inside disc, still (8k bricks) | ~900 | ~10–14 | ~80 (4 MB L2) | ~0,6–1,1 ms | Estimated |
| **Design 3** | Inside disc, instant teleport | ~1.900 (+gen) | ~10–14 | ~100 (fused) | ~1,1–1,8 ms | Estimated |

*\*60 % of Design 1's inside-disc FLOPs (135 special ops/px) came from re-evaluating the smooth background disc across tiny cloud sub-intervals; evaluating it only at coarse disc knots halves this.*

---

## 3. Literature across fields (all opened, no paywall)

- **Gabor Fields ([Condor et al., SIGGRAPH 2026, arXiv:2602.05081](https://arxiv.org/abs/2602.05081)):** Closed-form 3D anisotropic Gabor line integral (Eq. 52), ~4.300× compression over grids. §8 shows post-intersection masking barely speeds OptiX because BVH traversal dominates—motivating our **tile-level pre-intersection pruning**—and warns of negative-density artifacts (quantified in View 3B).
- **Exact Ellipsoids & Voronoi RT:** [EVER (Mai et al. 2024, arXiv:2410.01804)](https://arxiv.org/abs/2410.01804) integrates overlapping ellipsoids exactly via sorted entry/exit events (36 FPS, 720p, RTX 4090). [Radiant Foam (Govindarajan et al. 2025, arXiv:2502.01157)](https://arxiv.org/abs/2502.01157) and [VoroTracing (Taveira et al. 2026, arXiv:2608.17682)](https://arxiv.org/abs/2608.17682) reach 623 FPS (RTX 5090) via adjacency Voronoi walks, but §5.3 relies on opaque early exit (24 % of cells $\alpha>0,9$); thin galaxies prevent early exit and dynamic 3D Delaunay across 71 octaves breaks zero-loading flight.
- **Tomography:** Brady's $O(N^2\log N)$ ADRT ([Rim 2020, arXiv:1908.00887](https://arxiv.org/abs/1908.00887)) and 3D Multiscale DJT ([Marichal-Hernández et al. 2020/2025, arXiv:2501.13664](https://arxiv.org/abs/2501.13664), Eq. 15) fold line sums without interpolation (~20× faster than pseudo-polar Fourier on $512^3$). Full 4D DJT is $O(N^4)$, but camera-cone restriction ($K_b\le 2$) plus semigroup $(L,\tau)$ yields Design 3.
- **Astrophysics RT:** [Abel & Wandelt (2002, astro-ph/0111033)](https://arxiv.org/abs/astro-ph/0111033) introduced HEALPix ray splitting/merging (§2.4); Design 2 fixes shadow-blurring merges via associativity. [DexRT (Osborne 2025, arXiv:2511.08498)](https://arxiv.org/abs/2511.08498) pairs variance-limited mipmapping with HDDA (~10× speedup, <0,5 % p99,9 error).
- **Radio astronomy & fast summation:** [W-projection (Cornwell et al. 2008, arXiv:0807.4161)](https://arxiv.org/abs/0807.4161) factors 3D baselines into $w$-slabs + 2D FFT ($O(N^2\log N)$), ~10× faster than faceting; dust occlusion requires slab splitting rather than one global transform. [Ren, Zhang & Zhong (2019, arXiv:1610.00835)](https://arxiv.org/abs/1610.00835) accelerate heterogeneous RT via kernel-independent FMM, relevant to ambient starlight in Jord's event tree.

---

## 4. Breaking Design 1: CPU prototype & measurements

Our C99 prototype ([proto.c](file:///home/faye/.cache/jord/rethink-neon/proto.c), CPUs 24–31) counts ops directly (add/mul/fma = 1, div/sqrt = 4, exp/cos/sin/log/pow = 6; $O(N\log N)$ bitonic sort; L3/LDS bytes). Each view tests 64 real $8\times 8$ tiles (4.096 px) at true 2560×1440 pitch ($\theta_{\text{px}}=1,27\times 10^{-3}\text{ rad}$), comparing 256 px against an **unpruned active-set 2-point Gauss–Legendre reference** (converged to **0,00030/255 sRGB** and $10^{-6}\;\tau$ between 20 and 80 Gabor substeps), tone-mapped with `shown_glow()`.

| View (ops/err measured; ms est. at 50 % 1-issue = 11,9 TFLOP/s) | Tile cands (pruned) | Hits $M$ mean/p95/max | FLOPs/px | Est. ms | sRGB/255 mean/p99/max | Star $\tau$ max | D2 fine shells |
|---|---:|---:|---:|---:|---:|---:|---:|
| **1. Galaxy fills screen** (20.200 prims, 1,23 MB) | 1,1 (0,6) | 0,1/1/5 | 1.839 | 0,57 | 0,217/0,859/0,864 | 0,0278 | 15,1 % |
| **2. Inside disc → centre** (20.801 prims + rift, 1,27 MB) | 11,7 (1,5) | 3,3/10/13 | 3.424 | 1,06 | 0,027/0,150/0,151 | 0,0002 | 9,3 % |
| **3A. 100 % Nebula, valid Gabor** (4.119 prims, 5 oct) | **15,7 (41,3)** | **4,7/8/14** | **1.901** | **0,59** | **0,001/0,017/0,031** | **0,0019** | 37,7 % |
| **3A-off. Same nebula, NO prune** | 56,9 (0,0) | 18,7/28/32 | 5.729 | 1,77 | 0,002/0,017/0,031 | 0,0019 | 37,7 % |
| **3B. BREAK: Over-modulated Gabor** (3× base) | 15,7 (41,3) | 4,7/8/14 | 1.901 | 0,59 | 0,162/4,271/**4,820** | 0,0066 | 39,6 % |
| **4. BREAK: 6.000 isotropic 3D clumps** | 121,6 (6,8) | **82,1/153/169** | **19.624** | **6,08** | 0,015/0,139/0,184 | 0,0451 | 73,7 % |

**Four concrete findings:**
1. **Tile-level microlocal pruning excels on sheets:** View 3A culled 41,3 of 56,9 prims/tile (72,5 %) pre-intersection, cutting FLOPs 3,0× and LDS reads 3,6× at **0,031/255 max err** (matching unpruned 3A-off).
2. **Naive stepping breaks smooth backgrounds:** Round 1's 12 uniform $t^2$ knots stepped over the 900 pc bulge (24,6/255 err). Exact analytic disc-slab and bulge-sphere knots cut View 1 max err to **0,864/255**.
3. **Non-negativity is a hard invariant:** Exceeding $\sum|A_{\text{Gabor}}|\le\text{base}$ activates `max(0,...)` clamping, rectifying radial waves into DC bias (4,82/255 in View 3B; 85,9/255 in Round 1 outside walls).
4. **Isotropic 3D turbulence breaks Design 1:** View 4 hits 153–169 prims/ray (453 events) and costs 19.624 FLOPs/px even with $O(N\log N)$ sort (insertion sort took 22.075 ops alone). Thin-primitive depth bucketing (`thin_tau = 0,02`) failed because clumps had $\tau\sim 0,3\text{–}1,0$ and worsened inside-disc accuracy (mean err 0,42 → 1,51/255).

---

## 5. What would kill Design 1, and what remains unknown

**Killers (forcing Design 3 or a hybrid):**
1. **Dense isotropic 3D turbulence (>60–80 thick overlapping prims/ray):** Breaks 300 FPS once sheet/filament sparsity fails.
2. **Chained non-linear Lagrangian warps:** Exact quadratics handle sheared shells, blisters, filaments, and Gabor sheetlets, but 5+ nested inverse warps $\Phi_5\circ\dots\circ\Phi_1$ curve rays with no closed-form roots; events must compose as bounded forward primitives or piecewise-affine warps.
3. **Literal insistence on cubic voxels everywhere:** Disqualifies Design 1 in favour of Design 3.
4. **Directional self-shadowing of sharp knots/pillars:** Not prototyped; computing cluster shadow maps on arrival may dominate frame time (`gas-voxels.md` §7).

**Unknowns (unverified):**
- **RDNA 4 register pressure & warp divergence:** Sorting 40–120 events/px across 32/64-lane wavefronts risks spills and tail divergence; unmeasurable without running on the RX 9070 XT.
- **Visual sufficiency of Gabor-textured causal shells:** Prototype error proved fidelity to its own continuous field (<0,15/255), not subjective equivalence to 3D hydrodynamic turbulence.
- **128-galaxy superposition & GPU LBVH rebuild time** at extreme flight speeds were estimated (~0,15 ms), not measured.
