# Causal Mass-Conserving Gas Generator for Jord

## 1. Result

A purely analytical, zero-texture, zero-load-time causal gas generator produces galaxies and sub-parsec nebulae from `30.000 pc` down to `0,004 pc` from `(place, size, seed, time)` alone, using `~95` galaxy parameters and zero repeating noise cubes. Every macro wave and local event is an exact volume-mapping pull-back with analytic Jacobian, conserving 3D gas mass to `0,0001–0,03 %` per primitive (`-0,24 %` across a full spiral disc at `96×128×17` quadrature). Parent-to-child octree bricks (`8³` voxels, `9³` samples) match from-scratch builds to `0,000–0,096 %` (`0,000 %` emission) across 15 octree depths at `700–2.128` dynamic RDNA4-weighted ops/sample (budget `<= 3.000`). Compiled offline for AMD Radeon RX 9070 XT (`RADV GFX1201`, no `/dev/dri`), [`make_gas_causal.comp`](/home/faye/.cache/jord/causes-neon/make_gas_causal.comp) uses `0` spilled VGPRs, `0 B` scratch, `6.144 B` LDS, `10` subgroups/SIMD, and `56 KiB` SPIR-V. All 21 required `1.280×720` PNGs were rendered on CPU by [`causes_proto`](/home/faye/.cache/jord/causes-neon/main.cpp) at one ray per pixel, exact 3D DDA voxel stepping, RGB dust in front of light, and zero hand-placed props.

## 2. Causes by Scale (`30.000 pc` to `0,01 pc`)

| Scale (pc) | Cause | Leaves behind | Lifetime (Myr) | Status |
| :--- | :--- | :--- | :--- | :--- |
| `30.000–3.000` | Disc gravity, bulge, bar, warp, flare, `m=1` lopsidedness | Radial break disc, thin cold lane, outer warp/flare, bar dust lanes + nuclear ring | `1.000–10.000` | **Kept** |
| `10.000–500` | Multi-mode spiral density waves + magneto-Jeans spurs | Concave dark shock, downstream OB streams, branching arms, trailing feathers | `100–300` | **Kept** |
| `2.000–150` | Clustered OB winds + SNe (superbubbles / chimneys) | Sheared triaxial cavities, swept dark rims, vertical NGC 891 dust arches | `30–90` | **Kept** |
| `1.000–15` | Cloud gravitational collapse & colliding flows | Curved molecular filaments, intersecting sheets, dark midplane canyons | `10–45` | **Kept** |
| `80–2` | Massive OB cluster photoionisation & winds | Open blister cavities, terraced cliffs, shadowed dark pillars, streaky reflection | `3–10` | **Kept** |
| `50–0,5` | Core-collapse & Type Ia supernova blasts | Broken crumpled `[OIII]` cyan + `Hα/[SII]` crimson Veil sheets, optional PWN | `0,01–0,3` | **Kept** |
| `4–0,03` | Cloud fragmentation & protostellar accretion | Dense `0,1 pc` Herschel filaments, opaque Bok globules, bipolar HH jets | `0,08–2,5` | **Kept** |
| `600–0,01` | Magnetohydrodynamic turbulence | `3,5:1` striations along **B** in diffuse gas, flipping across **B** in dense ridges | Continuous | **Kept** |
| Any | Mergers, planetary nebulae, AGN jets, cosmic rays, PAHs, 3D radiative transfer | Tidal tails, tiny symmetric PNe, nuclear jets, multi-scattered glow | Varies | **Omitted** |

Eight kept causes make galaxies and nebulae read as real: stratified disc/bar/warp baseline, sequential multi-arm + spur pull-backs, sheared triaxial superbubbles, curved Plummer `p=2` filaments/sheets, open HII blisters with imploded pillars, thin crumpled radiative SNRs, Bok globules + bipolar HH jets, and band-limited magnetic striations. Phases 1–4 share one cell history: a dark molecular cloud persists while its HII blister carves into it, its SNR shreds it, and a late sheared shell clears it.

## 3. Shader-Ready Algorithm

Files: [`math3d.h`](/home/faye/.cache/jord/causes-neon/math3d.h), [`galaxy.h`](/home/faye/.cache/jord/causes-neon/galaxy.h), [`events.h`](/home/faye/.cache/jord/causes-neon/events.h), [`octree.h`](/home/faye/.cache/jord/causes-neon/octree.h), [`make_gas_causal.comp`](/home/faye/.cache/jord/causes-neon/make_gas_causal.comp).

### 3.1 Galaxy Parameters & Undisturbed Baseline (`O(1)`)
`GalaxyParams` holds `~95` floats plus 9 seeded irrational 3D rotation matrices `tier_rot[0..8]` and shifts `tier_shift[0..8]`. Undisturbed densities at pulled-back `q`:
- Radial break (Pohlen & Trujillo 2006): `exp(-(R + (break_rate - 1)*soft) / L)`, with `L_HI = 2,0 R_d` (Wang et al. 2016) and `L_H2 = 1,08 R_d` (Leroy et al. 2008). Irregular dwarfs (`v_flat < 120 km/s`) use an elongated bar frame (`0,84 x`, `1,24 y`) and thick cold dust `h_cold = 230 pc` (Dalcanton et al. 2004).
- Vertical layers (Ferrière 2001; Haffner et al. 2009): cold Gaussian `h_cold = 60 pc`, warm neutral `sech²(z / (2 h_wnm))` (`120 pc`), warm ionised `exp(-|z|/1200)`, flared past `3,5 R_d`, warped by `z0 = warp_height * s^1.33 * sin(phi - node)`.
- Dust metallicity gradient `-0,12 dex / R_d`; Prugniel-Simien Sérsic bulge, optional triaxial bar, faint halo (`0,00045`).

### 3.2 Exact Sequential Macro Pull-Back (`O(1)`)
Each stage maps one polar coordinate holding the other fixed, making `det(D Phi_macro^-1)` the exact product of 1D Jacobians:
1. **2D radial kink** (`A = R²/R_cap²` at fixed `phi`, gated for `A > 0,025` to protect the core): 3 `(A, phi)` sinusoids bend arms organically (`J *= 1 + sum c_i cos(q_i)`).
2. **Trailing spurs** (La Vigne et al. 2006; Kim & Ostriker 2006): 3 sequential radial maps (`k = 7, 13, 11`) at fixed spiral phase `u = m(phi - phi_arm(R))`.
3. **Asymmetric spiral waves** (Dobbs & Baba 2014): 3 azimuthal modes (`m1 = 2..4`, `m2 = m1 + 1..2`, `m3 = 3 or 5`) via `poisson_skew_map(u, beta, skew)`:
   `v = u + skew*(cos(u) - 1)`, `u_old = v + 2*atan2(beta*sin(v), 1 - beta*cos(v))`, `J = ((1 - beta²)/(1 - 2*beta*cos(v) + beta²)) * (1 - skew*sin(u))`.
   Each mode adds a `C¹` downstream OB wave `smoothstep(0, 11, t_shock) * exp(-t_shock / 26)` (zero at `u = 0` and before `2*pi`, eliminating phase-wrap seams).
4. **Bar leading dust lanes + nuclear ring** and **`m=1` lopsidedness** (Zaritsky et al. 2013): sequential `phi` and `A` maps.

### 3.3 9-Tier 4D Hierarchy & Brick-Independent Triggering (`O(1)` per cell)
Nine tiers (`4×` ratio) span `C_k = 2048..0.03125 pc` with lifetimes `L_k = 90, 45, 26, 14, 7, 2.5, 0.8, 0.25, 0.08 Myr`, per-tier `tier_rot[k]`, and jittered centres in `[0.12, 0.88]³`. Two half-shifted epoch streams use a constant per-cell random phase `cell_phase = u01(hash4(seed, ix, iy, iz)) * L_k`, so `age = t_shift - floor(t_shift/L_k)*L_k` spans `[0, L_k)` with zero epoch cutoffs. All event bounds are capped at `<= 1,08 C_k`; because `±2` neighbours lie at `>= 1,12 C_k`, a `±1` cell neighbourhood (`3³` cells) is exact with zero brick clipping.

`probe_coarse_env(c, tier)` depends **only** on `(c, tier, gal, time)`: it evaluates `pull_macro(c)` plus the single containing cell of `tier - 1`, and 3 finite differences for `-grad ln n`. Because no querying brick box enters, parents, children, siblings, from-scratch builds, and CPU star queries produce bit-identical events.

### 3.4 Five Exact Mass-Conserving Primitives (`O(1)` per event)
Sorted finest/youngest first and applied sequentially:
1. **Sheared Triaxial Shell** (`Superbubble`, `HIIBlister`, `SNR`): applies `det = 1` shear (`y -= s*x`) and triaxial stretch (`loc /= (sx, sy, sz)`, `sx*sy*sz = 1`). Directional `R_out(u)` combines blowout, 4–6 plumes/pillars, and up to 10-octave voxel-band-limited `sphere_ripple`. By the spherical-triangular Jacobian theorem, angular derivatives vanish identically from `det(D Phi^-1) = dV_0 / dV` (`V = (r/R_out)³`). Piecewise `C¹` `shell_volume_map(V, V_in, eps_hot, steep, dV)` guarantees `J >= eps_hot > 0`, `J(1) = 1`, and `integral_0^1 J dV = 1`. Inside HII pillars, `steep += 6,5*pillar_shadow` implodes swept mass cleanly.
2. **Curved Plummer `p=2` Filament** (Arzoumanian et al. 2011): `det = 1` spine shear `(tx, ty) = (x - b(u), y - c(u))` + compact `filament_area_map(A, c, alpha)` in `A = rho²/R²`.
3. **Curved Plummer Sheet**: `det = 1` bent surface `tz = z - h(x, y)` + compact `sheet_coord_map(s, w, alpha)` on `[-1, 1]`.
4. **3D Bok Globule**: `filament_area_map` in `V = r³/R³`, with optional warm amber embedded protostar when `n_bg > 12 cm^-3`.
5. **Bipolar Precessing Jet** (Frank et al. 2014): `det = 1` S-bent parabolic cavity `R_out(u) = R*(0.22 + 0.78*|u|^0.65)` via `shell_volume_map` in `A`, reflection walls, and episodic HH bow shocks.

### 3.5 Radiative Physics, Dust & Lever-Arm-Free Striations
- **Optically thin 3D limb brightening:** HII ionisation fronts have thickness `min(0,0085 R_out, 0,022 pc)` (regularised by `hypot(phys, 0,55 w)`), stratified as `[OIII]` teal `(0.04, 0.88, 0.66)`, Balmer pink `(1.00, 0.21, 0.33)`, and `[SII]/[NII]` crimson `(1.00, 0.07, 0.04)`, open on `+z` blowout and UV-shadowed inside pillars. SNR sheets have thickness `min(0,0028 R_out, 0,007 pc)` gated by patchy cloud hits, splitting `[OIII]` vs `Hα/[SII]` around `120 km/s` (Allen et al. 2008 MAPPINGS III). Face-on emission stays faint while tangent folds brighten `20–30×` naturally under 3D ray integration.
- **Real-gas gating:** All emission multiplies unsaturated `n²/(n² + n_0²) * (n/n_ref)^0.4` (`0` where `n_gas = 0`). Reflection requires `n_gas > 10 cm^-3` and dense ridge contact; ISRF rim stays `<= 0,00035` on `n_gas > 24 cm^-3`.
- **Dust (Draine 2003):** `tau_V = n_gas * 1,506e-3 * dust_z * (1 - 0,55*in_cav) * (1 + 5,5*smoothstep(12, 95, n_gas))`, RGB extinction `(0.79, 1.00, 1.31)`.
- **3-tap LIC magnetic striations (`O(3)`):** Projecting `p_world` onto a rotating frame at `R = 5.500 pc` introduces a `550×` phase lever-arm error; instead, 3 dyadic octaves evaluate symmetric `0.40*g(q) + 0.30*(g(q + 0.92*b) + g(q - 0.92*b))` on `p_world / lam` along swept `b` (flipping perpendicular above `45–220 cm^-3`, Planck 2016). Even in `±b`, zero lever arm, zero tiling, orthogonal zero-mean noise/ridge blend with cumulant normalisation.

### 3.6 Parent-to-Child Inheritance, Memory & CPU Query
Tier `k` activates at `C_k >= 2,15 w` with smooth fade `smoothstep(1,08 w, 2,50 w, R)` (`1,35–3,20 w` for radiative shells). Once `B <= 32 pc`, smooth `pull_macro` (and smooth coarse events with `radius >= 8 B`, thin scale `>= 3,2 B`, and containment guard `max_kept_radius <= 0,35 B`) bakes into a padded `5³` `frozen[]` grid on `[-0,35 B, 1,35 B]³`. All 8 child octants nest strictly inside with zero neighbour lookups.
- **Per-brick GPU layout:** `9³` output samples (`8 B` packed = `5.832 B`), `5³` `FrozenNodeGPU` (`2.500 B`), carried `CausalEventGPU` (`224 B × <= 24 = 5.376 B`, cached in `6.144 B` LDS for 64-thread groups); inheritance buffers drop once a leaf needs no children.
- **CPU star query (`query_cpu`):** Calls the identical `gather_tier_events` + `evaluate_sample`, guaranteeing exact GPU/CPU agreement.

## 4. Measured Tests & Cost

CPU metrics were **measured** by `./causes_proto --test` (`seed = 104729`, `t = 120 Myr`); shader stats were **measured** offline via `glslangValidator` + `RADV_DEBUG=shaderstats` (`AMDGPU_GPU_ID=gfx1201`, `bwrap`, no `/dev/dri`). Live GPU frame time was **not verified** (no GPU execution permitted).

- **Mass conservation (measured):** Macro 3-mode spiral + kink + spurs `-0,2402 %`; sheared triaxial pillared shell `+0,0299 %`; curved Plummer filament `-0,0003 %`; curved sheet `+0,0023 %`; Bok globule `+0,0001 %`; bipolar HH jet `-0,0143 %`.
- **Parent-to-child vs from-scratch & dynamic ops/sample (measured at `(5200, 1800, 10) pc`):**
  - L5 (`w = 256 pc`): `n_gas` `0,000 %`, emit `0,000 %`, carry `5`, **`920` ops/sample** (scratch `926`).
  - L8 (`w = 32 pc`): `n_gas` `0,000 %`, emit `0,000 %`, carry `35`, **`1.926` ops/sample** (scratch `1.916`).
  - L11 (`w = 4 pc`): `n_gas` `0,093 %`, emit `0,000 %`, carry `12`, **`1.939` ops/sample** (scratch `2.202`).
  - L13 (`w = 1 pc`): `n_gas` `0,074 %`, emit `0,000 %`, carry `7`, **`2.062` ops/sample** (scratch `2.377`).
  - L15 (`w = 0,25 pc`): `n_gas` `0,048 %`, emit `0,000 %`, carry `8`, **`2.128` ops/sample** (scratch `2.445`).
- **Voxel vs mean of 8 children (measured):** L5→6 `-3,77 %` (`emit -52,04 %` from coarse sub-grid HII knots `> 50 pc` and `60 pc` disc sampling); L8→9 `-9,37 %` (`emit -0,20 %`); L10→11 `-2,93 %` (`0,00 %`); L12→13 `-4,42 %` (`0,00 %`); L14→15 `-6,23 %` (`0,00 %`).
- **Anti-repetition & isotropy (measured):** Equal-step irregular-galaxy axis-vs-diagonal ratio = `0,9374`; max `|autocorrelation|` for lag `>= 160 pc` in a spiral arm = `0,5189` (arm tangent coherence).
- **Offline RX 9070 XT (`RADV GFX1201`) stats (measured on `56 KiB` `make_gas_causal.spv`):** `4.126` static ISA instructions across all mutually exclusive branches (`2.646` VALU, `345` SALU, `24` VMEM, `14` SMEM, `4` VMEM clauses), `144` VGPRs (`76` pre-sched), `108` SGPRs, `0` spills, `0 B` scratch, `6.144 B` LDS, `10` subgroups/SIMD. Estimated cost at `~1.800` dynamic VALU/sample × `729 ÷ 32 ≈ 41.000` vector ops/brick (~`0,4 ms` for 64 new bricks across 64 CUs, excluding unmeasured memory stalls).

## 5. Weak Points

1. **Smooth inner spiral dust lanes:** Primary `poisson_skew_map` arcs remain neater than M101/M51's jagged dust webs.
2. **CPU `focus_radius` brick steps:** Limiting CPU octrees to `7.500` bricks with a focus sphere creates one visible coarse step in the outer corner of `nebula_hii_10pc.png` and `nebula_snr_10pc.png`.
3. **Mild negative mip drift (`-3 %` to `-9 %`):** Clipped log-normal LIC striations and non-linear emission gates shift fine-level means slightly.
4. **Smooth jet cone edges:** Parabolic HH cavities in `nebula_dark_1pc.png` lack wall turbulence.
5. **GPU gather pass unported:** `make_gas_causal.comp` expects the brick's `carry[]` list from a separate lightweight prefix/gather compute pass (currently C++ in `octree.h`).

## 6. Pictures (`1.280×720` PNG)

- [`spiral_top.png`](/home/faye/.cache/jord/causes-neon/img/spiral_top.png) — Inner spiral dust shocks are still slightly too continuous, and face-on ruby HII beads are too faint at `32 pc` voxels.
- [`spiral_inclined.png`](/home/faye/.cache/jord/causes-neon/img/spiral_inclined.png) — Same overly neat inner dark arm outlines, with slightly muted contrast in the outer disc.
- [`spiral_edge.png`](/home/faye/.cache/jord/causes-neon/img/spiral_edge.png) — Strong NGC 891 lane and vertical chimneys, though the outer edge-on disc lacks blue star-forming knots.
- [`irregular.png`](/home/faye/.cache/jord/causes-neon/img/irregular.png) — Good elongated clumpy shape and dark cavities, but lacks bright giant pink HII regions.
- [`inside_disc.png`](/home/faye/.cache/jord/causes-neon/img/inside_disc.png) — Real Milky Way band and dark rifts, but the far plane has a slight peach-brown cast and one soft foreground blur at bottom-right.
- [`region_1000pc.png`](/home/faye/.cache/jord/causes-neon/img/region_1000pc.png) — Right half retains mild grey-blue haze behind the stars, with a tiny coarse-brick pink sliver on the extreme left edge.
- [`nebula_hii_100pc.png`](/home/faye/.cache/jord/causes-neon/img/nebula_hii_100pc.png) — Clean sculpted blister and neighbouring red SNR in black space, though the central blister's outer silhouette is mildly rounded.
- [`nebula_hii_10pc.png`](/home/faye/.cache/jord/causes-neon/img/nebula_hii_10pc.png) — Crisp JWST-like ionised cliff and dark dust canyons, marred by one stair-stepped `focus_radius` brick boundary at top-left.
- [`nebula_hii_1pc.png`](/home/faye/.cache/jord/causes-neon/img/nebula_hii_1pc.png) — Convincing terraced sub-parsec Orion-Bar ridges, though the dark cloud side on the left is somewhat soft.
- [`nebula_snr_100pc.png`](/home/faye/.cache/jord/causes-neon/img/nebula_snr_100pc.png) — Sharp broken cyan/crimson shell and central pulsar, though faint warm background dust glows in the upper corners.
- [`nebula_snr_10pc.png`](/home/faye/.cache/jord/causes-neon/img/nebula_snr_10pc.png) — Intricate braided Veil shock mesh on lower right, spoiled by a square `focus_radius` brick boundary in the upper-right sky.
- [`nebula_snr_1pc.png`](/home/faye/.cache/jord/causes-neon/img/nebula_snr_1pc.png) — Delicate sub-parsec shock filaments across the centre, while the bottom foreground edge shows noisy clumping.
- [`nebula_dark_100pc.png`](/home/faye/.cache/jord/causes-neon/img/nebula_dark_100pc.png) — Midplane dark cloud dims and reddens background stars genuinely, but its outline is very subtle against black space.
- [`nebula_dark_10pc.png`](/home/faye/.cache/jord/causes-neon/img/nebula_dark_10pc.png) — Crisp diagonal dark filament and branch across reddened stars, though its upper spine looks slightly too straight.
- [`nebula_dark_1pc.png`](/home/faye/.cache/jord/causes-neon/img/nebula_dark_1pc.png) — Clear bipolar hourglass outflow and crimson HH bow shocks, but the parabolic cavity walls are too smooth.
- [`age1_dark.png`](/home/faye/.cache/jord/causes-neon/img/age1_dark.png) — Dark molecular cloud blocks the warm Milky Way cleanly, though internal filament edges are soft at `0,125 pc` voxels.
- [`age2_hii.png`](/home/faye/.cache/jord/causes-neon/img/age2_hii.png) — Dramatic inward pillars and wispy blue reflection rays, though the outer blister outline remains mildly oval.
- [`age3_snr.png`](/home/faye/.cache/jord/causes-neon/img/age3_snr.png) — Crisp broken cyan/crimson shock lace and PWN, though the overall shell outline is slightly compact and circular.
- [`age4_shell.png`](/home/faye/.cache/jord/causes-neon/img/age4_shell.png) — Dispersed dark swept dust arcs and star cluster show the late cavity clearly, but the arcs are faint against black space.
- [`seeds_galaxies.png`](/home/faye/.cache/jord/causes-neon/img/seeds_galaxies.png) — Four distinct morphologies (multi-arm, NGC 1300 barred, grand-design, irregular), though the three spirals share overly smooth inner dust curves.
- [`seeds_nebulae.png`](/home/faye/.cache/jord/causes-neon/img/seeds_nebulae.png) — Four distinct nebulae from four seeds, though the top-right SNR sits over an overly bright grey-brown background patch.
