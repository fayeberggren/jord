//! The procedural terrain height function.
//!
//! [`Terrain::heights`] is the only implementation: single queries evaluate a
//! one-column grid, so gameplay queries and generated voxels always agree.

use crate::vectorised::vectorised;

/// The seed of the world that a new game shows.
pub const DEFAULT_SEED: u32 = 0x4a6f_7264;

// Each noise mixes its own number into the seed.
const WARP_SEEDS: [u32; 2] = [0x68bc_21eb, 0x02e5_be93];
const BROAD_SEEDS: [u32; 2] = [0x967a_889b, 0x368c_c8b7];
const RIDGE_SEED: u32 = 0x4f1b_bcdc;
const DETAIL_SEED: u32 = 0xb529_7a4d;

// Binary logarithms of the noises' wavelengths in voxels.
const WARP_WAVELENGTH_SHIFT: u32 = 15;
const BROAD_WAVELENGTH_SHIFTS: [u32; 2] = [15, 14];
const RIDGE_WAVELENGTH_SHIFT: u32 = 13;
const DETAIL_WAVELENGTH_SHIFT: u32 = 11;

/// The shares of the two noises in the broad hills.
const BROAD_SHARES: [f32; 2] = [0.70, 0.30];
/// Ridges begin where the broad hills, from -1 to 1, reach the first of these, and have
/// their full height from the second.
const RIDGE_ONSET: [f32; 2] = [-0.25, 0.55];

// In voxels.
const WARP_AMPLITUDE: f32 = 4096.0;
const BASE_HEIGHT: f32 = 1024.0;
const BROAD_AMPLITUDE: f32 = 4608.0;
const RIDGE_AMPLITUDE: f32 = 2560.0;
const DETAIL_AMPLITUDE: f32 = 320.0;
/// Between these heights lies all ground.
pub const MINIMUM_HEIGHT: f32 = BASE_HEIGHT - BROAD_AMPLITUDE - DETAIL_AMPLITUDE;
pub const MAXIMUM_HEIGHT: f32 = BASE_HEIGHT + BROAD_AMPLITUDE + RIDGE_AMPLITUDE + DETAIL_AMPLITUDE;

/// Longest row one evaluation pass handles.
const ROW: usize = 256;

/// A square grid of columns: `origin + index * 2^stride_shift` on both axes.
#[derive(Clone, Copy, Debug)]
pub struct ColumnGrid {
    pub origin: [i64; 2],
    pub stride_shift: u32,
    pub size: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Terrain {
    pub seed: u32,
}

impl Terrain {
    /// Surface height, in voxels, of the column at voxel coordinates `x`, `z`.
    pub fn height(self, x: i64, z: i64) -> f32 {
        let mut height = [0.0];
        self.heights(
            ColumnGrid {
                origin: [x, z],
                stride_shift: 0,
                size: 1,
            },
            &mut height,
        );
        height[0]
    }

    /// Writes surface heights in voxels, row by row along x. O(size^2).
    pub fn heights(self, grid: ColumnGrid, out: &mut [f32]) {
        grid.check(out.len());
        heights(self.seed, grid, out);
    }
}

impl ColumnGrid {
    fn check(self, columns: usize) {
        assert!((1..=ROW).contains(&self.size) && self.stride_shift < 24);
        assert_eq!(columns, self.size * self.size);
    }
}

vectorised! {
fn heights(seed: u32, grid: ColumnGrid, out: &mut [f32]) {
    for (row, out) in out.chunks_exact_mut(grid.size).enumerate() {
        height_row(seed, grid, row, out);
    }
}
}
vectorised! {
/// The [`solid_top`] of every height. O(heights).
pub fn solid_tops(heights: &[f32], level: u32, out: &mut [i32]) {
    for (top, height) in out.iter_mut().zip(heights) {
        *top = solid_top(*height, level);
    }
}
}

/// Surface heights of one grid row. O(grid.size).
#[inline(always)]
fn height_row(seed: u32, grid: ColumnGrid, row: usize, out: &mut [f32]) {
    let z = grid.origin[1].wrapping_add((row as i64) << grid.stride_shift);
    for (block, out) in out.chunks_mut(LANES).enumerate() {
        let columns = Block {
            x: grid.origin[0].wrapping_add(((block * LANES) as i64) << grid.stride_shift),
            z,
            stride_shift: grid.stride_shift,
        };
        let sample = |dx: &Lanes, dz: &Lanes, shift, salt| {
            gradient_noise(columns, dx, dz, shift, seed ^ salt)
        };
        let still = [0.0; LANES];
        let mut warp_x = sample(&still, &still, WARP_WAVELENGTH_SHIFT, WARP_SEEDS[0]);
        let mut warp_z = sample(&still, &still, WARP_WAVELENGTH_SHIFT, WARP_SEEDS[1]);
        for i in 0..LANES {
            warp_x[i] *= WARP_AMPLITUDE;
            warp_z[i] *= WARP_AMPLITUDE;
        }
        let broad_low = sample(&warp_x, &warp_z, BROAD_WAVELENGTH_SHIFTS[0], BROAD_SEEDS[0]);
        let broad_high = sample(&warp_x, &warp_z, BROAD_WAVELENGTH_SHIFTS[1], BROAD_SEEDS[1]);
        let ridge = sample(&warp_x, &warp_z, RIDGE_WAVELENGTH_SHIFT, RIDGE_SEED);
        let detail = sample(&warp_x, &warp_z, DETAIL_WAVELENGTH_SHIFT, DETAIL_SEED);
        let mut heights = [0.0; LANES];
        for i in 0..LANES {
            let broad = BROAD_SHARES[0] * broad_low[i] + BROAD_SHARES[1] * broad_high[i];
            let ridge = 1.0 - ridge[i].abs();
            let mask = (broad - RIDGE_ONSET[0]) / (RIDGE_ONSET[1] - RIDGE_ONSET[0]);
            let mask = mask.clamp(0.0, 1.0);
            let mask = mask * mask * (3.0 - 2.0 * mask);
            heights[i] = BASE_HEIGHT
                + broad * BROAD_AMPLITUDE
                + ridge * ridge * mask * RIDGE_AMPLITUDE
                + detail[i] * DETAIL_AMPLITUDE;
        }
        out.copy_from_slice(&heights[..out.len()]);
    }
}

/// Columns evaluated together: two registers on the widest CPUs.
const LANES: usize = 32;
type Lanes = [f32; LANES];

/// [`LANES`] columns along x, each 2^`stride_shift` voxels from the last.
#[derive(Clone, Copy)]
struct Block {
    x: i64,
    z: i64,
    stride_shift: u32,
}

/// Two-dimensional gradient noise in [-1, 1] on a lattice of 2^`shift` voxels,
/// sampled at the centre of each displaced column. O(LANES).
#[inline(always)]
fn gradient_noise(block: Block, dx: &Lanes, dz: &Lanes, shift: u32, seed: u32) -> Lanes {
    let wavelength = 1u32 << shift;
    let scale = 1.0 / wavelength as f32;
    let (base_x, base_z) = (block.x >> shift, block.z >> shift);
    let local_x = block.x as u32 & (wavelength - 1);
    let local_z = block.z as u32 & (wavelength - 1);
    let (mut cells_x, mut cells_z) = ([0i32; LANES], [0i32; LANES]);
    let (mut fractions_x, mut fractions_z) = ([0.0; LANES], [0.0; LANES]);
    for i in 0..LANES {
        let x = local_x + ((i as u32) << block.stride_shift);
        let px = ((x & (wavelength - 1)) as f32 + 0.5 + dx[i]) * scale;
        let pz = (local_z as f32 + 0.5 + dz[i]) * scale;
        let (floor_x, floor_z) = (px.floor(), pz.floor());
        (fractions_x[i], fractions_z[i]) = (px - floor_x, pz - floor_z);
        // SAFETY: displacements stay within a few lattice cells, so both values
        // are finite and far inside the i32 range.
        let (cell_x, cell_z): (i32, i32) =
            unsafe { (floor_x.to_int_unchecked(), floor_z.to_int_unchecked()) };
        cells_x[i] = (x >> shift) as i32 + cell_x;
        cells_z[i] = cell_z;
    }
    // Separate from the loop above, which must not read what it writes to vectorise.
    let mut changes = 0;
    for i in 0..LANES {
        changes |= (cells_x[i] ^ cells_x[0]) | (cells_z[i] ^ cells_z[0]);
    }

    let salt = seed ^ 0x9e37_79b9;
    let mut noise = [0.0; LANES];
    if changes == 0 {
        // The whole block lies in one lattice cell and shares its corners.
        let mut corners = [0; 4];
        for (i, corner) in corners.iter_mut().enumerate() {
            let (x, z) = (cells_x[0] + (i & 1) as i32, cells_z[0] + (i >> 1) as i32);
            let hash = hash_axis(salt, base_x, x, 0x85eb_ca6b) ^ 0xc2b2_ae35;
            *corner = hash_axis(hash, base_z, z, 0x27d4_eb2f);
        }
        for i in 0..LANES {
            noise[i] = interpolate(corners, fractions_x[i], fractions_z[i]);
        }
    } else {
        let mut corners = [[0u32; LANES]; 4];
        for side in 0..2 {
            let mut hashes = [0u32; LANES];
            for i in 0..LANES {
                hashes[i] = hash_axis(salt, base_x, cells_x[i] + side, 0x85eb_ca6b) ^ 0xc2b2_ae35;
            }
            for depth in 0..2 {
                let corner = &mut corners[(side + 2 * depth) as usize];
                for i in 0..LANES {
                    corner[i] = hash_axis(hashes[i], base_z, cells_z[i] + depth, 0x27d4_eb2f);
                }
            }
        }
        for i in 0..LANES {
            let corners = [corners[0][i], corners[1][i], corners[2][i], corners[3][i]];
            noise[i] = interpolate(corners, fractions_x[i], fractions_z[i]);
        }
    }
    noise
}

/// Blends the four corner gradients at a position inside one lattice cell.
#[inline(always)]
fn interpolate(corners: [u32; 4], x: f32, z: f32) -> f32 {
    let (u, v) = (quintic(x), quintic(z));
    let near = lerp(
        gradient_dot(corners[0], x, z),
        gradient_dot(corners[1], x - 1.0, z),
        u,
    );
    let far = lerp(
        gradient_dot(corners[2], x, z - 1.0),
        gradient_dot(corners[3], x - 1.0, z - 1.0),
        u,
    );
    (lerp(near, far, v) * std::f32::consts::SQRT_2).clamp(-1.0, 1.0)
}

/// Low and high halves of `base + offset`, in 32-bit operations that vectorise.
#[inline(always)]
fn offset(base: i64, offset: i32) -> (u32, u32) {
    let (low, high) = (base as u32, (base >> 32) as u32);
    let sum = low.wrapping_add(offset as u32);
    let carry = u32::from(sum < low);
    let extension = (offset >> 31) as u32;
    (sum, high.wrapping_add(extension).wrapping_add(carry))
}
#[inline(always)]
fn hash_axis(hash: u32, base: i64, step: i32, salt: u32) -> u32 {
    let (low, high) = offset(base, step);
    avalanche(avalanche(hash ^ low) ^ high ^ salt)
}
#[inline(always)]
fn avalanche(mut value: u32) -> u32 {
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846c_a68b);
    value ^ (value >> 16)
}
/// Dot product with one of eight unit gradients: four axes, four diagonals.
#[inline(always)]
fn gradient_dot(hash: u32, x: f32, z: f32) -> f32 {
    let negate = |value: f32, bit: u32| f32::from_bits(value.to_bits() ^ (bit << 31));
    let axis = negate(if hash & 2 == 0 { x } else { z }, hash & 1);
    let diagonal =
        std::f32::consts::FRAC_1_SQRT_2 * (negate(x, (hash >> 1) & 1) + negate(z, hash & 1));
    if hash & 4 == 0 { axis } else { diagonal }
}
#[inline(always)]
fn quintic(v: f32) -> f32 {
    v * v * v * (v * (v * 6.0 - 15.0) + 10.0)
}
#[inline(always)]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + t * (b - a)
}

/// Number of solid voxels of edge 2^`level` below the surface, counted from
/// voxel coordinate zero; negative below it. A voxel is solid when its centre
/// does not lie above the surface.
#[inline(always)]
pub fn solid_top(height: f32, level: u32) -> i32 {
    let voxels = height * (1.0 / (1u32 << level) as f32) + 0.5;
    // SAFETY: the terrain envelope bounds every height to a few thousand voxels.
    unsafe { voxels.floor().to_int_unchecked() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TERRAIN: Terrain = Terrain { seed: DEFAULT_SEED };

    /// The generator's definition written out for one column in 64-bit integers.
    fn reference(x: i64, z: i64, seed: u32) -> f64 {
        fn hash(x: i64, z: i64, seed: u32) -> u32 {
            let h = avalanche(seed ^ 0x9e37_79b9 ^ x as u32);
            let h = avalanche(h ^ (x >> 32) as u32 ^ 0x85eb_ca6b);
            let h = avalanche(h ^ z as u32 ^ 0xc2b2_ae35);
            avalanche(h ^ (z >> 32) as u32 ^ 0x27d4_eb2f)
        }
        fn noise(x: i64, z: i64, dx: f64, dz: f64, shift: u32, seed: u32) -> f64 {
            let wavelength = 1i64 << shift;
            let axis = |c: i64, d: f64| {
                let p = (c.rem_euclid(wavelength) as f64 + 0.5 + d) / wavelength as f64;
                (c.div_euclid(wavelength) + p.floor() as i64, p - p.floor())
            };
            let ((cx, fx), (cz, fz)) = (axis(x, dx), axis(z, dz));
            let d = std::f64::consts::FRAC_1_SQRT_2;
            let gradients = [
                [1.0, 0.0],
                [-1.0, 0.0],
                [0.0, 1.0],
                [0.0, -1.0],
                [d, d],
                [d, -d],
                [-d, d],
                [-d, -d],
            ];
            let mut value = 0.0;
            for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let g = gradients[(hash(cx + i, cz + j, seed) & 7) as usize];
                let (px, pz) = (fx - i as f64, fz - j as f64);
                let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
                let weight = |f: f64, side: i64| if side == 1 { fade(f) } else { 1.0 - fade(f) };
                value += (g[0] * px + g[1] * pz) * weight(fx, i) * weight(fz, j);
            }
            (value * std::f64::consts::SQRT_2).clamp(-1.0, 1.0)
        }
        let warp = f64::from(WARP_AMPLITUDE);
        let wx = warp * noise(x, z, 0.0, 0.0, WARP_WAVELENGTH_SHIFT, seed ^ WARP_SEEDS[0]);
        let wz = warp * noise(x, z, 0.0, 0.0, WARP_WAVELENGTH_SHIFT, seed ^ WARP_SEEDS[1]);
        let at = |shift, salt| noise(x, z, wx, wz, shift, seed ^ salt);
        let broad = 0.70 * at(BROAD_WAVELENGTH_SHIFTS[0], BROAD_SEEDS[0])
            + 0.30 * at(BROAD_WAVELENGTH_SHIFTS[1], BROAD_SEEDS[1]);
        let ridge = 1.0 - at(RIDGE_WAVELENGTH_SHIFT, RIDGE_SEED).abs();
        let mask = ((broad + 0.25) / 0.80).clamp(0.0, 1.0);
        let mask = mask * mask * (3.0 - 2.0 * mask);
        f64::from(BASE_HEIGHT)
            + broad * f64::from(BROAD_AMPLITUDE)
            + ridge * ridge * mask * f64::from(RIDGE_AMPLITUDE)
            + at(DETAIL_WAVELENGTH_SHIFT, DETAIL_SEED) * f64::from(DETAIL_AMPLITUDE)
    }

    #[test]
    fn batches_match_the_reference_at_every_stride_and_far_coordinate() {
        for origin in [
            [0, 0],
            [-256, 1536],
            [-70_000, 4_194_304 - 100],
            [(1 << 40) - 130, -(1 << 47) - 7],
            [(1 << 32) * 32768 - 256, -(1 << 32) * 2048 - 256],
        ] {
            for stride_shift in [0, 1, 5, 12] {
                let grid = ColumnGrid {
                    origin,
                    stride_shift,
                    size: 256,
                };
                let mut heights = vec![0.0; 256 * 256];
                TERRAIN.heights(grid, &mut heights);
                for (i, height) in heights.iter().enumerate().step_by(97) {
                    let x = origin[0] + (((i % 256) as i64) << stride_shift);
                    let z = origin[1] + (((i / 256) as i64) << stride_shift);
                    let expected = reference(x, z, TERRAIN.seed);
                    assert!(
                        (f64::from(*height) - expected).abs() < 0.02,
                        "({x}, {z}): {height} instead of {expected}"
                    );
                    assert_eq!(height.to_bits(), TERRAIN.height(x, z).to_bits());
                    assert!((MINIMUM_HEIGHT..=MAXIMUM_HEIGHT).contains(height));
                }
            }
        }
    }

    #[test]
    fn a_voxel_is_solid_when_its_centre_is_not_above_the_surface() {
        assert_eq!(solid_top(10.49, 0), 10);
        assert_eq!(solid_top(10.5, 0), 11);
        assert_eq!(solid_top(-3.2, 0), -3);
        assert_eq!(solid_top(12.0, 3), 2);
        assert_eq!(solid_top(11.9, 3), 1);
    }
}
