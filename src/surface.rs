//! The generated surface over a column of sectors, as the flat pieces that trees store.
//!
//! Every square of 4x4 columns has a [`Tile`], from which the [`Plane`] of a leaf comes.
//! Every square under a node has a [`Slab`], which encloses the voxels' surface there.

use crate::{
    terrain::Roughness,
    vectorised::vectorised,
    world::{CHUNK_EDGE, SECTOR_EDGE},
};

/// Edge of a leaf in voxels.
pub const LEAF_EDGE: usize = 4;
/// Leaves along the edge of a sector.
pub const SECTOR_LEAVES: usize = SECTOR_EDGE / LEAF_EDGE;

/// A flat surface: the points `p`, measured from the centre of a leaf in voxels of
/// its level, with `normal . p == distance`. The normal's absolute components add up
/// to one, which makes them the shares of exposed voxel faces along each axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub normal: [f32; 3],
    pub distance: f32,
    /// As [`Tile::roughness`].
    pub roughness: f32,
}
const PLANE_NORMAL_SCALE: f32 = 32767.0;
const ROUGHNESS_SCALE: f32 = 512.0;
/// The bits that hold the roughness.
const ROUGHNESS_BITS: u32 = 0xff;
impl Plane {
    /// The stored form of voxels that approximate no plane.
    pub const NONE: u64 = 0x8000_8000;

    /// The normal as two signed 16-bit octahedral coordinates, x then z, below the
    /// distance as a 32-bit float. That has eight binary digits more than it needs, and the
    /// roughness takes their place: the distance is still exact to 1 / 32768 of itself.
    #[inline(always)]
    pub fn packed(self) -> u64 {
        let [x, z] = octahedral(self.normal, PLANE_NORMAL_SCALE).map(|axis| axis as u32 & 0xffff);
        let roughness = (self.roughness * ROUGHNESS_SCALE + 0.5).min(ROUGHNESS_BITS as f32);
        // SAFETY: no roughness is negative.
        let roughness: u32 = unsafe { roughness.to_int_unchecked() };
        let upper = self.distance.to_bits() & !ROUGHNESS_BITS | roughness;
        u64::from(x | z << 16) | u64::from(upper) << 32
    }

    /// The plane whose [`Self::packed`] form is `stored`.
    #[cfg(test)]
    pub fn unpacked(stored: u64) -> Self {
        let [u, v] =
            [stored as i16, (stored >> 16) as i16].map(|axis| f32::from(axis) / PLANE_NORMAL_SCALE);
        let y = 1.0 - u.abs() - v.abs();
        let fold = |a: f32, b: f32| (1.0 - b.abs()).copysign(a);
        let upper = (stored >> 32) as u32;
        Self {
            normal: if y >= 0.0 {
                [u, y, v]
            } else {
                [fold(u, v), y, fold(v, u)]
            },
            distance: f32::from_bits(upper),
            roughness: (upper & ROUGHNESS_BITS) as f32 / ROUGHNESS_SCALE,
        }
    }
}

/// The octahedral coordinates of a normal whose absolute components add up to one: x and
/// z in steps of 1 / `scale`.
#[inline(always)]
fn octahedral([x, y, z]: [f32; 3], scale: f32) -> [i32; 2] {
    let (mut u, mut v) = (x, z);
    if y < 0.0 {
        (u, v) = ((1.0 - z.abs()).copysign(x), (1.0 - x.abs()).copysign(z));
    }
    [u, v].map(|axis| {
        let scaled = (axis.clamp(-1.0, 1.0) * scale).round_ties_even();
        // SAFETY: a component of a normal is a number, and the clamp keeps it in range.
        unsafe { scaled.to_int_unchecked() }
    })
}

/// The space between two parallel planes around the generated surface over a square of
/// columns. For points `p` measured from the lower border of `row` in the square's centre,
/// all is solid where `normal . p < lowest_air`, and all is air where it is above
/// `highest_solid`.
#[derive(Clone, Copy, Debug)]
pub struct Slab {
    /// Octahedral x and z in steps of 1 / [`SLAB_NORMAL_SCALE`]. Slabs always face up.
    pub normal: [i32; 2],
    /// How far the normals of the planes inside are from `normal`, as the sum of the
    /// differences of x and z, in steps of 1 / [`SPREAD_SCALE`].
    pub spread: u8,
    pub row: i32,
    pub lowest_air: f32,
    pub highest_solid: f32,
}
impl Slab {
    /// Promises nothing.
    pub const NONE: Self = Self {
        normal: [0; 2],
        spread: u8::MAX,
        row: 0,
        lowest_air: f32::NEG_INFINITY,
        highest_solid: f32::INFINITY,
    };

    /// The normal as the shaders read it, scaled like [`Plane::normal`].
    #[inline(always)]
    pub fn stored_normal(normal: [i32; 2]) -> [f32; 3] {
        let [x, z] = normal.map(|axis| axis as f32 / SLAB_NORMAL_SCALE);
        [x, 1.0 - x.abs() - z.abs(), z]
    }
}

/// Edges of the squares of columns that have slabs: those of the nodes.
pub const SLAB_EDGES: [usize; 3] = [LEAF_EDGE * 4, CHUNK_EDGE, SECTOR_EDGE];
const SLAB_NORMAL_SCALE: f32 = 2047.0;
/// The largest spread, 255 steps, stands for anything.
pub const SPREAD_SCALE: f32 = 254.0;
/// Columns looked at together: the edge of the smallest square with a slab.
const LANES: usize = SLAB_EDGES[0];
/// Covers rounding, in voxels.
const SLAB_MARGIN: f32 = 0.05;

/// The generated surface over 4x4 columns, in voxels of the sector's level.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tile {
    /// Normal of the unrounded surface, scaled like [`Plane::normal`].
    pub normal: [f32; 3],
    /// Unrounded height at the centre.
    pub height: f32,
    /// From the lowest voxel that can have an exposed face to the highest top.
    pub rows: [i32; 2],
    /// How far the slopes of the ground that the level leaves out are spread around those of the
    /// tile, as in [`Roughness`].
    pub roughness: f32,
}

vectorised! {
/// Fits a plane to every leaf-sized tile of columns. The heights must be ones that the
/// terrain can have. O(SECTOR_EDGE^2).
pub fn fit_tiles(
    heights: &[f32],
    tops: &[i32],
    level: u32,
    roughness: &Roughness,
    tiles: &mut [Tile],
) {
    let scale = 1.0 / (1u32 << level) as f32;
    let (heights, tops) = (heights.as_chunks::<SECTOR_EDGE>().0, tops.as_chunks::<SECTOR_EDGE>().0);
    let rows = heights.as_chunks::<LEAF_EDGE>().0.iter().zip(tops.as_chunks::<LEAF_EDGE>().0);
    for ((heights, tops), tiles) in rows.zip(tiles.as_chunks_mut::<SECTOR_LEAVES>().0) {
        // First along z, then along x, as the numbers of a row lie together.
        let mut inner = [0.0; SECTOR_EDGE];
        let mut across = [0.0; SECTOR_EDGE];
        let (mut lowest, mut highest) = ([0; SECTOR_EDGE], [0; SECTOR_EDGE]);
        for x in 0..SECTOR_EDGE {
            inner[x] = heights[1][x] + heights[2][x];
            across[x] = heights[3][x] - heights[0][x];
            lowest[x] = tops[0][x].min(tops[1][x]).min(tops[2][x].min(tops[3][x]));
            highest[x] = tops[0][x].max(tops[1][x]).max(tops[2][x].max(tops[3][x]));
        }
        let (inner, across) = (inner.as_chunks::<LEAF_EDGE>().0, across.as_chunks::<LEAF_EDGE>().0);
        let lowest = lowest.as_chunks::<LEAF_EDGE>().0;
        let highest = highest.as_chunks::<LEAF_EDGE>().0;
        for (x, tile) in tiles.iter_mut().enumerate() {
            let ([west, a, b, east], across) = (inner[x], across[x]);
            // Each slope is the mean of two differences over three columns.
            let slope_x = (east - west) * scale / 6.0;
            let slope_z = (across[1] + across[2]) * scale / 6.0;
            let share = 1.0 / (slope_x.abs() + 1.0 + slope_z.abs());
            // Neighbouring columns can be lower by the slope, rounded up.
            let steepest = slope_x.abs().max(slope_z.abs());
            // SAFETY: all heights of the terrain are numbers far below 2^30, and so are slopes.
            let hidden: i32 = unsafe { steepest.to_int_unchecked() };
            let (low, high) = (lowest[x], highest[x]);
            let height = (a + b) * 0.25;
            *tile = Tile {
                normal: [-slope_x * share, share, -slope_z * share],
                height: height * scale,
                roughness: roughness.at(height),
                rows: [
                    low[0].min(low[1]).min(low[2].min(low[3])) - 1 - hidden,
                    high[0].max(high[1]).max(high[2].max(high[3])),
                ],
            };
        }
    }
}
}

/// Lowers the rows that count as surface at the sides of a sector, where the next one can show
/// larger or smaller voxels whose tops are up to a voxel and what the slope adds lower.
/// O(SECTOR_LEAVES).
pub fn lower_sides(tiles: &mut [Tile]) {
    const LAST: usize = SECTOR_LEAVES - 1;
    let mut lower = |index: usize| {
        let tile = &mut tiles[index];
        let [x, up, z] = tile.normal;
        let steepest = x.abs().max(z.abs()) / up;
        tile.rows[0] -= 2 * (1 + steepest.ceil() as i32);
    };
    for i in 0..SECTOR_LEAVES {
        for index in [
            i,
            LAST * SECTOR_LEAVES + i,
            i * SECTOR_LEAVES,
            i * SECTOR_LEAVES + LAST,
        ] {
            lower(index);
        }
    }
}

vectorised! {
/// Fits a slab around the surface over every square of `edge` columns.
/// O(SECTOR_EDGE^2).
pub fn fit_slabs(tiles: &[Tile], tops: &[i32], edge: usize, slabs: &mut [Slab]) {
    let across = SECTOR_EDGE / edge;
    let half = edge as f32 * 0.5;
    let leaves = edge / LEAF_EDGE;
    for (index, slab) in slabs.iter_mut().enumerate() {
        let (first_x, first_z) = (index % across * edge, index / across * edge);
        // The slopes that fit the heights of the leaf-sized tiles best.
        let middle = (leaves as f32 - 1.0) * 0.5;
        let (mut along_x, mut along_z) = (0.0f32, 0.0f32);
        for z in 0..leaves {
            let start = (first_z / LEAF_EDGE + z) * SECTOR_LEAVES + first_x / LEAF_EDGE;
            for (x, tile) in tiles[start..][..leaves].iter().enumerate() {
                along_x += (x as f32 - middle) * tile.height;
                along_z += (z as f32 - middle) * tile.height;
            }
        }
        let count = leaves as f32;
        // The sum of (x - middle)^2 over all tiles, times the tiles' distance.
        let squares = LEAF_EDGE as f32 * count * count * (count * count - 1.0) / 12.0;
        let (slope_x, slope_z) = (along_x / squares, along_z / squares);
        let share = 1.0 / (slope_x.abs() + 1.0 + slope_z.abs());
        let stored = octahedral([-slope_x * share, share, -slope_z * share], SLAB_NORMAL_SCALE);
        let normal = Slab::stored_normal(stored);
        let mut spread = 0.0f32;
        for z in 0..leaves {
            let start = (first_z / LEAF_EDGE + z) * SECTOR_LEAVES + first_x / LEAF_EDGE;
            for tile in &tiles[start..][..leaves] {
                let [x, _, z] = tile.normal;
                let apart = (x - normal[0]).abs() + (z - normal[2]).abs();
                spread = if apart > spread { apart } else { spread };
            }
        }

        let row = tops[first_z * SECTOR_EDGE + first_x];
        let (mut lows, mut highs) = ([f32::INFINITY; LANES], [f32::NEG_INFINITY; LANES]);
        let beside: [f32; LANES] = std::array::from_fn(|x| normal[0] * (x as f32 + 0.5 - half));
        for z in 0..edge {
            let tops = &tops[(first_z + z) * SECTOR_EDGE + first_x..][..edge];
            for (block, tops) in tops.as_chunks::<LANES>().0.iter().enumerate() {
                let start = normal[2] * (z as f32 + 0.5 - half) + normal[0] * (block * LANES) as f32;
                for x in 0..LANES {
                    let height = normal[1] * (tops[x] - row) as f32 + start + beside[x];
                    lows[x] = if height < lows[x] { height } else { lows[x] };
                    highs[x] = if height > highs[x] { height } else { highs[x] };
                }
            }
        }
        let low = lows.into_iter().fold(f32::INFINITY, f32::min);
        let high = highs.into_iter().fold(f32::NEG_INFINITY, f32::max);
        // A voxel reaches half the sum of the normal's components beyond its centre,
        // which is half a voxel above or below its column's top.
        let excess = 0.5 * (1.0 - normal[1]) + SLAB_MARGIN;
        *slab = Slab {
            normal: stored,
            // A step more than needed, for rounding. The cast saturates.
            spread: (spread * SPREAD_SCALE + 2.0) as u8,
            row,
            lowest_air: low - excess,
            highest_solid: high + excess,
        };
    }
}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl;

    #[test]
    fn stored_planes_match_the_shaders() {
        glsl::assert_constants(&[
            ("no_plane", Plane::NONE as f64),
            ("plane_normal_scale", PLANE_NORMAL_SCALE.into()),
            ("roughness_scale", ROUGHNESS_SCALE.into()),
            ("slab_normal_scale", SLAB_NORMAL_SCALE.into()),
            ("cone_spread_scale", SPREAD_SCALE.into()),
        ]);
    }

    #[test]
    fn planes_survive_packing_in_every_direction() {
        for i in 0..4000 {
            let (a, b) = (i as f32 * 2.399_963, i as f32 / 1999.5 - 1.0);
            let ring = (1.0 - b * b).max(0.0).sqrt();
            let direction = [ring * a.cos(), b, ring * a.sin()];
            let length: f32 = direction.iter().map(|axis| axis.abs()).sum();
            let plane = Plane {
                normal: direction.map(|axis| axis / length),
                distance: b * 7.0,
                roughness: i as f32 / 4000.0 * 0.49,
            };
            let result = Plane::unpacked(plane.packed());
            assert!((result.distance - plane.distance).abs() <= plane.distance.abs() / 32768.0);
            assert!((result.roughness - plane.roughness).abs() <= 0.5 / ROUGHNESS_SCALE);
            for axis in 0..3 {
                assert!((result.normal[axis] - plane.normal[axis]).abs() < 1e-4);
            }
        }
    }

    /// Light that a view gets from the voxels on a slope, and how much it sees of them, both for
    /// the same area as seen from above.
    fn seen(rise: [f64; 2], view: [f64; 3]) -> [f64; 2] {
        let lights = [0.35, 0.9, 0.6];
        let ways = [rise[0] * view[0], rise[1] * view[2]];
        let area = (ways[0] + ways[1] - view[1]).max(0.0);
        // Only tops are hidden.
        let sides = ways.map(|way| way.max(0.0));
        let light = sides[0] * lights[0] + sides[1] * lights[2];
        let top = area - sides[0] - sides[1];
        [light + top * lights[1], area]
    }

    #[test]
    fn shaders_need_few_slopes_for_the_light_of_all() {
        let few: Vec<_> = (glsl::constant_vector("slope_spread").iter())
            .map(|spread| (*spread, 1.0))
            .collect();
        let many: Vec<_> = (-400..=400)
            .map(|i| f64::from(i) / 100.0)
            .map(|spread| (spread, (-0.5 * spread * spread).exp()))
            .collect();
        let mean = |slopes: &[(f64, f64)], slope: [f64; 2], roughness: f64, view: [f64; 3]| {
            let mut sum = [0.0; 2];
            for (x, share_x) in slopes {
                for (z, share_z) in slopes {
                    let rise = [slope[0] + roughness * x, slope[1] + roughness * z];
                    let seen = seen(rise, view);
                    sum[0] += share_x * share_z * seen[0];
                    sum[1] += share_x * share_z * seen[1];
                }
            }
            sum[0] / sum[1]
        };
        let mut errors = Vec::new();
        for (pitch, heading) in [
            (89.0, 0.0),
            (60.0, 0.4),
            (45.0, 0.8),
            (45.0, 4.0),
            (30.0, 0.3),
            (30.0, 4.0),
        ] {
            let (up, along) = f64::to_radians(pitch).sin_cos();
            let view = [along * f64::cos(heading), -up, along * f64::sin(heading)];
            for slope in [[0.0, 0.0], [0.2, 0.1], [-0.3, 0.2]] {
                for roughness in [0.1, 0.27, 0.4] {
                    let [few, all] =
                        [&few, &many].map(|slopes| mean(slopes, slope, roughness, view));
                    errors.push(few / all - 1.0);
                }
            }
        }
        let count = errors.len() as f64;
        let mean = errors.iter().sum::<f64>() / count;
        let square = errors.iter().map(|error| error * error).sum::<f64>() / count;
        assert!(mean.abs() < 0.004, "{mean}");
        assert!(square.sqrt() < 0.007, "{errors:?}");
        assert!(errors.iter().all(|error| error.abs() < 0.025), "{errors:?}");
    }
}
