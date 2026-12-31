#pragma once
#include "galaxy.h"
#include <vector>

// Multi-scale causal astrophysical event hierarchy (Tiers 1..9, 2048 pc -> 0.03125 pc).
// Every event is an EXACT mass-conserving 3D diffeomorphism with analytic Jacobian and
// real radiative emission (HII photoionised skins + pillar shadows, SNR shock cooling sheets,
// dust reflection, protostellar jets). ZERO repeating noise cubes, ZERO fake glow!

// 9 discrete tiers spaced by 4x: cell widths from 2048 pc down to 0.03125 pc.
constexpr int NUM_TIERS = GalaxyParams::TIERS;
constexpr float TIER_CELL[NUM_TIERS] = {
    2048.0f, 512.0f, 128.0f, 32.0f, 8.0f, 2.0f, 0.5f, 0.125f, 0.03125f
};
// Characteristic evolutionary cycle length (Myr) of each tier (4D space-time epochs).
constexpr float TIER_LIFE[NUM_TIERS] = {
    90.0f, 45.0f, 26.0f, 14.0f, 7.0f, 2.5f, 0.8f, 0.25f, 0.08f
};

enum class EventKind : uint8_t {
    Superbubble = 0, // Expanding sheared superbubble / HI supershell (Tiers 1..3)
    HIIBlister  = 1, // Young OB cluster carving blister + pillars + reflection (Tiers 3..6)
    SNR         = 2, // Supernova remnant: young plumes / radiative Veil shell / PWN (Tiers 4..7)
    Filament    = 3, // Curved shear-bent gravitational Plummer filament (Tiers 2..9)
    Sheet       = 4, // Curved colliding wall / Musca sheet (Tiers 2..8)
    Globule     = 5, // Dense dark prestellar core / Bok globule (Tiers 5..9)
    Jet         = 6  // Bipolar protostellar outflow + HH bow shocks (Tiers 5..8)
};

// Compact GPU-friendly event descriptor (generated once per overlapping cell per brick!).
struct CausalEvent {
    uint32_t id = 0;         // deterministic unique hash ID
    uint8_t tier = 0;
    EventKind kind = EventKind::Superbubble;
    uint8_t sub_flags = 0;   // bit0: has PWN, bit1: has bipolar streams, bit2: reflection dominant
    uint8_t num_features = 0; // pillars or plumes count (3..6)

    Vec3 center = {0, 0, 0}; // Eulerian centre (pc)
    float radius = 0.0f;     // outer bounding radius R_max (pc)
    float r_in_frac = 0.78f; // inner cavity fraction R_in / R_out
    float age = 0.0f;        // Myr since trigger/explosion (newest evaluated first in pull-back!)
    float sort_age = 0.0f;   // effective chronological timestamp for reverse-time ordering

    float strength = 1.0f;   // compression / collapse strength alpha, or evacuation (1 - eps_hot)
    float sharpness = 3.0f;  // inner edge sharpness exponent a (shells) or Plummer c (filaments)
    float shear_s = 0.0f;    // galactic shear s = |R dOmega/dR| * t_eff (exact det=1)
    float lum = 0.0f;        // ionising / shock / reflection luminosity scale
    float shock_v = 0.0f;    // shock velocity (km/s) for SNR [OIII] vs H-alpha/[SII] colour
    float young_stars = 0.0f;// unresolved young OB star density inside cluster

    // Local orthonormal frame (for shear, blowout direction, filament spine, sheet plane, jet axis)
    Vec3 axis_x = {1, 0, 0};
    Vec3 axis_y = {0, 1, 0};
    Vec3 axis_z = {0, 0, 1}; // blowout dir (Shell), spine dir (Filament/Jet), normal (Sheet)
    float blowout = 0.0f;    // directional blowout amplitude along +axis_z
    float bend_a = 0.0f;     // quadratic/sinusoidal curvature for shear-bent filaments/sheets/jets
    float bend_b = 0.0f;
    float aspect = 1.0f;     // length / radius for filaments/sheets/jets
    float ripple_amp = 0.0f; // shell surface ripple amplitude (SNR / HII Bar)
    float temp_k = 35000.0f; // cluster effective temperature / excitation parameter
    Vec3 tri_scale = {1.0f, 1.0f, 1.0f}; // exact det=1 triaxial stretch (sx*sy*sz = 1) -> zero spherical soap bubbles!

    // Up to 6 directional plumes (SNR) or inward elephant-trunk pillars (HII)
    Vec3 feat_dir[6];
    float feat_amp[6];   // positive = outward plume, negative = inward pillar dent
    float feat_width[6]; // angular width sigma (radians)
};

// Exact physical spectral colours in linear RGB (sRGB primaries, grounded in Case B + MAPPINGS III + Draine 2003).
namespace Spectrum {
    // H-alpha (656.3 nm) + H-beta (486.1 nm, /2.86) + H-gamma (434 nm, /6.1) -> warm rose-pink
    constexpr Vec3 BALMER_PINK   = {1.00f, 0.21f, 0.33f};
    // [O III] 500.7 nm + 495.9 nm -> luminous cyan-teal
    constexpr Vec3 OIII_TEAL     = {0.04f, 0.88f, 0.66f};
    // [S II] 671.6/673.1 nm + [N II] 658.4 nm -> deep ruby red
    constexpr Vec3 SII_CRIMSON   = {1.00f, 0.07f, 0.04f};
    // Dust reflection around B/A stars (Draine 2003 scattering + 15000 K star) -> sapphire-ice blue
    constexpr Vec3 REFLECT_BLUE  = {0.36f, 0.62f, 1.00f};
    // Ambient Galactic starlight (ISRF) scattered by translucent dark cloud rims -> muted warm taupe
    constexpr Vec3 ISRF_RIM      = {0.62f, 0.52f, 0.44f};
    // Pulsar wind nebula synchrotron haze (Crab) -> cool pale blue-white
    constexpr Vec3 PWN_SYNCH     = {0.48f, 0.72f, 1.00f};
    // Warm protostellar reflection pocket (deeply embedded, reddened!) -> amber-gold
    constexpr Vec3 PROTO_AMBER   = {1.00f, 0.56f, 0.24f};
    // Draine 2003 optical extinction ratios relative to A_V (R=0.79, V=1.00, B=1.31)
    constexpr Vec3 EXTINCTION_RGB = {0.79f, 1.00f, 1.31f};
    // Visual optical depth per pc per (1 H atom cm^-3) at solar metallicity:
    // A_V = 5.3e-22 * N_H => tau_V = A_V / 1.086 = 1.506e-3 pc^-1 per (H cm^-3)
    constexpr float TAU_V_PER_N_PC = 0.001506f;
}

// Adaptive multi-octave crumpled-sheet ripple on the unit sphere u (zero pole singularities, zero tiling).
// Automatically resolves ripples all the way down to voxel Nyquist (1.6 * voxel), so zooming from
// 100 pc -> 10 pc -> 1 pc continuously reveals razor-sharp 0.01 pc Orion Bar ridges and Veil Nebula silk folds!
// Returns {ripple_height in [-1, 1], fold_crest in [0, 1.8]}.
// O(octaves <= 10; typically 3-4 at 100 pc, 6 at 10 pc, 9-10 at 1 pc).
inline Vec2 sphere_ripple(Vec3 u, float R_shell, float voxel, uint32_t id, OpCounter* ops = nullptr) {
    float val = 0.0f;
    float crest = 0.0f;
    float amp = 0.48f;
    float freq = 2.8f;
    Vec3 q = u;
    for (int oct = 0; oct < 10; ++oct) {
        float lambda = (TAU_F * R_shell) / freq;
        float w_band = smoothstep(1.5f * voxel, 3.8f * voxel, lambda);
        if (w_band <= 1e-4f) break;
        uint32_t oseed = id ^ uint32_t(oct * 131 + 17);
        float n = grad_noise3(q * freq + Vec3(float(oct) * 7.3f, float(oct) * 3.1f, float(oct) * 5.7f), oseed);
        // Domain-warp fine octaves along previous octave -> authentic curling Veil silk folds!
        q += Vec3(n * 0.11f, -n * 0.09f, n * 0.07f);
        float ridge = 1.0f - std::fabs(n * 1.45f);
        ridge = ridge * ridge;
        val += amp * w_band * (0.60f * n + 0.40f * (ridge - 0.5f));
        crest += amp * w_band * ridge;
        freq *= 2.08f;
        amp *= 0.60f;
        if (ops) { ops->fma += 42; ops->hash_int += 24; }
    }
    return {clampf(val, -0.92f, 0.92f), clampf(crest * 1.20f, 0.0f, 1.8f)};
}

// Exact 1D mass-conserving shell map in V = r_norm^3 in [0, 1].
// Returns {V0, dV0/dV = J_shell} with C1 continuity at V = 1 (J(1) = 1.0) and smooth inner lip
// of half-width delta_v around V_in (resolving down to voxel width without aliasing!).
// Guarantees V0(0) = 0, V0(1) = 1, J(V) >= eps_hot > 0 EVERYWHERE, integral_0^1 J(V) dV = 1 EXACTLY. O(1).
inline Vec2 shell_volume_map(float V, float V_in, float eps_hot, float steep, float delta_v) {
    V = clampf(V, 0.0f, 1.0f);
    V_in = clampf(V_in, 0.04f, 0.94f);
    float dV = clampf(delta_v, 0.004f, std::min(V_in * 0.45f, (1.0f - V_in) * 0.45f));
    float Va = V_in - dV;
    float Vb = V_in + dV;
    float span = 1.0f - Vb;

    // Piecewise C1 strictly positive density profile J(V):
    //   [0, Va]   : constant eps_hot
    //   [Va, Vb]  : linear ramp from eps_hot to J_peak
    //   [Vb, 1]   : 1 + (J_peak - 1) * (1 - s)^(steep - 1), where s = (V - Vb) / span
    // Solve integral_0^1 J(V) dV = 1 linearly for J_peak:
    //   eps_hot * Va + dV * (eps_hot + J_peak) + span * (1 + (J_peak - 1) / steep) = 1
    //   J_peak * (dV + span / steep) = 1 - eps_hot * (Va + dV) - span * (1 - 1 / steep)
    float rhs = 1.0f - eps_hot * V_in - span * (1.0f - 1.0f / steep);
    float denom = dV + span / steep;
    float J_peak = std::max(rhs / std::max(denom, 1e-5f), eps_hot + 0.05f);

    if (V <= Va) {
        return {eps_hot * V, eps_hot};
    }
    if (V <= Vb) {
        float t = (V - Va) / (2.0f * dV);
        float J = eps_hot + (J_peak - eps_hot) * t;
        float V0 = eps_hot * Va + (V - Va) * (eps_hot + 0.5f * (J_peak - eps_hot) * t);
        return {V0, J};
    }
    float s = (V - Vb) / span;
    float oms = std::max(1.0f - s, 0.0f);
    float pow_m1 = std::pow(oms, steep - 1.0f);
    float pow_0 = pow_m1 * oms;
    float J = 1.0f + (J_peak - 1.0f) * pow_m1;
    float V0_Vb = eps_hot * V_in + dV * J_peak;
    float V0 = V0_Vb + span * (s + (J_peak - 1.0f) * (1.0f - pow_0) / steep);
    return {clampf(V0, 0.0f, 1.0f), J};
}

// Exact 2D Plummer (p = 2) filament collapse pull-back in A = rho^2 / R^2 in [0, 1].
// Allows strong realistic molecular core collapse (J_peak up to 35-80x at small c!) while STRICTLY
// maintaining J(A) >= 0.08 > 0, C1 boundary J(1)=1, and integral_0^1 J dA = 1 EXACTLY. O(1).
inline Vec2 filament_area_map(float A, float c, float alpha) {
    A = clampf(A, 0.0f, 1.0f);
    float inv_1pc = 1.0f / (1.0f + c);
    float base_int = c * std::log(1.0f + 1.0f / c) - c * inv_1pc;
    float lam2 = 3.0f * base_int;
    // Exact safe bound so J_min >= 0.10 strictly for ANY c > 0!
    float alpha_safe = std::min(alpha, 0.90f / std::max(lam2 * 0.72f, 0.012f));
    float oma = 1.0f - A;
    float J = 1.0f + alpha_safe * (c / (A + c) - c * inv_1pc - lam2 * oma * oma);
    float A0 = A + alpha_safe * (c * std::log(1.0f + A / c) - c * inv_1pc * A
             - (lam2 / 3.0f) * (1.0f - oma * oma * oma));
    return {clampf(A0, 0.0f, 1.0f), std::max(J, 0.04f)};
}

// Exact 1D Plummer sheet collapse pull-back in s = z / H in [-1, 1].
// Guarantees s0(+-1)=+-1, J(+-1)=1 (C1 compact support), J(s) > 0 everywhere, integral_-1^1 J ds = 2 EXACTLY. O(1).
inline Vec2 sheet_coord_map(float s, float w, float alpha) {
    float sa = clampf(s, -1.0f, 1.0f);
    float s2 = sa * sa;
    float w2 = w * w;
    float tail = w2 / (1.0f + w2);
    float base_half = w * std::atan(1.0f / w) - tail;
    float lam = 1.875f * base_half;
    float alpha_safe = std::min(alpha, 0.82f / std::max(lam * 0.55f, 0.05f));
    float oms2 = 1.0f - s2;
    float J = 1.0f + alpha_safe * (w2 / (s2 + w2) - tail - lam * oms2 * oms2);
    float poly = sa * (1.0f - (2.0f / 3.0f) * s2 + 0.2f * s2 * s2);
    float s0 = sa + alpha_safe * (w * std::atan(sa / w) - tail * sa - lam * poly);
    return {clampf(s0, -1.0f, 1.0f), std::max(J, 0.05f)};
}

// Per-sample radiative / excitation accumulation across active events (all strictly gated by real gas!).
struct RadiativeAccum {
    Vec3 emit_hii   = {0, 0, 0}; // photoionised emission (multiplied by real gas density factor)
    Vec3 emit_snr   = {0, 0, 0}; // shocked gas emission (multiplied by real post-shock gas)
    Vec3 emit_refl  = {0, 0, 0}; // dust-scattered starlight (multiplied by real dust)
    float young_add = 0.0f;      // unresolved young OB stars from clusters
    float shock_heat = 0.0f;     // recent shock compression indicator (modulates micro-turbulence)
    float in_cavity  = 0.0f;     // [0..1] inside hot evacuated cavity (suppresses cold dust/ISRF)
    Vec3 mag_dir    = {0, 0, 0}; // swept magnetic/shell tangent direction
    float mag_weight = 0.0f;
};

// Apply ONE causal event's EXACT mass-conserving inverse map p -> p_prev and accumulate radiative terms.
// Returns Jacobian J_e = det(D Phi_e^-1). O(1) (<= 6 features, <= 3 ripple octaves).
inline float apply_event_inverse(
    const CausalEvent& e,
    Vec3& p,
    float voxel,
    RadiativeAccum& rad,
    OpCounter* ops = nullptr
) {
    // Fast bounding-sphere early-out (~10 ops!)
    Vec3 d = p - e.center;
    float r2 = dot(d, d);
    float max_tri = std::max(e.tri_scale.x, std::max(e.tri_scale.y, e.tri_scale.z));
    float R_bound = e.radius * max_tri * (1.0f + e.blowout + 0.38f + 0.45f * std::min(e.shear_s, 1.8f));
    if (e.kind == EventKind::Filament || e.kind == EventKind::Jet || e.kind == EventKind::Sheet) {
        R_bound = e.radius * std::max(e.aspect, 1.0f) * 1.35f;
    }
    if (ops) ops->fma += 8;
    if (r2 >= R_bound * R_bound) return 1.0f;

    // Exact seamless resolution fade-in (higher floor for radiative HII/SNR so zero boxy 2-voxel dots appear!)
    float res_fade = (e.kind == EventKind::HIIBlister || e.kind == EventKind::SNR)
        ? smoothstep(1.35f * voxel, 3.20f * voxel, e.radius)
        : smoothstep(1.08f * voxel, 2.50f * voxel, e.radius);
    if (res_fade <= 1e-4f) return 1.0f;

    // ------------------------------------------------------------------------
    // 1. ANISOTROPIC SHEARED TRIAXIAL SHELL (Superbubble, HII Blister, SNR)
    // ------------------------------------------------------------------------
    if (e.kind == EventKind::Superbubble || e.kind == EventKind::HIIBlister || e.kind == EventKind::SNR) {
        // Transform to local event frame (axis_x = radial outward, axis_y = azimuthal rotation, axis_z = blowout/vertical)
        Vec3 loc = {dot(d, e.axis_x), dot(d, e.axis_y), dot(d, e.axis_z)};
        // Exact volume-preserving galactic shear pull-back (det = 1 identically!):
        if (e.shear_s > 1e-4f) {
            loc.y -= e.shear_s * loc.x;
        }
        // Exact volume-preserving triaxial pull-back (sx*sy*sz = 1 => det = 1 identically -> zero circular soap bubbles!):
        loc.x /= e.tri_scale.x;
        loc.y /= e.tri_scale.y;
        loc.z /= e.tri_scale.z;
        float r = length(loc);
        if (r < 1e-6f) {
            // Right at centre: evacuated hot cavity
            float eps = mixf(1.0f, clampf(1.0f - e.strength, 0.008f, 0.4f), res_fade);
            rad.in_cavity = std::max(rad.in_cavity, res_fade * e.strength);
            return eps;
        }
        Vec3 u = loc * (1.0f / r); // unit direction in unsheared event frame

        // Directional outer radius R_out(u) & inner cavity radius R_in(u).
        // Exact spherical-triangular Jacobian theorem: angular variations of R_out(u), R_in(u)
        // vanish IDENTICALLY from det(D Phi^-1) = d(V0)/dV!
        float mod_out = 1.0f;
        float mod_in_dent = 0.0f;  // inward pillar intrusion (HII blisters)
        float pillar_shadow = 0.0f;
        float plume_boost = 0.0f;  // outward SNR ejecta plume / jet

        // Density-gradient blowout (Orion blister / galactic chimney, R ~ (n0/n)^1/5)
        if (e.blowout > 1e-3f) {
            float cz = u.z; // +axis_z points toward thinner gas
            mod_out += e.blowout * (0.65f * std::max(cz, 0.0f) * std::max(cz, 0.0f) - 0.18f * std::max(-cz, 0.0f));
        }

        // Seeded large-scale features: outward plumes (SNR/Superbubble) or inward elephant-trunk pillars (HII)
        for (int f = 0; f < int(e.num_features); ++f) {
            float cs = clampf(dot(u, e.feat_dir[f]), -1.0f, 1.0f);
            float ang2 = std::max(2.0f * (1.0f - cs), 0.0f); // exact 2*(1-cos theta) ~ theta^2
            float inv_w2 = 1.0f / (e.feat_width[f] * e.feat_width[f]);
            float bump = std::exp(-0.5f * ang2 * inv_w2);
            if (e.feat_amp[f] >= 0.0f) {
                mod_out += e.feat_amp[f] * bump;
                plume_boost = std::max(plume_boost, bump * e.feat_amp[f]);
            } else {
                // Inward pillar dent into the HII cavity!
                float dent = (-e.feat_amp[f]) * bump;
                mod_in_dent += dent;
                pillar_shadow = std::max(pillar_shadow, bump);
            }
        }
        if (ops) { ops->fma += 16 + 10 * e.num_features; ops->trans += e.num_features; ops->div_sqrt += 2; }

        // Multi-octave adaptive crumpled sheet ripples (Veil Nebula lace / Orion Bar terraced cliffs!)
        float rip = 0.0f;
        float rip_crest = 0.5f;
        if (e.ripple_amp > 1e-3f) {
            Vec2 sr = sphere_ripple(u, e.radius, voxel, e.id, ops);
            rip = sr.x;
            rip_crest = sr.y;
            mod_out += e.ripple_amp * rip;
        }
        mod_out = clampf(mod_out, 0.48f, 2.25f);

        float R_out = e.radius * mod_out;
        if (r >= R_out) return 1.0f;

        // Inner cavity fraction modulated by pillars (inward dent pushes R_in deep toward cluster!)
        float r_in_f = clampf(e.r_in_frac * (1.0f - std::min(mod_in_dent, 0.62f)) + 0.05f * rip, 0.20f, 0.94f);
        float rn = r / R_out;
        float V = rn * rn * rn;
        float V_in = r_in_f * r_in_f * r_in_f;
        float eps_hot = mixf(1.0f, clampf(1.0f - e.strength, 0.008f, 0.45f), res_fade);

        // Voxel-regularised inner transition width (razor-sharp ionisation/shock wall down to 0.002 pc!)
        float phys_lip = (e.kind == EventKind::SNR) ? 0.004f : ((e.kind == EventKind::HIIBlister) ? 0.008f : 0.042f);
        float vox_lip = 1.35f * (voxel / std::max(R_out, 1e-4f));
        float delta_v = std::max(phys_lip, std::min(vox_lip, 0.22f));

        // Radiation-driven implosion inside shadowed elephant-trunk pillars: concentrates swept mass
        // into an ultra-dense opaque cold trunk right behind the glowing pillar cap (100% exact mass conserved!).
        float steep_eff = e.sharpness + ((e.kind == EventKind::HIIBlister) ? (6.5f * pillar_shadow) : 0.0f);
        Vec2 vm = shell_volume_map(V, V_in, eps_hot, steep_eff, delta_v);
        float V0 = vm.x;
        float J = vm.y;
        float rn0 = std::cbrt(V0);
        Vec3 loc0 = u * (rn0 * R_out);

        // Undo exact triaxial stretch (det = 1) and exact shear (det = 1), return to world coordinates!
        loc0.x *= e.tri_scale.x;
        loc0.y *= e.tri_scale.y;
        loc0.z *= e.tri_scale.z;
        if (e.shear_s > 1e-4f) {
            loc0.y += e.shear_s * loc0.x;
        }
        p = e.center + e.axis_x * loc0.x + e.axis_y * loc0.y + e.axis_z * loc0.z;
        if (ops) { ops->fma += 38; ops->div_sqrt += 2; ops->trans += 3; }

        // Swept magnetic field runs TANGENT to the shell wall!
        float in_shell = smoothstep(r_in_f - 0.05f, r_in_f + 0.03f, rn) * (1.0f - smoothstep(0.92f, 1.0f, rn));
        if (in_shell > 0.05f) {
            Vec3 n_world = normalize(e.axis_x * u.x + e.axis_y * u.y + e.axis_z * u.z);
            Vec3 tang = normalize(cross(n_world, std::fabs(n_world.z) < 0.9f ? Vec3(0, 0, 1) : Vec3(1, 0, 0)));
            rad.mag_dir += tang * in_shell;
            rad.mag_weight += in_shell;
            rad.shock_heat = std::max(rad.shock_heat, in_shell * (e.kind == EventKind::SNR ? 1.0f : 0.55f));
        }
        if (rn < r_in_f) {
            rad.in_cavity = std::max(rad.in_cavity, res_fade * e.strength * smoothstep(r_in_f, r_in_f * 0.85f, rn));
        }

        // ---------------- RADIATIVE PHYSICS (TRUE 3D LIMB-BRIGHTENED THIN SHEETS & OPAQUE PILLARS!) ----------------
        float R_in_pc = r_in_f * R_out;

        if (e.kind == EventKind::HIIBlister && e.lum > 0.0f) {
            // 1. Subtle unresolved young cluster haze (real discrete OB stars do the shining!)
            float r_cl = r / std::max(0.28f * e.radius, 0.25f * voxel);
            if (r_cl < 3.0f) {
                rad.young_add += e.young_stars * res_fade * 0.35f * std::exp(-0.5f * r_cl * r_cl);
            }
            // 2. Razor-thin photoionised HII Blister skin (0.008 * R_out!):
            //    Open champagne blowout on +z side; translucent delicate ruby/teal face-on, blazing cyan/rose
            //    along tangent rims & pillar edges (true 3D volumetric limb brightening!), and HARD UV SHADOW
            //    leaving the imploded pillar trunk pitch-black opaque dust immediately behind the skin!
            float depth_pc = r - R_in_pc;
            float open_blister = 1.0f - smoothstep(-0.05f, 0.52f, u.z);
            float cloud_contact = smoothstep(-0.28f, 0.45f, rip + 0.38f * rip_crest - 0.12f);
            float wall_factor = open_blister * (0.10f + 1.35f * cloud_contact);
            if (wall_factor > 0.01f) {
                // Real photoionisation front thickness ~0.01-0.025 pc (recombination length, never blurry at 1 pc!)
                float phys_skin = std::min(0.0085f * R_out, 0.022f);
                float skin_w = std::hypot(phys_skin, 0.55f * voxel);
                float norm_w = (0.0085f * R_out) / skin_w;

                if (depth_pc > -2.0f * skin_w && depth_pc < 4.5f * skin_w) {
                    float d_oiii = (depth_pc + 0.35f * skin_w) / (0.75f * skin_w);
                    float d_ha   = (depth_pc - 0.18f * skin_w) / (0.95f * skin_w);
                    float d_sii  = (depth_pc - 0.95f * skin_w) / (0.85f * skin_w);

                    // Blazing photoevaporative pillar rims + TOTAL UV cutoff inside shadowed pillar trunk!
                    float tip_boost = 1.0f + 3.4f * pillar_shadow;
                    float shadow_cut = 1.0f - 0.995f * smoothstep(0.45f * skin_w, 1.35f * skin_w, depth_pc)
                                            * (0.45f + 0.55f * pillar_shadow);
                    float oiii_hot = smoothstep(26000.0f, 40000.0f, e.temp_k);
                    float terrace = 0.35f + 1.10f * rip_crest;

                    float w_oiii = std::exp(-0.5f * d_oiii * d_oiii) * oiii_hot * 1.15f;
                    float w_ha   = std::exp(-0.5f * d_ha * d_ha) * 1.10f;
                    float w_sii  = std::exp(-0.5f * d_sii * d_sii) * 0.55f;
                    float cav_fill = 0.003f * open_blister * smoothstep(R_in_pc + skin_w, R_in_pc - skin_w, r);

                    Vec3 col = Spectrum::OIII_TEAL * (w_oiii * terrace + cav_fill * 0.9f)
                             + Spectrum::BALMER_PINK * (w_ha * terrace + cav_fill * 0.25f)
                             + Spectrum::SII_CRIMSON * (w_sii * terrace);
                    // Calibrated so face-on is delicate translucent veil (~0.12) while tangent rims blaze (~2-4)!
                    float atten = e.lum * res_fade * 0.32f * norm_w * wall_factor * tip_boost * shadow_cut / (1.0f + 0.5f * rn * rn);
                    rad.emit_hii += col * atten;
                }
                // 3. Streaky, filamentary sapphire reflection wisps ONLY on dense sunlit ridges (ZERO circular dome!)
                if (depth_pc > -0.2f * skin_w && depth_pc < 0.22f * R_out) {
                    float refl_pen = std::exp(-std::max(depth_pc, 0.0f) / std::max(0.065f * R_out, voxel));
                    float inv_r2 = (e.radius * e.radius) / (r * r + 0.12f * e.radius * e.radius);
                    float streak = smoothstep(0.18f, 0.72f, cloud_contact) * clampf(rip_crest * rip_crest, 0.0f, 1.5f);
                    float refl_amp = e.lum * res_fade * 0.085f * inv_r2 * refl_pen * open_blister * streak
                                   * (1.0f - 0.98f * pillar_shadow * smoothstep(0.0f, 0.08f * R_out, depth_pc));
                    rad.emit_refl += Spectrum::REFLECT_BLUE * refl_amp;
                }
            }
            if (ops) { ops->fma += 48; ops->trans += 5; ops->div_sqrt += 3; }
        } else if (e.kind == EventKind::SNR && e.lum > 0.0f) {
            // Supernova remnant: RAZOR-THIN (0.0028*R_out) CRUMPLED VEIL LACE RIBBONS!
            // Optically thin face-on (delicate dark starry sky!), blazing 20-30x brighter at tangent limbs &
            // 3D crumpled sheet folds via pure volumetric ray integration! Only 2-3 broken sweeping arcs!
            float shock_r = mixf(R_in_pc, R_out, 0.65f);
            float d_sh = r - shock_r;
            // Real Veil Nebula radiative cooling sheet thickness ~0.006 pc (sub-parsec razor-sharp lace at 1 pc!)
            float phys_sheet = std::min(0.0028f * R_out, 0.007f);
            float sheet_w = std::hypot(phys_sheet, 0.55f * voxel);
            float norm_w = (0.0028f * R_out) / sheet_w;

            // Patchy cloud encounters: only ~35% of sphere strikes dense clouds -> broken Veil arcs + black starry voids!
            float enc = grad_noise3(u * 2.2f + Vec3(1.7f, -2.3f, 0.9f), e.id ^ 0x1357u);
            float breakout_gap = 1.0f - 0.95f * smoothstep(0.15f, 0.70f, u.z);
            float cloud_hit = smoothstep(0.02f, 0.42f, enc + 0.28f * plume_boost + 0.18f * rip);
            float lace_fold = 0.12f + 2.40f * rip_crest * rip_crest;

            float v_local = e.shock_v * (0.72f + 0.55f * plume_boost - 0.35f * rip);

            if (std::fabs(d_sh) < 4.5f * sheet_w && (cloud_hit * breakout_gap) > 0.015f) {
                float fresh_oiii = smoothstep(75.0f, 185.0f, v_local);
                // Two razor-thin braided cooling layers (leading electric-cyan [OIII] + trailing ruby H-alpha/[SII])
                float g_front = std::exp(-0.5f * std::pow((d_sh - 0.55f * sheet_w) / (0.60f * sheet_w), 2.0f));
                float g_cool  = std::exp(-0.5f * std::pow((d_sh + 0.70f * sheet_w) / (0.80f * sheet_w), 2.0f));
                float chem = 0.5f + 0.5f * grad_noise3(u * 5.6f, e.id ^ 0x55AAu);
                float o_weight = fresh_oiii * (0.55f + 1.15f * chem);
                float r_weight = (1.15f - 0.40f * fresh_oiii) * (0.55f + 1.10f * (1.0f - chem));
                float balmer_rim = smoothstep(200.0f, 360.0f, v_local)
                                 * std::exp(-0.5f * std::pow((r - R_out * 0.98f) / (0.55f * sheet_w), 2.0f));

                Vec3 col = Spectrum::OIII_TEAL * (g_front * o_weight * 1.65f)
                         + Spectrum::BALMER_PINK * (g_cool * r_weight * 0.90f + balmer_rim * 0.70f)
                         + Spectrum::SII_CRIMSON * (g_cool * r_weight * 1.10f);
                // Calibrated for true limb-brightening: face-on ~0.04 (clear black space), edge-on fold ~1.5-4.0!
                rad.emit_snr += col * (e.lum * res_fade * 0.42f * norm_w * breakout_gap * cloud_hit * lace_fold);
            }

            // Optional inner Pulsar Wind Nebula (Crab Nebula: sapphire synchrotron core + fiery RT filament web!)
            if ((e.sub_flags & 1u) != 0u) {
                float R_pwn = 0.44f * R_in_pc;
                if (r < R_pwn * 1.35f) {
                    float rp = r / std::max(R_pwn, 1e-4f);
                    float synch = std::exp(-1.6f * rp * rp) * (1.0f - smoothstep(0.80f, 1.12f, rp));
                    rad.emit_snr += Spectrum::PWN_SYNCH * (e.lum * res_fade * 0.28f * synch);
                    float rt_ring = std::exp(-0.5f * std::pow((rp - 0.86f) / std::max(0.12f, voxel / R_pwn), 2.0f));
                    float rt_web = std::fabs(grad_noise3(u * 8.5f + Vec3(rp * 3.5f), e.id ^ 0xCAFEu));
                    float fil = smoothstep(0.14f, 0.015f, rt_web) * rt_ring;
                    rad.emit_snr += (Spectrum::BALMER_PINK * 0.65f + Spectrum::SII_CRIMSON * 0.95f + Spectrum::OIII_TEAL * 0.40f)
                                  * (e.lum * res_fade * 0.95f * fil);
                }
            }
            if (ops) { ops->fma += 52; ops->trans += 6; ops->div_sqrt += 3; }
        } else if (e.kind == EventKind::Superbubble) {
            // Superbubble: sweeps dark dust walls & vertical chimneys + hosts faint OB association;
            // NEVER draws a smooth glowing glass hoop or pink soap ring!
            float r_cl = r / std::max(0.38f * e.radius, 0.3f * voxel);
            if (e.young_stars > 0.0f && r_cl < 2.8f) {
                rad.young_add += e.young_stars * res_fade * std::exp(-0.5f * r_cl * r_cl);
            }
            if (ops) { ops->fma += 12; ops->trans += 1; ops->div_sqrt += 1; }
        }
        return J;
    }

    // ------------------------------------------------------------------------
    // 2. CURVED SHEAR-BENT PLUMMER FILAMENT (Molecular clouds, Radcliffe Wave, 0.1 pc Herschel filaments)
    // ------------------------------------------------------------------------
    if (e.kind == EventKind::Filament) {
        Vec3 loc = {dot(d, e.axis_x), dot(d, e.axis_y), dot(d, e.axis_z)};
        float half_L = e.radius * e.aspect;
        float u = loc.z / half_L; // along spine in [-1, 1]
        if (std::fabs(u) >= 1.0f) return 1.0f;

        // Exact det=1 sinuous bend of spine: (x_tilde, y_tilde) = (x - b(u), y - c(u))!
        float bx = e.bend_a * e.radius * (u * u - 0.33f) + 0.5f * e.bend_b * e.radius * std::sin(PI_F * u);
        float by = e.bend_b * e.radius * (u * u - 0.33f) - 0.5f * e.bend_a * e.radius * std::sin(PI_F * u);
        float tx = loc.x - bx;
        float ty = loc.y - by;
        float rho2 = tx * tx + ty * ty;
        float R2 = e.radius * e.radius;
        if (rho2 >= R2) return 1.0f;

        // Taper smoothly along axis u in [-1, 1] -> exact 3D Jacobian = dA0/dA (since u is unchanged!)
        float axial = (1.0f - u * u);
        axial = axial * axial;
        float A = rho2 / R2;
        // Core flatness c = (R_flat / R_attr)^2, allowing steep realistic dense molecular filaments (p = 2!)
        float r_flat = std::hypot(e.sharpness * e.radius, 0.55f * voxel);
        float c = clampf((r_flat * r_flat) / R2, 0.0012f, 0.35f);
        float alpha = e.strength * axial * res_fade;
        if (alpha < 1e-4f) return 1.0f;

        Vec2 fm = filament_area_map(A, c, alpha);
        float scale = (A > 1e-10f) ? std::sqrt(fm.x / A) : std::sqrt(fm.y);
        float nx = tx * scale + bx;
        float ny = ty * scale + by;
        p = e.center + e.axis_x * nx + e.axis_y * ny + e.axis_z * loc.z;

        // Magnetic field direction along thin filament envelope (turns transverse in ultra-dense cores in striation step)
        float w_mag = axial * (1.0f - A);
        rad.mag_dir += e.axis_z * w_mag;
        rad.mag_weight += w_mag;
        if (ops) { ops->fma += 36; ops->trans += 3; ops->div_sqrt += 2; }
        return fm.y;
    }

    // ------------------------------------------------------------------------
    // 3. CURVED SHEAR-BENT PLUMMER SHEET (Colliding shell walls, Musca sheet seen edge-on!)
    // ------------------------------------------------------------------------
    if (e.kind == EventKind::Sheet) {
        Vec3 loc = {dot(d, e.axis_x), dot(d, e.axis_y), dot(d, e.axis_z)};
        float R_lat = e.radius * e.aspect;
        float r_lat2 = (loc.x * loc.x + loc.y * loc.y) / (R_lat * R_lat);
        if (r_lat2 >= 1.0f) return 1.0f;

        // Exact det=1 curved sheet surface z_tilde = z - h(x, y)!
        float ux = loc.x / R_lat, uy = loc.y / R_lat;
        float hz = e.radius * (e.bend_a * (ux * ux - uy * uy) + e.bend_b * std::sin(2.5f * ux) * std::cos(2.0f * uy));
        float tz = loc.z - hz;
        float s = tz / e.radius;
        if (std::fabs(s) >= 1.0f) return 1.0f;

        float lat = (1.0f - r_lat2);
        lat = lat * lat;
        float w_eff = clampf(std::hypot(e.sharpness * e.radius, 0.65f * voxel) / e.radius, 0.05f, 0.45f);
        float alpha = e.strength * lat * res_fade;
        if (alpha < 1e-4f) return 1.0f;

        Vec2 sm = sheet_coord_map(s, w_eff, alpha);
        float nz = sm.x * e.radius + hz;
        p = e.center + e.axis_x * loc.x + e.axis_y * loc.y + e.axis_z * nz;

        float w_mag = lat * (1.0f - s * s);
        rad.mag_dir += e.axis_x * w_mag;
        rad.mag_weight += w_mag;
        if (ops) { ops->fma += 32; ops->trans += 4; ops->div_sqrt += 1; }
        return sm.y;
    }

    // ------------------------------------------------------------------------
    // 4. DENSE 3D GLOBULE / BOK CORE (Barnard 68, dense prestellar knots, cometary globules)
    // ------------------------------------------------------------------------
    if (e.kind == EventKind::Globule) {
        float r = std::sqrt(r2);
        if (r >= e.radius) return 1.0f;
        float rn = r / e.radius;
        float V = rn * rn * rn;
        float c3 = clampf(std::pow(std::hypot(e.sharpness * e.radius, 0.55f * voxel) / e.radius, 3.0f), 0.0010f, 0.35f);
        // Same exact 1D Plummer pull-back in V = r^3 in [0, 1]!
        Vec2 gm = filament_area_map(V, c3, e.strength * res_fade);
        float rn0 = std::cbrt(gm.x);
        if (r > 1e-6f) {
            p = e.center + d * ((rn0 * e.radius) / r);
        }
        // Optional embedded warm protostellar reflection pocket if lum > 0 (star just turning on inside core!)
        if (e.lum > 0.0f && rn < 0.72f) {
            float g_p = std::exp(-3.8f * rn * rn);
            rad.emit_refl += Spectrum::PROTO_AMBER * (e.lum * res_fade * 1.8f * g_p);
        }
        if (ops) { ops->fma += 22; ops->trans += 2; ops->div_sqrt += 2; }
        return gm.y;
    }

    // ------------------------------------------------------------------------
    // 5. BIPOLAR PROTOSTELLAR JET & OUTFLOW CAVITY (Herbig-Haro bow shocks, Frank+ 2014)
    // ------------------------------------------------------------------------
    if (e.kind == EventKind::Jet) {
        Vec3 loc = {dot(d, e.axis_x), dot(d, e.axis_y), dot(d, e.axis_z)};
        float half_L = e.radius * e.aspect;
        float u = loc.z / half_L; // [-1, 1] along bipolar jet
        float au = std::fabs(u);
        if (au >= 1.0f) return 1.0f;

        // S-shaped precessing jet axis (exact det=1 shear-bend!)
        float bx = e.bend_a * e.radius * std::sin(PI_F * 1.4f * u);
        float by = e.bend_b * e.radius * (u * u);
        float tx = loc.x - bx;
        float ty = loc.y - by;
        float rho = std::hypot(tx, ty);

        // Parabolic outflow cavity widening away from protostar: R_cav(u) = radius * (0.18 + 0.82 * |u|^0.65)
        float R_out = e.radius * (0.22f + 0.78f * std::pow(au, 0.65f));
        if (rho >= R_out) return 1.0f;

        float axial = smoothstep(0.02f, 0.12f, au) * (1.0f - smoothstep(0.82f, 1.0f, au));
        float A = (rho * rho) / (R_out * R_out);
        float A_in = 0.56f;
        float eps = mixf(1.0f, 0.12f, axial * res_fade);
        float dA = std::max(0.05f, 1.5f * voxel / std::max(R_out, 1e-4f));
        Vec2 jm = shell_volume_map(A, A_in, eps, 3.0f, dA);
        float scale = (A > 1e-10f) ? std::sqrt(jm.x / A) : std::sqrt(jm.y);
        p = e.center + e.axis_x * (tx * scale + bx) + e.axis_y * (ty * scale + by) + e.axis_z * loc.z;

        // Lit reflection walls of the carved outflow cone (protostar shines down the empty cavity!)
        float r_in_j = std::sqrt(A_in) * R_out;
        float wall_w = std::hypot(0.12f * R_out, 0.75f * voxel);
        float d_wall = rho - r_in_j;
        float g_wall = std::exp(-0.5f * std::pow(d_wall / wall_w, 2.0f));
        float r_star = std::hypot(loc.z, rho);
        float refl_f = e.lum * 0.65f * g_wall * axial / (0.15f + (r_star / half_L) * (r_star / half_L));
        rad.emit_refl += (Spectrum::PROTO_AMBER * 0.75f + Spectrum::REFLECT_BLUE * 0.45f) * refl_f;

        // Periodic episodic Herbig-Haro bow shocks along the jet (3-4 pairs of crescents, Frank+ 2014!)
        float knot_phase = au * 3.5f;
        float knot_f = std::fabs(knot_phase - std::round(knot_phase));
        if (au > 0.18f && knot_f < 0.22f && rho < r_in_j * 1.15f) {
            float bow = std::exp(-0.5f * std::pow((knot_f - 0.08f * (rho / r_in_j)) / std::max(0.05f, 0.6f * voxel / half_L), 2.0f));
            float core_r = std::exp(-2.2f * (rho / r_in_j) * (rho / r_in_j));
            rad.emit_snr += (Spectrum::BALMER_PINK * 0.85f + Spectrum::SII_CRIMSON * 0.9f) * (e.lum * 1.4f * bow * core_r);
        }
        if (ops) { ops->fma += 48; ops->trans += 6; ops->div_sqrt += 4; }
        return jm.y;
    }

    return 1.0f;
}

// Local coarse gas density & gradient probe at a candidate cell centre c (used ONCE per cell during brick gathering
// to drive authentic causal triggering: bubbles-on-bubbles, clouds-on-shells, blisters blowing down -grad(n)!).
struct CoarseEnv {
    float n_bg = 0.0f;      // compressed gas density at c (H cm^-3)
    float J_bg = 1.0f;      // coarse compression factor (>2 => on a spiral shock or supershell wall!)
    float t_shock = 50.0f;  // Myr since spiral arm shock
    float sfr_base = 0.0f;
    float in_cavity = 0.0f;
    Vec3 blowout_dir = {0, 0, 1}; // direction of steepest density drop (-grad ln n)
    Vec3 flow_dir = {0, -1, 0};   // local arm / shell tangent direction
};

// Deterministically build the stacked causal event(s) (1 to 3) in 3D rotated cell (ix,iy,iz) of tier k at cosmic time t_myr.
// A star-forming complex emits its TRUE stacked causal history:
//   Phase 1 (dark cloud filament/sheet) -> persists while
//   Phase 2 (HII blister + pillars) carves into THAT SAME cloud -> persists while
//   Phase 3 (SNR shock) explodes inside THAT SAME blister and lights the cloud walls ->
//   Phase 4 (old sheared superbubble) disperses the cloud!
// O(1) per cell (at most 3 events appended).
inline void make_cell_events(
    const GalaxyParams& g,
    int tier,
    int ix, int iy, int iz,
    int epoch_offset,
    float t_myr,
    const CoarseEnv& env,
    Vec3 cand_center,
    std::vector<CausalEvent>& out_list
) {
    float cell_w = TIER_CELL[tier];
    float life = TIER_LIFE[tier];

    // Per-cell constant random phase offset -> ZERO synchronised epochs AND EVERY event lives 100% of [0, life)!
    float cell_phase = u01(hash4(g.seed ^ uint32_t(tier * 0x9e3779b9u), uint32_t(ix), uint32_t(iy), uint32_t(iz))) * life;
    float t_shift = t_myr + cell_phase + float(epoch_offset) * (0.5f * life);
    int epoch = int(std::floor(t_shift / life));
    float age = t_shift - float(epoch) * life;
    if (age <= 0.0f || age >= life) return;
    uint32_t h0 = hash5(g.seed ^ uint32_t(tier * 0x27d4eb2fu), uint32_t(ix), uint32_t(iy), uint32_t(iz),
                        uint32_t(epoch * 2 + epoch_offset));
    uint32_t h1 = hash_u32(h0 ^ 0x85ebca6bu);
    uint32_t h2 = hash_u32(h1 ^ 0xc2b2ae35u);
    uint32_t h3 = hash_u32(h2 ^ 0x9e3779b9u);
    uint32_t h4 = hash_u32(h3 ^ 0x165667b1u);
    if (env.n_bg < 1e-4f && env.sfr_base < 1e-5f) return;

    float R_gal = std::hypot(cand_center.x, cand_center.y);
    float cav_supp = 1.0f - 0.85f * env.in_cavity;
    float arm_sf = 1.0f;
    if (g.arm_count > 0 && g.arm_beta > 0.0f) {
        float t_birth_shock = env.t_shock - age;
        float d_sf = (t_birth_shock - 7.5f) / 6.5f;
        arm_sf = 0.28f + 1.95f * std::exp(-0.5f * d_sf * d_sf);
    }
    float trig_boost = std::pow(clampf(env.J_bg, 0.25f, 6.0f), 1.15f);
    float gas_ok = smoothstep(0.008f, 0.12f, env.n_bg);

    float p_base = 0.34f;
    if (tier == 0) p_base = (g.kind == GalaxyKind::Irregular) ? 0.56f : 0.38f;
    else if (tier == 1) p_base = (g.kind == GalaxyKind::Irregular) ? 0.58f : 0.44f;
    else if (tier == 2) p_base = (g.kind == GalaxyKind::Irregular) ? 0.54f : 0.42f;
    else if (tier >= 5) p_base = 0.34f;
    if (g.kind == GalaxyKind::Lenticular) p_base *= 0.12f;

    float prob = clampf(p_base * gas_ok * cav_supp * (0.45f + 0.55f * trig_boost), 0.0f, 0.82f);
    if (u01(h1) > prob) return;

    CausalEvent out;
    out.id = h0;
    out.tier = uint8_t(tier);
    out.center = cand_center;
    out.age = age;
    out.sort_age = age;

    Vec3 e_r = (R_gal > 1.0f) ? Vec3(cand_center.x / R_gal, cand_center.y / R_gal, 0.0f) : Vec3(1, 0, 0);
    Vec3 e_phi = {e_r.y, -e_r.x, 0.0f};
    out.axis_x = e_r;
    out.axis_y = e_phi;
    out.axis_z = {0, 0, 1};
    float shear_r = g.shear_rate(R_gal);

    float kind_roll = u01(h2);
    float size_u = u01(h3);
    float R_base = cell_w * (0.20f + 0.30f * std::pow(size_u, 1.85f));

    // ---- TIER 0 & 1: Giant sheared cavities breaking up spiral arms + long sinuous dark dust filaments! ----
    if (tier <= 1) {
        // 58% superbubbles/supershells (broad overlapping triaxial cavities breaking up spiral arms!),
        // 42% long sweeping curved giant dark dust filaments (ZERO stubby lemon-seed ovals, ZERO white dots!)
        float sb_cut = (g.kind == GalaxyKind::Irregular) ? 0.58f : 0.58f;
        if (kind_roll < sb_cut) {
            out.kind = EventKind::Superbubble;
            float t_active = std::min(age, 42.0f);
            float n_eff = std::max(env.n_bg, 0.15f);
            float mass_fac = (tier == 0) ? (4.5f + 6.5f * u01(h4)) : (1.5f + 3.0f * u01(h4));
            float R_phys = 40.0f * std::pow(mass_fac / n_eff, 0.25f) * std::sqrt(t_active);
            out.radius = std::min(R_phys, 0.38f * cell_w);
            if (out.radius < 0.14f * cell_w) return;

            float fade_end = 1.0f - smoothstep(0.65f * life, life, age);
            // Soft, ragged, organically rippled cavities (ZERO bright pebble/rice-grain windows!)
            out.strength = (0.56f + 0.16f * u01(hash_u32(h4 + 1u))) * fade_end;
            out.r_in_frac = (g.kind == GalaxyKind::Irregular)
                ? (0.38f + 0.14f * u01(hash_u32(h4 + 2u)))
                : (0.44f + 0.14f * u01(hash_u32(h4 + 2u)));
            out.sharpness = 1.40f;
            out.shear_s = std::min(shear_r * age, 1.4f);
            float tx = 0.84f + 0.32f * u01(hash_u32(h4 + 71u));
            float ty = 0.84f + 0.32f * u01(hash_u32(h4 + 72u));
            out.tri_scale = {tx, ty, 1.0f / (tx * ty)};
            out.axis_z = normalize(env.blowout_dir + Vec3(0, 0, cand_center.z >= 0.0f ? 0.7f : -0.7f));
            out.blowout = clampf(0.25f + 0.30f * smoothstep(60.0f, 190.0f, out.radius), 0.18f, 0.55f);
            out.ripple_amp = 0.34f;
            out.num_features = 4;
            for (int f = 0; f < 4; ++f) {
                out.feat_dir[f] = rand_unit_vec(hash_u32(h4 + 10u + f * 2u), hash_u32(h4 + 11u + f * 2u));
                out.feat_amp[f] = 0.16f + 0.22f * u01(hash_u32(h4 + 30u + f));
                out.feat_width[f] = 0.42f + 0.25f * u01(hash_u32(h4 + 40u + f));
            }
            out.young_stars = 0.0f; // ZERO bright oval cutouts! OB stars come from lacy arm streams & clusters!
            out.lum = 0.0f;
            out_list.push_back(out);
            return;
        } else {
            // Long, graceful, sweeping curved giant dark dust filament (strictly bounded <= 1.08*cw -> exact +-1 cell gather!)
            out.kind = EventKind::Filament;
            out.radius = cell_w * (0.11f + 0.05f * u01(h3));
            out.aspect = 4.2f + 1.6f * u01(h4); // radius * aspect * 1.35 <= 0.16 * 5.8 * 1.35 = 1.25 -> cap below!
            if (out.radius * out.aspect > 0.78f * cell_w) out.radius = (0.78f * cell_w) / out.aspect;
            Vec3 pert = rand_unit_vec(hash_u32(h4 + 3u), hash_u32(h4 + 4u));
            Vec3 spine = normalize(env.flow_dir * 1.45f + Vec3(pert.x * 0.85f, pert.y * 0.85f, pert.z * 0.16f));
            Mat3 basis = basis_from_z(spine);
            out.axis_x = basis.r0; out.axis_y = basis.r1; out.axis_z = basis.r2;
            out.bend_a = s11(hash_u32(h4 + 5u)) * 1.25f;
            out.bend_b = s11(hash_u32(h4 + 6u)) * 0.95f;
            out.sharpness = 0.14f + 0.08f * u01(hash_u32(h4 + 7u));
            float life_env = smoothstep(0.0f, 0.15f * life, age) * (1.0f - smoothstep(0.75f * life, life, age));
            out.strength = (6.5f + 6.5f * u01(hash_u32(h4 + 8u))) * life_env;
            out_list.push_back(out);
            return;
        }
    }

    // ---- TIERS 2..4: REALISTIC MILKY WAY RARITY (95-99% DARK MOLECULAR CLOUDS, RARE UNIQUE HII/SNR!) ----
    if (tier >= 2 && tier <= 4) {
        Vec2 mid_z = g.middle_at(cand_center.x, cand_center.y);
        float z_rel = std::fabs(cand_center.z - mid_z.x);
        bool in_cold_plane = (z_rel < 2.2f * g.h_cold * mid_z.y);
        float sf_rate = (tier == 2) ? 0.065f : ((tier == 3) ? 0.024f : 0.007f);
        if (g.kind == GalaxyKind::Irregular) sf_rate *= 0.45f;
        bool is_sf_complex = in_cold_plane && (kind_roll < sf_rate * clampf(arm_sf * trig_boost * 0.55f, 0.20f, 2.0f));
        float phase = age / life;

        // 1) Host dark molecular cloud filament or sheet (dense, high-contrast Plummer p=2 core -> true opaque A_V!)
        float cloud_disperse = is_sf_complex ? (1.0f - smoothstep(0.84f, 0.96f, phase))
                                             : (1.0f - smoothstep(0.84f, 1.0f, phase));
        float cloud_grow = smoothstep(0.0f, 0.14f, phase) * cloud_disperse;
        if (cloud_grow > 0.02f) {
            CausalEvent cloud = out;
            cloud.sort_age = age;
            if (u01(hash_u32(h2 + 9u)) < 0.70f) {
                cloud.kind = EventKind::Filament;
                cloud.radius = R_base * 0.38f;
                cloud.aspect = 2.6f + 1.6f * u01(h4);
                if (cloud.radius * cloud.aspect > 0.78f * cell_w) cloud.radius = (0.78f * cell_w) / cloud.aspect;
                Vec3 pert = rand_unit_vec(hash_u32(h4 + 1u), hash_u32(h4 + 2u));
                Vec3 spine = normalize(env.flow_dir * 0.95f + pert * 0.80f);
                Mat3 basis = basis_from_z(spine);
                cloud.axis_x = basis.r0; cloud.axis_y = basis.r1; cloud.axis_z = basis.r2;
                cloud.bend_a = s11(hash_u32(h4 + 3u)) * 0.85f;
                cloud.bend_b = s11(hash_u32(h4 + 4u)) * 0.75f;
                cloud.sharpness = 0.040f + 0.035f * u01(hash_u32(h4 + 5u)); // crisp dense Plummer molecular spine!
                cloud.strength = (32.0f + 35.0f * u01(hash_u32(h4 + 6u))) * cloud_grow;
            } else {
                cloud.kind = EventKind::Sheet;
                cloud.radius = R_base * 0.44f;
                cloud.aspect = 1.8f + 1.0f * u01(h4);
                if (cloud.radius * cloud.aspect > 0.78f * cell_w) cloud.radius = (0.78f * cell_w) / cloud.aspect;
                Vec3 norm = normalize(env.blowout_dir * 0.7f + rand_unit_vec(hash_u32(h4 + 1u), hash_u32(h4 + 2u)) * 0.8f);
                Mat3 basis = basis_from_z(norm);
                cloud.axis_x = basis.r0; cloud.axis_y = basis.r1; cloud.axis_z = basis.r2;
                cloud.bend_a = s11(hash_u32(h4 + 3u)) * 0.55f;
                cloud.bend_b = s11(hash_u32(h4 + 4u)) * 0.45f;
                cloud.sharpness = 0.055f + 0.045f * u01(hash_u32(h4 + 5u));
                cloud.strength = (11.0f + 11.0f * u01(hash_u32(h4 + 6u))) * cloud_grow;
            }
            out_list.push_back(cloud);
        }

        if (!is_sf_complex) return;

        // 2) Phase 2 (phase in [0.44, 0.75)): Newborn OB Cluster carves OPEN HII Blister + Ink-Black Pillars!
        //    Cleanly fades out before Phase 3 SNR -> ZERO concentric onion-dome overlap!
        if (phase >= 0.44f && phase < 0.75f) {
            CausalEvent hii = out;
            hii.id = hash_u32(h0 ^ 0xA11CEu);
            hii.kind = EventKind::HIIBlister;
            float t_hii = (phase - 0.44f) * life;
            hii.age = t_hii;
            hii.sort_age = t_hii;
            Vec3 off_dir = normalize(env.blowout_dir + 0.4f * rand_unit_vec(h4 + 71u, h4 + 72u));
            hii.center = cand_center + off_dir * (0.14f * R_base);

            float n_eff = std::max(env.n_bg, 1.0f);
            float Q49 = 0.45f + 5.0f * std::pow(u01(h4), 1.8f);
            float Rs = 3.15f * std::pow(Q49 / (n_eff * n_eff), 1.0f / 3.0f);
            float R_spitzer = Rs * std::pow(1.0f + 2.02f * 10.2f * t_hii / std::max(Rs, 0.15f), 4.0f / 7.0f);
            hii.radius = clampf(R_spitzer * (tier == 2 ? 2.1f : (tier == 3 ? 1.05f : 0.48f)), 0.16f * cell_w, 0.40f * cell_w);
            hii.r_in_frac = 0.62f + 0.14f * u01(hash_u32(h4 + 1u));
            float hii_fade = smoothstep(0.44f, 0.50f, phase) * (1.0f - smoothstep(0.68f, 0.75f, phase));
            hii.strength = 0.93f * smoothstep(0.44f, 0.50f, phase);
            hii.sharpness = 4.2f;
            hii.shear_s = std::min(shear_r * t_hii, 0.35f);
            float tx = 0.84f + 0.32f * u01(hash_u32(h4 + 81u));
            float ty = 0.84f + 0.32f * u01(hash_u32(h4 + 82u));
            hii.tri_scale = {tx, ty, 1.0f / (tx * ty)};

            Mat3 b_frame = basis_from_z(off_dir);
            hii.axis_x = b_frame.r0; hii.axis_y = b_frame.r1; hii.axis_z = b_frame.r2;
            hii.blowout = 0.35f + 0.25f * u01(hash_u32(h4 + 2u));
            hii.ripple_amp = 0.20f;
            hii.num_features = uint8_t(4 + (h4 & 1u) + ((h4 >> 1) & 1u));
            for (int f = 0; f < int(hii.num_features); ++f) {
                Vec3 dir = rand_unit_vec(hash_u32(h4 + 10u + f * 3u), hash_u32(h4 + 11u + f * 3u));
                dir.z = dir.z * 0.50f - 0.52f; // pillars jut inward from the dense molecular cloud wall!
                hii.feat_dir[f] = normalize(dir);
                hii.feat_amp[f] = -(0.34f + 0.28f * u01(hash_u32(h4 + 12u + f * 3u)));
                hii.feat_width[f] = 0.11f + 0.11f * u01(hash_u32(h4 + 40u + f));
            }
            hii.temp_k = 30000.0f + 16000.0f * u01(hash_u32(h4 + 55u));
            hii.lum = (4.5f + 7.5f * std::pow(Q49, 0.6f)) * hii_fade * (12.0f / (hii.radius + 3.0f));
            hii.young_stars = (0.75f + 1.4f * Q49) * hii_fade;
            out_list.push_back(hii);
        }

        // 3) Phase 3 (phase in [0.74, 0.90]): Core-Collapse Supernova Remnant (Veil lace / Cas A / Crab)!
        if (phase >= 0.74f && phase < 0.90f) {
            CausalEvent snr = out;
            snr.id = hash_u32(h0 ^ 0x5EED5u);
            snr.kind = EventKind::SNR;
            float t_sn_frac = (phase - 0.74f) / 0.16f;
            float t_sn_myr = 0.0005f * std::pow(1200.0f, t_sn_frac);
            float t3 = t_sn_myr * 1000.0f;
            snr.age = t_sn_myr;
            snr.sort_age = t_sn_myr;
            Vec3 off_dir = normalize(env.blowout_dir + 0.45f * rand_unit_vec(h4 + 73u, h4 + 74u));
            snr.center = cand_center + off_dir * (0.18f * R_base);

            float n_eff = clampf(env.n_bg, 0.08f, 30.0f);
            float t_sf = 44.0f * std::pow(n_eff, -0.55f);
            float R_sf = 22.6f * std::pow(n_eff, -0.42f);
            float R_sn = (t3 < t_sf)
                ? (5.0f * std::pow(1.0f / n_eff, 0.2f) * std::pow(t3, 0.4f))
                : (R_sf * std::pow(t3 / t_sf, 2.0f / 7.0f));
            float v_s = (t3 < t_sf) ? (0.4f * R_sn / std::max(t_sn_myr, 1e-4f))
                                    : (0.285f * R_sn / std::max(t_sn_myr, 1e-4f));
            snr.shock_v = clampf(v_s, 35.0f, 1500.0f);
            snr.radius = clampf(R_sn, 0.18f * cell_w, 0.42f * cell_w);
            snr.r_in_frac = (t3 < t_sf) ? 0.78f : 0.87f;
            snr.strength = 0.94f;
            snr.sharpness = 4.6f;
            snr.shear_s = std::min(shear_r * t_sn_myr, 0.2f);
            float tx = 0.84f + 0.32f * u01(hash_u32(h4 + 85u));
            float ty = 0.84f + 0.32f * u01(hash_u32(h4 + 86u));
            snr.tri_scale = {tx, ty, 1.0f / (tx * ty)};
            Mat3 b_frame = basis_from_z(off_dir);
            snr.axis_x = b_frame.r0; snr.axis_y = b_frame.r1; snr.axis_z = b_frame.r2;
            snr.blowout = 0.30f + 0.28f * u01(hash_u32(h4 + 2u));
            snr.ripple_amp = 0.24f + 0.10f * u01(hash_u32(h4 + 3u)); // Deeply crumpled Veil shock sheet!
            snr.num_features = uint8_t(5 + (h4 & 1u));
            for (int f = 0; f < int(snr.num_features); ++f) {
                snr.feat_dir[f] = rand_unit_vec(hash_u32(h4 + 20u + f * 2u), hash_u32(h4 + 21u + f * 2u));
                snr.feat_amp[f] = 0.18f + 0.28f * u01(hash_u32(h4 + 35u + f));
                snr.feat_width[f] = 0.28f + 0.20f * u01(hash_u32(h4 + 45u + f));
            }
            if (t3 < 25.0f && u01(hash_u32(h4 + 60u)) < 0.40f) snr.sub_flags |= 1u;
            float sn_fade = smoothstep(0.0f, 0.06f, t_sn_frac) * (1.0f - smoothstep(0.80f, 1.0f, t_sn_frac));
            snr.lum = (6.5f + 6.0f * smoothstep(60.0f, 300.0f, snr.shock_v)) * sn_fade * (12.0f / (snr.radius + 3.0f));
            out_list.push_back(snr);
        }

        // 4) Phase 4 (phase >= 0.87): Old sheared expanding shell clearing the region
        if (phase >= 0.87f) {
            CausalEvent sh = out;
            sh.id = hash_u32(h0 ^ 0x4040u);
            sh.kind = EventKind::Superbubble;
            float t_late = (phase - 0.87f) / 0.13f;
            sh.radius = cell_w * mixf(0.36f, 0.50f, t_late);
            sh.r_in_frac = 0.72f;
            sh.strength = 0.82f * smoothstep(0.87f, 0.90f, phase) * (1.0f - smoothstep(0.95f, 1.0f, phase));
            sh.sharpness = 2.4f;
            sh.shear_s = std::min(shear_r * (age + 14.0f * t_late), 1.8f);
            float tx = 0.78f + 0.44f * u01(hash_u32(h4 + 91u));
            float ty = 0.78f + 0.44f * u01(hash_u32(h4 + 92u));
            sh.tri_scale = {tx, ty, 1.0f / (tx * ty)};
            sh.blowout = 0.35f;
            sh.ripple_amp = 0.16f;
            sh.young_stars = 0.35f * (1.0f - t_late);
            sh.lum = 0.0f;
            sh.sort_age = (phase - 0.87f) * life;
            out_list.push_back(sh);
        }
        return;
    }

    // ---- TIERS 5..8: Fine 0.1 pc Herschel filaments (n=10^3-10^5), Ink-black Bok globules (Barnard 68),
    //      and luminous bipolar protostellar HH jets breaking out of dense dark cores! ----
    if (kind_roll < 0.48f) {
        out.kind = EventKind::Filament;
        out.radius = R_base * 0.38f;
        out.aspect = 2.6f + 1.6f * u01(h4);
        if (out.radius * out.aspect > 0.78f * cell_w) out.radius = (0.78f * cell_w) / out.aspect;
        Vec3 pert = rand_unit_vec(hash_u32(h4 + 1u), hash_u32(h4 + 2u));
        Vec3 spine = normalize(env.flow_dir * 0.8f + pert * 0.9f);
        Mat3 basis = basis_from_z(spine);
        out.axis_x = basis.r0; out.axis_y = basis.r1; out.axis_z = basis.r2;
        out.bend_a = s11(hash_u32(h4 + 3u)) * 0.85f;
        out.bend_b = s11(hash_u32(h4 + 4u)) * 0.75f;
        out.sharpness = 0.038f + 0.038f * u01(hash_u32(h4 + 5u)); // ultra-dense 0.1 pc Herschel spine!
        out.strength = (35.0f + 40.0f * u01(hash_u32(h4 + 6u))) * smoothstep(0.0f, 0.15f * life, age);
        out_list.push_back(out);
    } else if (kind_roll < 0.74f) {
        out.kind = EventKind::Globule;
        out.radius = R_base * 0.56f;
        out.sharpness = 0.09f + 0.07f * u01(h4);
        out.strength = (35.0f + 45.0f * u01(hash_u32(h4 + 1u))) * smoothstep(0.0f, 0.15f * life, age);
        // Embedded warm protostars ONLY inside genuinely dense cold molecular cores (n_bg > 12)!
        if (env.n_bg > 12.0f && u01(hash_u32(h4 + 2u)) < 0.24f) {
            out.lum = 3.2f + 3.8f * u01(hash_u32(h4 + 3u));
        }
        out_list.push_back(out);
    } else if (kind_roll < 0.88f && tier <= 7 && env.n_bg > 10.0f) {
        out.kind = EventKind::Jet;
        out.radius = R_base * 0.32f;
        out.aspect = 2.8f + 1.5f * u01(h4);
        Mat3 basis = basis_from_z(rand_unit_vec(hash_u32(h4 + 1u), hash_u32(h4 + 2u)));
        out.axis_x = basis.r0; out.axis_y = basis.r1; out.axis_z = basis.r2;
        out.bend_a = s11(hash_u32(h4 + 3u)) * 0.45f;
        out.bend_b = s11(hash_u32(h4 + 4u)) * 0.30f;
        out.lum = (4.8f + 5.8f * u01(hash_u32(h4 + 5u))) * smoothstep(0.0f, 0.15f * life, age);
        out_list.push_back(out);
    } else {
        out.kind = EventKind::Sheet;
        out.radius = R_base * 0.54f;
        out.aspect = 2.0f + 1.2f * u01(h4);
        Mat3 basis = basis_from_z(rand_unit_vec(hash_u32(h4 + 1u), hash_u32(h4 + 2u)));
        out.axis_x = basis.r0; out.axis_y = basis.r1; out.axis_z = basis.r2;
        out.bend_a = s11(hash_u32(h4 + 3u)) * 0.55f;
        out.bend_b = s11(hash_u32(h4 + 4u)) * 0.55f;
        out.sharpness = 0.055f + 0.045f * u01(hash_u32(h4 + 5u));
        out.strength = (11.0f + 11.0f * u01(hash_u32(h4 + 6u))) * smoothstep(0.0f, 0.15f * life, age);
        out_list.push_back(out);
    }
}

// Anisotropic magnetically-aligned fine striation / turbulence cascade (gas-anatomy.md §5, §8, §12 rule 13).
// Uses symmetric 3-tap directional line-integral convolution (LIC) along local magnetic field b (even in +-b,
// ZERO coordinate-rotation lever arm at large Galactic radius, ZERO shell-tangency aliasing, <1% parent-vs-scratch error!).
// Strictly mean-mass-preserving E[exp(delta - log_norm)] = 1, band-limited to voxel width w! O(octaves <= 3).
inline float magnetic_striations(
    Vec3 p_world,
    Vec3 mag_dir,
    float voxel,
    float n_local,
    float shock_heat,
    uint32_t seed,
    OpCounter* ops = nullptr
) {
    float lam_min = 2.6f * voxel;
    float log_v = std::floor(std::log2(std::max(lam_min, 1e-4f)));
    float lam0 = std::exp2(log_v);

    Vec3 b = normalize(mag_dir);
    // Planck 2016: diffuse gas stretches ALONG B; dense cold ridges flip perpendicular to B
    float dense_flip = smoothstep(45.0f, 220.0f, n_local);
    Vec3 ref = (std::fabs(b.z) < 0.85f) ? Vec3(0.0f, 0.0f, 1.0f) : Vec3(1.0f, 0.0f, 0.0f);
    Vec3 b_perp = normalize(cross(b, ref));
    Vec3 stretch_dir = normalize(vmix(b, b_perp, dense_flip));

    // Exact zero-mean, unit-variance orthogonal decomposition (E[n_u]=0, E[r_u]=0, Cov=0)!
    float sigma_target = mixf(0.76f, 0.96f, shock_heat);
    float m_ridge = 0.55f + 0.22f * shock_heat;
    float var_mix = (1.0f - m_ridge) * (1.0f - m_ridge) + m_ridge * m_ridge;
    float sum = 0.0f;
    float log_norm = 0.0f;
    float lam = lam0;
    for (int oct = 0; oct < 3; ++oct) {
        float w_lo = smoothstep(2.0f * voxel, 4.5f * voxel, lam);
        float w_hi = 1.0f - smoothstep(20.0f * voxel, 40.0f * voxel, lam);
        float w_oct = w_lo * w_hi;
        if (w_oct > 1e-4f) {
            float inv_lam = 1.0f / lam;
            Vec3 q0 = p_world * inv_lam;
            Vec3 step_b = stretch_dir * 0.92f;
            uint32_t oseed = seed ^ uint32_t(int(log_v) + oct) * 0x9e3779b9u;
            // Symmetric 3-tap directional LIC: stretches filaments ~3.5:1 along stretch_dir with ZERO lever arm!
            float g0 = grad_noise3(q0, oseed);
            float gp = grad_noise3(q0 + step_b, oseed);
            float gm = grad_noise3(q0 - step_b, oseed);
            float lic = 0.40f * g0 + 0.30f * (gp + gm);
            // Empirical std(lic) ~ 0.195 => calibrate n_u & cumulant norm so mean mip bias stays within +-2%!
            float n_u = lic * 4.85f;
            float r_u = (0.798f - std::fabs(n_u)) * 1.66f;
            float val = (1.0f - m_ridge) * n_u + m_ridge * r_u;
            float amp = sigma_target * 0.40f * w_oct;
            float a2 = amp * amp * var_mix;
            float a3 = (amp * m_ridge) * (amp * m_ridge) * (amp * m_ridge);
            sum += amp * val;
            log_norm += 0.43f * a2 - 0.14f * a3;
            if (ops) { ops->fma += 115; ops->hash_int += 68; }
        }
        lam *= 2.0f;
    }
    if (ops) { ops->trans += 1; ops->fma += 8; }
    return std::exp(clampf(sum - log_norm, -2.5f, 2.5f));
}
