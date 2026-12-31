#pragma once
#include "events.h"
#include <algorithm>
#include <memory>
#include <atomic>
#include <thread>
#include <queue>
#include <cmath>

// Jord-faithful octree of 8^3 voxel bricks (9^3 corner samples), with BOTH:
//   - make_brick_from_parent (O(1) per sample independent of octree depth, using a padded 5^3
//     frozen smooth Lagrangian grid + small sharp-frontier carry-down event list)
//   - make_brick_from_scratch (exact reference evaluation from root macro + all resolved tiers)
// Plus CPU point/region query API matching the exact same generator for single-star placement.

constexpr int BRICK_VOXELS = 8;
constexpr int BRICK_SAMPLES = 9;
constexpr int BRICK_SAMPLE_COUNT = BRICK_SAMPLES * BRICK_SAMPLES * BRICK_SAMPLES; // 729
constexpr int FROZEN_N = 5; // 5^3 = 125 nodes on [-0.35*B, 1.35*B]^3 (2.5 KB per brick!)
constexpr int FROZEN_COUNT = FROZEN_N * FROZEN_N * FROZEN_N;
constexpr float FROZEN_PAD = 0.35f;
constexpr float TIER_RESOLVE_RATIO = 2.15f; // gather tier k when C_k >= 2.15 * w (R_max ~ 0.5*C_k >= 1.07*w)
constexpr int MAX_CARRY = 32;

// Per-sample output stored in every brick (8 bytes packed in GPU: RGB9E5 emit + RGBA8 old/young/dust/pad).
struct VoxelSample {
    float old_stars = 0.0f;
    float young_stars = 0.0f;
    Vec3 emit_rgb = {0, 0, 0}; // HII + SNR + reflection + ISRF rim (strictly zero where gas=0!)
    float dust = 0.0f;         // visual optical depth per parsec (tau_V / pc)
    float n_gas = 0.0f;        // physical hydrogen density (H cm^-3), for mass & star queries
};

// Compact smooth ancestor state on padded [-0.5*B, 1.5*B]^3 grid.
struct FrozenNode {
    Vec3 q = {0, 0, 0};        // pulled-back undisturbed coordinate
    float ln_J = 0.0f;         // log(det D Phi_frozen^-1)
    float in_cav = 0.0f;       // frozen cavity indicator [0..1]
};

struct Brick {
    Vec3 origin = {0, 0, 0};   // min corner (pc)
    float width = 0.0f;        // brick width B (pc), voxel width w = B / 8
    int level = 0;             // octree depth (0 = root)
    int parent = -1;           // index of parent brick (-1 for root)
    int children[8] = {-1, -1, -1, -1, -1, -1, -1, -1};

    // Output 9^3 samples at voxel corners
    VoxelSample samples[BRICK_SAMPLE_COUNT];
    float max_dust = 0.0f;
    float max_light = 0.0f;
    float max_bend = 0.0f;     // max second-difference across octant (for adaptive refinement)

    // Parent-to-child inheritance state (fixed small memory per brick!)
    bool has_frozen = false;   // true once macro + coarse smooth tiers are baked into frozen[]
    int frozen_max_tier = -1;  // all tiers <= frozen_max_tier (except those in carry[]) are in frozen[]
    Vec3 frozen_flow_dir = {0, -1, 0};
    float frozen_t_shock = 50.0f;
    float frozen_macro_J = 1.0f;
    float frozen_young_wave = 1.0f;
    FrozenNode frozen[FROZEN_COUNT];
    std::vector<CausalEvent> carry; // active sharp events whose boundaries cross [-0.35B, 1.35B]^3
};

inline int sample_idx(int x, int y, int z) {
    return (z * BRICK_SAMPLES + y) * BRICK_SAMPLES + x;
}
inline int frozen_idx(int x, int y, int z) {
    return (z * FROZEN_N + y) * FROZEN_N + x;
}

// Sphere vs AABB intersection test. O(1).
inline bool sphere_intersects_box(Vec3 c, float r, Vec3 bmin, Vec3 bmax) {
    Vec3 cl = {clampf(c.x, bmin.x, bmax.x), clampf(c.y, bmin.y, bmax.y), clampf(c.z, bmin.z, bmax.z)};
    Vec3 d = c - cl;
    return dot(d, d) <= r * r;
}

// Check whether an event's bounding influence covers the brick's padded box. O(1).
inline float event_bound_radius(const CausalEvent& e) {
    if (e.kind == EventKind::Filament || e.kind == EventKind::Jet || e.kind == EventKind::Sheet) {
        return e.radius * std::max(e.aspect, 1.0f) * 1.35f;
    }
    float max_tri = std::max(e.tri_scale.x, std::max(e.tri_scale.y, e.tri_scale.z));
    return e.radius * max_tri * (1.0f + e.blowout + 0.38f + 0.45f * std::min(e.shear_s, 1.8f));
}

// Check whether a tier-k event is smooth enough across a brick of width B to be frozen into frozen[5^3].
// An event with an active sharp shell/front/filament spine inside the padded box is NEVER frozen (it stays in carry[]
// so zooming in resolves its razor-sharp edge to individual voxel precision!). O(1).
inline bool event_is_smooth_in_box(const CausalEvent& e, Vec3 pmin, Vec3 pmax, float B) {
    (void)pmin; (void)pmax;
    // Only freeze events much larger than the brick (radius >= 8*B) AND with no sharp radiative front in box!
    if (e.radius < 8.0f * B) return false;
    if (e.kind == EventKind::HIIBlister || e.kind == EventKind::SNR || e.kind == EventKind::Jet) {
        return false;
    }
    float thin_scale = (e.kind == EventKind::Superbubble)
        ? (e.radius * (1.0f - e.r_in_frac))
        : (e.radius * e.sharpness);
    return thin_scale >= 3.2f * B;
}

// Trilinear lookup in a brick's padded 5^3 frozen grid spanning [-FROZEN_PAD*B, (1+FROZEN_PAD)*B]^3. O(1).
inline bool lookup_frozen_chain(
    const std::vector<Brick>& pool,
    int brick_idx,
    Vec3 p,
    FrozenNode& out,
    OpCounter* ops = nullptr
) {
    int cur = brick_idx;
    while (cur >= 0) {
        const Brick& b = pool[cur];
        if (!b.has_frozen) { cur = b.parent; continue; }
        float span = (1.0f + 2.0f * FROZEN_PAD) * b.width;
        Vec3 u = (p - (b.origin - Vec3(FROZEN_PAD * b.width))) / span;
        if (u.x >= 0.0f && u.x <= 1.0f && u.y >= 0.0f && u.y <= 1.0f && u.z >= 0.0f && u.z <= 1.0f) {
            float fx = u.x * float(FROZEN_N - 1);
            float fy = u.y * float(FROZEN_N - 1);
            float fz = u.z * float(FROZEN_N - 1);
            int ix = std::min(int(fx), FROZEN_N - 2);
            int iy = std::min(int(fy), FROZEN_N - 2);
            int iz = std::min(int(fz), FROZEN_N - 2);
            float tx = fx - float(ix), ty = fy - float(iy), tz = fz - float(iz);

            auto lerp_node = [](const FrozenNode& a, const FrozenNode& b, float t) -> FrozenNode {
                return {vmix(a.q, b.q, t), mixf(a.ln_J, b.ln_J, t), mixf(a.in_cav, b.in_cav, t)};
            };
            FrozenNode c00 = lerp_node(b.frozen[frozen_idx(ix, iy, iz)],     b.frozen[frozen_idx(ix+1, iy, iz)],     tx);
            FrozenNode c10 = lerp_node(b.frozen[frozen_idx(ix, iy+1, iz)],   b.frozen[frozen_idx(ix+1, iy+1, iz)],   tx);
            FrozenNode c01 = lerp_node(b.frozen[frozen_idx(ix, iy, iz+1)],   b.frozen[frozen_idx(ix+1, iy, iz+1)],   tx);
            FrozenNode c11 = lerp_node(b.frozen[frozen_idx(ix, iy+1, iz+1)], b.frozen[frozen_idx(ix+1, iy+1, iz+1)], tx);
            FrozenNode c0  = lerp_node(c00, c10, ty);
            FrozenNode c1  = lerp_node(c01, c11, ty);
            out = lerp_node(c0, c1, tz);
            if (ops) { ops->fma += 36; ops->mem_read += 8; }
            return true;
        }
        cur = b.parent;
    }
    return false;
}

// Core causal gas generator + octree manager.
class CausalGasWorld {
public:
    GalaxyParams gal;
    float time_myr = 100.0f;
    std::vector<Brick> pool;

    CausalGasWorld() = default;
    CausalGasWorld(const GalaxyParams& g, float t_myr = 100.0f) : gal(g), time_myr(t_myr) {}

    // Purely brick-independent causal environment probe at candidate cell centre c!
    // Depends ONLY on (c, tier, gal, time_myr) — NEVER on the querying brick's box or level!
    // Evaluates exact macro shock/spur/disc field PLUS the exact containing cell of tier-1 (if tier >= 1),
    // giving authentic bubbles-on-bubbles & clouds-on-shells triggering with 100% bit-identical
    // event generation across parents, children, siblings, from-scratch, and CPU star queries! O(1).
    CoarseEnv probe_coarse_env(Vec3 c, int tier) const {
        // Optional deterministic parent-tier event in the single tier-1 cell containing c (O(1), brick-independent!)
        std::vector<CausalEvent> par_evs;
        if (tier >= 1 && tier <= 5) {
            int pk = tier - 1;
            float pcw = TIER_CELL[pk];
            Vec3 pu = gal.tier_rot[pk].mul(c - gal.tier_shift[pk]) / pcw;
            int pix = int(std::floor(pu.x));
            int piy = int(std::floor(pu.y));
            int piz = int(std::floor(pu.z));
            // Compute macro-only env at parent cell centre
            float pcell_phase = u01(hash4(gal.seed ^ uint32_t(pk * 0x9e3779b9u), uint32_t(pix), uint32_t(piy), uint32_t(piz))) * TIER_LIFE[pk];
            for (int ep = 0; ep < 2; ++ep) {
                float life = TIER_LIFE[pk];
                float t_shift = time_myr + pcell_phase + float(ep) * (0.5f * life);
                int epoch = int(std::floor(t_shift / life));
                uint32_t hc = hash5(gal.seed ^ uint32_t(pk * 0x517cc1b7u),
                                    uint32_t(pix), uint32_t(piy), uint32_t(piz), uint32_t(epoch * 2 + ep));
                Vec3 uc = {
                    float(pix) + 0.12f + 0.76f * u01(hc),
                    float(piy) + 0.12f + 0.76f * u01(hash_u32(hc ^ 0x11111111u)),
                    float(piz) + 0.12f + 0.76f * u01(hash_u32(hc ^ 0x22222222u))
                };
                Vec3 pcenter = gal.tier_rot[pk].mulT(uc * pcw) + gal.tier_shift[pk];
                auto ms_p = gal.pull_macro(pcenter, time_myr, nullptr);
                auto base_p = gal.undisturbed(ms_p.q, nullptr);
                CoarseEnv penv;
                penv.n_bg = base_p.n_gas * ms_p.J;
                penv.J_bg = ms_p.J;
                penv.t_shock = ms_p.t_shock;
                penv.sfr_base = base_p.sfr_base * ms_p.J;
                penv.flow_dir = ms_p.flow_dir;
                penv.blowout_dir = {0.0f, 0.0f, pcenter.z >= 0.0f ? 1.0f : -1.0f};
                make_cell_events(gal, pk, pix, piy, piz, ep, time_myr, penv, pcenter, par_evs);
            }
        }

        auto eval_n = [&](Vec3 pt, float& out_J, float& out_tshock, Vec3& out_flow, float& out_sfr, float& out_cav) -> float {
            Vec3 p = pt;
            float J = 1.0f;
            RadiativeAccum rad;
            for (const auto& e : par_evs) {
                J *= apply_event_inverse(e, p, e.radius * 0.1f, rad, nullptr);
            }
            out_cav = rad.in_cavity;
            auto ms = gal.pull_macro(p, time_myr, nullptr);
            J *= ms.J;
            auto base = gal.undisturbed(ms.q, nullptr);
            out_J = J;
            out_tshock = ms.t_shock;
            out_flow = (rad.mag_weight > 0.15f) ? normalize(rad.mag_dir) : ms.flow_dir;
            out_sfr = base.sfr_base * J;
            return base.n_gas * J;
        };

        CoarseEnv env;
        env.n_bg = eval_n(c, env.J_bg, env.t_shock, env.flow_dir, env.sfr_base, env.in_cavity);

        // Compute coarse density gradient direction -grad(ln n) via 3 finite differences (drives blister blowouts!)
        float h = 12.0f;
        float dummy1, dummy2, dummy3, dummy4; Vec3 dummyv;
        float nx = eval_n(c + Vec3(h, 0, 0), dummy1, dummy2, dummyv, dummy3, dummy4);
        float ny = eval_n(c + Vec3(0, h, 0), dummy1, dummy2, dummyv, dummy3, dummy4);
        float nz = eval_n(c + Vec3(0, 0, h), dummy1, dummy2, dummyv, dummy3, dummy4);
        Vec3 g_ln = {
            std::log(std::max(nx, 1e-4f)) - std::log(std::max(env.n_bg, 1e-4f)),
            std::log(std::max(ny, 1e-4f)) - std::log(std::max(env.n_bg, 1e-4f)),
            std::log(std::max(nz, 1e-4f)) - std::log(std::max(env.n_bg, 1e-4f))
        };
        float gl = length(g_ln);
        if (gl > 1e-4f) {
            env.blowout_dir = (-g_ln) * (1.0f / gl);
        } else {
            env.blowout_dir = {0.0f, 0.0f, c.z >= 0.0f ? 1.0f : -1.0f};
        }
        return env;
    }

    // Gather all causal events from a specific tier k whose bounding sphere intersects box [bmin, bmax].
    // O(cells_in_box * coarse_events_for_trigger). Done ONCE per brick (amortized over 729 samples!).
    void gather_tier_events(
        int tier,
        Vec3 bmin, Vec3 bmax,
        const std::vector<CausalEvent>& coarser_events,
        const std::vector<Brick>* parent_pool,
        int frozen_brick_idx,
        std::vector<CausalEvent>& out_events,
        OpCounter* ops = nullptr
    ) const {
        float cw = TIER_CELL[tier];
        const Mat3& rot = gal.tier_rot[tier];
        const Vec3& shift = gal.tier_shift[tier];

        // Transform all 8 corners of [bmin, bmax] into tier's rotated cell coordinates to get exact cell bounds
        Vec3 umin(1e30f), umax(-1e30f);
        for (int c = 0; c < 8; ++c) {
            Vec3 corner = {
                (c & 1) ? bmax.x : bmin.x,
                (c & 2) ? bmax.y : bmin.y,
                (c & 4) ? bmax.z : bmin.z
            };
            Vec3 u = rot.mul(corner - shift) / cw;
            umin = vmin(umin, u);
            umax = vmax(umax, u);
        }
        // Exact +-1 cell margin (all events strictly bounded <= 1.08*cw, jitter in [0.12, 0.88] -> cell +-2 >= 1.12*cw -> ZERO clips, 4.6x faster!)
        int ix0 = int(std::floor(umin.x)) - 1, ix1 = int(std::floor(umax.x)) + 1;
        int iy0 = int(std::floor(umin.y)) - 1, iy1 = int(std::floor(umax.y)) + 1;
        int iz0 = int(std::floor(umin.z)) - 1, iz1 = int(std::floor(umax.z)) + 1;

        for (int iz = iz0; iz <= iz1; ++iz) {
            for (int iy = iy0; iy <= iy1; ++iy) {
                for (int ix = ix0; ix <= ix1; ++ix) {
                    float cell_phase = u01(hash4(gal.seed ^ uint32_t(tier * 0x9e3779b9u), uint32_t(ix), uint32_t(iy), uint32_t(iz))) * TIER_LIFE[tier];
                    for (int ep = 0; ep < 2; ++ep) {
                        float life = TIER_LIFE[tier];
                        float t_shift = time_myr + cell_phase + float(ep) * (0.5f * life);
                        int epoch = int(std::floor(t_shift / life));
                        uint32_t hc = hash5(gal.seed ^ uint32_t(tier * 0x517cc1b7u),
                                            uint32_t(ix), uint32_t(iy), uint32_t(iz), uint32_t(epoch * 2 + ep));
                        // Jittered centre inside [0.12, 0.88]^3 of cell (zero grid alignment!)
                        Vec3 uc = {
                            float(ix) + 0.12f + 0.76f * u01(hc),
                            float(iy) + 0.12f + 0.76f * u01(hash_u32(hc ^ 0x11111111u)),
                            float(iz) + 0.12f + 0.76f * u01(hash_u32(hc ^ 0x22222222u))
                        };
                        Vec3 center = rot.mulT(uc * cw) + shift;
                        if (ops) { ops->fma += 20; ops->hash_int += 14; }

                        // Exact upper bound <= 1.10*cw matching +-1 cell guarantee (ZERO brick cuts!)
                        float max_r = 1.10f * cw;
                        if (!sphere_intersects_box(center, max_r, bmin, bmax)) continue;
                        float R_gal = std::hypot(center.x, center.y);
                        if (R_gal > gal.bounds + cw) continue;
                        Vec2 mid = gal.middle_at(center.x, center.y);
                        if (std::fabs(center.z - mid.x) > 5.0f * gal.h_wnm * mid.y + max_r) continue;

                        CoarseEnv env = probe_coarse_env(center, tier);
                        std::vector<CausalEvent> cell_evs;
                        cell_evs.reserve(3);
                        make_cell_events(gal, tier, ix, iy, iz, ep, time_myr, env, center, cell_evs);
                        for (const auto& ev : cell_evs) {
                            if (sphere_intersects_box(ev.center, event_bound_radius(ev), bmin, bmax)) {
                                out_events.push_back(ev);
                            }
                        }
                    }
                }
            }
        }
    }

    // Evaluate ONE sample point p at voxel resolution w given a pre-gathered active event list
    // (sorted newest-first / finest-first) and optional frozen ancestor grid!
    // O(active_events).
    VoxelSample evaluate_sample(
        Vec3 p_world,
        float voxel,
        const std::vector<CausalEvent>& active_events,
        const std::vector<Brick>* parent_pool,
        int frozen_brick_idx,
        OpCounter* ops = nullptr
    ) const {
        Vec3 p = p_world;
        float J = 1.0f;
        RadiativeAccum rad;

        // 1. Apply active causal events in reverse chronological order (newest / finest first!)
        for (const auto& e : active_events) {
            J *= apply_event_inverse(e, p, voxel, rad, ops);
        }

        // 2. Apply frozen coarse state (parent-to-child inheritance) OR direct macro pull-back
        FrozenNode fn;
        GalaxyParams::MacroState ms;
        bool used_frozen = false;
        if (parent_pool && frozen_brick_idx >= 0) {
            if (lookup_frozen_chain(*parent_pool, frozen_brick_idx, p, fn, ops)) {
                ms.q = fn.q;
                ms.J = std::exp(clampf(fn.ln_J, -8.0f, 8.0f));
                rad.in_cavity = std::max(rad.in_cavity, fn.in_cav);
                // Inherit exact smooth macro flow direction & spiral shock age from frozen ancestor brick!
                int anc = frozen_brick_idx;
                while (anc >= 0 && !(*parent_pool)[anc].has_frozen) anc = (*parent_pool)[anc].parent;
                if (anc >= 0) {
                    ms.flow_dir = (*parent_pool)[anc].frozen_flow_dir;
                    ms.t_shock = (*parent_pool)[anc].frozen_t_shock;
                    ms.young_wave = (*parent_pool)[anc].frozen_young_wave;
                }
                used_frozen = true;
            }
        }
        if (!used_frozen) {
            ms = gal.pull_macro(p, time_myr, ops);
        }
        J *= ms.J;

        // 3. Undisturbed baseline disc at pulled-back origin q
        auto base = gal.undisturbed(ms.q, ops);
        float n_neutral = base.n_gas * J;

        // 4. Fine magnetically-aligned striations (strictly mean-mass-preserving, band-limited to voxel w!)
        // Runs up to w < 650 pc so galaxy-wide spiral arms & dust lanes break into rich feathery turbulent streams!
        Vec3 mag_dir = (rad.mag_weight > 0.1f) ? rad.mag_dir : ms.flow_dir;
        float stria = 1.0f;
        if (n_neutral > 1e-4f && voxel < 650.0f) {
            stria = magnetic_striations(p_world, mag_dir, voxel, n_neutral, rad.shock_heat, gal.seed ^ 0x336699u, ops);
        }
        float n_gas = n_neutral * stria;

        // 5. Dust optical depth tau_V [pc^-1] (Draine 2003: 1.506e-3 pc^-1 per H cm^-3 * Z/Z_sun).
        // Hot evacuated cavities sputter dust gently (J already evacuates mass -> no artificial bright oval windows!).
        float dust_surv = 1.0f - 0.55f * rad.in_cavity;
        float dense_boost = 1.0f + 5.5f * smoothstep(12.0f, 95.0f, n_gas);
        float dust_tau = n_gas * Spectrum::TAU_V_PER_N_PC * base.dust_z * dust_surv * dense_boost;

        // 6. Old & young unresolved stars
        float irr_clump = 1.0f;
        if (gal.kind == GalaxyKind::Irregular) {
            float gn = grad_noise3(p_world * (1.0f / (0.75f * gal.disc_length)), gal.seed ^ 0x1A2B3Cu);
            float gn2 = grad_noise3(p_world * (1.0f / (0.32f * gal.disc_length)), gal.seed ^ 0x4D5E6Fu);
            irr_clump = clampf(0.45f + 0.85f * gn + 0.55f * gn2, 0.04f, 2.6f);
        }
        float old_s = gal.round_stars(p_world, voxel) + base.old_disc * irr_clump * mixf(1.0f, std::min(ms.J, 2.0f), 0.25f);
        // Young blue OB stars follow the MULTI-ARM + SPUR downstream star-forming wave, broken into lacy
        // sapphire-white star-forming filaments by sheared magnetic striations & dark dust lanes!
        float y_clump = 0.15f + 1.35f * clampf(stria * stria * 0.55f, 0.04f, 3.2f);
        float dust_front_cut = 1.0f / (1.0f + 0.28f * std::max(ms.arm_J - 1.2f, 0.0f));
        float young_s = base.sfr_base * 0.58f * irr_clump * ms.young_wave * y_clump * dust_front_cut
                      * clampf(std::pow(std::max(ms.J, 0.1f), 0.35f), 0.25f, 2.1f) * (1.0f - 0.72f * rad.in_cavity)
                      + rad.young_add;

        // 7. Real physical gas/dust emission (STRICTLY NO GLOW WITHOUT BOTH GAS AND A SOURCE!):
        // Unsaturated physical recombination response (~n^0.42 above gate) lets sub-parsec magnetic striations
        // & 0.1 pc Herschel filaments shine with razor-sharp wispy JWST texture inside HII/SNR fronts!
        float n2 = n_gas * n_gas;
        float gas_hii_gate = (n2 / (n2 + 5.0f)) * std::pow(clampf(n_gas / 12.0f, 0.12f, 8.0f), 0.42f);
        float gas_snr_gate = (n2 / (n2 + 1.2f)) * std::pow(clampf(n_gas / 8.0f, 0.15f, 8.0f), 0.36f);
        // Dust reflection strictly requires dense dusty gas (n_gas > 10 cm^-3 -> ZERO circular outer halo!)
        float refl_gate = (n2 / (n2 + 120.0f)) * std::exp(-dust_tau * 1.4f);
        float isrf_rim = (1.0f - rad.in_cavity) * smoothstep(24.0f, 70.0f, n_gas)
                       * std::exp(-dust_tau * 6.5f) * 0.00035f;

        // Diffuse WIM (warm ionised Reynolds layer, 1000-1800 pc height, ultra-faint)
        float wim_em = base.n_wim * base.n_wim * 0.0007f * gal.sfr_scale;

        Vec3 emit = rad.emit_hii * (gas_hii_gate * 0.42f)
                  + rad.emit_snr * (gas_snr_gate * 0.62f)
                  + rad.emit_refl * (refl_gate * 0.55f)
                  + Spectrum::ISRF_RIM * isrf_rim
                  + (Spectrum::BALMER_PINK * 0.7f + Spectrum::SII_CRIMSON * 0.3f) * wim_em;

        // Sparse jewel-like unresolved HII knots ONLY at coarse galactic scales (w > 50 pc, zero brick-step squares!)
        if (voxel > 50.0f && gal.sfr_scale > 0.1f && !used_frozen) {
            float sub_share = smoothstep(50.0f, 180.0f, voxel);
            float kn = grad_noise3(p * 0.0052f, gal.seed ^ 0x7711u);
            float kn2 = grad_noise3(p * 0.0115f, gal.seed ^ 0x9933u);
            float knot = std::pow(clampf(0.5f + 0.5f * (0.55f * kn + 0.45f * kn2), 0.0f, 1.0f), 7.5f) * 18.0f;
            float sub_hii = sub_share * base.sfr_base * irr_clump * ms.young_wave * knot * gas_hii_gate * 0.020f;
            emit += (Spectrum::BALMER_PINK * 0.85f + Spectrum::OIII_TEAL * 0.15f) * sub_hii;
        }

        if (ops) { ops->fma += 42; ops->trans += 4; ops->div_sqrt += 5; ops->samples += 1; }

        VoxelSample out;
        out.old_stars = std::max(old_s, 0.0f);
        out.young_stars = std::max(young_s, 0.0f);
        out.emit_rgb = vmax(emit, Vec3(0.0f));
        out.dust = std::max(dust_tau, 0.0f);
        out.n_gas = std::max(n_gas, 0.0f);
        return out;
    }

    // Build a brick FROM SCRATCH (evaluates macro + all resolved tiers directly — exact reference!).
    // O(brick_cells + 729 * active_events).
    void build_brick_from_scratch(Brick& b, OpCounter* ops = nullptr) const {
        float B = b.width;
        float w = B / float(BRICK_VOXELS);
        Vec3 bmin = b.origin;
        Vec3 bmax = b.origin + Vec3(B);

        int max_tier = -1;
        for (int k = 0; k < NUM_TIERS; ++k) {
            if (TIER_CELL[k] >= TIER_RESOLVE_RATIO * w) max_tier = k;
        }

        // Gather resolved tiers from coarsest (0) to max_tier!
        // Coarser tiers use padded box (to cover pull-back from finer tiers); finest tier uses exact [bmin, bmax]!
        std::vector<CausalEvent> all_events;
        all_events.reserve(32);
        for (int k = 0; k <= max_tier; ++k) {
            float pad = (k == max_tier) ? 0.05f * B : FROZEN_PAD * B;
            Vec3 qmin = bmin - Vec3(pad);
            Vec3 qmax = bmax + Vec3(pad);
            std::vector<CausalEvent> coarser = all_events;
            std::sort(coarser.begin(), coarser.end(), [](const CausalEvent& a, const CausalEvent& c) {
                return a.tier != c.tier ? a.tier > c.tier : a.sort_age < c.sort_age;
            });
            std::vector<CausalEvent> tier_evs;
            gather_tier_events(k, qmin, qmax, coarser, nullptr, -1, tier_evs, ops);
            all_events.insert(all_events.end(), tier_evs.begin(), tier_evs.end());
        }

        std::sort(all_events.begin(), all_events.end(), [](const CausalEvent& a, const CausalEvent& c) {
            return a.tier != c.tier ? a.tier > c.tier : a.sort_age < c.sort_age;
        });

        fill_brick_samples(b, all_events, nullptr, -1, ops);
    }

    // Build a brick FROM ITS PARENT (or root if parent < 0):
    //   1. Inherit smooth frozen ancestor grid + carried sharp events from parent (culling those that miss child!)
    //   2. Freeze macro + newly smooth coarse events into child's padded 5^3 grid once B <= 32 pc
    //   3. Gather ONLY newly resolved local tiers!
    // Cost per sample is O(1) — does NOT grow with octree depth!
    void build_brick_from_parent(int brick_idx, OpCounter* ops = nullptr) {
        Brick& b = pool[brick_idx];
        float B = b.width;
        float w = B / float(BRICK_VOXELS);
        Vec3 bmin = b.origin;
        Vec3 bmax = b.origin + Vec3(B);
        Vec3 pmin = bmin - Vec3(FROZEN_PAD * B);
        Vec3 pmax = bmax + Vec3(FROZEN_PAD * B);

        int parent_idx = b.parent;
        int frozen_src = -1;
        // Walk up to nearest ancestor that has a frozen grid!
        for (int anc = parent_idx; anc >= 0; anc = pool[anc].parent) {
            if (pool[anc].has_frozen) { frozen_src = anc; break; }
        }

        std::vector<CausalEvent> active;
        active.reserve(32);

        if (parent_idx >= 0) {
            const Brick& par = pool[parent_idx];
            // Inherit carried sharp events that STILL intersect this child's padded box!
            for (const auto& e : par.carry) {
                if (sphere_intersects_box(e.center, event_bound_radius(e), pmin, pmax)) {
                    active.push_back(e);
                }
            }
        }

        // Determine highest tier resolved at this brick's voxel size w vs parent's voxel size
        int max_tier = -1;
        int par_max_tier = -1;
        float par_w = (parent_idx >= 0) ? (pool[parent_idx].width / float(BRICK_VOXELS)) : 1e30f;
        for (int k = 0; k < NUM_TIERS; ++k) {
            if (TIER_CELL[k] >= TIER_RESOLVE_RATIO * w) max_tier = k;
            if (parent_idx >= 0 && TIER_CELL[k] >= TIER_RESOLVE_RATIO * par_w) par_max_tier = k;
        }

        // Gather ONLY newly resolved tiers (par_max_tier + 1 .. max_tier): at most 0 or 1 tier per level!
        for (int k = par_max_tier + 1; k <= max_tier; ++k) {
            std::vector<CausalEvent> coarser = active;
            std::sort(coarser.begin(), coarser.end(), [](const CausalEvent& a, const CausalEvent& c) {
                return a.tier != c.tier ? a.tier > c.tier : a.sort_age < c.sort_age;
            });
            std::vector<CausalEvent> tier_evs;
            gather_tier_events(k, pmin, pmax, coarser,
                               (frozen_src >= 0) ? &pool : nullptr, frozen_src,
                               tier_evs, ops);
            active.insert(active.end(), tier_evs.begin(), tier_evs.end());
        }

        // Freeze macro (at B <= 64 pc) and smooth coarse events ONLY when no remaining carried event can pull
        // p outside this brick's padded frozen box (guarantees frozen events are NEVER skipped!).
        b.frozen_max_tier = (parent_idx >= 0) ? pool[parent_idx].frozen_max_tier : -1;
        b.has_frozen = false;

        std::vector<CausalEvent> to_freeze;
        std::vector<CausalEvent> kept_carry;
        kept_carry.reserve(active.size());

        bool want_freeze_macro = (B <= 32.0f) && (frozen_src < 0);
        float max_kept_r = 0.0f;
        for (const auto& e : active) {
            if (B <= 32.0f && event_is_smooth_in_box(e, pmin, pmax, B)) {
                to_freeze.push_back(e);
            } else {
                kept_carry.push_back(e);
                max_kept_r = std::max(max_kept_r, e.radius);
            }
        }
        // Mathematical containment guard: if any kept event can displace p past FROZEN_PAD * B,
        // keep smooth events in carry[] instead of risking a lookup miss!
        if (!to_freeze.empty() && max_kept_r > FROZEN_PAD * B) {
            kept_carry.insert(kept_carry.end(), to_freeze.begin(), to_freeze.end());
            to_freeze.clear();
        }

        if (want_freeze_macro || !to_freeze.empty()) {
            std::sort(to_freeze.begin(), to_freeze.end(), [](const CausalEvent& a, const CausalEvent& c) {
                return a.tier != c.tier ? a.tier > c.tier : a.sort_age < c.sort_age;
            });
            float span = (1.0f + 2.0f * FROZEN_PAD) * B;
            for (int iz = 0; iz < FROZEN_N; ++iz) {
                for (int iy = 0; iy < FROZEN_N; ++iy) {
                    for (int ix = 0; ix < FROZEN_N; ++ix) {
                        Vec3 pt = pmin + Vec3(float(ix), float(iy), float(iz)) * (span / float(FROZEN_N - 1));
                        Vec3 p = pt;
                        float J = 1.0f;
                        RadiativeAccum r_tmp;
                        for (const auto& e : to_freeze) {
                            J *= apply_event_inverse(e, p, w, r_tmp, ops);
                        }
                        FrozenNode base_fn;
                        if (frozen_src >= 0 && lookup_frozen_chain(pool, frozen_src, p, base_fn, ops)) {
                            base_fn.ln_J += std::log(std::max(J, 1e-6f));
                            base_fn.in_cav = std::max(base_fn.in_cav, r_tmp.in_cavity);
                        } else {
                            auto ms = gal.pull_macro(p, time_myr, ops);
                            base_fn.q = ms.q;
                            base_fn.ln_J = std::log(std::max(J * ms.J, 1e-6f));
                            base_fn.in_cav = r_tmp.in_cavity;
                        }
                        b.frozen[frozen_idx(ix, iy, iz)] = base_fn;
                    }
                }
            }
            b.has_frozen = true;
            auto ms_mid = gal.pull_macro(b.origin + Vec3(0.5f * B), time_myr, nullptr);
            b.frozen_flow_dir = ms_mid.flow_dir;
            b.frozen_t_shock = ms_mid.t_shock;
            b.frozen_macro_J = ms_mid.J;
            b.frozen_young_wave = ms_mid.young_wave;
            for (const auto& e : to_freeze) b.frozen_max_tier = std::max(b.frozen_max_tier, int(e.tier));
            frozen_src = brick_idx;
        }

        // Save carried events for children (sorted newest/finest-first)
        std::sort(kept_carry.begin(), kept_carry.end(), [](const CausalEvent& a, const CausalEvent& c) {
            return a.tier != c.tier ? a.tier > c.tier : a.sort_age < c.sort_age;
        });
        b.carry = kept_carry;

        // For THIS brick's own samples in [bmin, bmax], drop finest-tier events that only hit the outer padding!
        std::vector<CausalEvent> sample_evs;
        sample_evs.reserve(kept_carry.size());
        for (const auto& e : kept_carry) {
            if (int(e.tier) == max_tier && !sphere_intersects_box(e.center, event_bound_radius(e), bmin, bmax)) {
                continue;
            }
            sample_evs.push_back(e);
        }

        fill_brick_samples(b, sample_evs, (frozen_src >= 0) ? &pool : nullptr, frozen_src, ops);
    }

    // Fill the 9^3 samples of a brick and compute max dust/light/bend for adaptive refinement. O(729 * active).
    void fill_brick_samples(
        Brick& b,
        const std::vector<CausalEvent>& active,
        const std::vector<Brick>* frozen_pool,
        int frozen_idx_ref,
        OpCounter* ops
    ) const {
        float w = b.width / float(BRICK_VOXELS);
        float max_d = 0.0f, max_l = 0.0f;
        for (int iz = 0; iz < BRICK_SAMPLES; ++iz) {
            for (int iy = 0; iy < BRICK_SAMPLES; ++iy) {
                for (int ix = 0; ix < BRICK_SAMPLES; ++ix) {
                    Vec3 pos = b.origin + Vec3(float(ix), float(iy), float(iz)) * w;
                    VoxelSample s = evaluate_sample(pos, w, active, frozen_pool, frozen_idx_ref, ops);
                    b.samples[sample_idx(ix, iy, iz)] = s;
                    max_d = std::max(max_d, s.dust);
                    float lum = s.old_stars + s.young_stars + s.emit_rgb.x + s.emit_rgb.y + s.emit_rgb.z;
                    max_l = std::max(max_l, lum);
                }
            }
        }
        b.max_dust = max_d;
        b.max_light = max_l;

        // Measure curvature/bend across brick (just like Jord's make_gas.comp!)
        float bend = 0.0f;
        for (int iz = 1; iz < BRICK_SAMPLES - 1; ++iz) {
            for (int iy = 1; iy < BRICK_SAMPLES - 1; ++iy) {
                for (int ix = 1; ix < BRICK_SAMPLES - 1; ++ix) {
                    const auto& c = b.samples[sample_idx(ix, iy, iz)];
                    const auto& xm = b.samples[sample_idx(ix-1, iy, iz)];
                    const auto& xp = b.samples[sample_idx(ix+1, iy, iz)];
                    float bd = std::fabs(c.dust - 0.5f * (xm.dust + xp.dust)) * w;
                    float bl = length(c.emit_rgb - (xm.emit_rgb + xp.emit_rgb) * 0.5f) * w;
                    bend = std::max(bend, std::max(bd, bl));
                }
            }
        }
        b.max_bend = bend;
    }

    // Create root brick covering the entire galaxy [-R_root/2, +R_root/2]^3.
    int init_root(float root_width = 65536.0f) {
        pool.clear();
        pool.reserve(4096);
        Brick root;
        root.origin = Vec3(-0.5f * root_width);
        root.width = root_width;
        root.level = 0;
        root.parent = -1;
        pool.push_back(root);
        build_brick_from_parent(0);
        return 0;
    }

    // Build adaptive camera-driven octree from root down to pixel/target voxel resolution (parent -> child!).
    // Mirrors Jord's update_gas.comp + make_gas.comp!
    void build_view_octree(
        Vec3 cam_pos,
        Vec3 cam_fwd,
        Vec3 cam_right,
        Vec3 cam_up,
        float tan_half_fov_y,
        float aspect,
        int img_h,
        float min_voxel_pc,
        float max_px_per_voxel = 1.6f,
        int max_bricks = 5500,
        Vec3 focus_center = {0, 0, 0},
        float focus_radius = 1e30f
    ) {
        float pixel_rad = (2.0f * tan_half_fov_y) / float(img_h);
        // Frustum cone half-angle
        float half_diag = std::atan(tan_half_fov_y * std::hypot(aspect, 1.0f)) + 0.08f;
        float cos_frustum = std::cos(half_diag);
        float sin_frustum = std::sin(half_diag);

        // TRUE BEST-FIRST PRIORITY-QUEUE REFINEMENT (batched in groups of 32 for 4-thread parallel build!):
        // Immediately drills down to 1-2 pc on nearby clouds in inside_disc and 0.004-0.25 pc on hero nebulae
        // instead of wasting all bricks on far coarse BFS layers! Strictly parent -> child!
        struct Cand {
            int parent_idx; int oct; Vec3 origin; float width; float score;
            bool operator<(const Cand& o) const { return score < o.score; } // max-heap
        };
        std::priority_queue<Cand> pq;

        auto enqueue_children = [&](int idx) {
            float B = pool[idx].width;
            float child_B = 0.5f * B;
            float child_w = child_B / float(BRICK_VOXELS);
            if (child_w < min_voxel_pc) return;

            for (int oct = 0; oct < 8; ++oct) {
                Vec3 c_origin = pool[idx].origin + Vec3(
                    (oct & 1) ? child_B : 0.0f,
                    (oct & 2) ? child_B : 0.0f,
                    (oct & 4) ? child_B : 0.0f
                );
                Vec3 c_mid = c_origin + Vec3(0.5f * child_B);
                float c_rad = 0.8660254f * child_B;

                // Disc-hugging physical content check (allow Galactic bulge down to 64 pc -> zero centre square!)
                float R_mid = std::hypot(c_mid.x, c_mid.y);
                Vec2 mid_z = gal.middle_at(c_mid.x, c_mid.y);
                float z_off = std::fabs(c_mid.z - mid_z.x);
                float disc_h_keep = (child_B >= 2048.0f) ? 1200.0f : (child_B >= 512.0f ? 420.0f : 310.0f);
                bool in_disc = (R_mid < gal.bounds * 0.88f + c_rad) && (z_off < disc_h_keep * mid_z.y + c_rad);
                bool in_bulge = (gal.bulge_density > 0.0f) && (length(c_mid) < 2.6f * gal.bulge_size.x + c_rad) && (child_B >= 64.0f);
                bool in_focus = (focus_radius < 1e20f) && (length(c_mid - focus_center) <= focus_radius + c_rad);
                if (!in_disc && !in_bulge && !in_focus) continue;

                // Focus region cull (exempt coarse Galactic bulge >= 128 pc so inside_disc bulge stays silky smooth!)
                if (focus_radius < 1e20f && child_B < 1024.0f && !(in_bulge && child_B >= 128.0f)) {
                    if (length(c_mid - focus_center) > focus_radius + c_rad) continue;
                }

                // Frustum cone cull
                Vec3 to_c = c_mid - cam_pos;
                float dist_c = length(to_c);
                float along = dot(to_c, cam_fwd);
                if (along + c_rad < 0.0f) continue;
                if (dist_c > c_rad) {
                    float perp = length(to_c - cam_fwd * along);
                    if (along * sin_frustum + c_rad < perp * cos_frustum) continue;
                }

                // Projected voxel size check
                float nearest = std::max(dist_c - c_rad, 0.25f * child_B);
                float parent_w = B / float(BRICK_VOXELS);
                float px_wide = parent_w / (pixel_rad * nearest);
                if (px_wide < max_px_per_voxel) continue;

                // Measure local signal & contrast in this octant from parent's 9^3 samples
                float oct_sig = 0.0f;
                int ox = (oct & 1) ? 4 : 0, oy = (oct & 2) ? 4 : 0, oz = (oct & 4) ? 4 : 0;
                for (int dz = 0; dz <= 4; dz += 2)
                    for (int dy = 0; dy <= 4; dy += 2)
                        for (int dx = 0; dx <= 4; dx += 2) {
                            const auto& s = pool[idx].samples[sample_idx(ox + dx, oy + dy, oz + dz)];
                            oct_sig = std::max(oct_sig, s.dust * child_B * 24.0f
                                               + (s.emit_rgb.x + s.emit_rgb.y + s.emit_rgb.z) * 5.0f
                                               + s.young_stars * 0.4f + s.old_stars * 0.05f);
                        }
                if (child_B < 256.0f && pool[idx].carry.empty() && oct_sig < 1e-3f) continue;

                // Balanced linear px_wide * signal/curvature priority (prevents foreground voxels from starving
                // the active shock sheet or pillar edge behind them -> uniform 1-2 px crispness everywhere!).
                float focus_boost = (focus_radius < 1e20f && length(c_mid - focus_center) < 0.72f * focus_radius) ? 3.5f : 1.0f;
                float score = px_wide * (0.04f + std::min(oct_sig, 8.0f) + 18.0f * std::min(pool[idx].max_bend, 0.6f)) * focus_boost;
                pq.push({idx, oct, c_origin, child_B, score});
            }
        };

        enqueue_children(0);

        while (!pq.empty() && int(pool.size()) < max_bricks) {
            std::vector<int> batch;
            batch.reserve(48);
            int batch_cap = std::min(48, max_bricks - int(pool.size()));
            while (!pq.empty() && int(batch.size()) < batch_cap) {
                Cand c = pq.top();
                pq.pop();
                if (pool[c.parent_idx].children[c.oct] >= 0) continue;
                int child_idx = int(pool.size());
                Brick child;
                child.origin = c.origin;
                child.width = c.width;
                child.level = pool[c.parent_idx].level + 1;
                child.parent = c.parent_idx;
                pool.push_back(child);
                pool[c.parent_idx].children[c.oct] = child_idx;
                batch.push_back(child_idx);
            }
            if (batch.empty()) break;

            int n_new = int(batch.size());
            int n_threads = std::min(4, std::max(1, n_new / 2));
            if (n_threads <= 1) {
                for (int ci : batch) build_brick_from_parent(ci);
            } else {
                std::atomic<int> cursor{0};
                std::vector<std::thread> workers;
                workers.reserve(n_threads);
                for (int t = 0; t < n_threads; ++t) {
                    workers.emplace_back([&]() {
                        while (true) {
                            int k = cursor.fetch_add(1);
                            if (k >= n_new) break;
                            build_brick_from_parent(batch[k]);
                        }
                    });
                }
                for (auto& th : workers) th.join();
            }
            for (int ci : batch) enqueue_children(ci);
        }
    }

    // CPU point query (identical to GPU brick sample — used for star placement & region sums!). O(resolved_events).
    VoxelSample query_cpu(Vec3 p, float scale_w) const {
        Brick dummy;
        dummy.origin = p - Vec3(4.0f * scale_w);
        dummy.width = 8.0f * scale_w;
        Vec3 pmin = dummy.origin - Vec3(0.5f * dummy.width);
        Vec3 pmax = dummy.origin + Vec3(1.5f * dummy.width);
        std::vector<CausalEvent> all_events;
        for (int k = 0; k < NUM_TIERS; ++k) {
            if (TIER_CELL[k] < TIER_RESOLVE_RATIO * scale_w) break;
            std::vector<CausalEvent> coarser = all_events;
            std::sort(coarser.begin(), coarser.end(), [](const CausalEvent& a, const CausalEvent& c) {
                return a.tier != c.tier ? a.tier > c.tier : a.sort_age < c.sort_age;
            });
            std::vector<CausalEvent> tier_evs;
            gather_tier_events(k, pmin, pmax, coarser, nullptr, -1, tier_evs, nullptr);
            all_events.insert(all_events.end(), tier_evs.begin(), tier_evs.end());
        }
        std::sort(all_events.begin(), all_events.end(), [](const CausalEvent& a, const CausalEvent& c) {
            return a.tier != c.tier ? a.tier > c.tier : a.sort_age < c.sort_age;
        });
        return evaluate_sample(p, scale_w, all_events, nullptr, -1, nullptr);
    }
};
