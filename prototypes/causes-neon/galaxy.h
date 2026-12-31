#pragma once
#include "math3d.h"

// Compact galaxy macro-parameters (~95 floats, zero precomputed maps/textures).
// All lengths in parsecs, times in Myr, densities in H atoms/cm^3 (gas) or solar-neighbourhood units (stars).
// Rotation is clockwise (+x towards -y): azimuth phi = atan2(-y, x) increases with rotation.

enum class GalaxyKind : int {
    Spiral = 0,
    BarredSpiral = 1,
    Irregular = 2,
    Lenticular = 3
};

struct GalaxyParams {
    uint32_t seed = 42;
    GalaxyKind kind = GalaxyKind::Spiral;

    // Radial disc scale & Pohlen-Trujillo break
    float disc_length = 2800.0f;   // R_d (pc)
    float break_r = 10500.0f;      // R_break (pc)
    float break_rate = 1.9f;       // outer exponential slope multiplier
    float bounds = 24000.0f;       // soft outer envelope (pc)

    // Vertical structure & warp (Ferriere 2001, Haffner+ 2009, Dalcanton+ 2004)
    float h_old_thin = 300.0f;
    float h_old_thick = 900.0f;
    float h_young = 85.0f;
    float h_cold = 75.0f;          // Gaussian molecular/CNM scale height (pc)
    float h_wnm = 120.0f;          // Warm neutral HI scale height (pc)
    float h_wim = 1200.0f;         // Warm ionised layer (pc)
    float thickness = 1.0f;        // overall disc thickness scale
    float warp_height = 650.0f;
    float warp_from = 8500.0f;
    float warp_span = 11000.0f;
    float warp_node = 0.4f;

    // Rotation curve (flat speed in pc/Myr ~ 1.0227 km/s)
    float v_flat = 225.0f;         // pc/Myr (~220 km/s)
    float r_rise = 1200.0f;        // pc
    float omega_p = 0.026f;        // pattern speed (rad/Myr)

    // Undisturbed densities (normalized at R=0 before inner hole)
    float old_disc_mid = 9.5f;     // solar-neighbourhood old-star column units
    float gas_hi_mid = 1.45f;      // H cm^-3 equivalent midplane density at peak
    float gas_h2_mid = 3.8f;       // molecular peak midplane density (H cm^-3)
    float gas_hi_len = 5600.0f;    // HI extends further than stars (Wang+ 2016)
    float gas_h2_len = 2800.0f;    // H2 follows stellar disc (Leroy+ 2008)
    float gas_hole = 300.0f;       // inner central gas depression (pc)
    float metals = 1.0f;           // Z / Z_sun at solar radius
    float sfr_scale = 1.0f;        // overall star formation multiplier

    // Bulge (Prugniel-Simien deprojected Sersic, compact & realistic)
    float bulge_density = 35.0f;
    Vec3 bulge_size = {950.0f, 820.0f, 620.0f};
    float bulge_cusp = 0.68f;
    float bulge_bend = 3.2f;
    float bulge_power = 0.55f;

    // Bar (optional)
    float bar_density = 0.0f;
    Vec3 bar_size = {1800.0f, 650.0f, 260.0f};
    float bar_end0 = 2600.0f;
    float bar_end1 = 3600.0f;
    float bar_turn = 0.35f;        // radians
    float nuc_ring_r = 420.0f;     // nuclear molecular ring radius (pc)
    float nuc_ring_amp = 0.0f;

    // Halo (realistic faint stellar halo ~0.0008 solar-neighbourhood density, NOT grey fog!)
    float halo_density = 0.0008f;
    float halo_size = 2400.0f;

    // Spiral density wave (zero textures! exact mass-conserving asymmetric Poisson-skew pull-back)
    int arm_count = 2;             // m1 (0 for irregular/lenticular)
    float pitch_cot = 3.2f;        // cot(pitch_angle): ~3.2 => ~17.3 deg
    float arm_phase0 = 0.0f;
    float arm_beta = 0.38f;        // broad organic arm compression (broken up by filaments & bubbles!)
    float arm_skew = 0.60f;        // sharp concave upstream dust-lane shock, soft downstream tail
    float arm_inner = 750.0f;      // where spiral shock begins
    float arm_outer = 14500.0f;    // where spiral shock fades
    float arm_wiggle_a[3] = {0.34f, 0.22f, 0.14f};
    float arm_wiggle_w[3] = {1.3f, 2.7f, 4.9f};
    float arm_wiggle_p[3] = {0.5f, 2.1f, 4.3f};

    // Secondary / branching arm modes (gives organic forks, pinches & multi-arm breakup, 100% exact mass conserved!)
    int arm2_count = 4;
    float arm2_pitch_cot = 2.4f;
    float arm2_phase0 = 1.1f;
    float arm2_beta = 0.36f;
    int arm3_count = 3;
    float arm3_pitch_cot = 1.85f;
    float arm3_phase0 = 2.7f;
    float arm3_beta = 0.24f;

    // Feathers / spurs (La Vigne+ 2006, Kim & Ostriker 2006 — non-periodic multi-harmonic!)
    float spur_beta = 0.62f;
    float spur_spacing = 650.0f;

    // Lopsidedness (m=1, Zaritsky+ 2013)
    float lopsided_amp = 0.12f;
    float lopsided_phase = 1.2f;

    // Colours of unresolved starlight (warmth-adjusted)
    Vec3 col_old = {1.00f, 0.84f, 0.64f};
    Vec3 col_young = {0.66f, 0.82f, 1.00f};

    // Precomputed tier rotations & origin shifts (9 tiers, irrational 3D rotations -> zero grid alignment)
    static constexpr int TIERS = 9;
    Mat3 tier_rot[TIERS];
    Vec3 tier_shift[TIERS];

    void init_rotations() {
        for (int k = 0; k < TIERS; ++k) {
            tier_rot[k] = random_rotation(seed ^ 0xA511E9B3u, uint32_t(k * 73 + 19));
            tier_shift[k] = {
                s11(hash4(seed, uint32_t(k), 101u, 1u)) * 37.3f,
                s11(hash4(seed, uint32_t(k), 102u, 2u)) * 41.7f,
                s11(hash4(seed, uint32_t(k), 103u, 3u)) * 29.1f
            };
        }
    }

    // Build preset / seeded galaxy with realistic astrophysical scaling relations. O(1).
    static GalaxyParams make(GalaxyKind kind_, uint32_t seed_) {
        GalaxyParams g;
        g.seed = seed_;
        g.kind = kind_;
        auto r01 = [&](uint32_t salt) { return u01(hash4(seed_, salt, 0x9e3779b9u, 17u)); };

        g.arm_phase0 = r01(1) * TAU_F;
        g.arm2_phase0 = r01(2) * TAU_F;
        g.arm3_phase0 = r01(6) * TAU_F;
        g.bar_turn = r01(3) * TAU_F;
        g.warp_node = r01(4) * TAU_F;
        g.lopsided_phase = r01(5) * TAU_F;
        for (int i = 0; i < 3; ++i) {
            g.arm_wiggle_a[i] = (0.30f + 0.24f * r01(10 + i)) / float(i + 1);
            g.arm_wiggle_w[i] = 1.4f + 1.9f * float(i) + 0.8f * r01(20 + i);
            g.arm_wiggle_p[i] = r01(30 + i) * TAU_F;
        }

        if (kind_ == GalaxyKind::Spiral) {
            g.disc_length = 2600.0f + 700.0f * r01(40);
            g.break_r = (3.4f + 0.8f * r01(41)) * g.disc_length;
            g.bounds = 7.5f * g.disc_length;
            g.arm_count = (r01(42) < 0.55f) ? 2 : (r01(43) < 0.65f ? 3 : 4);
            float pitch_deg = (g.arm_count == 2 ? 18.0f : 22.0f) + 7.0f * r01(44);
            g.pitch_cot = 1.0f / std::tan(pitch_deg * PI_F / 180.0f);
            g.arm_beta = (g.arm_count == 2 ? 0.21f : 0.19f) + 0.05f * r01(45);
            g.arm_skew = 0.15f + 0.09f * r01(46); // soft organic arm, broken by multi-arm forks & spurs (no pencil outline!)
            g.arm2_count = g.arm_count + (r01(47) < 0.5f ? 1 : 2);
            g.arm2_pitch_cot = g.pitch_cot * (0.58f + 0.22f * r01(48));
            g.arm2_beta = 0.36f + 0.08f * r01(49);
            g.arm3_count = (g.arm_count == 2) ? 5 : 3;
            g.arm3_pitch_cot = g.pitch_cot * (0.45f + 0.20f * r01(59));
            g.arm3_beta = 0.26f + 0.08f * r01(63);
            g.spur_beta = 0.76f + 0.14f * r01(50);
            g.arm_inner = 0.16f * g.disc_length;
            g.arm_outer = 4.6f * g.disc_length;
            g.v_flat = 205.0f + 45.0f * r01(51);
            g.r_rise = (0.35f + 0.2f * r01(52)) * g.disc_length;
            // Place corotation near outer optical edge (4.5 R_d) so gas flows cleanly inside->outside
            // across the whole visible spiral disc with ZERO corotation discontinuity ring!
            float r_corot = (4.3f + 0.7f * r01(53)) * g.disc_length;
            g.omega_p = g.v_flat / std::hypot(r_corot, g.r_rise);
            g.old_disc_mid = 3.1f;
            g.bulge_density = 34.0f + 14.0f * r01(54);
            float bs = (0.16f + 0.05f * r01(55)) * g.disc_length;
            g.bulge_size = {bs * 1.05f, bs * 0.95f, bs * 0.60f};
            g.warp_height = (r01(56) < 0.6f) ? (450.0f + 450.0f * r01(57)) : 0.0f;
            g.warp_from = 2.8f * g.disc_length;
            g.warp_span = 4.0f * g.disc_length;
            g.h_cold = 60.0f;
            g.gas_hi_mid = 3.0f;
            g.gas_h2_mid = 14.5f; // Rich dark chocolate-black branching dust lanes & opaque clouds!
            g.gas_hi_len = 2.0f * g.disc_length;
            g.gas_h2_len = 1.08f * g.disc_length;
            g.gas_hole = 0.04f * g.disc_length;
            g.lopsided_amp = 0.12f + 0.10f * r01(58);
            g.halo_density = 0.00045f;
            g.halo_size = 2200.0f;
        } else if (kind_ == GalaxyKind::BarredSpiral) {
            g = make(GalaxyKind::Spiral, seed_);
            g.kind = GalaxyKind::BarredSpiral;
            g.arm_count = 2;
            g.arm_beta = 0.62f + 0.10f * r01(60);
            float bar_r = (0.95f + 0.35f * r01(61)) * g.disc_length;
            g.bar_density = 6.5f + 4.0f * r01(62);
            g.bar_size = {0.55f * bar_r, 0.22f * bar_r, 240.0f};
            g.bar_end0 = 0.80f * bar_r;
            g.bar_end1 = 1.10f * bar_r;
            g.arm_inner = 0.85f * bar_r;
            g.nuc_ring_r = 0.13f * bar_r;
            g.nuc_ring_amp = 0.62f;
            g.gas_hole = 0.65f * bar_r;
            g.omega_p = g.v_flat / std::hypot(1.25f * bar_r, g.r_rise);
            // Lock primary arm start to bar ends!
            g.arm_phase0 = g.bar_turn + g.pitch_cot * std::log(g.arm_inner / g.disc_length);
        } else if (kind_ == GalaxyKind::Irregular) {
            // Dwarf irregular (LMC / Holmberg II scale: v_flat < 120 km/s => thick diffuse dust, round holes!)
            g.disc_length = 1400.0f + 500.0f * r01(70);
            g.break_r = 2.8f * g.disc_length;
            g.break_rate = 1.6f;
            g.bounds = 5.5f * g.disc_length;
            g.h_old_thin = 360.0f;
            g.h_old_thick = 750.0f;
            g.h_young = 220.0f;
            g.h_cold = 230.0f;       // Dalcanton+ 2004: thick diffuse dust layer below 120 km/s!
            g.h_wnm = 380.0f;
            g.h_wim = 900.0f;
            g.v_flat = 72.0f + 28.0f * r01(71); // < 120 km/s -> low shear!
            g.r_rise = 1.6f * g.disc_length;    // solid-body rotation -> round long-lived holes!
            g.omega_p = 0.01f;
            g.old_disc_mid = 0.85f;
            g.gas_hi_mid = 3.2f;
            g.gas_h2_mid = 4.2f;
            g.gas_hi_len = 1.6f * g.disc_length;
            g.gas_h2_len = 1.1f * g.disc_length;
            g.gas_hole = 0.0f;
            g.metals = 0.55f + 0.20f * r01(72); // metal-poor dwarf
            g.sfr_scale = 2.4f + 0.7f * r01(73);
            g.bulge_density = 0.0f;
            g.bar_density = 1.2f + 0.7f * r01(74); // asymmetric LMC-like off-centre stellar bar!
            g.bar_size = {0.85f * g.disc_length, 0.26f * g.disc_length, 260.0f};
            g.bar_end0 = 0.85f * g.disc_length;
            g.bar_end1 = 1.45f * g.disc_length;
            g.halo_density = 0.00015f;
            g.halo_size = 1.3f * g.disc_length;
            g.arm_count = 0;
            g.arm_beta = 0.0f;
            g.arm2_beta = 0.0f;
            g.arm3_beta = 0.0f;
            g.spur_beta = 0.0f;
            g.warp_height = 0.0f;
            g.lopsided_amp = 0.36f + 0.12f * r01(75);
            g.col_old = {0.94f, 0.88f, 0.78f}; // bluer, metal-poor old stars
        } else {
            // Lenticular (smooth fine concentric dust rings, prominent bulge, almost no clumps)
            g.disc_length = 2600.0f;
            g.bounds = 6.5f * g.disc_length;
            g.arm_count = 0;
            g.arm_beta = 0.0f;
            g.arm2_beta = 0.0f;
            g.arm3_beta = 0.0f;
            g.spur_beta = 0.0f;
            g.gas_hi_mid = 0.18f;
            g.gas_h2_mid = 0.25f;
            g.sfr_scale = 0.08f;
            g.bulge_density = 55.0f;
            g.bulge_size = {1200.0f, 1100.0f, 800.0f};
        }
        g.init_rotations();
        return g;
    }

    // Angular rotation speed Omega(R) [rad/Myr] and shear rate |R dOmega/dR| [1/Myr]. O(1).
    float omega(float R) const {
        return v_flat / std::hypot(R, r_rise);
    }
    float shear_rate(float R) const {
        float denom = R * R + r_rise * r_rise;
        return v_flat * R * R / (denom * std::sqrt(denom));
    }

    // Disc warp z0(x, y) and flare thickness factor. O(1).
    Vec2 middle_at(float x, float y) const {
        float R = std::hypot(x, y);
        float lengths = R / disc_length;
        float flare = thickness * std::exp(std::max((lengths - 3.5f) / 3.8f, 0.0f));
        if (warp_height == 0.0f || R <= warp_from) return {0.0f, flare};
        float s = clampf((R - warp_from) / warp_span, 0.0f, 1.0f);
        float phi = std::atan2(-y, x);
        float z0 = warp_height * std::pow(s, 1.33f) * std::sin(phi - warp_node);
        return {z0, flare};
    }

    // Radial break exponential profile (Pohlen & Trujillo 2006). O(1).
    float radial_exp(float R, float len) const {
        float past = R - break_r;
        float soft = 0.5f * (past + std::hypot(past, 0.5f * len));
        return std::exp(-(R + (break_rate - 1.0f) * soft) / len);
    }

    // Old spheroid stars (bulge + bar + halo) at p. O(1).
    float round_stars(Vec3 p, float voxel) const {
        float least = std::max(0.35f * voxel, 2.0f);
        float d = length(p);
        Vec3 ps = (d < least) ? (d < 1e-4f ? Vec3(least, 0.0f, 0.0f) : p * (least / d)) : p;
        float ct = std::cos(bar_turn), st = std::sin(bar_turn);
        Vec3 beside = {
            std::fabs(ps.x * ct - ps.y * st),
            std::fabs(ps.x * st + ps.y * ct),
            std::fabs(ps.z)
        };
        float stars = 0.0f;
        if (bulge_density > 0.0f) {
            float rel = std::max(length({beside.x / bulge_size.x, beside.y / bulge_size.y, beside.z / bulge_size.z}), 0.02f);
            stars += bulge_density * std::exp(-bulge_cusp * std::log(rel) - bulge_bend * std::pow(rel, bulge_power));
        }
        if (bar_density > 0.0f && beside.x < bar_end1) {
            float across = beside.y / bar_size.y;
            float end = 1.0f - smoothstep(bar_end0, bar_end1, beside.x);
            stars += bar_density * end * std::exp(-beside.x / bar_size.x - across * across - beside.z / bar_size.z);
        }
        float hr = std::hypot(ps.x, ps.y) / halo_size;
        float hz = ps.z / (0.6f * halo_size);
        stars += halo_density * std::pow(hr * hr + hz * hz + 1.0f, -1.4f);
        return stars;
    }

    // Arm phase curve phi_arm(R, t) for primary or secondary mode. O(1).
    float arm_angle(float R, float t_myr, float cot_p, float phase0, bool wiggle) const {
        float lr = std::log(std::max(R, 40.0f) / disc_length);
        float a = phase0 + omega_p * t_myr - cot_p * lr;
        if (wiggle) {
            a += arm_wiggle_a[0] * std::sin(arm_wiggle_w[0] * lr + arm_wiggle_p[0])
               + arm_wiggle_a[1] * std::sin(arm_wiggle_w[1] * lr + arm_wiggle_p[1])
               + arm_wiggle_a[2] * std::sin(arm_wiggle_w[2] * lr + arm_wiggle_p[2]);
        }
        return a;
    }

    // Exact 2pi-periodic asymmetric Poisson-skew diffeomorphism on phase u in (-pi, pi].
    // Maps Eulerian phase u -> Lagrangian phase u_old, returning {u_old, Jacobian du_old/du}.
    // Guarantees integral_0^{2pi} J(u) du = 2pi identically (100% exact mass conservation). O(1).
    static Vec2 poisson_skew_map(float u, float beta, float skew) {
        // Wrap u to [-pi, pi]
        float uw = std::remainder(u, TAU_F);
        // Step 1: periodic skew diffeomorphism v(u) = u + skew * (cos(u) - 1)
        // dv/du = 1 - skew * sin(u) > 0 for |skew| < 1.
        // Steepest compression on upstream side (u < 0 -> sin(u) < 0 -> dv/du > 1), gentle tail downstream (u > 0).
        float su = std::sin(uw);
        float cu = std::cos(uw);
        float v = uw + skew * (cu - 1.0f);
        float dv_du = 1.0f - skew * su;
        // Step 2: periodic Poisson compression P_beta(v) = v + 2*atan2(beta*sin(v), 1 - beta*cos(v))
        float sv = std::sin(v);
        float cv = std::cos(v);
        float u_old = v + 2.0f * std::atan2(beta * sv, 1.0f - beta * cv);
        float dp_dv = (1.0f - beta * beta) / std::max(1.0f - 2.0f * beta * cv + beta * beta, 1e-5f);
        return {u_old, dp_dv * dv_du};
    }

    // Macro-level mass-conserving pull-back (spiral shock + secondary arms + spurs + bar lanes/ring + lopsidedness).
    // Returns pulled-back undisturbed position q, exact Jacobian J_macro, time since spiral shock t_shock (Myr),
    // local arm compression factor, and local magnetic/flow tangent direction b_dir. O(1).
    struct MacroState {
        Vec3 q;              // undisturbed disc coordinate
        float J = 1.0f;      // exact volume Jacobian det(D Phi_macro^-1)
        float t_shock = 50.0f; // Myr since last primary spiral arm shock passage
        float arm_J = 1.0f;  // spiral/bar shock compression alone
        float spur_J = 1.0f; // spur/feather compression
        float young_wave = 1.0f; // multi-arm + spur smooth downstream OB star-formation wave!
        Vec3 flow_dir = {0.0f, -1.0f, 0.0f}; // local shear/arm magnetic direction
    };

    MacroState pull_macro(Vec3 p, float t_myr, OpCounter* ops = nullptr) const {
        MacroState out;
        out.q = p;
        float R = std::hypot(p.x, p.y);
        if (R < 1e-2f) {
            out.flow_dir = {1.0f, 0.0f, 0.0f};
            return out;
        }
        float phi = std::atan2(-p.y, p.x); // increases in direction of rotation (+x -> -y)
        float cphi = p.x / R, sphi = -p.y / R;
        // Azimuthal tangent direction (direction of rotation) and radial outward direction:
        Vec3 e_r = {cphi, -sphi, 0.0f};
        Vec3 e_phi = {sphi, cphi, 0.0f};
        out.flow_dir = e_phi;
        if (ops) { ops->fma += 12; ops->div_sqrt += 2; ops->trans += 1; }

        float R_curr = R;
        float phi_curr = phi;
        float J_total = 1.0f;

        // Every macro pull-back below is composed SEQUENTIALLY so the product of Jacobians
        // is 100% exact and global 3D mass conservation holds to floating-point precision.

        // 0. Exact mass-conserving 2D non-axisymmetric radial warp (dA_old/dA at fixed phi -> 100% exact det!)
        // Kinks, meanders, and breaks up mathematical logarithmic spirals organically in (R, phi)!
        bool has_arms = (arm_count > 0 && arm_beta > 0.0f);
        if (has_arms) {
            float R_cap = arm_outer * 1.35f;
            if (R_curr < R_cap) {
                float A = (R_curr * R_curr) / (R_cap * R_cap);
                // Smoothly starts outside inner bulge/core (A > 0.03) -> zero inner heart-pinch, organic outer arm kinks!
                float k_env = smoothstep(0.025f, 0.16f, A)
                            * (1.0f - smoothstep(arm_outer * 0.75f, R_cap, R_curr));
                if (k_env > 1e-4f) {
                    float s1 = float(seed & 63u) * 0.13f;
                    float s2 = float((seed >> 6) & 63u) * 0.17f;
                    float s3 = float((seed >> 12) & 63u) * 0.21f;
                    float q1 = TAU_F * 3.0f * A + 2.0f * phi_curr + s1;
                    float q2 = TAU_F * 5.0f * A - 3.0f * phi_curr + s2;
                    float q3 = TAU_F * 8.0f * A + 5.0f * phi_curr + s3;
                    float c1 = 0.14f * k_env, c2 = 0.11f * k_env, c3 = 0.08f * k_env;
                    float dA = (c1 / (TAU_F * 3.0f)) * std::sin(q1)
                             + (c2 / (TAU_F * 5.0f)) * std::sin(q2)
                             + (c3 / (TAU_F * 8.0f)) * std::sin(q3);
                    float J_k = 1.0f + c1 * std::cos(q1) + c2 * std::cos(q2) + c3 * std::cos(q3);
                    float A_new = A + dA;
                    if (A_new > 1e-5f && A_new < 0.9999f) {
                        R_curr = std::sqrt(A_new) * R_cap;
                        J_total *= J_k;
                    }
                    if (ops) { ops->fma += 26; ops->trans += 6; ops->div_sqrt += 1; }
                }
            }
        }

        // 1. Primary spiral density wave shock + trailing spurs/feathers (exact sequential composition
        // in spiral coordinates (R, psi), det = 1, where spurs act along R at fixed psi and shock acts along psi at fixed R!)
        float yw_sum = 0.0f;
        if (has_arms) {
            float env_in = smoothstep(arm_inner * 0.65f, arm_inner * 1.35f, R_curr);
            float env_out = 1.0f - smoothstep(arm_outer * 0.72f, arm_outer * 1.25f, R_curr);
            float env = env_in * env_out;
            if (env > 1e-4f) {
                float phi_arm = arm_angle(R_curr, t_myr, pitch_cot, arm_phase0, true);
                float rel_omega = omega(R_curr) - omega_p;
                float skew_sign = std::tanh(rel_omega / 0.012f);
                float u = float(arm_count) * (phi_curr - phi_arm);

                float u_pos = std::fmod(u, TAU_F);
                if (u_pos < 0.0f) u_pos += TAU_F;
                float rate = std::max(std::fabs(rel_omega) * float(arm_count), 0.015f);
                out.t_shock = u_pos / rate;
                // Smooth downstream OB star wave for primary arm (0 at u=0, decays cleanly before u=2pi!)
                yw_sum += env * 1.45f * smoothstep(0.0f, 11.0f, out.t_shock) * std::exp(-out.t_shock / 26.0f);

                // Spiral arm tangent direction
                float inv_norm = 1.0f / std::hypot(1.0f, pitch_cot);
                out.flow_dir = normalize(e_phi * (pitch_cot * inv_norm) - e_r * inv_norm);

                // Step 1a: Organic, non-periodic trailing feathers/spurs peeling off downstream of shock (La Vigne+ 2006).
                if (spur_beta > 0.0f && u_pos < 5.2f) {
                    float spur_env = smoothstep(0.05f, 0.30f, u_pos) * std::exp(-u_pos * 0.35f);
                    float R_cap = arm_outer * 1.35f;
                    if (R_curr < R_cap && spur_env > 1e-4f) {
                        float A = (R_curr * R_curr) / (R_cap * R_cap);
                        float k1 = 7.0f, k2 = 13.0f;
                        float p1 = TAU_F * k1 * A - 1.35f * u_pos + 0.7f * float(seed & 31u);
                        float p2 = TAU_F * k2 * A - 2.15f * u_pos + 1.9f * float((seed >> 5) & 31u);
                        float a1 = 0.32f * spur_beta * spur_env;
                        float a2 = 0.23f * spur_beta * spur_env;
                        float dA = (a1 / (TAU_F * k1)) * std::sin(p1) + (a2 / (TAU_F * k2)) * std::sin(p2);
                        float J_sp = 1.0f + a1 * std::cos(p1) + a2 * std::cos(p2);
                        float A_mid = A + dA;
                        if (A_mid < 0.0f) A_mid += 1.0f;
                        if (A_mid >= 1.0f) A_mid -= 1.0f;
                        float p3 = TAU_F * 11.0f * A_mid - 1.75f * u_pos + 2.8f;
                        float a3 = 0.26f * spur_beta * spur_env;
                        float A_old = A_mid + (a3 / (TAU_F * 11.0f)) * std::sin(p3);
                        if (A_old < 0.0f) A_old += 1.0f;
                        if (A_old >= 1.0f) A_old -= 1.0f;
                        J_sp *= (1.0f + a3 * std::cos(p3));

                        R_curr = std::sqrt(A_old) * R_cap;
                        float phi_arm_new = arm_angle(R_curr, t_myr, pitch_cot, arm_phase0, true);
                        phi_curr = phi_arm_new + (u / float(arm_count));
                        J_total *= J_sp;
                        out.spur_J = J_sp;
                        if (ops) { ops->fma += 30; ops->trans += 6; ops->div_sqrt += 2; }
                    }
                }

                // Step 1b: Primary spiral shock along phi at FIXED R_curr -> exact Jacobian = dphi_old/dphi!
                float env_b = smoothstep(arm_inner * 0.65f, arm_inner * 1.35f, R_curr)
                            * (1.0f - smoothstep(arm_outer * 0.72f, arm_outer * 1.25f, R_curr));
                if (env_b > 1e-4f) {
                    float phi_arm2 = arm_angle(R_curr, t_myr, pitch_cot, arm_phase0, true);
                    float u_b = float(arm_count) * (phi_curr - phi_arm2);
                    Vec2 ps = poisson_skew_map(u_b, arm_beta * env_b, arm_skew * env_b * skew_sign);
                    float du = ps.x - std::remainder(u_b, TAU_F);
                    phi_curr += (du / float(arm_count));
                    J_total *= ps.y;
                    out.arm_J = ps.y;
                    if (ops) { ops->fma += 24; ops->trans += 7; ops->div_sqrt += 3; }
                }
            }
        }

        // 2. Secondary & tertiary branching spiral modes (each carries its OWN branching OB star-forming wave!)
        if (arm2_count > 0 && arm2_beta > 0.0f) {
            float env = smoothstep(arm_inner * 0.7f, arm_inner * 1.7f, R_curr)
                      * (1.0f - smoothstep(arm_outer * 0.65f, arm_outer * 1.15f, R_curr));
            if (env > 1e-4f) {
                float phi2 = arm_angle(R_curr, t_myr, arm2_pitch_cot, arm2_phase0, false);
                float u2 = float(arm2_count) * (phi_curr - phi2);
                float u2_pos = std::fmod(u2, TAU_F); if (u2_pos < 0.0f) u2_pos += TAU_F;
                float t2 = u2_pos / std::max(std::fabs(omega(R_curr) - omega_p) * float(arm2_count), 0.015f);
                yw_sum += env * 1.25f * smoothstep(0.0f, 10.0f, t2) * std::exp(-t2 / 22.0f);
                Vec2 ps2 = poisson_skew_map(u2, arm2_beta * env, 0.30f * env);
                phi_curr += (ps2.x - std::remainder(u2, TAU_F)) / float(arm2_count);
                J_total *= ps2.y;
                out.arm_J = std::max(out.arm_J, ps2.y);
                if (ops) { ops->fma += 22; ops->trans += 6; ops->div_sqrt += 2; }
            }
        }
        if (arm3_count > 0 && arm3_beta > 0.0f) {
            float env = smoothstep(arm_inner * 1.0f, arm_inner * 2.2f, R_curr)
                      * (1.0f - smoothstep(arm_outer * 0.60f, arm_outer * 1.10f, R_curr));
            if (env > 1e-4f) {
                float phi3 = arm_angle(R_curr, t_myr, arm3_pitch_cot, arm3_phase0, false);
                float u3 = float(arm3_count) * (phi_curr - phi3);
                float u3_pos = std::fmod(u3, TAU_F); if (u3_pos < 0.0f) u3_pos += TAU_F;
                float t3 = u3_pos / std::max(std::fabs(omega(R_curr) - omega_p) * float(arm3_count), 0.015f);
                yw_sum += env * 0.90f * smoothstep(0.0f, 9.0f, t3) * std::exp(-t3 / 18.0f);
                Vec2 ps3 = poisson_skew_map(u3, arm3_beta * env, 0.25f * env);
                phi_curr += (ps3.x - std::remainder(u3, TAU_F)) / float(arm3_count);
                J_total *= ps3.y;
                out.arm_J = std::max(out.arm_J, ps3.y);
                if (ops) { ops->fma += 22; ops->trans += 6; ops->div_sqrt += 2; }
            }
        }
        out.young_wave = has_arms ? (0.08f + yw_sum * clampf(std::pow(out.spur_J, 0.45f), 0.55f, 1.65f)) : 1.0f;

        // 3. Bar leading-edge dust lanes + nuclear molecular ring (sequential R then phi -> exact!)
        if (bar_density > 0.0f && nuc_ring_amp > 0.0f && R_curr < bar_end1 * 1.15f) {
            // Two leading-edge bar dust lanes (azimuthal map at fixed R_curr)
            float bar_env = smoothstep(nuc_ring_r * 1.1f, nuc_ring_r * 2.2f, R_curr)
                          * (1.0f - smoothstep(bar_end0 * 0.85f, bar_end1 * 1.05f, R_curr));
            if (bar_env > 1e-4f) {
                float lead = 0.24f * (1.0f - 0.35f * (R_curr / bar_end0));
                float u_bar = 2.0f * (phi_curr - (bar_turn + omega_p * t_myr + lead));
                Vec2 pb = poisson_skew_map(u_bar, 0.58f * bar_env, 0.50f * bar_env);
                phi_curr += (pb.x - std::remainder(u_bar, TAU_F)) * 0.5f;
                J_total *= pb.y;
                out.arm_J = std::max(out.arm_J, pb.y);
                if (pb.y > 1.8f) out.t_shock = std::min(out.t_shock, 3.0f);
            }
            // Nuclear ring: exact 1D radial map on A = R^2 / R_max^2 in [0, 1] (periodic on [0,1]!)
            float R_max_ring = 2.4f * nuc_ring_r;
            if (R_curr < R_max_ring) {
                float A = (R_curr * R_curr) / (R_max_ring * R_max_ring);
                float A_ring = (nuc_ring_r * nuc_ring_r) / (R_max_ring * R_max_ring);
                float u_r = (A - A_ring) * TAU_F;
                Vec2 pr = poisson_skew_map(u_r, nuc_ring_amp, 0.20f);
                float A_new = A + (pr.x - std::remainder(u_r, TAU_F)) / TAU_F;
                if (A_new < 0.0f) A_new += 1.0f;
                if (A_new >= 1.0f) A_new -= 1.0f;
                R_curr = std::sqrt(A_new) * R_max_ring;
                J_total *= pr.y;
                out.arm_J = std::max(out.arm_J, pr.y);
                if (pr.y > 1.8f) out.t_shock = std::min(out.t_shock, 6.0f);
            }
            if (ops) { ops->fma += 30; ops->trans += 8; ops->div_sqrt += 3; }
        }

        // 4. Lopsidedness (m=1 periodic azimuthal map at fixed R_curr -> exact!)
        if (lopsided_amp > 0.0f) {
            float env = smoothstep(0.3f * disc_length, 2.0f * disc_length, R_curr);
            float a1 = std::min(lopsided_amp * env, 0.45f);
            float ang = phi_curr - (lopsided_phase - 0.22f * R_curr / disc_length);
            phi_curr += a1 * std::sin(ang);
            J_total *= (1.0f + a1 * std::cos(ang));
            if (ops) { ops->fma += 8; ops->trans += 2; }
        }

        out.q = {R_curr * std::cos(phi_curr), -R_curr * std::sin(phi_curr), p.z};
        out.J = std::max(J_total, 1e-4f);
        if (ops) { ops->fma += 8; ops->trans += 2; }
        return out;
    }

    // Undisturbed baseline gas density n_0(q) [H cm^-3], separated into cold+WNM and WIM,
    // plus dust metallicity factor and undisturbed disc old/young star densities. O(1).
    struct Baseline {
        float n_gas = 0.0f;     // total neutral gas density (H cm^-3)
        float n_cold = 0.0f;    // molecular/CNM share (H cm^-3)
        float n_wim = 0.0f;     // warm ionised layer (H cm^-3)
        float dust_z = 1.0f;    // dust-to-gas ratio relative to solar neighbourhood
        float old_disc = 0.0f;  // undisturbed disc old stars
        float sfr_base = 0.0f;  // local baseline SFR density (arbitrary normalized to 1 at solar circle)
        float z_rel = 0.0f;     // z - z_warp (pc)
        float flare = 1.0f;
    };

    Baseline undisturbed(Vec3 q, OpCounter* ops = nullptr) const {
        Baseline b;
        float R = std::hypot(q.x, q.y);
        // Mild intrinsic triaxial elongation for Irregular dwarfs (LMC / NGC 4449 shape, never circular!)
        float R_prof = R;
        if (kind == GalaxyKind::Irregular) {
            float ct = std::cos(bar_turn), st = std::sin(bar_turn);
            float xb = q.x * ct - q.y * st;
            float yb = q.x * st + q.y * ct;
            R_prof = std::hypot(xb * 0.84f, yb * 1.24f);
        }
        Vec2 mid = middle_at(q.x, q.y);
        b.z_rel = q.z - mid.x;
        b.flare = mid.y;
        float az = std::fabs(b.z_rel) / b.flare;

        // Soft outer envelope (zero hard edge!)
        float outer = 1.0f - smoothstep(bounds * 0.72f, bounds, std::hypot(R_prof, q.z));
        if (outer <= 0.0f) return b;

        float hole = (gas_hole > 1.0f) ? std::exp(-gas_hole / std::max(R, 10.0f)) : 1.0f;
        float r_hi = gas_hi_mid * hole * radial_exp(R_prof, gas_hi_len);
        float r_h2 = gas_h2_mid * hole * radial_exp(R_prof, gas_h2_len);

        // Vertical profiles: Gaussian cold molecular layer (Ferriere 2001: 71-81 pc),
        // sech^2-like WNM HI layer (~230 pc FWHM), exponential WIM (~1200 pc, Haffner+ 2009).
        float zc = az / h_cold;
        float v_cold = std::exp(-0.5f * zc * zc);
        float zw = az / h_wnm;
        float ezw = std::exp(-zw);
        float v_wnm = (4.0f * ezw) / ((1.0f + ezw) * (1.0f + ezw)); // sech^2(zw/2)
        float v_wim = std::exp(-az / h_wim);

        b.n_cold = outer * (r_h2 * v_cold) / b.flare;
        float n_wnm = outer * (r_hi * v_wnm) / b.flare;
        b.n_gas = b.n_cold + n_wnm;
        b.n_wim = outer * (0.045f * r_hi * v_wim) / b.flare;

        // Dust metallicity gradient (-0.05 dex/kpc, clamped inside bar)
        float len_eff = std::max(R / disc_length, 1.4f);
        b.dust_z = metals * std::pow(10.0f, -0.12f * (len_eff - 3.0f));

        // Old disc stars (96% thin 300 pc, 4% thick 900 pc)
        float old_hole = (bar_density > 0.0f)
            ? (1.0f - std::exp(-std::pow(R / (0.55f * bar_end0), 1.7f))) : 1.0f;
        float old_col = old_disc_mid * old_hole * radial_exp(R_prof, disc_length);
        float v_old = 0.96f * std::exp(-az / h_old_thin) + 0.04f * std::exp(-az / h_old_thick);
        b.old_disc = outer * old_col * v_old / b.flare;

        // Baseline SFR density (follows molecular gas + nuclear core)
        float z_y = az / h_young;
        b.sfr_base = outer * sfr_scale * (r_h2 + 0.25f * r_hi) * std::exp(-z_y) / b.flare;

        if (ops) { ops->fma += 36; ops->div_sqrt += 8; ops->trans += 8; }
        return b;
    }
};
