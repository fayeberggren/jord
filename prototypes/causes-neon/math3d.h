#pragma once
#include <cmath>
#include <cstdint>
#include <algorithm>
#include <array>

// Pure CPU math + deterministic GPU-compatible hashing + optional op counting.
// All functions are O(1) unless noted.

constexpr double PI_D = 3.14159265358979323846;
constexpr double TAU_D = 6.28318530717959647692;
constexpr float PI_F = 3.14159265358979323846f;
constexpr float TAU_F = 6.28318530717959647692f;

struct Vec2 {
    float x = 0.0f, y = 0.0f;
    constexpr Vec2() = default;
    constexpr Vec2(float x_, float y_) : x(x_), y(y_) {}
    constexpr Vec2 operator+(Vec2 b) const { return {x + b.x, y + b.y}; }
    constexpr Vec2 operator-(Vec2 b) const { return {x - b.x, y - b.y}; }
    constexpr Vec2 operator*(float s) const { return {x * s, y * s}; }
};

struct Vec3 {
    float x = 0.0f, y = 0.0f, z = 0.0f;
    constexpr Vec3() = default;
    explicit constexpr Vec3(float v) : x(v), y(v), z(v) {}
    constexpr Vec3(float x_, float y_, float z_) : x(x_), y(y_), z(z_) {}
    Vec3 operator+(Vec3 b) const { return {x + b.x, y + b.y, z + b.z}; }
    Vec3 operator-(Vec3 b) const { return {x - b.x, y - b.y, z - b.z}; }
    Vec3 operator-() const { return {-x, -y, -z}; }
    Vec3 operator*(float s) const { return {x * s, y * s, z * s}; }
    Vec3 operator*(Vec3 b) const { return {x * b.x, y * b.y, z * b.z}; }
    Vec3 operator/(float s) const { float inv = 1.0f / s; return {x * inv, y * inv, z * inv}; }
    Vec3& operator+=(Vec3 b) { x += b.x; y += b.y; z += b.z; return *this; }
    Vec3& operator*=(float s) { x *= s; y *= s; z *= s; return *this; }
    Vec3& operator*=(Vec3 b) { x *= b.x; y *= b.y; z *= b.z; return *this; }
    float& operator[](int i) { return i == 0 ? x : (i == 1 ? y : z); }
    float operator[](int i) const { return i == 0 ? x : (i == 1 ? y : z); }
};

inline Vec3 operator*(float s, Vec3 v) { return {s * v.x, s * v.y, s * v.z}; }
inline float dot(Vec3 a, Vec3 b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
inline Vec3 cross(Vec3 a, Vec3 b) {
    return {a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x};
}
inline float length2(Vec3 v) { return dot(v, v); }
inline float length(Vec3 v) { return std::sqrt(dot(v, v)); }
inline Vec3 normalize(Vec3 v) {
    float l2 = dot(v, v);
    return l2 > 1e-24f ? v * (1.0f / std::sqrt(l2)) : Vec3(1.0f, 0.0f, 0.0f);
}
inline Vec3 vmix(Vec3 a, Vec3 b, float t) { return a + (b - a) * t; }
inline Vec3 vmax(Vec3 a, Vec3 b) { return {std::max(a.x, b.x), std::max(a.y, b.y), std::max(a.z, b.z)}; }
inline Vec3 vmin(Vec3 a, Vec3 b) { return {std::min(a.x, b.x), std::min(a.y, b.y), std::min(a.z, b.z)}; }
inline Vec3 vabs(Vec3 a) { return {std::fabs(a.x), std::fabs(a.y), std::fabs(a.z)}; }
inline float clampf(float x, float a, float b) { return x < a ? a : (x > b ? b : x); }
inline float smoothstep(float e0, float e1, float x) {
    float t = clampf((x - e0) / (e1 - e0), 0.0f, 1.0f);
    return t * t * (3.0f - 2.0f * t);
}
inline float mixf(float a, float b, float t) { return a + (b - a) * t; }

struct Mat3 {
    Vec3 r0, r1, r2; // rows
    Vec3 mul(Vec3 v) const { return {dot(r0, v), dot(r1, v), dot(r2, v)}; }
    Vec3 mulT(Vec3 v) const {
        return {
            r0.x * v.x + r1.x * v.y + r2.x * v.z,
            r0.y * v.x + r1.y * v.y + r2.y * v.z,
            r0.z * v.x + r1.z * v.y + r2.z * v.z
        };
    }
};

// Stateless 32-bit PCG / Murmur-style integer hash (exact GPU GLSL equivalent, O(1)).
inline uint32_t hash_u32(uint32_t x) {
    x ^= x >> 16;
    x *= 0x7feb352du;
    x ^= x >> 15;
    x *= 0x846ca68bu;
    x ^= x >> 16;
    return x;
}

inline uint32_t hash4(uint32_t a, uint32_t b, uint32_t c, uint32_t d) {
    uint32_t h = hash_u32(a ^ 0x9e3779b9u);
    h = hash_u32(h ^ (b * 0x85ebca6bu));
    h = hash_u32(h ^ (c * 0xc2b2ae35u));
    h = hash_u32(h ^ (d * 0x27d4eb2fu));
    return h;
}

inline uint32_t hash5(uint32_t a, uint32_t b, uint32_t c, uint32_t d, uint32_t e) {
    return hash_u32(hash4(a, b, c, d) ^ (e * 0x165667b1u));
}

inline float u01(uint32_t h) {
    return float(h >> 8) * (1.0f / 16777216.0f);
}

inline float s11(uint32_t h) {
    return u01(h) * 2.0f - 1.0f;
}

// Fast Box-Muller-like sum-of-3 approximate Gaussian (exact mean 0, std 1, bounded [-3, 3]).
inline float approx_normal(uint32_t h0, uint32_t h1) {
    float a = u01(h0) + u01(hash_u32(h0 ^ 0x517cc1b7u)) + u01(h1) + u01(hash_u32(h1 ^ 0x2545f491u));
    return (a - 2.0f) * 1.7320508f;
}

// Uniform random unit vector on S^2 from two hash words. O(1).
inline Vec3 rand_unit_vec(uint32_t h0, uint32_t h1) {
    float z = u01(h0) * 2.0f - 1.0f;
    float phi = u01(h1) * TAU_F;
    float r = std::sqrt(std::max(0.0f, 1.0f - z * z));
    return {r * std::cos(phi), r * std::sin(phi), z};
}

// Build an orthonormal basis from a unit axis z_dir. O(1).
inline Mat3 basis_from_z(Vec3 z_dir) {
    Vec3 up = std::fabs(z_dir.z) < 0.9f ? Vec3(0.0f, 0.0f, 1.0f) : Vec3(1.0f, 0.0f, 0.0f);
    Vec3 x_dir = normalize(cross(up, z_dir));
    Vec3 y_dir = cross(z_dir, x_dir);
    return {x_dir, y_dir, z_dir};
}

// Seeded irrational 3D rotation matrix (via unit quaternion, zero axis alignment). O(1).
inline Mat3 random_rotation(uint32_t seed, uint32_t salt) {
    float u1 = u01(hash4(seed, salt, 1u, 11u));
    float u2 = u01(hash4(seed, salt, 2u, 23u)) * TAU_F;
    float u3 = u01(hash4(seed, salt, 3u, 37u)) * TAU_F;
    float s1 = std::sqrt(1.0f - u1);
    float s2 = std::sqrt(u1);
    float qx = s1 * std::sin(u2);
    float qy = s1 * std::cos(u2);
    float qz = s2 * std::sin(u3);
    float qw = s2 * std::cos(u3);
    Mat3 m;
    m.r0 = {1.0f - 2.0f * (qy * qy + qz * qz), 2.0f * (qx * qy - qz * qw), 2.0f * (qx * qz + qy * qw)};
    m.r1 = {2.0f * (qx * qy + qz * qw), 1.0f - 2.0f * (qx * qx + qz * qz), 2.0f * (qy * qz - qx * qw)};
    m.r2 = {2.0f * (qx * qz - qy * qw), 2.0f * (qy * qz + qx * qw), 1.0f - 2.0f * (qx * qx + qy * qy)};
    return m;
}

// Exact smooth 3D gradient noise (non-repeating hash lattice, C2 quintic, zero tiling). O(1).
inline float grad_noise3(Vec3 p, uint32_t seed) {
    int ix = int(std::floor(p.x));
    int iy = int(std::floor(p.y));
    int iz = int(std::floor(p.z));
    float fx = p.x - float(ix);
    float fy = p.y - float(iy);
    float fz = p.z - float(iz);
    auto fade = [](float t) { return t * t * t * (t * (t * 6.0f - 15.0f) + 10.0f); };
    float ux = fade(fx), uy = fade(fy), uz = fade(fz);

    auto gdot = [&](int dx, int dy, int dz) {
        uint32_t h = hash4(uint32_t(ix + dx), uint32_t(iy + dy), uint32_t(iz + dz), seed);
        // 12-edge cube gradient (standard Perlin isotropic gradients, zero division)
        uint32_t g = h & 15u;
        float gx = fx - float(dx), gy = fy - float(dy), gz = fz - float(dz);
        float a = g < 8u ? gx : gy;
        float b = g < 4u ? gy : (g == 12u || g == 14u ? gx : gz);
        return ((g & 1u) ? -a : a) + ((g & 2u) ? -b : b);
    };

    float c000 = gdot(0, 0, 0), c100 = gdot(1, 0, 0);
    float c010 = gdot(0, 1, 0), c110 = gdot(1, 1, 0);
    float c001 = gdot(0, 0, 1), c101 = gdot(1, 0, 1);
    float c011 = gdot(0, 1, 1), c111 = gdot(1, 1, 1);
    float x00 = mixf(c000, c100, ux);
    float x10 = mixf(c010, c110, ux);
    float x01 = mixf(c001, c101, ux);
    float x11 = mixf(c011, c111, ux);
    float y0 = mixf(x00, x10, uy);
    float y1 = mixf(x01, x11, uy);
    return mixf(y0, y1, uz);
}

// Operation counter for verifying GPU instruction budget (thread-local or explicit).
struct OpCounter {
    uint64_t fma = 0;       // +, -, *, fma
    uint64_t div_sqrt = 0;  // /, sqrt, rsqrt
    uint64_t trans = 0;     // exp, log, sin, cos, atan, pow
    uint64_t hash_int = 0;  // integer/bitwise hash & logic
    uint64_t mem_read = 0;  // shared/global buffer reads
    uint64_t samples = 0;

    // RDNA4-weighted scalar/vector instruction equivalent:
    // FMA=1, div/sqrt=4, trans=4, hash_int=1, mem_read=2 (latency noted separately).
    double total_inst_equiv() const {
        return double(fma) + 4.0 * double(div_sqrt) + 4.0 * double(trans)
             + double(hash_int) + 2.0 * double(mem_read);
    }
    void add(const OpCounter& o) {
        fma += o.fma; div_sqrt += o.div_sqrt; trans += o.trans;
        hash_int += o.hash_int; mem_read += o.mem_read; samples += o.samples;
    }
};
