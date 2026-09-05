pub mod constants {
    include!(concat!(env!("OUT_DIR"), "/terrain_constants.rs"));
}
use constants::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitCoordinate {
    pub low: u32,
    pub high: u32,
}

pub fn split_coordinate(value: i64) -> SplitCoordinate {
    SplitCoordinate {
        low: value as u32,
        high: (value as u64 >> 32) as u32,
    }
}
pub fn join_split_coordinate(value: SplitCoordinate) -> i64 {
    (value.low as u64 | ((value.high as u64) << 32)) as i64
}
pub fn add_split_coordinate(value: SplitCoordinate, offset: i32) -> SplitCoordinate {
    split_coordinate(join_split_coordinate(value).wrapping_add(offset as i64))
}
pub fn floor_shift_split_coordinate(value: SplitCoordinate, shift: u32) -> SplitCoordinate {
    assert!(shift < 32, "Terrain lattice shifts must be below 32 bits");
    split_coordinate(join_split_coordinate(value) >> shift)
}
fn avalanche(mut value: u32) -> u32 {
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb352d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846ca68b);
    value ^ (value >> 16)
}
fn lattice_hash(x: SplitCoordinate, z: SplitCoordinate, seed: u32) -> u32 {
    let hash = avalanche(seed ^ 0x9e3779b9 ^ x.low);
    let hash = avalanche(hash ^ x.high ^ 0x85ebca6b);
    let hash = avalanche(hash ^ z.low ^ 0xc2b2ae35);
    avalanche(hash ^ z.high ^ 0x27d4eb2f)
}
fn gradient_dot(hash: u32, x: f32, z: f32) -> f32 {
    let d = std::f32::consts::FRAC_1_SQRT_2;
    match hash & 7 {
        0 => x,
        1 => -x,
        2 => z,
        3 => -z,
        4 => d * (x + z),
        5 => d * (x - z),
        6 => d * (-x + z),
        _ => d * (-x - z),
    }
}
fn quintic(v: f32) -> f32 {
    v * v * v * (v * (v * 6.0 - 15.0) + 10.0)
}

// Match the arithmetic in the GPU generator, including opposite-sign endpoints.
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    if (a <= 0.0 && b >= 0.0) || (a >= 0.0 && b <= 0.0) {
        return t * b + (1.0 - t) * a;
    }
    if t == 1.0 {
        return b;
    }
    let result = a + t * (b - a);
    if (t > 1.0) == (b > a) {
        b.max(result)
    } else {
        b.min(result)
    }
}
fn noise_axis(
    coordinate: SplitCoordinate,
    displacement: f32,
    shift: u32,
) -> (SplitCoordinate, f32) {
    assert!(shift > 0 && shift < 32);
    let wavelength = 1u32 << shift;
    let position =
        ((coordinate.low & (wavelength - 1)) as f32 + 0.5 + displacement) / wavelength as f32;
    let adjustment = position.floor() as i32;
    (
        add_split_coordinate(floor_shift_split_coordinate(coordinate, shift), adjustment),
        position - adjustment as f32,
    )
}
fn noise2(x: SplitCoordinate, z: SplitCoordinate, dx: f32, dz: f32, shift: u32, seed: u32) -> f32 {
    let (lx, fx) = noise_axis(x, dx, shift);
    let (lz, fz) = noise_axis(z, dz, shift);
    let nx = add_split_coordinate(lx, 1);
    let nz = add_split_coordinate(lz, 1);
    let lower = lerp(
        gradient_dot(lattice_hash(lx, lz, seed), fx, fz),
        gradient_dot(lattice_hash(nx, lz, seed), fx - 1.0, fz),
        quintic(fx),
    );
    let upper = lerp(
        gradient_dot(lattice_hash(lx, nz, seed), fx, fz - 1.0),
        gradient_dot(lattice_hash(nx, nz, seed), fx - 1.0, fz - 1.0),
        quintic(fx),
    );
    (lerp(lower, upper, quintic(fz)) * std::f32::consts::SQRT_2).clamp(-1.0, 1.0)
}
pub fn terrain_height_voxels(x: SplitCoordinate, z: SplitCoordinate, seed: u32) -> f32 {
    let wx =
        WARP_AMPLITUDE_VOXELS * noise2(x, z, 0.0, 0.0, WAVELENGTH_2048M_SHIFT, seed ^ WARP_SEED_X);
    let wz =
        WARP_AMPLITUDE_VOXELS * noise2(x, z, 0.0, 0.0, WAVELENGTH_2048M_SHIFT, seed ^ WARP_SEED_Z);
    let broad = 0.70 * noise2(x, z, wx, wz, WAVELENGTH_2048M_SHIFT, seed ^ BROAD_SEED_0)
        + 0.30 * noise2(x, z, wx, wz, WAVELENGTH_1024M_SHIFT, seed ^ BROAD_SEED_1);
    let ridge = 1.0 - noise2(x, z, wx, wz, WAVELENGTH_512M_SHIFT, seed ^ RIDGE_SEED).abs();
    let mask = ((broad + 0.25) / (0.55 + 0.25)).clamp(0.0, 1.0);
    let mask = mask * mask * (3.0 - 2.0 * mask);
    let detail = noise2(x, z, wx, wz, WAVELENGTH_128M_SHIFT, seed ^ DETAIL_SEED);
    BASE_HEIGHT_VOXELS
        + broad * BROAD_AMPLITUDE_VOXELS
        + ridge * ridge * mask * RIDGE_AMPLITUDE_VOXELS
        + detail * DETAIL_AMPLITUDE_VOXELS
}
pub fn terrain_lod_omitted_error_metres(lod: u32) -> f32 {
    if lod <= WAVELENGTH_128M_SHIFT {
        0.0
    } else if lod <= WAVELENGTH_512M_SHIFT {
        DETAIL_AMPLITUDE_VOXELS / 16.0
    } else if lod <= WAVELENGTH_1024M_SHIFT {
        (RIDGE_AMPLITUDE_VOXELS + DETAIL_AMPLITUDE_VOXELS) / 16.0
    } else if lod <= WAVELENGTH_2048M_SHIFT {
        (0.30 * BROAD_AMPLITUDE_VOXELS + RIDGE_AMPLITUDE_VOXELS + DETAIL_AMPLITUDE_VOXELS) / 16.0
    } else {
        (MAXIMUM_HEIGHT_VOXELS - BASE_HEIGHT_VOXELS).max(BASE_HEIGHT_VOXELS - MINIMUM_HEIGHT_VOXELS)
            / 16.0
    }
}
pub fn terrain_lod_surface_uncertainty_metres(lod: u32) -> f32 {
    let interpolation = if lod <= WAVELENGTH_2048M_SHIFT {
        ((2.0f32).powi(lod as i32) / 16.0 * (3.0f32).sqrt())
            .min((MAXIMUM_HEIGHT_VOXELS - MINIMUM_HEIGHT_VOXELS) / 16.0)
    } else {
        0.0
    };
    terrain_lod_omitted_error_metres(lod) + interpolation
}
