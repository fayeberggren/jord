#pragma once
#include "octree.h"
#include <png.h>
#include <cstdio>
#include <thread>
#include <atomic>
#include <vector>

// Exact 1-ray-per-pixel front-to-back octree volumetric ray integrator + real star renderer
// (stars dimmed & reddened by the EXACT same voxel dust along the ray!) + Lupton asinh filmic stretch + PNG writer.

struct Camera {
    Vec3 pos = {0, 0, 20000.0f};
    Vec3 target = {0, 0, 0};
    Vec3 up_hint = {0, 1, 0};
    float fov_y_deg = 50.0f;
    float exposure = 1.0f;
    float asinh_soft = 0.08f; // Lupton asinh stretch softness (prevents bright bulge clipping!)
    float resolved_pc = 0.0f; // Distance where stars resolve to dots (0 = galaxy from outside, >0 = inside/close-up)
    bool draw_stars = false;  // Render discrete physical stars (background field + local cluster stars!)
    float star_scale = 1.0f;
    int star_count = 4500;
};

struct StarPoint {
    Vec3 pos;
    Vec3 color;   // linear RGB luminosity
    float radius_px;
};

// Trilinear sample inside a brick at normalized coordinate u in [0, 1]^3. O(1).
inline VoxelSample sample_brick_trilinear(const Brick& b, Vec3 u) {
    float fx = clampf(u.x, 0.0f, 1.0f) * float(BRICK_VOXELS);
    float fy = clampf(u.y, 0.0f, 1.0f) * float(BRICK_VOXELS);
    float fz = clampf(u.z, 0.0f, 1.0f) * float(BRICK_VOXELS);
    int ix = std::min(int(fx), BRICK_VOXELS - 1);
    int iy = std::min(int(fy), BRICK_VOXELS - 1);
    int iz = std::min(int(fz), BRICK_VOXELS - 1);
    float tx = fx - float(ix), ty = fy - float(iy), tz = fz - float(iz);

    auto mix_s = [](const VoxelSample& a, const VoxelSample& c, float t) -> VoxelSample {
        return {
            mixf(a.old_stars, c.old_stars, t),
            mixf(a.young_stars, c.young_stars, t),
            vmix(a.emit_rgb, c.emit_rgb, t),
            mixf(a.dust, c.dust, t),
            mixf(a.n_gas, c.n_gas, t)
        };
    };
    const auto* s = b.samples;
    auto c00 = mix_s(s[sample_idx(ix, iy, iz)],     s[sample_idx(ix+1, iy, iz)],     tx);
    auto c10 = mix_s(s[sample_idx(ix, iy+1, iz)],   s[sample_idx(ix+1, iy+1, iz)],   tx);
    auto c01 = mix_s(s[sample_idx(ix, iy, iz+1)],   s[sample_idx(ix+1, iy, iz+1)],   tx);
    auto c11 = mix_s(s[sample_idx(ix, iy+1, iz+1)], s[sample_idx(ix+1, iy+1, iz+1)], tx);
    return mix_s(mix_s(c00, c10, ty), mix_s(c01, c11, ty), tz);
}

// Ray-AABB intersection [t0, t1] with t0 >= 0. O(1).
inline bool ray_box(Vec3 ro, Vec3 inv_rd, Vec3 bmin, Vec3 bmax, float& t0, float& t1) {
    Vec3 a = (bmin - ro) * inv_rd;
    Vec3 b = (bmax - ro) * inv_rd;
    Vec3 en = vmin(a, b);
    Vec3 lv = vmax(a, b);
    t0 = std::max(std::max(en.x, en.y), std::max(en.z, 0.0f));
    t1 = std::min(lv.x, std::min(lv.y, lv.z));
    return t1 > t0;
}

// Integrate emission & RGB dust along a ray chord [t_enter, t_exit] through one leaf octant/brick
// using exact voxel-by-voxel 3D DDA (Amanatides-Woo) — NO ray marching steps skipped! O(voxels crossed <= 24).
inline void integrate_leaf_dda(
    const Brick& b,
    const GalaxyParams& gal,
    Vec3 ro, Vec3 rd, Vec3 inv_rd,
    float t_enter, float t_exit,
    float resolved_pc,
    Vec3& light,
    Vec3& trans
) {
    if (b.max_dust < 1e-8f && b.max_light < 1e-8f) return;
    float w = b.width / float(BRICK_VOXELS);
    float inv_B = 1.0f / b.width;

    // Exact voxel-by-voxel 3D DDA stepping through the brick's 8^3 grid!
    Vec3 p_start = (ro + rd * (t_enter + 1e-6f * w) - b.origin) / w;
    int vx = clampf(std::floor(p_start.x), 0.0f, float(BRICK_VOXELS - 1));
    int vy = clampf(std::floor(p_start.y), 0.0f, float(BRICK_VOXELS - 1));
    int vz = clampf(std::floor(p_start.z), 0.0f, float(BRICK_VOXELS - 1));

    int sx = (rd.x >= 0.0f) ? 1 : -1;
    int sy = (rd.y >= 0.0f) ? 1 : -1;
    int sz = (rd.z >= 0.0f) ? 1 : -1;

    float next_x = b.origin.x + float(vx + (sx > 0 ? 1 : 0)) * w;
    float next_y = b.origin.y + float(vy + (sy > 0 ? 1 : 0)) * w;
    float next_z = b.origin.z + float(vz + (sz > 0 ? 1 : 0)) * w;

    float tmx = (std::fabs(rd.x) > 1e-9f) ? (next_x - ro.x) * inv_rd.x : 1e30f;
    float tmy = (std::fabs(rd.y) > 1e-9f) ? (next_y - ro.y) * inv_rd.y : 1e30f;
    float tmz = (std::fabs(rd.z) > 1e-9f) ? (next_z - ro.z) * inv_rd.z : 1e30f;

    float tdx = (std::fabs(rd.x) > 1e-9f) ? std::fabs(w * inv_rd.x) : 1e30f;
    float tdy = (std::fabs(rd.y) > 1e-9f) ? std::fabs(w * inv_rd.y) : 1e30f;
    float tdz = (std::fabs(rd.z) > 1e-9f) ? std::fabs(w * inv_rd.z) : 1e30f;

    float t_cur = t_enter;
    for (int step = 0; step < 30; ++step) {
        float t_next = std::min(t_exit, std::min(tmx, std::min(tmy, tmz)));
        float ds = t_next - t_cur;
        if (ds > 1e-7f) {
            float t_mid = 0.5f * (t_cur + t_next);
            Vec3 u = (ro + rd * t_mid - b.origin) * inv_B;
            VoxelSample s = sample_brick_trilinear(b, u);

            // Dim unresolved stellar light where stars are close enough to resolve as dots (matches Jord glow.glsl!)
            float undr = (resolved_pc > 0.0f)
                ? (1.0f / (1.0f + std::pow(resolved_pc / std::max(t_mid, 1e-2f), 1.4f)))
                : 1.0f;

            // Physical emissivity (linear RGB per pc):
            // Realistic astrophysical surface brightness ratio:
            //   bright HII/SNR nebula skins (~16 mag/arcsec^2) are 50-500x brighter than
            //   diffuse unresolved disc starlight (~22 mag/arcsec^2), so space behind nebulae stays DEEP DARK!
            Vec3 j_rgb = gal.col_old * (s.old_stars * undr * 0.000056f)
                       + gal.col_young * (s.young_stars * undr * 0.00048f)
                       + s.emit_rgb * 0.36f;

            float tau_v = s.dust * ds;
            Vec3 tau_rgb = Spectrum::EXTINCTION_RGB * tau_v;
            // Exact Beer-Lambert analytic integration of constant emissivity & dust across chord ds:
            // integral_0^ds j * exp(-tau * s/ds) ds = j * ds * (1 - exp(-tau)) / tau
            Vec3 ex = {std::exp(-tau_rgb.x), std::exp(-tau_rgb.y), std::exp(-tau_rgb.z)};
            Vec3 fac = {
                (tau_rgb.x > 1e-4f) ? (1.0f - ex.x) / tau_rgb.x : (1.0f - 0.5f * tau_rgb.x),
                (tau_rgb.y > 1e-4f) ? (1.0f - ex.y) / tau_rgb.y : (1.0f - 0.5f * tau_rgb.y),
                (tau_rgb.z > 1e-4f) ? (1.0f - ex.z) / tau_rgb.z : (1.0f - 0.5f * tau_rgb.z)
            };
            light += trans * j_rgb * fac * ds;
            trans *= ex;
            if (trans.x < 9e-4f && trans.y < 9e-4f && trans.z < 9e-4f) return;
        }
        if (t_next >= t_exit - 1e-7f) break;
        t_cur = t_next;
        if (tmx <= tmy && tmx <= tmz) { vx += sx; tmx += tdx; }
        else if (tmy <= tmz)          { vy += sy; tmy += tdy; }
        else                          { vz += sz; tmz += tdz; }
        if (vx < 0 || vx >= BRICK_VOXELS || vy < 0 || vy >= BRICK_VOXELS || vz < 0 || vz >= BRICK_VOXELS) break;
    }
}

// Front-to-back octree traversal for ONE ray, integrating every crossed leaf voxel (or measuring dust up to max_dist).
// O(crossed_octree_voxels).
inline void trace_octree_ray(
    const CausalGasWorld& world,
    Vec3 ro, Vec3 rd,
    float max_dist,
    float resolved_pc,
    bool dust_only,
    Vec3& light,
    Vec3& trans
) {
    Vec3 inv_rd = {
        std::fabs(rd.x) > 1e-9f ? 1.0f / rd.x : (rd.x >= 0.0f ? 1e9f : -1e9f),
        std::fabs(rd.y) > 1e-9f ? 1.0f / rd.y : (rd.y >= 0.0f ? 1e9f : -1e9f),
        std::fabs(rd.z) > 1e-9f ? 1.0f / rd.z : (rd.z >= 0.0f ? 1e9f : -1e9f)
    };

    // Front-to-back octant order determined by ray direction sign bits!
    int flip_mask = (rd.x < 0.0f ? 1 : 0) | (rd.y < 0.0f ? 2 : 0) | (rd.z < 0.0f ? 4 : 0);

    struct Frame { int brick_idx; int oct_mask; float t0, t1; }; // oct_mask = -1 means whole brick
    Frame stack[96];
    int sp = 0;

    const Brick& root = world.pool[0];
    float rt0, rt1;
    if (!ray_box(ro, inv_rd, root.origin, root.origin + Vec3(root.width), rt0, rt1)) return;
    rt1 = std::min(rt1, max_dist);
    if (rt1 <= rt0) return;

    stack[sp++] = {0, -1, rt0, rt1};

    while (sp > 0) {
        if (trans.x < 9e-4f && trans.y < 9e-4f && trans.z < 9e-4f) break;
        Frame fr = stack[--sp];
        const Brick& b = world.pool[fr.brick_idx];

        if (fr.oct_mask >= 0) {
            // Leaf octant of brick b!
            if (dust_only) {
                Vec3 dummy_l(0.0f);
                integrate_leaf_dda(b, world.gal, ro, rd, inv_rd, fr.t0, fr.t1, 0.0f, dummy_l, trans);
            } else {
                integrate_leaf_dda(b, world.gal, ro, rd, inv_rd, fr.t0, fr.t1, resolved_pc, light, trans);
            }
            continue;
        }

        // Check if brick has ANY children
        bool has_any = false;
        for (int o = 0; o < 8; ++o) if (b.children[o] >= 0) { has_any = true; break; }
        if (!has_any) {
            if (dust_only) {
                Vec3 dummy_l(0.0f);
                integrate_leaf_dda(b, world.gal, ro, rd, inv_rd, fr.t0, fr.t1, 0.0f, dummy_l, trans);
            } else {
                integrate_leaf_dda(b, world.gal, ro, rd, inv_rd, fr.t0, fr.t1, resolved_pc, light, trans);
            }
            continue;
        }

        // Push octants in BACK-to-FRONT order onto LIFO stack so frontmost pops FIRST!
        float half_B = 0.5f * b.width;
        for (int step = 7; step >= 0; --step) {
            int oct = step ^ flip_mask;
            Vec3 omin = b.origin + Vec3((oct & 1) ? half_B : 0.0f, (oct & 2) ? half_B : 0.0f, (oct & 4) ? half_B : 0.0f);
            Vec3 omax = omin + Vec3(half_B);
            float ot0, ot1;
            if (!ray_box(ro, inv_rd, omin, omax, ot0, ot1)) continue;
            ot0 = std::max(ot0, fr.t0);
            ot1 = std::min(ot1, fr.t1);
            if (ot1 <= ot0) continue;
            int child = b.children[oct];
            if (child >= 0) {
                if (sp < 96) stack[sp++] = {child, -1, ot0, ot1};
            } else {
                if (sp < 96) stack[sp++] = {fr.brick_idx, oct, ot0, ot1};
            }
        }
    }
}

// Generate realistic discrete stars for a view:
//   1. OB cluster & protostars DIRECTLY at the centres of real procedural HII/SNR/Jet events in the octree!
//   2. Foreground & background Galactic field stars weighted by the galaxy's real stellar density!
// Every star is dimmed and reddened by exact 3D voxel dust along the ray from camera to star!
inline std::vector<StarPoint> generate_scene_stars(
    const CausalGasWorld& world,
    const Camera& cam,
    Vec3 cam_fwd, Vec3 cam_right, Vec3 cam_up,
    float tan_y, float aspect,
    float scene_span
) {
    std::vector<StarPoint> stars;
    if (!cam.draw_stars) return stars;

    // 1. Place real hot OB stars inside every HIIBlister / Superbubble / SNR(PWN) / Jet event in active bricks!
    std::vector<uint32_t> seen_ids;
    for (const auto& b : world.pool) {
        for (const auto& e : b.carry) {
            if (e.kind != EventKind::HIIBlister && e.kind != EventKind::Superbubble
                && e.kind != EventKind::SNR && e.kind != EventKind::Jet) continue;
            if (std::find(seen_ids.begin(), seen_ids.end(), e.id) != seen_ids.end()) continue;
            seen_ids.push_back(e.id);

            if (e.kind == EventKind::HIIBlister || e.kind == EventKind::Superbubble) {
                int n_ob = (e.kind == EventKind::HIIBlister) ? 12 : 6;
                for (int s = 0; s < n_ob; ++s) {
                    uint32_t hs = hash4(e.id, uint32_t(s), 0xBEEFu, 19u);
                    Vec3 dir = rand_unit_vec(hs, hash_u32(hs ^ 0x12345u));
                    float rad = e.radius * 0.22f * std::pow(u01(hash_u32(hs ^ 0x54321u)), 0.8f);
                    Vec3 sp = e.center + dir * rad;
                    float bright = (s < 3 ? 2.2f : 0.45f) * std::pow(u01(hash_u32(hs ^ 0x9999u)) + 0.18f, -0.65f);
                    Vec3 col = (s < 4) ? Vec3(0.70f, 0.85f, 1.00f) : Vec3(0.88f, 0.93f, 1.00f);
                    stars.push_back({sp, col * (bright * 0.35f * cam.star_scale), (s < 2) ? 1.55f : 0.95f});
                }
            } else if (e.kind == EventKind::SNR && (e.sub_flags & 1u)) {
                stars.push_back({e.center, Vec3(0.72f, 0.88f, 1.00f) * (2.2f * cam.star_scale), 1.4f});
            } else if (e.kind == EventKind::Jet) {
                stars.push_back({e.center, Vec3(1.00f, 0.65f, 0.32f) * (1.8f * cam.star_scale), 1.3f});
            }
        }
    }

    // 2. Field stars spread across the viewing frustum (foreground + through + behind nebula!)
    int n_field = cam.star_count;
    for (int i = 0; i < n_field; ++i) {
        uint32_t h = hash4(world.gal.seed ^ 0x7777u, uint32_t(i), 31u, 97u);
        float sx = s11(h) * tan_y * aspect * 1.05f;
        float sy = s11(hash_u32(h ^ 0x1357u)) * tan_y * 1.05f;
        Vec3 rd = normalize(cam_fwd + cam_right * sx + cam_up * sy);
        float u_d = u01(hash_u32(h ^ 0x2468u));
        float dist = scene_span * 0.25f * std::pow(180.0f, u_d);
        Vec3 sp = cam.pos + rd * dist;

        auto base = world.gal.undisturbed(sp);
        float dens = base.old_disc + world.gal.round_stars(sp, 50.0f);
        float accept = clampf(dens * 0.45f, 0.05f, 1.0f);
        if (u01(hash_u32(h ^ 0x9991u)) > accept) continue;

        float t_u = u01(hash_u32(h ^ 0xABCDu));
        Vec3 col;
        if (t_u < 0.08f)      col = {0.72f, 0.85f, 1.00f};
        else if (t_u < 0.28f) col = {0.95f, 0.96f, 1.00f};
        else if (t_u < 0.62f) col = {1.00f, 0.91f, 0.78f};
        else                  col = {1.00f, 0.74f, 0.50f};

        float mag_u = u01(hash_u32(h ^ 0xDEADu));
        float lum = 0.04f * std::pow(1.0f - 0.965f * mag_u, -1.6f) * cam.star_scale;
        lum = std::min(lum, 2.8f * cam.star_scale);
        float rpx = (lum > 1.0f * cam.star_scale) ? 1.25f : 0.78f;
        stars.push_back({sp, col * lum, rpx});
    }
    return stars;
}

// Strictly monotonic C^infinity hue-preserving astrophotography filmic curve!
// Preserves true velvety black deep space (dark toe), crisp saturated nebula & dust colours,
// and gentle highlight rolloff in bright nuclei & OB stars!
inline Vec3 tonemap_asinh(Vec3 rgb, float exposure, float softness) {
    rgb *= exposure;
    float m = std::max(rgb.x, std::max(rgb.y, rgb.z));
    if (m <= 1e-8f) return {0, 0, 0};
    // Crisp dark toe (keeps faint <0.04 sky truly velvety dark like Hubble/JWST!)
    float toe = (m * m) / (m + 0.095f);
    float s = std::log1p(toe / std::max(softness, 1e-3f));
    float mapped = s / (s + 2.25f);
    float desat = mapped * mapped * mapped * mapped * mapped * 0.26f;
    Vec3 out = vmix(rgb * (1.0f / m), Vec3(1.0f), desat) * mapped;
    auto to_srgb = [](float c) {
        c = clampf(c, 0.0f, 1.0f);
        return (c <= 0.0031308f) ? (12.92f * c) : (1.055f * std::pow(c, 1.0f / 2.4f) - 0.055f);
    };
    return {to_srgb(out.x), to_srgb(out.y), to_srgb(out.z)};
}

// Save RGB8 PNG using libpng. O(width * height).
inline bool write_png(const char* path, int W, int H, const std::vector<uint8_t>& rgb) {
    FILE* fp = std::fopen(path, "wb");
    if (!fp) return false;
    png_structp png = png_create_write_struct(PNG_LIBPNG_VER_STRING, nullptr, nullptr, nullptr);
    png_infop info = png_create_info_struct(png);
    if (!png || !info || setjmp(png_jmpbuf(png))) {
        if (png) png_destroy_write_struct(&png, &info);
        std::fclose(fp);
        return false;
    }
    png_init_io(png, fp);
    png_set_IHDR(png, info, W, H, 8, PNG_COLOR_TYPE_RGB, PNG_INTERLACE_NONE,
                 PNG_COMPRESSION_TYPE_DEFAULT, PNG_FILTER_TYPE_DEFAULT);
    png_write_info(png, info);
    std::vector<const png_byte*> rows(H);
    for (int y = 0; y < H; ++y) rows[y] = &rgb[size_t(y) * size_t(W) * 3];
    png_write_image(png, const_cast<png_bytepp>(rows.data()));
    png_write_end(png, nullptr);
    png_destroy_write_struct(&png, &info);
    std::fclose(fp);
    return true;
}

// Render full 1-ray-per-pixel image on 4 CPU threads (returns linear HDR buffer + writes sRGB PNG!).
inline std::vector<Vec3> render_image(
    const CausalGasWorld& world,
    const Camera& cam,
    int W, int H,
    float scene_span,
    const char* out_png_path
) {
    Vec3 fwd = normalize(cam.target - cam.pos);
    Vec3 right = normalize(cross(fwd, cam.up_hint));
    Vec3 up = cross(right, fwd);
    float tan_y = std::tan(0.5f * cam.fov_y_deg * PI_F / 180.0f);
    float aspect = float(W) / float(H);

    std::vector<Vec3> hdr(size_t(W) * size_t(H), Vec3(0.0f));

    // 1. Trace 1 ray per pixel through the exact octree on 4 threads!
    std::atomic<int> next_row{0};
    int n_threads = 4;
    std::vector<std::thread> workers;
    workers.reserve(n_threads);
    for (int t = 0; t < n_threads; ++t) {
        workers.emplace_back([&]() {
            while (true) {
                int y = next_row.fetch_add(1);
                if (y >= H) break;
                float ny = (1.0f - 2.0f * (float(y) + 0.5f) / float(H)) * tan_y;
                for (int x = 0; x < W; ++x) {
                    float nx = (2.0f * (float(x) + 0.5f) / float(W) - 1.0f) * tan_y * aspect;
                    Vec3 rd = normalize(fwd + right * nx + up * ny);
                    Vec3 light(0.0f), trans(1.0f);
                    trace_octree_ray(world, cam.pos, rd, 1e9f, cam.resolved_pc, false, light, trans);
                    hdr[size_t(y) * size_t(W) + size_t(x)] = light;
                }
            }
        });
    }
    for (auto& th : workers) th.join();

    // 2. Render physical discrete stars, dimmed and reddened by the EXACT same 3D voxel dust!
    if (cam.draw_stars) {
        auto stars = generate_scene_stars(world, cam, fwd, right, up, tan_y, aspect, scene_span);
        for (const auto& st : stars) {
            Vec3 rel = st.pos - cam.pos;
            float z_cam = dot(rel, fwd);
            if (z_cam <= 1e-3f) continue;
            float x_cam = dot(rel, right);
            float y_cam = dot(rel, up);
            float px = (0.5f + 0.5f * (x_cam / (z_cam * tan_y * aspect))) * float(W);
            float py = (0.5f - 0.5f * (y_cam / (z_cam * tan_y))) * float(H);
            if (px < -4.0f || px > float(W) + 4.0f || py < -4.0f || py > float(H) + 4.0f) continue;

            // Exact dust transmittance along the ray from camera to this star!
            float dist = length(rel);
            Vec3 rd = rel * (1.0f / dist);
            Vec3 dummy_l(0.0f), trans(1.0f);
            trace_octree_ray(world, cam.pos, rd, dist, 0.0f, true, dummy_l, trans);
            Vec3 app = st.color * trans; // dust reddens & dims the star!
            if (app.x + app.y + app.z < 1e-5f) continue;

            int rad_i = int(std::ceil(st.radius_px * 2.4f));
            int ix0 = std::max(0, int(px) - rad_i), ix1 = std::min(W - 1, int(px) + rad_i);
            int iy0 = std::max(0, int(py) - rad_i), iy1 = std::min(H - 1, int(py) + rad_i);
            float sig = 0.44f * st.radius_px;
            float inv2s2 = 0.5f / (sig * sig);
            for (int y = iy0; y <= iy1; ++y) {
                for (int x = ix0; x <= ix1; ++x) {
                    float dx = (float(x) + 0.5f) - px;
                    float dy = (float(y) + 0.5f) - py;
                    float r2 = dx * dx + dy * dy;
                    float w_psf = std::exp(-r2 * inv2s2) + (st.radius_px > 1.2f ? 0.03f / (1.0f + r2 * 0.9f) : 0.0f);
                    hdr[size_t(y) * size_t(W) + size_t(x)] += app * (w_psf * 0.95f);
                }
            }
        }
    }

    // 3. Tone-map and write PNG
    if (out_png_path) {
        std::vector<uint8_t> rgb(size_t(W) * size_t(H) * 3);
        for (size_t i = 0; i < hdr.size(); ++i) {
            Vec3 c = tonemap_asinh(hdr[i], cam.exposure, cam.asinh_soft);
            rgb[i * 3 + 0] = uint8_t(clampf(c.x * 255.0f + 0.5f, 0.0f, 255.0f));
            rgb[i * 3 + 1] = uint8_t(clampf(c.y * 255.0f + 0.5f, 0.0f, 255.0f));
            rgb[i * 3 + 2] = uint8_t(clampf(c.z * 255.0f + 0.5f, 0.0f, 255.0f));
        }
        write_png(out_png_path, W, H, rgb);
    }
    return hdr;
}
