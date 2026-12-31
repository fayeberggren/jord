# First-Principles Algorithms for Exact Emission-Absorption Volume Integration on a Sparse Octree

Independent derivation, refutation, and numerical verification of exact algorithms for computing
$$L_c(u, v) = \int_0^\infty e_c(t\mathbf{d}(u,v)) \exp\!\left(-\alpha_c \int_0^t \kappa(s\mathbf{d}(u,v))\,ds\right) dt, \qquad \boldsymbol{\alpha} = (0{,}75,\; 1{,}0,\; 1{,}33)$$
for every pixel $(u, v)$ of a $2560 \times 1440$ image through a sparse octree of grid-aligned bricks on Radeon RX 9070 XT (RDNA 4: 64 CUs, 128 SIMD32s / 4.096 lanes at 2,97 GHz, 256 TMUs, target $< 1{,}2\text{ ms}$).

All numerical checks were run single-threaded on CPU under `/home/faye/.cache/jord/gas-ideas-2` (`exp1`–`exp9`).

---

## 1. Exact Error Tolerance and Hardware Budget

### 1.1 Exact 8-bit Display Sensitivity (`shown_glow` + sRGB)

The display pipeline maps linear radiance $\mathbf{L} = (L_R, L_G, L_B)$ via `shown_glow` ($M = \max_c L_c$, $s = M^2 / (M + 0{,}05)$, $y_c = (L_c / M) \cdot s/(1+s)$) followed by sRGB encoding $S(y_c)$ and 8-bit quantisation $255 \cdot S(y_c)$. Numerical differentiation across $L \in [10^{-5}, 10^3]$ (`exp2_absorption_factoring.py`) gives:

| Perturbation mode | Peak sensitivity | Where peak occurs | Tolerance for $< 0{,}5$ LSB |
| --- | --- | --- | --- |
| Uniform grayscale scaling $L \cdot \partial(255 S)/\partial L$ | 52,751 steps | $L = 0{,}3472$ | $\varepsilon_{\text{rel}} \le 0{,}948\,\%$ |
| Single-channel chromatic ($M \le 2{,}0$) | 94,303 steps | $M = 2{,}0$ | $\varepsilon_{\text{rel}} \le 0{,}530\,\%$ |
| Single-channel chromatic (all $M \to \infty$) | 112,000 steps | $y_c \to 1$ | $\varepsilon_{\text{rel}} \le \mathbf{0{,}446\,\%}$ |
| Absolute radiance $\partial(255 S)/\partial L$ | 1.288,08 steps/unit | $L = 0{,}0142$ | $\Delta L \le \mathbf{3{,}88 \times 10^{-4}}$ |

Thus an **unconditional** guarantee of $< 0{,}5$ 8-bit step for every brightness and colour requires either $|\Delta L_c| / L_c < 0{,}446\,\%$ or $|\Delta L_c| < 3{,}88 \times 10^{-4}$.

### 1.2 RDNA 4 Throughput Wall at 1,2 ms

- Image: $P_{\text{img}} = 2560 \times 1440 = 3.686.400$ pixels $= 57.600$ tiles of $8 \times 8$ pixels.
- Baseline load: $59$ cubes/tile $\implies 3{,}398\text{ M}$ `(wave64, cube)` pairs and $217{,}5\text{ M}$ `(pixel, cube)` pairs.
- Total compute cycles in 1,2 ms across 128 SIMD32s at 2,97 GHz: **$456{,}2\text{ M}$ SIMD32 cycles**.
  - Per baseline `(wave64, cube)` pair: **$134{,}2$ SIMD32 cycles** ($67{,}1$ single-issue Wave64 VALU, up to $\sim 120$ dual-issue VOPD FMAs, or $134{,}2$ SALU).
- Total 3D trilinear texture throughput in 1,2 ms across 256 TMUs (3D linear reads 8 texels = 2 bilinear quads, half rate): **$456{,}2\text{ M}$ 3D samples**.
  - Per baseline `(pixel, cube)` pair: **$2{,}10$ 3D trilinear samples**!
- Calibration check against the brief's measured baseline (`105` VALU, `280` SALU, `2–4` trilinear samples $\to 3{,}2\text{–}4{,}5\text{ ms}$): ideal floors are $2{,}50\text{ ms}$ SALU, $1{,}88\text{ ms}$ VALU, $1{,}72\text{ ms}$ TMU; real execution carries a **$1{,}3\times\text{–}1{,}8\times$** stall/cache/blend overhead over the ideal floor.

**Immediate consequence:** Naive exact per-voxel DDA for Reading (b) crosses $\bar{v} \approx 9{,}2$ voxels/cube (50/50 mix of $8^3$ bricks at 12,35 voxels and $4^3$ eighths at 6,06 voxels, `exp3`/`exp7`). At 3-point Simpson (`27,6` 3D TMU ops/cube), texture units alone impose an unbreakable **$15{,}9\text{ ms}$ floor**; even 2-point Gauss-Legendre (`18,4` 3D TMU ops) hits **$10{,}6\text{ ms}$**, and Endpoint-Shared Simpson (`9,2` 3D + `10,2` 2D TMU ops) hits **$8{,}2\text{ ms}$**. Breaking $1{,}2\text{ ms}$ requires **(1) eliminating per-voxel 3D texture fetches** and **(2) shrinking effective `(wave64, cube)` and voxel work**.

---

## 2. True Lower Bounds on Work (Q5)

Let $P_{\text{img}}$ be pixels, $B_{\text{vis}}$ visible bricks of $N^3$ voxels ($V_{\text{vis}} = B_{\text{vis}} N^3$ visible voxels), $\bar{D}_{\text{vox}}$ mean voxels per ray, $W$ voxel screen width in pixels (harmonic mean $W_{\text{harm}} \approx 11{,}6\text{ px}$ for log-uniform $W \in [4, 60]$), and $G$ the number of ordered absorption groups required on a ray.

1. **I/O lower bound:** $\Omega(V_{\text{vis}} + P_{\text{img}})$. For $B_{\text{vis}} \approx 10^4$ bricks ($5\text{ M}$ voxels, $20\text{ MB}$ at 4 B/voxel) plus $3{,}69\text{ M}$ output pixels, reading inputs once and writing pixels once takes $< 0{,}08\text{ ms}$ at 640 GB/s. I/O is **not** the barrier.
2. **View-independent brick-table lower bound (Q2 — proved in §4):** Precomputing $M$ sums per $N^3$ brick before knowing the camera origin cannot yield $O(1)$ exact slanted-ray queries at $M = O(N^3)$:
   - Non-negative sums (semigroup): $M \cdot K^2 = \Omega(N^4) \implies K = \Omega(\sqrt{N})$ at $M = O(N^3)$.
   - Signed linear combinations with $K = 2$ reads: $M = \Omega(N^4 / \log^2 N) \gg N^3$.
3. **Optically-thin exact perspective-image bound (one camera origin, one grid):**
   - For arbitrary unstructured 3D polygons, exact visibility/integration hits the 2D simplex-stabbing barrier.
   - Here, **every ray shares one origin $\mathbf{o}$ and every cube lies on one Cartesian grid**. As proved in §3.3, gnomonic projection maps every $a$-normal voxel face in the universe to an **exact axis-aligned 2D rectangle**, reducing exact unweighted integration over ALL bricks to three 2D orthogonal dominance sums solvable in
     $$O\!\left((V_{\text{vis}} + P_{\text{img}}) \log V_{\text{vis}}\right)$$
     — **strictly independent of voxel screen width $W$** and asymptotically beating both naive $O(P_{\text{img}} \bar{D}_{\text{vox}})$ and perimeter-bound $O(P_{\text{img}} \bar{D}_{\text{vox}} / W_{\text{harm}} + P_{\text{img}})$.
   - Thus for optically-thin volumes (or $G$ ordered thin groups), the true asymptotic work complexity is $\tilde{\Theta}(G(V_{\text{vis}} + P_{\text{img}}))$, NOT $\Theta(P_{\text{img}} \bar{D}_{\text{vox}})$.
4. **Coupled non-linear absorption barrier (thick dust lanes):**
   - In a dust lane of total optical depth $\tau_{\text{tot}} \gg 1$ where emission and dust interleave at every voxel, §5 proves that no finite unordered grouping or moment basis can guarantee $< 0{,}5$ LSB without keeping group optical depth $\tau_g \le \tau_{\text{crit}} \approx 0{,}00669 / f_g$, forcing $G = \Omega(\min(\bar{D}_{\text{vox, dusty}},\; \tau_{\text{eff}} / \tau_{\text{crit}}))$ sequential absorption stages along dusty rays.
   - Because dust is thin over most cubes ($\sim 68\,\%$ have $\tau_b < 0{,}0067$), this non-linear barrier applies **only** to the minority of dusty midplane cubes, while the thin majority obeys the linear/thin bound.

---

## 3. Exact Tile-Shared and Global Algorithms (Q1)

Let the camera sit at $\mathbf{o} = \mathbf{0}$ in world star-axis coordinates, and let pixel $(u, v)$ have unnormalised ray $\mathbf{w}(u, v) = \mathbf{a}_2 + u \mathbf{a}_0 + v \mathbf{a}_1$ (unit ray $\mathbf{d} = \mathbf{w} / \|\mathbf{w}\|$, parameter $t = s \|\mathbf{w}\|$).

### Idea 1: Exact Face-Jump Rational Form + Wave-Cooperative 64-Lane Plane Sweep

#### Mathematics
For a brick $B = [X_0, X_N] \times [Y_0, Y_N] \times [Z_0, Z_N]$ (grid spacing $\Delta$, zero outside $B$) and ray $\mathbf{x}(s) = s\mathbf{w}$ crossing voxels $r = 0, \dots, m-1$ at face parameters $0 \le s_0 < s_1 < \dots < s_m$:

- **Reading (a) (piecewise constant $f_{i,j,k}$):** Summation by parts collapses the voxel sum into a pure sum over crossed faces with $s_F > 0$ (camera outside *or* inside $B$, since $s = 0$ vanishes):
  $$\int_B f(t\mathbf{d})\,dt = \|\mathbf{w}\| \left( \frac{A_x(\mathbf{w})}{|w_x|} + \frac{A_y(\mathbf{w})}{|w_y|} + \frac{A_z(\mathbf{w})}{|w_z|} \right), \qquad A_x = \sum_{\substack{i=0..N \\ X_i w_x > 0}} \left(f_{i-1, j_i, k_i} - f_{i, j_i, k_i}\right) X_i$$
  where $(j_i, k_i) = \left(\lfloor (X_i w_y / w_x - Y_0)/\Delta \rfloor,\; \lfloor (X_i w_z / w_x - Z_0)/\Delta \rfloor\right)$ restricted to $[0, N)^2$, and cyclically for $y, z$. Within every cell of the 2D arrangement of projected voxel edges, $(A_x, A_y, A_z)$ is **identically constant**. Across an entire optically-thin group of bricks, $(A_x, A_y, A_z)$ sums **linearly across bricks** before the single per-pixel division by $|w_a|$.

- **Reading (b) (piecewise trilinear):** Inside each cell, $f(s\mathbf{w})$ is cubic in $s$, so its antiderivative $F(s) = \int_0^s f(\sigma\mathbf{w})\,d\sigma$ is quartic with $F(0) = 0$. Regrouping by faces gives:
  $$F_{\text{diff}}(X_i / w_x) = \text{sign}(w_x) \left( \frac{q_0}{w_x} + q_y \frac{w_y}{w_x^2} + q_z \frac{w_z}{w_x^2} + q_{yz} \frac{w_y w_z}{w_x^3} \right)$$
  with 4 constants per axis (**12 total per channel**). Across internal faces, $C^0$ continuity kills $d_0 + d_x X_i = 0$ etc., leaving only the normal-derivative jump $\Delta(\partial_x f)$ from 4 face corners:
  $$q_0 = -\tfrac{1}{2} d_x X_i^2, \quad q_y = -\tfrac{1}{6} d_{xy} X_i^3, \quad q_z = -\tfrac{1}{6} d_{zx} X_i^3, \quad q_{yz} = -\tfrac{1}{12} d_{xyz} X_i^4.$$

#### Refutation & Numerical Stability Fix (`exp1`, `exp5`)
- **Unshifted Reading (b) explodes catastrophically in float32!** Because $q_{yz} \propto X_i^4$, entry and exit planes at distance $25 W$ cancel by $(25 \cdot 8)^4 = 1{,}6 \times 10^9$: `exp1` measured **3.638 %** relative error at $25 W$ and **3.846.000 %** at $120 W$ (even float64 loses 11 digits at $120 W$: $4{,}6 \times 10^{-5}$). Thus unshifted Reading (b) **cannot** merge distant bricks in float32.
- **Unshifted Reading (a) is completely safe in float32:** Only linear in $X_i$, max relative error in `exp1` is $2{,}3 \times 10^{-5}$ at $25 W$ and $1{,}8 \times 10^{-4}$ at $120 W$ ($< 0{,}02$ LSB), because bricks only exist when $W \ge 1{,}5\text{ px}$ (distance $\le 120$ brick widths).
- **Brick-centred 8-term Reading (b) + Grazing-Axis Hybrid (`exp5`):** Shifting coordinates to brick centre $\tilde{\mathbf{x}} = \mathbf{x} - \mathbf{x}_c \in [-\tfrac{1}{2}W, \tfrac{1}{2}W]^3$ and lower limit to common ray reference $s_{\text{ref}} = x_{c,\text{dom}} / w_{\text{dom}}$ expands the per-axis basis from 4 to 8 $O(1)$ terms $[1, \gamma_b, \gamma_c, m_b, m_c, \gamma_b \gamma_c, \gamma_b m_c + \gamma_c m_b, m_b m_c]$. Pure shifted still suffered a $13{,}2\,\%$ outlier at $3 W$ (`exp1`) on grazing rays ($|d_a| \ll 1$) due to $1 / w_a^3$. Handling grazing axes ($|d_a| < 0{,}25$, which hit only 1–2 planes) directly via $u_F = (\tilde{X}_i - \alpha_a)/w_a = O(W)$ reduced float32 max error across 250 rays (including 25 % injected grazing rays) to **$2{,}86 \times 10^{-4}$ at $3 W$, $1{,}24 \times 10^{-4}$ at $25 W$, and $1{,}32 \times 10^{-4}$ at $120 W$** (`exp5`).

#### Wave-Cooperative 64-Lane Execution (Why Scalar Looping Fails & Parallel Planes Succeed)
Looping over $\sim 14$ hit planes serially in scalar takes $\sim 250$ SALU/cube ($2{,}2\text{ ms}$ alone at $3{,}4\text{ M}$ pairs). Instead, assign the $3(N+1) \le 27$ brick planes to **lanes `0..26` of the Wave64 in parallel** (or 2 bricks across 54 lanes; 4 eighths of $N=4$ across 60 lanes):
1. All 27 planes test the tile's 4 corner rays in parallel (~12 VALU). Any plane where all 64 pixels hit the same single face `(ib, ic)` (**Uniform Plane**) loads 1 face-diff and accumulates directly into that lane's private register across all bricks in the thin group — **zero per-brick subgroup reductions, zero pixel VALU**.
2. A 64-bit `subgroupBallot` collects only the **Split Planes** (where a projected voxel edge cuts the $8 \times 8$ tile). For Split2 / Split4 planes, 2 or 4 face-diffs are loaded in scalar (SGPRs) and all 64 lanes switch to 1-lane-per-pixel mode to execute 1 or 2 linear half-space comparisons (`w_b * X_i >= Y_split * w_a`) and accumulate.

#### Measured Oblique-3D Plane Sharing (`exp3`, 250 random 3D rotations per $W$)

| Voxel width $W$ (px) | Brick (px, $N=8$) | Hit planes ($N=8$) | Uniform | Split2 | Split4 | Split$>4$ | % Uniform | Reads/px (vs 12,4 DDA) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 32 | 17,95 | 0,00 | 0,79 | 1,86 | 15,30 | 0,0 % | Falls back to LDS DDA |
| 8 | 64 | 15,82 | 0,02 | 1,24 | 8,98 | 5,59 | 0,1 % | Falls back to LDS DDA |
| 16 | 128 | 14,48 | 1,82 | 6,10 | 5,70 | 0,86 | 12,6 % | 0,58 (21× fewer) |
| 24 | 192 | 14,33 | 4,20 | 6,40 | 3,43 | 0,30 | 29,3 % | 0,48 (26× fewer) |
| 32 | 256 | 13,83 | 5,32 | 6,35 | 1,98 | 0,18 | 38,5 % | 0,41 (30× fewer) |
| 48 | 384 | 14,02 | 7,93 | 5,12 | 0,88 | 0,09 | 56,5 % | 0,34 (37× fewer) |
| 60 | 480 | 13,81 | 8,76 | 4,36 | 0,67 | 0,02 | 63,5 % | 0,31 (40× fewer) |

**Critical refutation finding:** Naive face-on estimates ($(1 - 8/W)^2$) overestimate uniformity by $2\times$! In oblique 3D views, tilted planes foreshorten the tile footprint so at $W = 16$ only $12{,}6\,\%$ of planes are uniform (and `Split2 + Split4` takes ~110 VALU, no faster than LDS DDA). The true crossover where Wave-Cooperative Face-Jump beats LDS-cached traversal is **$W \ge 20\text{ px}$ for Reading (a)** and **$W \ge 32\text{ px}$ (or $W \ge 24\text{ px}$ for $N=4$) for Reading (b)**.

- **Exactness:** Exact for Reading (a) and (b) within any brick/group with $\tau \le 0{,}0067$ (for $\tau > 0{,}0067$, flush accumulator at mid-brick $z$-planes to split into 2–4 sub-slabs at zero extra plane loads).
- **Complexity:** $O(N/64 + K_{\text{split}}(W))$ per `(pixel, cube)` where $K_{\text{split}} = O(\min(N, N \cdot T/W))$.
- **Ops & reads per `(pixel, cube)` (for $W \ge 20$, $N=8$):** Reading (a): ~45–85 Wave64 VALU ($\sim 0{,}7\text{–}1{,}3$ per pixel-equivalent), 0,31–0,48 reads/px. Reading (b) shifted: ~85–120 Wave64 VALU (at $N=4$/$N=8$, $W \ge 32$), 0,6–0,8 reads/px, 0 TMU.
- **What breaks it:** Small voxels ($W < 20$ px, where $K_{\text{split}} \to \text{HitPln}$); high optical depth inside one brick ($\tau_b > 0{,}05$ requires slab flushing or DDA); unshifted float32 in Reading (b).

---

### Idea 2: Exact 7-Monomial Analytical Chord Integral for $1 \times 1 \times 1$ Trilinear Cells (SGPR-Shared)

#### Mathematics
For a single $1 \times 1 \times 1$ trilinear cell $[0, 1]^3$ with 8 corner values $c_{ijk} \in \mathbb{R}^4$ (for all 4 channels) and polynomial coefficients $(a_0, a_x, a_y, a_z, a_{xy}, a_{yz}, a_{zx}, a_{xyz})$:
Parameterise any ray chord from $\mathbf{p}_0$ to $\mathbf{p}_1$ of length $\Delta t$ as $\mathbf{p}(s) = \mathbf{p}_m + s\,\Delta\mathbf{p}$ for $s \in [-\tfrac{1}{2}, +\tfrac{1}{2}]$, where $\mathbf{p}_m = \tfrac{1}{2}(\mathbf{p}_0 + \mathbf{p}_1)$ and $\Delta\mathbf{p} = \mathbf{p}_1 - \mathbf{p}_0$. Since $\int_{-1/2}^{1/2} s\,ds = \int_{-1/2}^{1/2} s^3\,ds = 0$ and $\int_{-1/2}^{1/2} s^2\,ds = \frac{1}{12}$, every monomial integrates in closed form:
$$\overline{x} = x_m, \quad \overline{y} = y_m, \quad \overline{z} = z_m, \quad \overline{xy} = x_m y_m + \tfrac{1}{12}\Delta x \Delta y \text{ (cyclic)},$$
$$\overline{xyz} = x_m y_m z_m + \tfrac{1}{12}(x_m \Delta y \Delta z + y_m \Delta z \Delta x + z_m \Delta x \Delta y).$$
Then for **each channel $k \in \{0, 1, 2, 3\}$**:
$$\int_{t_0}^{t_1} f_k(t)\,dt = \Delta t \cdot \left(a_{0,k} + a_{x,k}\overline{x} + a_{y,k}\overline{y} + a_{z,k}\overline{z} + a_{xy,k}\overline{xy} + a_{yz,k}\overline{yz} + a_{zx,k}\overline{zx} + a_{xyz,k}\overline{xyz}\right).$$

**Why this beats both Simpson and 2-point Gauss-Legendre:**
1. **Shared tile setup:** The 8 `rgba8` corners (32 bytes total = half a cache line) are loaded **once in scalar** for all 64 pixels (**0,125 reads/px**, zero TMU). Computing $(a_0 \dots a_{xyz})$ takes 1 cooperative 32-lane butterfly (6 VALU) or 28 SALU; parent-child blending `mix(parent, child, share)` happens **once on the 8 corners** at zero per-pixel cost.
2. **Shared monomials across all 4 channels:** Computing all 7 averaged monomials costs only **13 FMAs per pixel** (shared by all 4 channels), followed by $4 \times 7 = \mathbf{28}$ **pure FP32 FMAs** (100 % VOPD dual-issueable on RDNA 4!).
3. **Numerical stability (`exp9`):** Across 2.000 random 4-channel chords, max relative error is **$8{,}21 \times 10^{-16}$ (float64)** and **$3{,}92 \times 10^{-7}$ (float32)** — zero distance cancellation, zero grazing singularity, zero internal edges, $C^1$-smooth image.
4. **2-sub-slab absorption for free:** If $\tau_{\text{cell}} > 0{,}0067$, evaluate the same formula on $[t_0, t_m]$ and $[t_m, t_1]$ using the exact same 8 SGPR coefficients already in registers (0 extra memory reads).

- **Exactness:** 100 % exact for Reading (b) on $1 \times 1 \times 1$ cells (and collapses trivially to $a_0 \Delta t$ for Reading (a) uniform cells).
- **Complexity:** $O(1)$ per `(pixel, cell)`.
- **Ops & reads per `(pixel, cube)`:** 55 Wave64 VALU (75 % FMA $\to \sim 73$ VOPD SIMD32 cycles), 32 SALU, **0 TMU**, **0,125 reads/px**.
- **What breaks it:** Only applies directly to $1 \times 1 \times 1$ cells (or $2 \times 2 \times 2$ bricks via 27 SGPR corners, $\sim 2{,}2$ cells/ray). Using $N = 1$ globally across turbulent clouds inflates tile cube counts by $2{,}8\times\text{–}3{,}2\times$ (`exp6`); its optimal use is **inside adaptive-collapse bricks** (§6) where 50–60 % of bricks/eighths collapse cleanly to $1^3$ or $2^3$.

---

### Idea 3: Gnomonic 2D Dominance Sum & 2D Tile-SAT (Breaking $O(P_{\text{img}} \bar{D}_{\text{vox}})$ Asymptotically)

#### Mathematics
For all $a$-normal voxel faces with $X_i \cdot w_a > 0$, change variables to the **gnomonic chart** $(p, q) = (w_b / w_a,\; w_c / w_a)$ (one chart per axis and sign, 6 total; pixels with $w_a = 0$ hit zero $a$-faces). Because all bricks lie on one Cartesian grid and rays share one origin:
- Every $a$-face $[X_i] \times [Y_j, Y_{j+1}] \times [Z_k, Z_{k+1}]$ projects to an **exact axis-aligned rectangle** $[Y_j / X_i,\; Y_{j+1} / X_i) \times [Z_k / X_i,\; Z_{k+1} / X_i)$ in $(p, q)$ (flipped when $X_i < 0$).
- Adding face weight $C_F$ to every pixel inside the rectangle reduces to **4 point impulses** at its corners (and adjacent faces on plane $X_i$ merge into $(N+1)^3$ 3D mixed-difference impulses $\Delta_x \Delta_y \Delta_z f \cdot X_i$).
- Exact evaluation at all $P_{\text{img}}$ pixel coordinates $(p(u, v), q(u, v))$ is 2D orthogonal dominance counting, solvable in **$O((V_{\text{vis}} + P_{\text{img}})\log V_{\text{vis}})$** via sweep-line + Fenwick tree — completely independent of $W$!
- **GPU-friendly variant (Gnomonic 2D Tile-SAT + Boundary Strips):** Bin $(p, q)$ into a coarse grid of tiles ($T \approx 8\text{ px}$). Strictly interior tiles of each face rectangle are accumulated in $O(1)$ via 4 `int32`/`int64` fixed-point atomic adds to a $320 \times 180$ difference grid (2,8 MB, fits in L2, exact associative sum with zero float drift) + a 0,01 ms 2D prefix sum; only boundary tiles store exact 1D rectangle bounds.

#### Refutation (`exp3` Test 2)
On a $128 \times 128$ crop viewing 20 random oblique $8^3$ bricks ($W \in [8, 48]\text{ px}$):
- Exactness verified: max relative error **$9{,}18 \times 10^{-8}$** vs exact DDA (fixed-point `int64` SAT).
- **HOWEVER, practical boundary overhead defeats it at $W \in [4, 60]$:** Naive `(tile, face)` pairs were `120.847`; boundary-only pairs were **`108.332` — only a `1,12×` reduction!** Why? On oblique views, two axes are foreshortened so most voxel faces span $\le 2\text{–}3$ tiles and have zero or few interior tiles; building per-tile boundary face lists costs more than evaluating the 14 hit planes in-register (Idea 1).
- **Verdict:** Establishes the true $\tilde{O}(V_{\text{vis}} + P_{\text{img}})$ theoretical upper bound and works for Reading (a) (and shifted per-brick only for (b)), **but refuted as a general RDNA 4 win** at $W \in [4, 60]$ (only wins on extreme close-ups $W \gg 60$).

---

### Idea 4: 1D Scanline Edge-Event Difference Array (Exact Perimeter Rasterisation)

#### Mathematics & Refutation (`exp3` Test 2)
Each projected voxel face is a convex quad in screen space $(u, v)$; along each horizontal scanline $v$, adding $+C_F$ at $u_{\text{left}}(v)$ and $-C_F$ at $u_{\text{right}}(v) + 1$ followed by a horizontal prefix sum reconstructs $(A_x, A_y, A_z)$ in $O(P_{\text{img}} \bar{D}_{\text{vox}} / W_{\text{harm}} + P_{\text{img}})$ total writes ($\approx 110\text{ M}$ edge crossings across the whole image, vs $1{,}33\text{ B}$ pixel-voxels).

**Refuted on three independent counts:**
1. **Catastrophic float32 drift (`exp3`):** Across 50 overlapping bricks on a 2560-pixel scanline, non-associative float32 round-off left a **`5,07 \times 10^{-3}` residual (`> 6,5` LSB horizontal streak!)** at $x = 2559$ where the exact value is $0{,}0$. Fixing it requires 64-bit fixed-point atomics (`0,000` residual).
2. **Global atomic bottleneck:** $\sim 110\text{ M}$ edge crossings $\times 8$ channels/axes (Reading (a)) $= \sim 0{,}9\text{ B}$ scattered 64-bit global atomics (and $32$ per crossing for Reading (b) $= 3{,}5\text{ B}$ atomics), far exceeding 1,2 ms.
3. **Absorption memory blowup:** Separating $G$ depth groups requires $G \times 12 \times 8\text{ B} \times 3{,}69\text{ M} \approx 350 G\text{ MB}$ of scanline buffers.

---

### Idea 5: Cooperative LDS Brick Loading + Exact Per-Pixel Traversal (Small-Voxel Regime $W < 20$)

When $W < 20$ px, different pixels in an $8 \times 8$ tile hit different voxels so tile-uniform sharing vanishes. Instead, all 64 lanes load the brick **cooperatively once** into LDS (or wave registers):
- **Reading (a):** An $8^3$ brick is $2\text{ KB}$ (`8 u32/lane`), a $4^3$ eighth is $256\text{ B}$ (`1 u32/lane` — fits in **1 VGPR across the Wave64** via `ds_bpermute`!). Exact branchless DDA reads from LDS at 1 `ds_read_b32`/voxel (**0 TMU**, $8\times$ higher throughput than TMUs, coalesced memory burst of $1\text{–}8$ reads/px instead of 12 random gathers).
- **Reading (b):**
  - **2-Point Gauss-Legendre** ($t_m \pm \frac{\Delta t}{2\sqrt{3}}$): verified exact to $4{,}5 \times 10^{-15}$ (`exp1`) for unweighted cubic integrals — 33 % fewer samples than 3-point Simpson. On coupled emission-absorption (`exp1` Test 2), splitting into two half-slabs gives max error $0{,}056\,\%$ at $\tau_{\text{vox}} = 0{,}01$ and $0{,}27\,\%$ at $\tau_{\text{vox}} = 0{,}05$ (still $< 0{,}5$ LSB!).
  - **Endpoint-Shared 3-Point Simpson:** Because trilinear interpolation is $C^0$ continuous across voxel faces, exit sample $f(t_{k+1})$ is the next voxel's entry sample AND lies on a voxel face (**2D bilinear**, 4 corners, $2\times$ TMU rate!). Cost for $K$ voxels drops from $3K$ 3D TMU ops to **$K$ 3D + $(K+1)$ 2D TMU ops** (cutting TMU cost by $1{,}93\times$ vs naive Simpson AND outperforming 2-pt GL by $1{,}28\times$ on TMU!). On coupled emission-absorption, fitting quadratic $\tau(t)$ across $(f_0, f_m, f_1)$ keeps error $\le 0{,}32\,\%$ all the way to $\tau_{\text{vox}} = 0{,}10$ (`exp1` Test 2).
  - **Limitation:** For Reading (b) in LDS, reading 8 corners per voxel costs 8 `ds_read_b32` = 16 cycles/voxel, so LDS loses to TMU Endpoint-Shared Simpson on full $8^3$ bricks — **unless** $N \le 2$ (SGPR corners) or total full-brick `(wave64, cube)` pairs are cut below $\sim 0{,}6\text{ M}$ via adaptive collapse (§6).

---

## 4. Can Precomputed Brick Sums Give $O(1)$ Cost for Slanted Rays? (Q2)

**Short answer: No** for arbitrary slanted rays using view-independent storage of $O(N^3)$ per brick.

### 4.1 Proof of Impossibility (Two Theorems)

Consider an $N \times N \times N$ brick ($N \ge 16$) with densities $\mathbf{f} \in \mathbb{R}^{N^3}$ and a precomputed view-independent table $T = P\mathbf{f} \in \mathbb{R}^M$ queried by combining at most $K$ entries per ray.

**Construction of a high-spark ray family $\mathcal{F}(r)$:** Choose slope spacing $\delta = \frac{8r}{N}$ ($r < N/8$) on $m_x, m_y \in [0, 1)$, giving $D = \lfloor N / (8r) \rfloor^2 = \Theta(N^2 / r^2)$ directions. For each direction, take the $(N/4)^2$ parallel rays entering $z = 0$ at $(2a + \tfrac{1}{2}, 2b + \tfrac{1}{2}, 0)$ for $0 \le a, b < N/4$. Total rays: $Q = \Theta(N^4 / r^2)$.
- Every ray stays in $[0, N)^3$ across all $N/2$ $z$-slices $k \in [0, N/2)$.
- Parallel rays in the same direction are strictly disjoint (spaced by $\ge 2$).
- Two rays of different directions have slope difference $\ge \delta$; if they share a voxel at $t_1$ and $t_2$, triangle inequality gives $|(t_2 - t_1)\delta| \le 2 \implies |k_2 - k_1| \le \frac{N}{4r} + 1$, so they share voxels in **at most $\frac{N}{4r} + 2$ distinct $z$-slices**.
- Therefore, in any subset of $r$ rays from $\mathcal{F}(r)$, any one ray shares voxels with the other $r - 1$ rays in at most $(r - 1)(\frac{N}{4r} + 2) < \frac{N}{2}$ $z$-slices, leaving unique voxels untouched by the rest $\implies$ **every $r$-subset of $\mathcal{F}(r)$ is linearly independent!**

**Theorem 1 (Semigroup / non-negative sums, any $K < N/8$):**
If every ray $\ell \in \mathcal{F}(K)$ is a non-negative combination $\mathbf{w}(\ell) = \sum_{j=1}^K \alpha_j \mathbf{p}_{i_j}$ ($\alpha_j > 0, \mathbf{p}_{i_j} \ge 0$), then $\text{supp}(\mathbf{p}_{i_j}) \subseteq \text{supp}(\ell)$, and by pigeonhole some $\mathbf{p}_{i_j}$ spans $\ge \frac{N}{2K}$ $z$-slices. Since no two rays in $\mathcal{F}(K)$ share $> \frac{N}{4K} + 2 < \frac{N}{2K}$ $z$-slices, each ray requires a distinct table entry:
$$M \ge Q = \Omega\!\left(\frac{N^4}{K^2}\right) \implies K = \Omega(\sqrt{N}) \text{ when } M = O(N^3), \quad M = \Omega(N^4) \text{ when } K = O(1).$$

**Theorem 2 (Arbitrary signed linear combinations & weights, $K = 2$):**
Represent each ray $\ell \in \mathcal{F}(r)$ as an edge $(u, v)$ in a graph on $M$ vertices where $\mathbf{w}(\ell) \in \text{span}(\mathbf{p}_u, \mathbf{p}_v)$. Any subgraph with $e \le r$ edges on $v < e$ vertices implies $e$ ray vectors in a $v$-dimensional subspace, contradicting $r$-wise linear independence! Thus every subgraph of $\le r$ edges is unicyclic (at most 1 cycle). Peeling vertices below half average degree $d/2 = Q/M$ yields a core of min degree $\delta' \ge Q/M$; BFS to depth $t = \lfloor (r - 2)/4 \rfloor$ cannot hit two back-edges (which would form a bicyclic subgraph of $\le 4t + 2 \le r$ edges and $\le e - 1$ vertices), forcing $(Q/M - 1)^t \le M$. Setting $r = 4\lceil \log_2 M \rceil + 2$ gives $M^{1/t} \le 2$, hence:
$$M \ge \frac{Q}{3} = \Omega\!\left(\frac{N^4}{\log^2 N}\right) \gg N^3.$$
*(Honest boundary: for $K \ge 3$ with arbitrary signed linear combinations, the analogous hypergraph girth bound only yields $M = \Omega(N^{4/(K-1)}/\text{polylog } N)$, which does not rule out $M = O(N^3)$ for $K \ge 3$ by counting alone; however, no $O(N^3)$-space $O(1)$-query exact scheme is known, and the combinatorial chamber count of exact slanted rays through an $N^3$ cube is $\Omega(N^4)$ to $\Theta(N^6)$.)*

### 4.2 Empirical Refutation of 1D Axis Prefix Sums (`exp1` Test 3)

Storing 1D prefix sums along all 3 axes ($P_x, P_y, P_z$, $3\times$ memory) gives exact $O(1)$ integrals only for axis-parallel rays, and $O(1 + N(|m_x| + |m_y|))$ column runs for slanted rays. Tested across 2.000 isotropic rays on $N = 8$:
- Exactness confirmed (`3,02e-15` max relative error).
- Loop iterations drop **$1{,}99\times$** (mean `11,65` voxels $\to$ `5,85` column runs; max `22` $\to$ `15`).
- **Refuted on memory reads:** Every multi-voxel run needs 2 endpoint voxel reads + 2 prefix reads, so memory reads **increase** from `11,65` (plain DDA) to **`12,42`** (with both voxel + prefix tables, $4\times$ memory) or **`~15,8`** (prefix-only, $3\times$ memory).
- Storing 13 diagonal directions ($13\times$ memory) still leaves angular gaps of $\sim 0{,}3$, giving $\Theta(N)$ jumps; covering all slopes within 1 voxel requires $\Omega(N^2)$ directions = $\Omega(N^5)$ storage.

**What DOES beat $\Theta(N)$:** (a) fixing one camera origin (collapsing 4D ray space to 2D $\implies$ §3), or (b) collapsing smooth bricks to $1 \times 1 \times 1$ (§6).

---

## 5. Factoring Absorption with a Proven $< 0{,}5$ LSB Bound (Q3)

### 5.1 Proven 0th-Order Unordered Group Bound

Partition a ray into ordered groups $\mathcal{G}_1, \dots, \mathcal{G}_G$ with cumulative optical depth $T_{g-1} = \sum_{j < g} \tau_j$. Inside group $\mathcal{G}_g$ (total unattenuated emission $E_{g,c}$ and optical depth $\tau_g$, summed in **any order**), apply the homogeneous slab factor $\phi(x) = (1 - e^{-x})/x$ with $x = \alpha_c \tau_g$:
$$L_{g,c}^{(0)} = E_{g,c} \cdot \phi(\alpha_c \tau_g), \qquad L_c^{(0)} = \sum_{g=1}^G e^{-\alpha_c T_{g-1}} L_{g,c}^{(0)}.$$
Since true attenuation inside $\mathcal{G}_g$ lies in $[e^{-x}, 1]$ while $\phi(x) \in (e^{-x}, 1)$, the worst-case relative error (all emission at the back of the group, dust at the front) is strictly bounded for **any** spatial profile without assumptions:
$$\frac{|L_c - L_c^{(0)}|}{L_c} \le \max_{g} \left(\frac{e^{\alpha_c \tau_g} - 1}{\alpha_c \tau_g} - 1\right) \approx \frac{\alpha_c}{2} \max_g \tau_g.$$
Solving for the unconditional chromatic tolerance $0{,}446\,\%$ at worst-case blue $\alpha_B = 1{,}33$ (`exp2` Test 1):
- **Unconditional chromatic $< 0{,}5$ LSB:** $\mathbf{\tau_g \le 0{,}00669}$.
- **Grayscale-only $< 0{,}5$ LSB ($0{,}948\,\%$):** $\tau_g \le 0{,}01415$.

### 5.2 Refutation of Higher-Order Unordered Moments and Fixed Depth Shells

1. **Higher-order depth moments / Fourier opacity / Moment OIT have NO tighter worst-case bound:** Take a dust sheet $\tau_g \delta(t - t_m)$ at the group midpoint and emission $E_g \delta(t - (t_m \mp \epsilon))$ immediately in front or behind. As $\epsilon \to 0$, both configurations have **identical** moments $\int t^k e\,dt$ and $\int t^k \kappa\,dt$ for all $k = 0, 1, \dots, P$, yet their radiances differ by $E_g(1 - e^{-\alpha_c \tau_g})$. Thus smooth moments cannot prove a $< 0{,}5$ LSB bound when $\tau_g > 0{,}00669$.
2. **Fixed $G$ depth shells fail (`exp2` Test 5, 550 realistic + 50 adversarial rays, $\tau_{\text{tot}} \in [0{,}05, 6{,}0]$):**

| Fixed depth shells $G$ | Realistic max error | Realistic p99 | % rays $> 0{,}5$ LSB | Adversarial max error |
| ---: | ---: | ---: | ---: | ---: |
| 4 | 7,805 LSB | 3,680 LSB | 49,3 % | 4,420 LSB |
| 8 | 2,169 LSB | 1,553 LSB | 16,2 % | 2,462 LSB |
| 16 | 1,094 LSB | 0,742 LSB | 2,2 % | 2,708 LSB |
| 32 | 0,620 LSB | 0,302 LSB | 0,2 % | 1,744 LSB |

### 5.3 What Survives: Hybrid Thin-Run Grouping + Conditional 2-Slab Intra-Brick Split (`exp2`, `exp8`)

On a brief-calibrated dataset of 1.000 rays (`39,8 %` weak cubes $< 0{,}1\,\%$, `96,0 %` bricks $\tau_b < 0{,}1$, `67,6 %` bricks $\tau_b < 0{,}0067$, `exp8`):
- **Intra-brick decoupling (`exp2` Test 3):**
  - Every brick with $\tau_b \le 0{,}00669$ (68 % of bricks) is provably exact as a single unweighted integral $(E_b, \tau_b)$ + $\phi(\alpha_c \tau_b)$.
  - For bricks with $0{,}0067 < \tau_b \le 0{,}1$: 1 slab gives max `0,405 LSB` on realistic rays but fails adversarial front/back separation (`1,601 LSB`). Splitting bricks with $\tau_b > 0{,}015$ into **2 half-slabs** drops realistic max error to **`0,057 LSB`** (`p99 = 0,028 LSB`) and adversarial to **`0,000 LSB`**.
- **Inter-brick thin-run merging (`exp8`):**
  - Greedily merging contiguous thin bricks while $\sum \tau_i \le 0{,}00669$ (keeping order strictly between groups and across dusty midplane bricks) merges **`59,8 %` of all bricks** into unordered thin groups, cutting ordered absorption steps from ~40 bricks to **median 19 (p95 = 28)** with max error **`0,00515 LSB`** (100× below 0,5 LSB!).
  - **What breaks global grouping:** In edge-on dust lanes ($\tau_{\text{tot}} = 2\text{–}6$), thick dust bricks cannot be merged into fewer than $\sim \tau_{\text{tot}} / 0{,}02$ groups without exceeding 0,5 LSB.

---

## 6. Brick Shape, Size, Adaptive Collapse, and Weak-Cube Pruning (Q4)

### 6.1 Optimal Brick Size $N$: `8×8×8` Is Too Large (`exp4`, `exp5`, `exp6`)

Tested at identical visual error tolerance (`tol = 0,004`) on both a $64^3$ full-turbulence fractal-wisp tilted disc (`exp5`) and high-resolution 512-voxel rays matching the brief's cube counts (`exp6` Test 2):

| Brick size $N$ | 3D Fractal Bricks (`64^3`) | 3D Total Voxels | 3D Mem (KB) | 512-vox Typical Cubes/Ray | 512-vox Typical Vox/Ray | 512-vox Edge-On Cubes/Ray | 512-vox Edge-On Vox/Ray |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **1** ($2^3$ corners, 32 B) | 2.384 | 2.384 | 223,5 | 47,4 (2,78×) | **47,4** | 95,7 (3,17×) | **95,7** |
| **2** ($3^3$ corners, 108 B) | 1.124 | 8.992 | **188,8** | 36,2 (2,12×) | 72,4 | 74,0 (2,45×) | 148,1 |
| **4** ($5^3$ corners, 500 B) | 447 | 28.608 | 246,2 | 24,9 (1,46×) | 99,7 | 48,9 (1,62×) | 195,7 |
| **8** ($9^3$ corners, 2.916 B) | 174 | 89.088 | 506,4 | **17,1** (1,00×) | 136,4 | **30,2** (1,00×) | 241,9 |
| **16** ($17^3$ corners, 19,7 KB) | 64 | 262.144 | 1.232,2 | 6,7 (in 3D) | 84,8 (in 3D) | — | — |

Key findings:
1. **`4×4×4` strictly dominates `8×8×8`:** Cuts total voxels by `3,1×`, VRAM by `2,1×` (500 B/brick fits in 2 `u32`/lane LDS!), cuts exact voxels/ray by `1,3×–1,43×`, and note that the current `list_gas.comp` *already* splits partially subdivided `8^3` bricks into `4^3` eighths, so tile-list growth over today's `59` pieces/tile is only $\sim 1{,}1\times\text{–}1{,}2\times$.
2. **`N = 1` vs `N = 2`:** `N = 1` eliminates DDA and TMU completely (Idea 2: 7-monomial dot in SGPRs!) and cuts voxels/ray by `2,5×–2,9×`, **but** inflates cube lists by `2,8×–3,2×` in dense turbulent clouds (`~6,4 M`–`7,3 M` pairs after pruning) and grows the octree node pool by `~10–14×`. `N = 2` has the absolute lowest VRAM (`2,7×` below `8^3`) and fits all 27 corners in SGPRs, with `2,1×–2,45×` cube growth.
3. **Disc-aligned / anisotropic bricks (`exp6` Test 1):** Disc-aligned `4×4×8` (2× finer vertically) gives `31.104` total voxels and `51,5` vox/ray vs `91.648` / `66,6` for world-tilted `8^3` — **but** isotropic world-tilted `4×4×4` *already* achieves `33.280` total voxels and `48,3` vox/ray **without** breaking the single global Cartesian grid.
4. **Higher-order polynomial bricks (`p = 2, 3`, `exp6` Test 3) — refuted:** On wispy clouds, `poly_p3` (64 coeffs, 5-pt GL) has slightly worse error (`0,0198` med / `0,083` max) than `tri_4` (`0,0161` / `0,058`) due to polynomial oscillation on sharp clouds, while costing ~340 VALU/cube.

### 6.2 Adaptive Intra-Brick Collapse (Best of `N = 1` and `N = 4`/`8`) (`exp4` Test 2)

When creating a `4×4×4` brick (or eighth of `8×8×8`), certify its exact minimum representation with chord-weighted error $\sqrt{3} W \max |f - \hat{f}| < 0{,}002$ (`< 0,2` LSB):
- Measured on realistic tilted galaxy bricks (`width = 0,25` and `0,125`):
  - **58,6 % – 78,7 %** of eighths are **empty** (skipped completely).
  - Among **non-empty** eighths: **9,4 %** collapse to `1^3` uniform, **18,8 % – 44,1 %** collapse to `1^3` trilinear (8 inline corners $\to$ Idea 2, 0 TMU!), **9,9 % – 17,4 %** collapse to `2^3` trilinear (27 corners in SGPRs, 0 TMU!), and **only 36,6 % – 54,3 %** need full `4×4×4`!
- This captures `N = 1`'s massive voxel savings on smooth halo/bulge/outer-disc regions **without** exploding the octree or tile list in turbulent clouds.

### 6.3 Reading (a) Mach Bands vs Reading (b) Smoothness (`exp4` Tests 1 & 3)

- At equal error tolerance (`0,005`), Reading (a) ($O(h)$ piecewise constant) requires **`1,5×` more `4^3` bricks** and **`4,5×` more `1^3` leaves** than Reading (b) ($O(h^2)$ trilinear).
- Across a modest density step $\Delta f = 0{,}15$ at $W = 30\text{ px}$, Reading (a) produces a $C^0$ kink with discrete second derivative **`7,16 LSB/px^2`** (visible Mach-band crease!), **`4,9×` harsher** than Reading (b)'s $C^1$-smooth **`1,46 LSB/px^2`**. Thus Reading (a) only avoids visible cubes by over-refining voxels $2\times\text{–}4\times$ finer, which erodes much of its per-cube speed lead.

### 6.4 Provable Budget-Capped Pruning of the 40 % Weak Cubes (`exp8`)

Dropping every cube adding $< 0{,}1\,\%$ naively has **no worst-case guarantee** (20 cubes $\times 0{,}09\,\% = 1{,}8\,\% > 0{,}45\,\%$). Instead, maintain a **per-tile (or per-ray) cumulative error budget** using each brick's known upper bounds (`Drawn.most` $\times \sqrt{3} W$): drop a cube only if its individual error is small AND $\sum_{\text{dropped}} (\Delta L_{\text{upper}} / L_{\text{lb}} + 1{,}33\,\tau_{\text{upper}}) \le 0{,}003$ (strictly $< 0{,}34$ LSB).
- Measured on brief-calibrated rays (`39,8 %` cubes $< 0{,}1\,\%$, `exp8`): **prunes `28,2 %` of cubes** with max error **`0,148 LSB`** (`p99 = 0,145 LSB`, **`0,0 %` exceeding 0,5 LSB**). Coalescing faint un-subdivided sibling eighths back into their parent recovers additional cubes without dropping their light at all.

### 6.5 Stars (`100.000–300.000` Dots Needing Exact Dust $\tau(t_{\text{star}})$)

Dust optical depth $\tau(t_{\text{star}}) = \int_0^{t_{\text{star}}} \kappa\,dt$ is a **single linear scalar channel** (no emission, no `exp` per brick). Tracing each of the 300.000 stars directly through its tile's brick list (stopping at $t_{\text{star}}$, reusing the exact same collapsed `1^3` 7-monomial / `4^3` dust data) processes only $0{,}3\text{ M} \times 30 \approx 9\text{ M}$ scalar `(star, brick)` pairs — **4 % of gas pixel work ($< 0{,}05\text{ ms}$)** — giving **100 % exact per-star dust** and eliminating the approximate 16-slice `written_dust` / `written_ways` 3D buffers entirely.

---

## 7. Complete Quantitative Comparison & Ranking (`exp7`, `exp9`)

Ideal RDNA 4 throughput floor (`max(VALU, SALU, LDS, TMU)` at 128 SIMD32s / 256 TMUs, 2,97 GHz, log-uniform $W \in [4, 60]$). Realistic wall time includes a $\sim 1{,}3\times\text{–}1{,}6\times$ stall/cache factor (matching the baseline's `2,50 ms` floor vs `3,2–4,5 ms` measured).

| Rank | Algorithm | Exact (a)? | Exact (b)? | Pairs (M) | VALU / Wave64 | SALU / Wave64 | 3D TMU / (px,cube) | Reads / (px,cube) | Ideal Floor (1-iss / VOPD) | Est. Real (ms) |
| --- | --- | :---: | :---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| — | *Measured baseline (2–4 trilin approx)* | *No* | *No* | *3,40* | *105,0* | *280* | *3,00* | *3,00* | *2,50 / 2,50 ms* | *3,2–4,5* |
| — | *Naive Exact DDA + 3-pt Simpson* | *—* | *Yes* | *3,40* | *191,5* | *35* | *27,80* | *27,75* | *15,91 / 15,91 ms* | *>20* |
| — | *Naive Exact DDA + Endpoint-Shared Simpson* | *—* | *Yes* | *3,40* | *173,0* | *35* | *9,25* | *19,50* | *8,23 / 8,23 ms* | *>10* |
| **1 (b)** | **`4×4×4` Collapsible Bricks + 7-Monomial SGPR (`1^3`/`2^3`) + Wave-Coop Shifted FJ ($W \ge 24$) + Hybrid ShSimp/LDS ($W < 24$) + Budget Prune + Thin-Run Grouping** | Yes | **Yes** | **2,60** | **~76** | **24** | **1,36** | **~3,0** | **1,03 / 0,71 ms** *(TMU 0,66–0,94)* | **1,0–1,4** |
| **1 (a)** | **Wave-Coop Face-Jump ($W \ge 20$) + LDS-Cached DDA ($W < 20$) + Adaptive Collapse + Budget Prune + Thin-Run Grouping** | **Yes** | No | **2,30** | **54,6** | **21** | **0,00** | **1,52** | **0,66 / 0,48 ms** | **0,7–1,1** *(before Mach-band refinement!)* |
| **2 (b)** | **Hybrid `8^3`/`4^3` Collapse (`1^3`/`2^3`) + Wave-Coop Shifted FJ ($W \ge 32$) + Endpoint-Shared Simpson ($W < 32$) + Prune** (keeps existing `8×8×8` octree) | Yes | **Yes** | 2,30 | 86,0 | 24 | 1,84 | 4,10 | 1,12 / 1,12 ms *(TMU bound)* | 1,4–1,8 |
| **3 (b)** | **Native `N = 1` Trilinear Octree + 7-Monomial SGPR Dot + Prune** (0 TMU, 0 DDA, simplest shader; high cube/node count) | Yes | **Yes** | 6,40 | 55,0 | 32 | 0,00 | **0,125** | 1,85 / 1,23 ms | 1,6–2,1 |
| **4 (b)** | **Native `N = 2` SGPR Bricks (27 corners) + `1^3` Collapse + Prune** (lowest VRAM, 0 TMU, 0 LDS) | Yes | **Yes** | 4,80 | 88,0 | 34 | 0,00 | 0,29 | 2,22 / 1,49 ms | 1,9–2,4 |
| *Refuted* | *Gnomonic 2D Tile-SAT + Boundary Strips* | Yes | Shifted only | — | — | — | 0,00 | — | *Only 1,12× boundary cut at $W \in [8,48]$* | — |
| *Refuted* | *1D Scanline Edge-Event Difference Array* | Yes | Shifted only | — | — | — | 0,00 | — | *Float32 drift (6,5 LSB); $\sim 10^9$ 64-bit atomics* | — |
| *Refuted* | *1D Axis Prefix Sums per Brick* | Yes | No | 3,40 | ~110 | 35 | 0,00 | 12,4–15,8 | *More reads than plain DDA, $3\times$ VRAM* | — |
| *Refuted* | *Fixed $G$ Depth Shells / Higher-Order Moments* | No | No | — | — | — | — | — | *Fails 0,5 LSB ($G=16 \to 1{,}09$ LSB)* | — |
| *Refuted* | *High-Order Polynomial Bricks ($p = 2, 3$)* | No | No | 2,00 | 180–340 | 25 | 0,00 | 0,42–1,0 | *1,59–2,50 ms VALU; oscillates on wisps* | — |

### Summary of What Survives and Why

1. **For Reading (b) (recommended — avoids Mach bands without $2\times\text{–}4\times$ extra bricks):** No single trick reaches $< 1{,}2\text{ ms}$ alone, because naive exact trilinear hits a $15{,}9\text{ ms}$ TMU wall. Reaching the **~1,0–1,4 ms** zone requires **combining four orthogonal exact wins**:
   - **Change brick shape to `4×4×4` with adaptive intra-brick collapse (`empty` / `1^3` unif / `1^3` trilin / `2^3` / `4^3`)**: removes 55–65 % of non-empty cubes from DDA/TMU completely.
   - **7-Monomial Analytical Chord Integral (8 SGPR corners)** for all collapsed `1^3` (and `2^3`) cubes: **0 TMU, 0,125 reads/px, 55 VALU (75 % VOPD FMA), parent-blend folded in scalar**, float32 error $3{,}9 \times 10^{-7}$.
   - **Wave-Cooperative Shifted Face-Jump + Grazing Hybrid** for full `4^3` bricks with $W \ge 24\text{ px}$: 0 TMU, float32 error $\le 2{,}9 \times 10^{-4}$, parallel 15-plane evaluation across Wave64 lanes.
   - **Endpoint-Shared Simpson (TMU) + Budget-Capped Weak-Cube Pruning ($\sim 28\,\%$ cut, $< 0{,}15$ LSB) + Thin-Run Optical-Depth Grouping ($\tau_g \le 0{,}00669$, 2-slab split when $\tau_b > 0{,}015$)** for the remaining $\sim 23\,\%$ of cubes (`4^3` with $W < 24\text{ px}$), keeping TMU load below $0{,}7\text{–}0{,}9\text{ ms}$ concurrently with VALU.
2. **For Reading (a):** Wave-Cooperative Face-Jump ($W \ge 20$) + LDS-Cached Branchless DDA ($W < 20$) + Collapse + Budget Pruning hits an ideal floor of **`0,48 ms` VOPD (`0,7–1,1 ms` real)** with **zero TMU** — the fastest exact path per fixed brick count, **provided** the octree's voxel-difference threshold is tightened enough to suppress $C^0$ Mach bands (which may add $1{,}5\times\text{–}3\times$ more cubes and bring it back toward Reading (b)'s cost).
3. **Unverified boundary:** All timings are RDNA 4 throughput-floor models calibrated to the brief's measured baseline (`3,2–4,5 ms` vs `2,50 ms` floor), not GPU hardware measurements; actual RADV compiler register pressure (VGPR/SGPR occupancy with 32 SGPR polynomial coefficients and VOPD dual-issue scheduling) and real galaxy brick-collapse fractions must be measured on the card.
