//! The generated surface over a column of sectors, as the flat pieces that trees store.
//!
//! Every square of 4x4 columns has a [`Tile`], from which the [`Plane`] of a leaf comes.
//! Every square under a node has a [`Slab`], which encloses the voxels' surface there.

use crate::{
    terrain::{CORNERS, Roughness},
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
    pub relief: Relief,
}
const PLANE_NORMAL_SCALE: f32 = 32767.0;
const ROUGH_NORMAL_SCALE: f32 = 511.0;
const ROUGH_DISTANCE_SCALE: f32 = 64.0;
const ROUGHNESS_SCALE: f32 = 512.0;
/// The bits that hold the roughness.
const ROUGHNESS_BITS: u32 = 0xff;
impl Plane {
    /// The stored form of voxels that approximate no plane.
    pub const NONE: u64 = 0x8000_8000;

    /// Without a relief, the normal as two signed 16-bit octahedral coordinates, x then z, below
    /// the distance as a 32-bit float whose last eight digits are zero: it is still exact to
    /// 1 / 32768 of itself.
    ///
    /// With one, these eight digits are the roughness, which is never zero then, and the rest
    /// takes fewer digits, as the voxels are smaller than pixels:
    ///
    /// ```text
    /// normal x: 10 | normal z: 10 | distance: 9 | step of bends: 3 | roughness: 8 | bends: 6 * 4
    /// ```
    #[inline(always)]
    pub fn packed(self) -> u64 {
        let Relief { roughness, bends } = self.relief;
        let [lower, upper] = if roughness > 0.0 {
            let [x, z] =
                octahedral(self.normal, ROUGH_NORMAL_SCALE).map(|axis| axis as u32 & 0x3ff);
            let distance = (self.distance * ROUGH_DISTANCE_SCALE).clamp(-256.0, 255.0);
            let roughness = (roughness * ROUGHNESS_SCALE + 0.5).clamp(1.0, ROUGHNESS_BITS as f32);
            // SAFETY: the distance is a number, and the clamps keep both in range.
            let (distance, roughness): (i32, u32) =
                unsafe { (distance.to_int_unchecked(), roughness.to_int_unchecked()) };
            [
                x | z << 10 | (distance as u32 & 0x1ff) << 20 | (bends & 7) << 29,
                roughness | bends & !ROUGHNESS_BITS,
            ]
        } else {
            let [x, z] =
                octahedral(self.normal, PLANE_NORMAL_SCALE).map(|axis| axis as u32 & 0xffff);
            [x | z << 16, self.distance.to_bits() & !ROUGHNESS_BITS]
        };
        u64::from(lower) | u64::from(upper) << 32
    }

    /// The plane whose [`Self::packed`] form is `stored`.
    #[cfg(test)]
    pub fn unpacked(stored: u64) -> Self {
        let [lower, upper] = [stored as u32, (stored >> 32) as u32];
        let roughness = upper & ROUGHNESS_BITS;
        let signed = |first: u32, size: u32| (lower << (32 - first - size)) as i32 >> (32 - size);
        let ([u, v], distance) = if roughness > 0 {
            (
                [signed(0, 10), signed(10, 10)].map(|axis| axis as f32 / ROUGH_NORMAL_SCALE),
                signed(20, 9) as f32 / ROUGH_DISTANCE_SCALE,
            )
        } else {
            (
                [signed(0, 16), signed(16, 16)].map(|axis| axis as f32 / PLANE_NORMAL_SCALE),
                f32::from_bits(upper),
            )
        };
        let y = 1.0 - u.abs() - v.abs();
        let fold = |a: f32, b: f32| (1.0 - b.abs()).copysign(a);
        Self {
            normal: if y >= 0.0 {
                [u, y, v]
            } else {
                [fold(u, v), y, fold(v, u)]
            },
            distance,
            relief: Relief {
                roughness: roughness as f32 / ROUGHNESS_SCALE,
                bends: if roughness > 0 {
                    upper & !ROUGHNESS_BITS | lower >> 29
                } else {
                    0
                },
            },
        }
    }
}

/// How the slopes of the ground over 4x4 columns differ from those of their plane, on levels
/// that leave out some. All zero on others.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Relief {
    /// How far the slopes that the level leaves out are spread around those of the quarters, as in
    /// [`Roughness`].
    pub roughness: f32,
    /// How the slopes of the four quarters of 2x2 columns differ from their mean. In a quarter that
    /// is on the side `x` and `z` of the middle, both -1 or 1, that is `a x + b z + c x z`. These
    /// six numbers are signed, of four bits each, from the ninth bit on: `a`, `b`, and `c` for the
    /// slope along x, and then for that along z. The lowest three bits are `n` for steps of
    /// `BEND_RANGE / 7 / 2^(n / 2)`.
    pub bends: u32,
}
/// The largest bend that can be stored.
const BEND_RANGE: f32 = 0.5;
#[cfg(test)]
impl Relief {
    /// How much steeper along x and z the quarter on a side of the middle is than the plane.
    fn bend(self, [x, z]: [f32; 2]) -> [f32; 2] {
        let step = BEND_RANGE / 7.0 / 2f32.powf(0.5 * (self.bends & 7) as f32);
        [0, 12].map(|first| {
            let [a, b, c] = [0, 4, 8].map(|bit| (self.bends << (20 - first - bit)) as i32 >> 28);
            step * (a as f32 * x + b as f32 * z + c as f32 * x * z)
        })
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
    pub relief: Relief,
}

vectorised! {
/// The mean height of the four corners of every column. O(CORNERS^2).
pub fn mean_heights(corners: &[f32], heights: &mut [f32]) {
    let rows = corners.as_chunks::<CORNERS>().0;
    for (z, heights) in heights.as_chunks_mut::<SECTOR_EDGE>().0.iter_mut().enumerate() {
        let (near, far) = (&rows[z], &rows[z + 1]);
        for x in 0..SECTOR_EDGE {
            heights[x] = 0.25 * ((near[x] + near[x + 1]) + (far[x] + far[x + 1]));
        }
    }
}
}

vectorised! {
/// Gives every tile the mean slopes of the ground on it, and those of its quarters, from the
/// heights at the corners of its columns.
///
/// The mean slope of a square is how much higher the mean of one side is than that of the other. The
/// mean of a side comes from its ends and its middle, which counts four times, by Simpson's rule. That is
/// nearly exact, as the ground has no waves shorter than the side. The next finer level has a
/// tile where this one has a quarter, with the same waves. So both have the same slopes, and
/// nobody can see where one level ends and the other begins. O(CORNERS^2).
pub fn fit_quarters(corners: &[f32], level: u32, tiles: &mut [Tile]) {
    let share = 1.0 / (12.0 * (1u32 << level) as f32);
    let rows = corners.as_chunks::<CORNERS>().0;
    for (row, tiles) in tiles.as_chunks_mut::<SECTOR_LEAVES>().0.iter_mut().enumerate() {
        let [r0, r1, r2, r3, r4] = std::array::from_fn(|i| &rows[row * LEAF_EDGE + i]);
        // Along the sides of the near and the far quarters, and from one side to the other.
        let mut sums = [[0.0; CORNERS]; 2];
        let mut rises = [[0.0; CORNERS]; 2];
        for x in 0..CORNERS {
            sums[0][x] = r0[x] + 4.0 * r1[x] + r2[x];
            sums[1][x] = r2[x] + 4.0 * r3[x] + r4[x];
            rises[0][x] = r2[x] - r0[x];
            rises[1][x] = r4[x] - r2[x];
        }
        // Slopes along x and along z of the quarters: near and far, each left and right.
        let mut slopes = [[[0.0; SECTOR_LEAVES]; 4]; 2];
        for far in 0..2 {
            let (sums, rises) = (&sums[far], &rises[far]);
            for i in 0..SECTOR_LEAVES {
                let x = i * LEAF_EDGE;
                slopes[0][2 * far][i] = (sums[x + 2] - sums[x]) * share;
                slopes[0][2 * far + 1][i] = (sums[x + 4] - sums[x + 2]) * share;
                slopes[1][2 * far][i] = (rises[x] + 4.0 * rises[x + 1] + rises[x + 2]) * share;
                slopes[1][2 * far + 1][i] =
                    (rises[x + 2] + 4.0 * rises[x + 3] + rises[x + 4]) * share;
            }
        }
        // The mean, and the three bends of `Relief`.
        let mut means = [[0.0; SECTOR_LEAVES]; 2];
        let mut bends = [[[0.0; SECTOR_LEAVES]; 3]; 2];
        let mut largest = [0.0f32; SECTOR_LEAVES];
        for axis in 0..2 {
            let [s0, s1, s2, s3] = &slopes[axis];
            let [along_x, along_z, both] = &mut bends[axis];
            for i in 0..SECTOR_LEAVES {
                let (near, far) = (s0[i] + s1[i], s2[i] + s3[i]);
                let (near_rise, far_rise) = (s1[i] - s0[i], s3[i] - s2[i]);
                means[axis][i] = 0.25 * (near + far);
                along_x[i] = 0.25 * (near_rise + far_rise);
                along_z[i] = 0.25 * (far - near);
                both[i] = 0.25 * (far_rise - near_rise);
                let size = along_x[i].abs().max(along_z[i].abs()).max(both[i].abs());
                largest[i] = largest[i].max(size);
            }
        }
        let mut stored = [0u32; SECTOR_LEAVES];
        let mut per_step = [0.0f32; SECTOR_LEAVES];
        for i in 0..SECTOR_LEAVES {
            let largest = largest[i] * (1.0 / BEND_RANGE);
            // The binary logarithm of a number between a half and one is -1 in a float's exponent.
            let halvings = (126 - ((largest * largest).to_bits() >> 23) as i32).clamp(0, 7) as u32;
            stored[i] = halvings;
            // The root of 2^halvings.
            per_step[i] = 7.0 / BEND_RANGE * f32::from_bits((127 + halvings) << 23).sqrt();
        }
        for (index, bends) in bends.iter().flatten().enumerate() {
            for i in 0..SECTOR_LEAVES {
                let steps = (bends[i] * per_step[i]).clamp(-7.0, 7.0).round_ties_even();
                // SAFETY: slopes are numbers, and the clamp keeps them in range.
                let steps: i32 = unsafe { steps.to_int_unchecked() };
                stored[i] |= (steps as u32 & 0xf) << (8 + 4 * index);
            }
        }
        for (i, tile) in tiles.iter_mut().enumerate() {
            let [slope_x, slope_z] = [means[0][i], means[1][i]];
            let share = 1.0 / (slope_x.abs() + 1.0 + slope_z.abs());
            tile.normal = [-slope_x * share, share, -slope_z * share];
            tile.relief.bends = stored[i];
        }
    }
}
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
                relief: Relief {
                    roughness: roughness.at(height),
                    bends: 0,
                },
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
    use crate::{
        globe::Face,
        glsl,
        terrain::{Block, DEFAULT_SEED, Terrain, solid_tops},
        vector::{length, sum},
        world::{EARTH_RADIUS, VOXEL_EDGE},
    };

    #[test]
    fn stored_planes_match_the_shaders() {
        glsl::assert_constants(&[
            ("no_plane", Plane::NONE as f64),
            ("plane_normal_scale", PLANE_NORMAL_SCALE.into()),
            ("rough_normal_scale", ROUGH_NORMAL_SCALE.into()),
            ("rough_distance_scale", ROUGH_DISTANCE_SCALE.into()),
            ("bend_range", BEND_RANGE.into()),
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
                relief: Relief::default(),
            };
            let result = Plane::unpacked(plane.packed());
            assert!((result.distance - plane.distance).abs() <= plane.distance.abs() / 32768.0);
            assert_eq!(result.relief, plane.relief);
            for axis in 0..3 {
                assert!((result.normal[axis] - plane.normal[axis]).abs() < 1e-4);
            }
            // Those with a relief take fewer digits.
            let plane = Plane {
                distance: b * 3.9,
                relief: Relief {
                    roughness: (i + 8) as f32 / 4008.0 * 0.49,
                    bends: (i as u32).wrapping_mul(0x9e37_79b1) & !0xf8,
                },
                ..plane
            };
            let result = Plane::unpacked(plane.packed());
            assert!((result.distance - plane.distance).abs() <= 1.0 / ROUGH_DISTANCE_SCALE);
            let apart = result.relief.roughness - plane.relief.roughness;
            assert!(apart.abs() <= 0.51 / ROUGHNESS_SCALE);
            assert_eq!(result.relief.bends, plane.relief.bends);
            for axis in 0..3 {
                assert!((result.normal[axis] - plane.normal[axis]).abs() < 4e-3);
            }
        }
    }

    /// The tiles of a block that has heights at its corners. O(BLOCK_EDGE^2).
    fn rough_tiles(terrain: Terrain, block: Block) -> Vec<Tile> {
        let mut corners = vec![0.0; CORNERS * CORNERS];
        let mut heights = vec![0.0; SECTOR_EDGE * SECTOR_EDGE];
        let mut tops = vec![0; heights.len()];
        let mut tiles = vec![Tile::default(); SECTOR_LEAVES * SECTOR_LEAVES];
        terrain.corners(block, &mut corners);
        mean_heights(&corners, &mut heights);
        solid_tops(&heights, block.level, &mut tops);
        let roughness = terrain.roughness(block.level);
        fit_tiles(&heights, &tops, block.level, &roughness, &mut tiles);
        fit_quarters(&corners, block.level, &mut tiles);
        tiles
    }
    fn slope(tile: &Tile) -> [f32; 2] {
        let [x, up, z] = tile.normal;
        [-x / up, -z / up]
    }
    /// That of the quarter at a place, counted in quarters.
    fn quarter_slope(tiles: &[Tile], [x, z]: [usize; 2]) -> [f32; 2] {
        let tile = &tiles[z / 2 * SECTOR_LEAVES + x / 2];
        let side = [x, z].map(|axis| (axis % 2) as f32 * 2.0 - 1.0);
        let (slope, bend) = (slope(tile), tile.relief.bend(side));
        [slope[0] + bend[0], slope[1] + bend[1]]
    }

    #[test]
    fn quarters_have_the_slopes_of_the_leaves_of_the_next_finer_level() {
        let terrain = Terrain::new(DEFAULT_SEED, EARTH_RADIUS);
        for level in 7..terrain.levels() {
            let across = (terrain.globe().edge >> level) / SECTOR_EDGE as i64;
            let (mut apart, mut size) = (0.0, 0.0);
            for i in 0..8 {
                let position = [i * 7919 % across, i * 104_729 % across];
                let block = |level, position| Block {
                    face: Face::ALL[2],
                    level,
                    position,
                };
                let coarse = rough_tiles(terrain, block(level, position));
                let fine =
                    rough_tiles(terrain, block(level - 1, position.map(|axis| 2 * axis + 1)));
                for (index, tile) in fine.iter().enumerate() {
                    let place = [index % SECTOR_LEAVES, index / SECTOR_LEAVES];
                    let quarter = quarter_slope(&coarse, place.map(|axis| axis + SECTOR_LEAVES));
                    let leaf = slope(tile);
                    for axis in 0..2 {
                        apart += (quarter[axis] - leaf[axis]).powi(2);
                        size += leaf[axis].powi(2);
                    }
                }
            }
            let apart = (apart / size).sqrt();
            // Where the finer level has shorter waves, little is left of them in the mean of a leaf.
            assert!(apart < 0.17, "level {level}: {apart}");
        }
    }

    #[test]
    fn levels_are_as_much_rougher_as_the_slopes_that_they_leave_out() {
        let terrain = Terrain::new(DEFAULT_SEED, EARTH_RADIUS);
        let globe = terrain.globe();
        let [first, second] = glsl::constant_vector("slopes_lost")[..] else {
            panic!("two numbers")
        };
        for level in 6..terrain.levels() {
            let across = (globe.edge >> level) / SECTOR_EDGE as i64;
            let (mut shown, mut whole) = (0.0, 0.0);
            // Finer levels show rarer places in as many blocks.
            let blocks = if level < 9 { 600 } else { 150 };
            for i in 0..blocks {
                let block = Block {
                    face: Face::ALL[(i % 6) as usize],
                    level,
                    position: [i * 7919 % across, i * 104_729 % across],
                };
                // Slopes are in metres for each metre, but voxels are not everywhere as wide as high.
                let ends = [100, 101].map(|x| {
                    let place = [x, 100].map(|axis| (axis << level) as f64);
                    let place = [0, 1].map(|axis| {
                        let first = (block.position[axis] * SECTOR_EDGE as i64) << level;
                        first as f64 + place[axis] - 0.5 * globe.edge as f64
                    });
                    globe.direction(block.face.tile(), place)
                });
                let apart = length(sum([(1.0, ends[0]), (-1.0, ends[1])]));
                let width = apart * globe.radius / VOXEL_EDGE / f64::from(1u32 << level);
                let tiles = rough_tiles(terrain, block);
                for index in 0..tiles.len() {
                    let place = [
                        2 * (index % SECTOR_LEAVES) + index % 2,
                        2 * (index / SECTOR_LEAVES) + index / 2 % 2,
                    ];
                    let [x, z] = quarter_slope(&tiles, place).map(f64::from);
                    let slopes = 0.5 * (x * x + z * z) / (width * width);
                    let count = (tiles.len() * blocks as usize) as f64;
                    shown += slopes / count;
                    whole += (slopes + f64::from(tiles[index].relief.roughness).powi(2)) / count;
                }
            }
            let [shown, whole] = [shown, whole].map(|square| square / 0.260f64.powi(2));
            assert!((whole - 1.0).abs() < 0.03, "level {level}: {whole}");
            // As `slopes_left` in shaders/shading.glsl.
            let share = f64::from(2u32 << level) * 4.0 / f64::from(terrain.broadest_waves());
            let expected = 1.0 / (1.0 + share * (first + second * share * share));
            assert!(
                (shown - expected).abs() < 0.09,
                "level {level}: {shown} {expected}"
            );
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
