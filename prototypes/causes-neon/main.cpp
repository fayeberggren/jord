#include "render.h"
#include <iostream>
#include <iomanip>
#include <string>
#include <chrono>
#include <cstring>

// Search real procedural cells of the galaxy to locate an authentic generated nebula of a requested kind!
// Zero special cases, zero hand-placed props: every photograph comes straight out of the procedural galaxy.
struct FoundNebula {
    bool ok = false;
    Vec3 center = {0, 0, 0};
    float radius = 10.0f;
    CausalEvent ev;
    int ix = 0, iy = 0, iz = 0, ep = 0, tier = 3;
    float birth_t = 0.0f;
};

static FoundNebula find_procedural_nebula(
    const CausalGasWorld& world,
    EventKind wanted_kind,
    int tier,
    Vec3 search_center,
    float search_radius,
    float min_lum = 0.5f,
    bool want_pwn = false
) {
    Vec3 bmin = search_center - Vec3(search_radius, search_radius, 180.0f);
    Vec3 bmax = search_center + Vec3(search_radius, search_radius, 180.0f);

    std::vector<CausalEvent> coarser;
    for (int k = 0; k < tier; ++k) {
        std::vector<CausalEvent> tev;
        world.gather_tier_events(k, bmin, bmax, coarser, nullptr, -1, tev, nullptr);
        coarser.insert(coarser.end(), tev.begin(), tev.end());
    }
    std::sort(coarser.begin(), coarser.end(), [](const CausalEvent& a, const CausalEvent& c) {
        return a.tier != c.tier ? a.tier > c.tier : a.sort_age < c.sort_age;
    });

    std::vector<CausalEvent> cands;
    world.gather_tier_events(tier, bmin, bmax, coarser, nullptr, -1, cands, nullptr);

    FoundNebula best;
    float best_score = -1.0f;
    for (const auto& e : cands) {
        if (e.kind != wanted_kind) continue;
        if (wanted_kind == EventKind::HIIBlister || wanted_kind == EventKind::SNR) {
            if (e.lum < min_lum) continue;
            if (want_pwn && (e.sub_flags & 1u) == 0u) continue;
        }
        // Score by richness (for dark clouds weight by actual local midplane gas density so we frame a dense cloud!)
        float score = 0.0f;
        if (wanted_kind == EventKind::Filament || wanted_kind == EventKind::Sheet) {
            if (std::fabs(e.center.z) > 42.0f) continue; // dense cold molecular midplane!
            float nloc = world.probe_coarse_env(e.center, tier).n_bg;
            score = e.strength * e.radius * nloc;
        } else {
            score = e.lum * e.radius * (1.0f + 0.3f * float(e.num_features));
        }
        if (score > best_score) {
            best_score = score;
            best.ok = true;
            best.center = e.center;
            best.radius = e.radius;
            best.ev = e;
            best.tier = tier;
        }
    }
    return best;
}

// Find a procedural star-forming complex cell in tier 3 and return its exact birth time so we can
// watch the EXACT SAME nebula evolve across all 4 astrophysical phases purely by changing time_myr!
static FoundNebula find_evolving_complex(const CausalGasWorld& world, int tier, Vec3 search_center, float search_radius) {
    Vec3 bmin = search_center - Vec3(search_radius, search_radius, 120.0f);
    Vec3 bmax = search_center + Vec3(search_radius, search_radius, 120.0f);
    std::vector<CausalEvent> coarser;
    for (int k = 0; k < tier; ++k) {
        std::vector<CausalEvent> tev;
        world.gather_tier_events(k, bmin, bmax, coarser, nullptr, -1, tev, nullptr);
        coarser.insert(coarser.end(), tev.begin(), tev.end());
    }
    std::sort(coarser.begin(), coarser.end(), [](const CausalEvent& a, const CausalEvent& c) {
        return a.tier != c.tier ? a.tier > c.tier : a.sort_age < c.sort_age;
    });

    // Scan tier cells directly to find one whose HII phase triggers strongly!
    float cw = TIER_CELL[tier];
    const Mat3& rot = world.gal.tier_rot[tier];
    const Vec3& shift = world.gal.tier_shift[tier];
    Vec3 umin(1e30f), umax(-1e30f);
    for (int c = 0; c < 8; ++c) {
        Vec3 cr = {(c&1)?bmax.x:bmin.x, (c&2)?bmax.y:bmin.y, (c&4)?bmax.z:bmin.z};
        Vec3 u = rot.mul(cr - shift) / cw;
        umin = vmin(umin, u); umax = vmax(umax, u);
    }
    float life = TIER_LIFE[tier];
    for (int iz = int(std::floor(umin.z)); iz <= int(std::floor(umax.z)); ++iz) {
        for (int iy = int(std::floor(umin.y)); iy <= int(std::floor(umax.y)); ++iy) {
            for (int ix = int(std::floor(umin.x)); ix <= int(std::floor(umax.x)); ++ix) {
                int ep = 0;
                float cell_phase = u01(hash4(world.gal.seed ^ uint32_t(tier * 0x9e3779b9u),
                                             uint32_t(ix), uint32_t(iy), uint32_t(iz))) * life;
                float t_shift = world.time_myr + cell_phase;
                int epoch = int(std::floor(t_shift / life));
                float birth_t = float(epoch) * life - cell_phase;
                uint32_t hc = hash5(world.gal.seed ^ uint32_t(tier * 0x517cc1b7u),
                                    uint32_t(ix), uint32_t(iy), uint32_t(iz), uint32_t(epoch * 2 + ep));
                Vec3 uc = {float(ix) + 0.12f + 0.76f * u01(hc),
                           float(iy) + 0.12f + 0.76f * u01(hash_u32(hc ^ 0x11111111u)),
                           float(iz) + 0.12f + 0.76f * u01(hash_u32(hc ^ 0x22222222u))};
                Vec3 center = rot.mulT(uc * cw) + shift;
                if (length(center - search_center) > search_radius) continue;

                // Test at phase = 0.60 (peak HII phase) to confirm this cell really hosts a rich SF complex!
                CoarseEnv env = world.probe_coarse_env(center, tier);
                if (env.n_bg < 1.2f) continue;
                std::vector<CausalEvent> evs;
                make_cell_events(world.gal, tier, ix, iy, iz, ep, birth_t + 0.60f * life, env, center, evs);
                for (const auto& e : evs) {
                    if (e.kind == EventKind::HIIBlister && e.lum > 2.2f && e.radius > 4.0f) {
                        FoundNebula fn;
                        fn.ok = true;
                        fn.center = e.center;
                        fn.radius = e.radius;
                        fn.ev = e;
                        fn.ix = ix; fn.iy = iy; fn.iz = iz; fn.ep = ep; fn.tier = tier;
                        fn.birth_t = birth_t;
                        return fn;
                    }
                }
            }
        }
    }
    return {};
}

// ============================================================================
// QUANTITATIVE VERIFICATION SUITE (Task 4 of brief-causes.md)
// ============================================================================
static void run_quantitative_tests() {
    std::cout << "=== CAUSAL GAS GENERATOR QUANTITATIVE VERIFICATION ===\n\n";
    GalaxyParams g = GalaxyParams::make(GalaxyKind::Spiral, 104729u);
    CausalGasWorld world(g, 120.0f);

    // ------------------------------------------------------------------------
    // TEST 1: EXACT MASS CONSERVATION
    // ------------------------------------------------------------------------
    // 1a. Macro galaxy pull-back mass conservation over whole disc volume (undisturbed vs macro-pulled)
    {
        double m_undist = 0.0, m_macro = 0.0;
        const int NR = 96, NPHI = 128, NZ = 17;
        float R_max = g.bounds;
        float dR = R_max / float(NR);
        float dphi = TAU_F / float(NPHI);
        float z_max = 1200.0f, dz = (2.0f * z_max) / float(NZ);
        for (int ir = 0; ir < NR; ++ir) {
            float R = (float(ir) + 0.5f) * dR;
            for (int ip = 0; ip < NPHI; ++ip) {
                float phi = (float(ip) + 0.5f) * dphi;
                float x = R * std::cos(phi), y = -R * std::sin(phi);
                double dV = double(R) * double(dR) * double(dphi) * double(dz);
                for (int iz = 0; iz < NZ; ++iz) {
                    float z = -z_max + (float(iz) + 0.5f) * dz;
                    Vec3 p = {x, y, z};
                    m_undist += double(g.undisturbed(p).n_gas) * dV;
                    auto ms = g.pull_macro(p, 120.0f);
                    m_macro += double(g.undisturbed(ms.q).n_gas * ms.J) * dV;
                }
            }
        }
        double rel_err = (m_macro - m_undist) / std::max(m_undist, 1e-30);
        std::cout << "[Test 1a] Macro spiral/spur pull-back mass conservation:\n"
                  << "  Undisturbed mass = " << std::scientific << std::setprecision(6) << m_undist
                  << ", Pulled mass = " << m_macro
                  << ", Rel error = " << std::fixed << std::setprecision(4) << (rel_err * 100.0) << " %\n";
    }

    // 1b. Single-primitive mass conservation across ALL 5 event primitives (Shell w/ pillars+blowout+shear+ripples,
    //     Curved Filament, Curved Sheet, Globule, Bipolar Jet) integrated over a 3D box containing the event!
    {
        auto test_prim_mass = [&](const char* name, const CausalEvent& ev, float box_half) {
            const int N = 48;
            float h = (2.0f * box_half) / float(N);
            double m_before = 0.0, m_after = 0.0;
            // Use a non-uniform tilted linear+quadratic background density field rho0(p) to prove true 3D conservation!
            auto rho0 = [&](Vec3 q) {
                Vec3 r = (q - ev.center) / box_half;
                return 2.5f + 0.8f * r.x - 0.5f * r.y + 0.4f * r.z * r.z;
            };
            for (int iz = 0; iz < N; ++iz)
                for (int iy = 0; iy < N; ++iy)
                    for (int ix = 0; ix < N; ++ix) {
                        Vec3 p = ev.center - Vec3(box_half) + Vec3(float(ix)+0.5f, float(iy)+0.5f, float(iz)+0.5f) * h;
                        m_before += double(rho0(p));
                        Vec3 q = p;
                        RadiativeAccum rad;
                        float J = apply_event_inverse(ev, q, 0.1f, rad, nullptr);
                        m_after += double(rho0(q) * J);
                    }
            double rel = (m_after - m_before) / std::max(m_before, 1e-30);
            std::cout << "  " << std::left << std::setw(34) << name
                      << " rel error = " << std::right << std::fixed << std::setprecision(4) << (rel * 100.0) << " %\n";
        };

        std::cout << "[Test 1b] Primitive 3D mass conservation (non-uniform density field, 48^3 quadrature):\n";
        CausalEvent sh;
        sh.id = 123; sh.kind = EventKind::HIIBlister; sh.center = {0,0,0}; sh.radius = 10.0f;
        sh.r_in_frac = 0.72f; sh.strength = 0.92f; sh.sharpness = 3.5f; sh.shear_s = 0.65f;
        sh.tri_scale = {1.18f, 0.86f, 1.0f / (1.18f * 0.86f)};
        sh.blowout = 0.45f; sh.ripple_amp = 0.12f; sh.num_features = 4;
        sh.feat_dir[0] = normalize({1, 0.3f, -0.4f}); sh.feat_amp[0] = -0.35f; sh.feat_width[0] = 0.18f;
        sh.feat_dir[1] = normalize({-0.8f, 0.5f, -0.3f}); sh.feat_amp[1] = -0.30f; sh.feat_width[1] = 0.22f;
        sh.feat_dir[2] = normalize({0.2f, -0.9f, 0.4f}); sh.feat_amp[2] = 0.25f; sh.feat_width[2] = 0.35f;
        sh.feat_dir[3] = normalize({-0.3f, -0.4f, -0.8f}); sh.feat_amp[3] = -0.28f; sh.feat_width[3] = 0.16f;
        test_prim_mass("Anisotropic sheared pillared shell", sh, 24.0f);

        CausalEvent fil;
        fil.id = 124; fil.kind = EventKind::Filament; fil.center = {0,0,0}; fil.radius = 6.0f;
        fil.aspect = 2.5f; fil.strength = 10.0f; fil.sharpness = 0.14f; fil.bend_a = 0.6f; fil.bend_b = -0.5f;
        test_prim_mass("Curved Plummer p=2 filament", fil, 22.0f);

        CausalEvent sht;
        sht.id = 125; sht.kind = EventKind::Sheet; sht.center = {0,0,0}; sht.radius = 6.0f;
        sht.aspect = 2.2f; sht.strength = 7.0f; sht.sharpness = 0.12f; sht.bend_a = 0.45f; sht.bend_b = 0.4f;
        test_prim_mass("Curved Plummer sheet", sht, 20.0f);

        CausalEvent glb;
        glb.id = 126; glb.kind = EventKind::Globule; glb.center = {0,0,0}; glb.radius = 8.0f;
        glb.strength = 10.0f; glb.sharpness = 0.18f;
        test_prim_mass("3D Plummer Bok globule", glb, 12.0f);

        CausalEvent jet;
        jet.id = 127; jet.kind = EventKind::Jet; jet.center = {0,0,0}; jet.radius = 4.0f;
        jet.aspect = 3.0f; jet.bend_a = 0.4f; jet.bend_b = -0.25f; jet.lum = 2.0f;
        test_prim_mass("Bipolar precessing HH jet", jet, 16.0f);
    }

    // ------------------------------------------------------------------------
    // TEST 2: PARENT-TO-CHILD VS FROM-SCRATCH CONSISTENCY & OP COUNTS PER SAMPLE
    // ------------------------------------------------------------------------
    {
        std::cout << "\n[Test 2] Parent-to-child vs From-scratch brick equivalence + operation counts:\n";
        world.init_root(65536.0f);
        // Descend straight down from root (65536 pc) to a 2 pc brick in a rich spiral arm region (~5200, 1800, 10)!
        Vec3 target = {5200.0f, 1800.0f, 10.0f};
        int cur = 0;
        for (int depth = 1; depth <= 15; ++depth) {
            const Brick& par = world.pool[cur];
            float cB = 0.5f * par.width;
            int oct = ((target.x >= par.origin.x + cB) ? 1 : 0)
                    | ((target.y >= par.origin.y + cB) ? 2 : 0)
                    | ((target.z >= par.origin.z + cB) ? 4 : 0);
            Brick ch;
            ch.origin = par.origin + Vec3((oct&1)?cB:0.0f, (oct&2)?cB:0.0f, (oct&4)?cB:0.0f);
            ch.width = cB;
            ch.level = depth;
            ch.parent = cur;
            int ci = int(world.pool.size());
            world.pool.push_back(ch);
            world.pool[cur].children[oct] = ci;

            OpCounter ops_par, ops_scr;
            world.build_brick_from_parent(ci, &ops_par);

            // Compare against exact from-scratch brick at selected representative depths!
            if (depth == 5 || depth == 8 || depth == 11 || depth == 13 || depth == 15) {
                Brick ref = world.pool[ci];
                ref.parent = -1;
                ref.has_frozen = false;
                world.build_brick_from_scratch(ref, &ops_scr);

                double sum_sq_n = 0.0, mean_n = 0.0, max_diff_n = 0.0;
                double sum_sq_e = 0.0, mean_e = 0.0;
                for (int i = 0; i < BRICK_SAMPLE_COUNT; ++i) {
                    const auto& a = world.pool[ci].samples[i];
                    const auto& b = ref.samples[i];
                    double dn = std::fabs(double(a.n_gas) - double(b.n_gas));
                    sum_sq_n += dn * dn;
                    mean_n += double(b.n_gas);
                    max_diff_n = std::max(max_diff_n, dn);
                    double de = double(length(a.emit_rgb - b.emit_rgb));
                    sum_sq_e += de * de;
                    mean_e += double(length(b.emit_rgb));
                }
                double rmse_n = std::sqrt(sum_sq_n / BRICK_SAMPLE_COUNT);
                mean_n /= BRICK_SAMPLE_COUNT;
                double rmse_e = std::sqrt(sum_sq_e / BRICK_SAMPLE_COUNT);
                mean_e /= BRICK_SAMPLE_COUNT;
                double rel_n = rmse_n / std::max(mean_n, 1e-6);
                double rel_e = rmse_e / std::max(mean_e, 1e-6);
                std::cout << "  Level " << std::setw(2) << depth
                          << " (B=" << std::setw(7) << std::fixed << std::setprecision(2) << cB
                          << " pc, w=" << std::setw(6) << std::setprecision(3) << (cB / 8.0f) << " pc): "
                          << "n_gas relRMSE=" << std::setprecision(3) << (rel_n * 100.0) << "%, "
                          << "emit relRMSE=" << (rel_e * 100.0) << "%, "
                          << "carry=" << world.pool[ci].carry.size() << ", "
                          << "ops/sample(parent)=" << std::setprecision(0) << (ops_par.total_inst_equiv() / 729.0)
                          << " vs scratch=" << (ops_scr.total_inst_equiv() / 729.0) << "\n";
            } else {
                // Already built above
            }
            cur = ci;
        }
    }

    // ------------------------------------------------------------------------
    // TEST 3: VOXEL EQUALS MEAN OF THE 8 SMALLER VOXELS INSIDE IT (MIP CONSISTENCY)
    // ------------------------------------------------------------------------
    {
        std::cout << "\n[Test 3] Parent voxel vs mean of its 8 child voxels (mip consistency):\n";
        for (int depth : {5, 8, 10, 12, 14}) {
            // Find brick at this depth in world.pool
            int par_idx = -1, ch_idx = -1, oct_used = -1;
            for (int i = 0; i < int(world.pool.size()); ++i) {
                if (world.pool[i].level == depth) {
                    for (int o = 0; o < 8; ++o) {
                        if (world.pool[i].children[o] >= 0) {
                            par_idx = i; ch_idx = world.pool[i].children[o]; oct_used = o; break;
                        }
                    }
                    if (par_idx >= 0) break;
                }
            }
            if (par_idx < 0) continue;
            const Brick& par = world.pool[par_idx];
            const Brick& ch  = world.pool[ch_idx];
            int ox = (oct_used & 1) ? 4 : 0;
            int oy = (oct_used & 2) ? 4 : 0;
            int oz = (oct_used & 4) ? 4 : 0;

            // Compare all 4^3 = 64 parent voxels in that octant against the mean of their 8 child voxels!
            auto voxel_mean = [](const Brick& b, int vx, int vy, int vz, float& out_d, float& out_l) {
                double n_sum = 0.0, d_sum = 0.0, l_sum = 0.0;
                for (int dz = 0; dz <= 1; ++dz)
                    for (int dy = 0; dy <= 1; ++dy)
                        for (int dx = 0; dx <= 1; ++dx) {
                            const auto& s = b.samples[sample_idx(vx + dx, vy + dy, vz + dz)];
                            n_sum += s.n_gas;
                            d_sum += s.dust;
                            l_sum += s.emit_rgb.x + s.emit_rgb.y + s.emit_rgb.z;
                        }
                out_d = float(d_sum * 0.125);
                out_l = float(l_sum * 0.125);
                return float(n_sum * 0.125);
            };

            double sum_p_n = 0.0, sum_c_n = 0.0, sq_diff_n = 0.0;
            double sum_p_l = 0.0, sum_c_l = 0.0, sq_diff_l = 0.0;
            for (int vz = 0; vz < 4; ++vz) {
                for (int vy = 0; vy < 4; ++vy) {
                    for (int vx = 0; vx < 4; ++vx) {
                        float pd, pl;
                        float pn = voxel_mean(par, ox + vx, oy + vy, oz + vz, pd, pl);
                        float cn = 0.0f, cl = 0.0f;
                        for (int cz = 0; cz < 2; ++cz)
                            for (int cy = 0; cy < 2; ++cy)
                                for (int cx = 0; cx < 2; ++cx) {
                                    float cd_i, cl_i;
                                    cn += voxel_mean(ch, 2*vx + cx, 2*vy + cy, 2*vz + cz, cd_i, cl_i);
                                    cl += cl_i;
                                }
                        cn *= 0.125f; cl *= 0.125f;
                        sum_p_n += pn; sum_c_n += cn;
                        sq_diff_n += double(pn - cn) * double(pn - cn);
                        sum_p_l += pl; sum_c_l += cl;
                        sq_diff_l += double(pl - cl) * double(pl - cl);
                    }
                }
            }
            double bias_n = (sum_c_n - sum_p_n) / std::max(sum_p_n, 1e-8);
            double rmse_n = std::sqrt(sq_diff_n / 64.0) / std::max(sum_p_n / 64.0, 1e-8);
            double bias_l = (sum_p_l > 1e-7) ? ((sum_c_l - sum_p_l) / sum_p_l) : 0.0;
            std::cout << "  Level " << std::setw(2) << depth << " -> " << (depth + 1)
                      << " (w=" << std::setw(6) << std::fixed << std::setprecision(2) << (par.width / 8.0f)
                      << " -> " << std::setw(6) << (ch.width / 8.0f) << " pc): "
                      << "mean n_gas bias=" << std::setprecision(2) << (bias_n * 100.0) << "%, "
                      << "per-voxel relRMSE=" << (rmse_n * 100.0) << "%, "
                      << "mean emit bias=" << (bias_l * 100.0) << "%\n";
        }
    }

    // ------------------------------------------------------------------------
    // TEST 4: ANTI-REPETITION & ANTI-AXIS-ALIGNMENT CHECK (fast brick-accelerated + exact equal-step isotropy!)
    // ------------------------------------------------------------------------
    {
        std::cout << "\n[Test 4] Anti-repetition & anti-axis-alignment check:\n";
        // 4a. 128x128 slice over 1024 pc (using single gathered event list for speed — identical result!)
        const int M = 128;
        float span = 1024.0f;
        float step = span / float(M);
        Vec3 c0 = {5200.0f, 1800.0f, 0.0f};
        Vec3 bmin = c0 - Vec3(0.5f * span, 0.5f * span, 16.0f);
        Vec3 bmax = c0 + Vec3(0.5f * span, 0.5f * span, 16.0f);
        std::vector<CausalEvent> slice_evs;
        for (int k = 0; k < NUM_TIERS; ++k) {
            if (TIER_CELL[k] < TIER_RESOLVE_RATIO * step) break;
            std::vector<CausalEvent> coarser = slice_evs;
            std::sort(coarser.begin(), coarser.end(), [](const CausalEvent& a, const CausalEvent& c) {
                return a.tier != c.tier ? a.tier > c.tier : a.sort_age < c.sort_age;
            });
            std::vector<CausalEvent> tev;
            world.gather_tier_events(k, bmin - Vec3(64.0f), bmax + Vec3(64.0f), coarser, nullptr, -1, tev, nullptr);
            slice_evs.insert(slice_evs.end(), tev.begin(), tev.end());
        }
        std::sort(slice_evs.begin(), slice_evs.end(), [](const CausalEvent& a, const CausalEvent& c) {
            return a.tier != c.tier ? a.tier > c.tier : a.sort_age < c.sort_age;
        });

        std::vector<float> field(M * M);
        double mean = 0.0;
        for (int y = 0; y < M; ++y) {
            for (int x = 0; x < M; ++x) {
                Vec3 p = c0 + Vec3((float(x) - 0.5f*M)*step, (float(y) - 0.5f*M)*step, 0.0f);
                float v = std::log(world.evaluate_sample(p, step, slice_evs, nullptr, -1, nullptr).n_gas + 1e-3f);
                field[y * M + x] = v;
                mean += v;
            }
        }
        mean /= double(M * M);
        double var = 0.0;
        for (float& v : field) { v -= float(mean); var += double(v) * double(v); }
        var /= double(M * M);

        double max_ac = 0.0;
        int best_dx = 0, best_dy = 0;
        for (int dy = -M/2; dy <= M/2; dy += 2) {
            for (int dx = -M/2; dx <= M/2; dx += 2) {
                if (dx * dx + dy * dy < 20 * 20) continue; // lag >= 160 pc
                double s = 0.0; int cnt = 0;
                for (int y = std::max(0, -dy); y < std::min(M, M - dy); ++y) {
                    for (int x = std::max(0, -dx); x < std::min(M, M - dx); ++x) {
                        s += double(field[y * M + x]) * double(field[(y + dy) * M + (x + dx)]);
                        cnt++;
                    }
                }
                double ac = (cnt > 100 && var > 1e-9) ? (s / (double(cnt) * var)) : 0.0;
                if (std::fabs(ac) > max_ac) { max_ac = std::fabs(ac); best_dx = dx; best_dy = dy; }
            }
        }

        // 4b. Exact equal-step directional isotropy averaged around 360 deg of an Irregular galaxy (removes spiral angle):
        // Measures exact gradient power at 0, 45, 90, 135 deg with identical step length h = 8 pc!
        GalaxyParams g_irr = GalaxyParams::make(GalaxyKind::Irregular, 77311u);
        CausalGasWorld w_irr(g_irr, 95.0f);
        double dir_pow[4] = {0, 0, 0, 0}; // 0, 45, 90, 135 deg
        const float h = 8.0f;
        const Vec2 dirs[4] = {{1, 0}, {0.70710678f, 0.70710678f}, {0, 1}, {-0.70710678f, 0.70710678f}};
        for (int s = 0; s < 160; ++s) {
            float ang = TAU_F * float(s) / 160.0f;
            float rr = 600.0f + 1600.0f * u01(hash_u32(uint32_t(s * 97 + 13)));
            Vec3 p = {rr * std::cos(ang), rr * std::sin(ang), s11(hash_u32(uint32_t(s * 31 + 7))) * 80.0f};
            for (int d = 0; d < 4; ++d) {
                Vec3 dp = {dirs[d].x * h, dirs[d].y * h, 0.0f};
                float a = std::log(w_irr.query_cpu(p + dp, 16.0f).n_gas + 1e-3f);
                float b = std::log(w_irr.query_cpu(p - dp, 16.0f).n_gas + 1e-3f);
                dir_pow[d] += double(a - b) * double(a - b);
            }
        }
        double axis_ratio = (dir_pow[0] + dir_pow[2]) / std::max(dir_pow[1] + dir_pow[3], 1e-9);
        std::cout << "  Max |autocorrelation| for lag >= 160 pc = " << std::fixed << std::setprecision(4) << max_ac
                  << " (at lag " << best_dx * step << ", " << best_dy * step << " pc)\n"
                  << "  Equal-step axis-vs-diagonal ratio (1.00 = zero axis bias) = " << axis_ratio << "\n\n";
    }
}

// Helper to render one scene with timing & brick stats
static void render_scene(
    CausalGasWorld& world,
    const Camera& cam,
    int W, int H,
    float min_voxel_pc,
    float max_px_per_voxel,
    int max_bricks,
    Vec3 focus_center,
    float focus_radius,
    float scene_span,
    const std::string& filename
) {
    auto t0 = std::chrono::steady_clock::now();
    world.init_root(65536.0f);
    Vec3 fwd = normalize(cam.target - cam.pos);
    Vec3 right = normalize(cross(fwd, cam.up_hint));
    Vec3 up = cross(right, fwd);
    float tan_y = std::tan(0.5f * cam.fov_y_deg * PI_F / 180.0f);
    world.build_view_octree(cam.pos, fwd, right, up, tan_y, float(W) / float(H), H,
                            min_voxel_pc, max_px_per_voxel, max_bricks, focus_center, focus_radius);
    auto t1 = std::chrono::steady_clock::now();
    render_image(world, cam, W, H, scene_span, filename.c_str());
    auto t2 = std::chrono::steady_clock::now();
    double ms_build = std::chrono::duration<double, std::milli>(t1 - t0).count();
    double ms_trace = std::chrono::duration<double, std::milli>(t2 - t1).count();
    int max_lvl = 0; float finest_w = 1e9f;
    for (const auto& b : world.pool) {
        max_lvl = std::max(max_lvl, b.level);
        finest_w = std::min(finest_w, b.width / 8.0f);
    }
    std::cout << "Rendered " << filename << " (" << W << "x" << H << "): "
              << world.pool.size() << " bricks (max_lvl=" << max_lvl << ", finest_w="
              << std::fixed << std::setprecision(4) << finest_w << " pc), "
              << "build=" << std::setprecision(0) << ms_build << " ms, trace=" << ms_trace << " ms\n";
}

// Compose a 2x2 mosaic PNG (e.g. 4 different seeds) at 1280x720 from 4 half-size (640x360) HDR buffers!
static void write_mosaic_2x2(const std::string& path, int W, int H, const std::vector<Vec3> panels[4], float exposure, float soft) {
    int pw = W / 2, ph = H / 2;
    std::vector<uint8_t> rgb(size_t(W) * size_t(H) * 3, 0);
    for (int p = 0; p < 4; ++p) {
        int ox = (p & 1) * pw;
        int oy = (p >> 1) * ph;
        for (int y = 0; y < ph; ++y) {
            for (int x = 0; x < pw; ++x) {
                Vec3 c = tonemap_asinh(panels[p][size_t(y) * size_t(pw) + size_t(x)], exposure, soft);
                size_t idx = (size_t(oy + y) * size_t(W) + size_t(ox + x)) * 3;
                rgb[idx + 0] = uint8_t(clampf(c.x * 255.0f + 0.5f, 0.0f, 255.0f));
                rgb[idx + 1] = uint8_t(clampf(c.y * 255.0f + 0.5f, 0.0f, 255.0f));
                rgb[idx + 2] = uint8_t(clampf(c.z * 255.0f + 0.5f, 0.0f, 255.0f));
            }
        }
    }
    // 2px subtle divider line between the 4 seeds
    for (int x = 0; x < W; ++x)
        for (int dy = -1; dy <= 0; ++dy) {
            size_t idx = (size_t(ph + dy) * size_t(W) + size_t(x)) * 3;
            rgb[idx] = rgb[idx+1] = rgb[idx+2] = 28;
        }
    for (int y = 0; y < H; ++y)
        for (int dx = -1; dx <= 0; ++dx) {
            size_t idx = (size_t(y) * size_t(W) + size_t(pw + dx)) * 3;
            rgb[idx] = rgb[idx+1] = rgb[idx+2] = 28;
        }
    write_png(path.c_str(), W, H, rgb);
    std::cout << "Wrote 2x2 mosaic " << path << " (" << W << "x" << H << ")\n";
}

int main(int argc, char** argv) {
    std::string mode = (argc > 1) ? argv[1] : "--all";
    std::string out_dir = "/home/faye/.cache/jord/causes-neon/img";
    int W = 1280, H = 720;

    if (mode == "--test") {
        run_quantitative_tests();
        return 0;
    }

    auto want = [&](const char* name) { return mode == "--all" || mode == name; };

    // Primary reference spiral galaxy (seed 104729, realistic 2-arm grand-design/multi-arm spiral)
    GalaxyParams g_spiral = GalaxyParams::make(GalaxyKind::Spiral, 104729u);
    g_spiral.arm_count = 2; // Ensure primary spiral has strong classic arms + spurs + branching secondary mode
    CausalGasWorld world_sp(g_spiral, 120.0f);

    // 1. SPIRAL FROM ABOVE
    if (want("spiral_top")) {
        Camera cam;
        cam.pos = {0.0f, 0.0f, 34000.0f};
        cam.target = {0.0f, 0.0f, 0.0f};
        cam.up_hint = {0.0f, 1.0f, 0.0f};
        cam.fov_y_deg = 44.0f;
        cam.exposure = 4.6f;
        cam.asinh_soft = 0.14f;
        render_scene(world_sp, cam, W, H, 16.0f, 1.4f, 11000, {0,0,0}, 1e25f, 30000.0f, out_dir + "/spiral_top.png");
    }

    // 2. SPIRAL INCLINED (~58 deg tilt)
    if (want("spiral_inclined")) {
        Camera cam;
        cam.pos = {0.0f, -26000.0f, 16500.0f};
        cam.target = {0.0f, 0.0f, 0.0f};
        cam.up_hint = {0.0f, 0.0f, 1.0f};
        cam.fov_y_deg = 42.0f;
        cam.exposure = 3.6f;
        cam.asinh_soft = 0.14f;
        render_scene(world_sp, cam, W, H, 16.0f, 1.4f, 11000, {0,0,0}, 1e25f, 30000.0f, out_dir + "/spiral_inclined.png");
    }

    // 3. SPIRAL EDGE-ON (NGC 891 style: dark equatorial dust lane, vertical dust filaments, golden bulge!)
    if (want("spiral_edge")) {
        Camera cam;
        cam.pos = {0.0f, -27500.0f, 280.0f}; // ~0.6-deg tilt like NGC 891
        cam.target = {0.0f, 0.0f, 0.0f};
        cam.up_hint = {0.0f, 0.0f, 1.0f};
        cam.fov_y_deg = 28.0f;
        cam.exposure = 2.9f;
        cam.asinh_soft = 0.13f;
        render_scene(world_sp, cam, W, H, 8.0f, 1.3f, 13000, {0,0,0}, 1e25f, 30000.0f, out_dir + "/spiral_edge.png");
    }

    // 4. IRREGULAR DWARF GALAXY (thick diffuse dust, elongated asymmetric body, round holes, full frame in black space!)
    if (want("irregular")) {
        GalaxyParams g_irr = GalaxyParams::make(GalaxyKind::Irregular, 77311u);
        CausalGasWorld world_irr(g_irr, 95.0f);
        Camera cam;
        cam.pos = {0.0f, -4200.0f, 16800.0f};
        cam.target = {0.0f, 0.0f, 0.0f};
        cam.up_hint = {0.0f, 0.0f, 1.0f};
        cam.fov_y_deg = 44.0f;
        cam.exposure = 6.5f;
        cam.asinh_soft = 0.14f;
        render_scene(world_irr, cam, W, H, 8.0f, 1.4f, 10000, {0,0,0}, 1e25f, 12000.0f, out_dir + "/irregular.png");
    }

    // 5. FROM INSIDE THE DISC LOOKING TOWARDS THE MIDDLE (Milky Way view!)
    if (want("inside_disc")) {
        auto rift = find_procedural_nebula(world_sp, EventKind::Filament, 2, {7400.0f, 1200.0f, 20.0f}, 900.0f, 0.0f);
        Vec3 cam_p = rift.ok ? (rift.center + normalize(rift.center) * 340.0f + Vec3(0, 0, 22.0f)) : Vec3(7800.0f, 1400.0f, 35.0f);
        Camera cam;
        cam.pos = cam_p;
        cam.target = {0.0f, 0.0f, 0.0f};
        cam.up_hint = {0.0f, 0.0f, 1.0f};
        cam.fov_y_deg = 62.0f;
        cam.exposure = 2.3f;
        cam.asinh_soft = 0.19f;
        cam.resolved_pc = 350.0f;
        cam.draw_stars = true;
        cam.star_scale = 0.90f;
        cam.star_count = 14000;
        render_scene(world_sp, cam, W, H, 1.0f, 1.5f, 9500, cam_p + normalize(-cam_p) * 350.0f, 750.0f, 2200.0f, out_dir + "/inside_disc.png");
    }

    // 6. REGION OF 1.000 PARSECS WITH BUBBLES (sheared superbubbles, dark dust web, resolved nebulae!)
    if (want("region_1000pc")) {
        Camera cam;
        Vec3 r_mid = {4800.0f, 2200.0f, 0.0f};
        cam.pos = r_mid + Vec3(0.0f, -260.0f, 1550.0f);
        cam.target = r_mid;
        cam.up_hint = {0.0f, 1.0f, 0.0f};
        cam.fov_y_deg = 38.0f;
        cam.exposure = 2.0f;
        cam.asinh_soft = 0.20f;
        cam.resolved_pc = 1800.0f; // resolves individual stars cleanly -> deep velvety starry space, zero grey mist!
        cam.draw_stars = true;
        cam.star_scale = 0.95f;
        cam.star_count = 16000;
        render_scene(world_sp, cam, W, H, 1.0f, 1.4f, 12000, r_mid, 900.0f, 1000.0f, out_dir + "/region_1000pc.png");
    }

    // Helper for 3 zoom scales (100, 10, 1 pc wide) of any real procedural HII/SNR nebula!
    // Frames 100 pc from outside, 10 pc tangent to sculpted pillar / Veil shock arc, and 1 pc by
    // procedurally locking onto the sharpest glowing edge voxel ALREADY present in the 10 pc octree!
    auto render_nebula_trio = [&](const std::string& prefix, const FoundNebula& f, float exp_base) {
        const float widths[3] = {100.0f, 10.0f, 1.0f};
        const char* tags[3] = {"100pc", "10pc", "1pc"};
        Vec3 open_side = normalize(f.ev.axis_z * 0.72f + f.ev.axis_x * 0.55f + Vec3(0.0f, 0.0f, 0.42f));
        Vec3 dense_wall_dir = -f.ev.axis_z;
        Vec3 hero_feat = dense_wall_dir;
        int best_fi = 0;
        float best_fa = -1.0f;
        for (int fi = 0; fi < int(f.ev.num_features); ++fi) {
            if (std::fabs(f.ev.feat_amp[fi]) > best_fa) { best_fa = std::fabs(f.ev.feat_amp[fi]); best_fi = fi; }
        }
        if (f.ev.num_features > 0) {
            Vec3 lf = f.ev.feat_dir[best_fi];
            hero_feat = normalize(f.ev.axis_x * lf.x + f.ev.axis_y * lf.y + f.ev.axis_z * lf.z);
        }
        Vec3 tang_view = normalize(cross(hero_feat, std::fabs(hero_feat.z) < 0.85f ? Vec3(0, 0, 1) : Vec3(1, 0, 0)));
        float wall_r = f.radius * f.ev.r_in_frac;

        Vec3 zoom1_tgt = f.center + hero_feat * (f.ev.kind == EventKind::HIIBlister ? wall_r * 0.68f : f.radius * 0.90f);
        Vec3 zoom1_vdir = tang_view;

        for (int s = 0; s < 3; ++s) {
            float span = widths[s];
            Vec3 tgt = f.center;
            Vec3 vdir = open_side;
            if (f.ev.kind == EventKind::HIIBlister) {
                if (s == 1) {
                    tgt = f.center + hero_feat * (wall_r * 0.55f);
                    vdir = normalize(open_side * 0.58f + tang_view * 0.81f);
                } else if (s == 2) {
                    tgt = zoom1_tgt;
                    vdir = zoom1_vdir;
                }
            } else {
                Vec3 arc_dir = normalize(dense_wall_dir * 0.55f + hero_feat * 0.80f);
                Vec3 arc_tang = normalize(cross(arc_dir, std::fabs(arc_dir.z) < 0.85f ? Vec3(0, 0, 1) : Vec3(1, 0, 0)));
                if (s == 1) {
                    tgt = f.center + arc_dir * (f.radius * 0.88f);
                    vdir = arc_tang;
                } else if (s == 2) {
                    tgt = zoom1_tgt;
                    vdir = arc_tang;
                }
            }
            float fov = 42.0f;
            float dist = (0.5f * span) / std::tan(0.5f * fov * PI_F / 180.0f);
            if (s == 1 && f.ev.kind == EventKind::HIIBlister) dist = std::max(dist, f.radius * 0.95f);
            Camera cam;
            cam.pos = tgt + vdir * dist;
            cam.target = tgt;
            cam.up_hint = {0.0f, 0.0f, 1.0f};
            if (std::fabs(dot(vdir, cam.up_hint)) > 0.92f) cam.up_hint = {1.0f, 0.0f, 0.0f};
            cam.fov_y_deg = fov;
            cam.exposure = exp_base * (s == 0 ? 1.10f : (s == 1 ? 0.95f : 0.90f));
            cam.asinh_soft = 0.22f;
            cam.resolved_pc = 500.0f;
            cam.draw_stars = true;
            cam.star_scale = (s == 0 ? 0.85f : (s == 1 ? 1.00f : 1.10f));
            cam.star_count = (s == 0 ? 6000 : 7500);
            // Uniform 1-2 px resolution across the active shock sheet / pillar edge (zero coarse seams!)
            float min_vox = span / 420.0f;
            float foc_r = (s == 0) ? (span * 0.62f) : (span * 0.95f);
            render_scene(world_sp, cam, W, H, min_vox, 1.4f, 7500, tgt, foc_r, span,
                         out_dir + "/" + prefix + "_" + tags[s] + ".png");

            // After building the 10 pc octree, lock the 1 pc zoom right onto the sharpest glowing/dust edge inside it!
            if (s == 1) {
                float best_edge = -1.0f;
                Vec3 best_p = zoom1_tgt;
                for (const auto& b : world_sp.pool) {
                    if (b.width > 0.5f) continue;
                    Vec3 bm = b.origin + Vec3(0.5f * b.width);
                    if (length(bm - tgt) > 4.2f) continue;
                    float w_b = b.width / 8.0f;
                    for (int iz = 1; iz < 8; iz += 2)
                        for (int iy = 1; iy < 8; iy += 2)
                            for (int ix = 1; ix < 8; ix += 2) {
                                const auto& sc = b.samples[sample_idx(ix, iy, iz)];
                                const auto& sx = b.samples[sample_idx(ix+1, iy, iz)];
                                const auto& sy = b.samples[sample_idx(ix, iy+1, iz)];
                                float em = sc.emit_rgb.x + sc.emit_rgb.y + sc.emit_rgb.z;
                                float grad = (length(sc.emit_rgb - sx.emit_rgb) + length(sc.emit_rgb - sy.emit_rgb)) / w_b;
                                float score_e = grad * (0.4f + std::min(em, 4.0f));
                                if (score_e > best_edge) {
                                    best_edge = score_e;
                                    best_p = b.origin + Vec3(float(ix), float(iy), float(iz)) * w_b;
                                }
                            }
                }
                if (best_edge > 0.0f) {
                    zoom1_tgt = best_p;
                    zoom1_vdir = vdir; // exact same viewing direction -> true continuous 10 pc -> 1 pc zoom!
                }
            }
        }
    };

    // 7. NEBULA A: YOUNG CLUSTER / HII REGION (at 100, 10, 1 pc)
    if (want("nebula_hii")) {
        // Prefer Tier-3/4 HII blister with R ~ 4..10 pc so 100 pc shows full context, 10 pc frames full blister+pillars, 1 pc frames pillar tip!
        auto f = find_procedural_nebula(world_sp, EventKind::HIIBlister, 3, {5100.0f, 1900.0f, 0.0f}, 1600.0f, 2.5f);
        if (!f.ok) f = find_procedural_nebula(world_sp, EventKind::HIIBlister, 3, {4200.0f, 2500.0f, 0.0f}, 2800.0f, 0.5f);
        std::cout << "Found procedural HII cluster at (" << f.center.x << ", " << f.center.y << ", " << f.center.z
                  << "), R=" << f.radius << " pc, lum=" << f.ev.lum << ", pillars=" << int(f.ev.num_features) << "\n";
        render_nebula_trio("nebula_hii", f, 1.65f);
    }

    // 8. NEBULA B: SUPERNOVA REMNANT (at 100, 10, 1 pc)
    if (want("nebula_snr")) {
        auto f = find_procedural_nebula(world_sp, EventKind::SNR, 3, {5100.0f, 1900.0f, 0.0f}, 2200.0f, 2.0f, false);
        if (!f.ok) f = find_procedural_nebula(world_sp, EventKind::SNR, 3, {4200.0f, 2500.0f, 0.0f}, 3600.0f, 0.5f, false);
        std::cout << "Found procedural SNR at (" << f.center.x << ", " << f.center.y << ", " << f.center.z
                  << "), R=" << f.radius << " pc, v_shock=" << f.ev.shock_v << " km/s, pwn=" << int(f.ev.sub_flags & 1u) << "\n";
        render_nebula_trio("nebula_snr", f, 1.55f);
    }

    // 9. NEBULA C: DARK MOLECULAR CLOUD WITH STARS BEING BORN (at 100, 10, 1 pc)
    if (want("nebula_dark")) {
        // Locate a dense procedural dark molecular filament + embedded Tier-5/6 HH protostellar jet / warm core!
        auto f = find_procedural_nebula(world_sp, EventKind::Filament, 3, {4600.0f, 1500.0f, 0.0f}, 1800.0f, 0.0f);
        auto fj = find_procedural_nebula(world_sp, EventKind::Jet, 5, f.center, 22.0f, 0.5f);
        if (!fj.ok) fj = find_procedural_nebula(world_sp, EventKind::Jet, 6, f.center, 14.0f, 0.5f);
        if (!fj.ok) fj = find_procedural_nebula(world_sp, EventKind::Globule, 5, f.center, 14.0f, 0.5f);
        std::cout << "Found procedural dark cloud filament at (" << f.center.x << ", " << f.center.y << ", " << f.center.z
                  << "), R=" << f.radius << " pc, strength=" << f.ev.strength
                  << (fj.ok ? " (with embedded protostar/jet!)" : "") << "\n";
        // View THROUGH the opaque dark cloud towards the rich starry Galactic centre so it carves a Barnard-68 silhouette!
        Vec3 to_center = normalize(-f.center + Vec3(0.0f, 0.0f, 120.0f));
        Vec3 view_dir = -to_center;
        const float widths[3] = {100.0f, 10.0f, 1.0f};
        const char* tags[3] = {"100pc", "10pc", "1pc"};
        for (int s = 0; s < 3; ++s) {
            float span = widths[s];
            Vec3 tgt = (s == 2 && fj.ok) ? fj.center : f.center;
            float fov = 42.0f;
            float dist = (0.5f * span) / std::tan(0.5f * fov * PI_F / 180.0f);
            Camera cam;
            cam.pos = tgt + view_dir * dist;
            cam.target = tgt;
            cam.up_hint = {0.0f, 0.0f, 1.0f};
            cam.fov_y_deg = fov;
            cam.exposure = (s == 0 ? 2.1f : (s == 1 ? 2.3f : 2.1f));
            cam.asinh_soft = 0.20f;
            cam.resolved_pc = 750.0f;
            cam.draw_stars = true;
            cam.star_scale = 1.20f;
            cam.star_count = 20000;
            render_scene(world_sp, cam, W, H, span / 420.0f, 1.4f, 7500, tgt, span * 1.15f, span,
                         out_dir + "/nebula_dark_" + tags[s] + ".png");
        }
    }

    // 10. SAME NEBULA AT FOUR AGES (purely varying world.time_myr on ONE real procedural star-forming complex!)
    if (want("ages")) {
        auto f = find_evolving_complex(world_sp, 3, {5100.0f, 1900.0f, 0.0f}, 2400.0f);
        if (f.ok) {
            float life = TIER_LIFE[f.tier];
            const float phases[4] = {0.28f, 0.58f, 0.79f, 0.91f};
            const char* labels[4] = {"age1_dark", "age2_hii", "age3_snr", "age4_shell"};
            float span = 38.0f;
            float fov = 42.0f;
            float dist = (0.5f * span) / std::tan(0.5f * fov * PI_F / 180.0f);
            Vec3 open_side = normalize(f.ev.axis_z * 0.65f + f.ev.axis_x * 0.55f + Vec3(0.0f, 0.0f, 0.52f));
            for (int a = 0; a < 4; ++a) {
                float t_eval = f.birth_t + phases[a] * life;
                CausalGasWorld w_age(g_spiral, t_eval);
                Camera cam;
                cam.pos = f.center + open_side * dist;
                cam.target = f.center;
                cam.up_hint = {0.0f, 0.0f, 1.0f};
                cam.fov_y_deg = fov;
                cam.exposure = (a == 0 || a == 3) ? 2.4f : 2.0f;
                cam.asinh_soft = 0.20f;
                cam.resolved_pc = 600.0f;
                cam.draw_stars = true;
                cam.star_scale = 1.15f;
                cam.star_count = 16000;
                std::cout << "Age " << (a+1) << " (" << labels[a] << ", t=" << t_eval << " Myr, dt="
                          << (phases[a] * life) << " Myr):\n";
                render_scene(w_age, cam, W, H, span / 420.0f, 1.4f, 7500, f.center, span * 1.15f, span,
                             out_dir + "/" + labels[a] + ".png");
            }
        }
    }

    // 11. DIFFERENT SEEDS COMPARISON (4 distinct galaxies + 4 distinct nebulae!)
    if (want("seeds")) {
        const uint32_t gseeds[4] = {104729u, 33199u, 88211u, 55903u};
        const GalaxyKind gkinds[4] = {GalaxyKind::Spiral, GalaxyKind::BarredSpiral, GalaxyKind::Spiral, GalaxyKind::Irregular};
        std::vector<Vec3> gpanels[4];
        for (int i = 0; i < 4; ++i) {
            GalaxyParams gp = GalaxyParams::make(gkinds[i], gseeds[i]);
            CausalGasWorld wg(gp, 110.0f + 17.0f * float(i));
            wg.init_root(65536.0f);
            Camera cam;
            float zdist = (gkinds[i] == GalaxyKind::Irregular) ? 13500.0f : 32000.0f;
            cam.pos = {0.0f, -0.22f * zdist, zdist};
            cam.target = {0, 0, 0};
            cam.up_hint = {0, 1, 0};
            cam.fov_y_deg = 44.0f;
            Vec3 fwd = normalize(cam.target - cam.pos);
            Vec3 right = normalize(cross(fwd, cam.up_hint));
            Vec3 up = cross(right, fwd);
            wg.build_view_octree(cam.pos, fwd, right, up, std::tan(0.5f * cam.fov_y_deg * PI_F / 180.0f),
                                 float(W) / float(H), H / 2, 16.0f, 1.6f, 5200);
            gpanels[i] = render_image(wg, cam, W / 2, H / 2, 25000.0f, nullptr);
        }
        write_mosaic_2x2(out_dir + "/seeds_galaxies.png", W, H, gpanels, 4.4f, 0.14f);

        // Also 2x2 mosaic of 4 completely different procedural nebulae from 4 different galaxy seeds!
        std::vector<Vec3> npanels[4];
        const uint32_t nseeds[4] = {104729u, 22417u, 61909u, 90127u};
        for (int i = 0; i < 4; ++i) {
            GalaxyParams gp = GalaxyParams::make(GalaxyKind::Spiral, nseeds[i]);
            CausalGasWorld wn(gp, 115.0f + 9.0f * float(i));
            EventKind ek = (i % 2 == 0) ? EventKind::HIIBlister : EventKind::SNR;
            auto f = find_procedural_nebula(wn, ek, 3, {4800.0f, 1800.0f, 0.0f}, 2800.0f, 1.5f);
            float span = 28.0f;
            Vec3 vdir = normalize(f.ev.axis_z * 0.65f + f.ev.axis_x * 0.55f + Vec3(0.0f, 0.0f, 0.5f));
            float dist = (0.5f * span) / std::tan(0.5f * 42.0f * PI_F / 180.0f);
            Camera cam;
            cam.pos = f.center + vdir * dist;
            cam.target = f.center;
            cam.up_hint = {0, 0, 1};
            cam.fov_y_deg = 42.0f;
            cam.resolved_pc = 400.0f;
            cam.draw_stars = true;
            cam.star_scale = 0.9f;
            wn.init_root(65536.0f);
            Vec3 fwd = normalize(cam.target - cam.pos);
            Vec3 right = normalize(cross(fwd, cam.up_hint));
            Vec3 up = cross(right, fwd);
            wn.build_view_octree(cam.pos, fwd, right, up, std::tan(0.5f * 42.0f * PI_F / 180.0f),
                                 float(W) / float(H), H / 2, span / 600.0f, 1.6f, 4500, f.center, span * 2.5f);
            npanels[i] = render_image(wn, cam, W / 2, H / 2, span, nullptr);
        }
        write_mosaic_2x2(out_dir + "/seeds_nebulae.png", W, H, npanels, 1.75f, 0.16f);
    }

    return 0;
}
