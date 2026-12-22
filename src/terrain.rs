//! The procedural terrain height function.
//!
//! The surface is a sum of noises in the space that the planet is in, so it has no seams. Each
//! is evaluated only at points in fixed places on the grid, and smooth curves lead from point to
//! point. A noise of wide hills needs few points, so most of the work for a column is to follow
//! the curves.
//!
//! Heights come in blocks of [`BLOCK_EDGE`]^2 columns. The blocks of coarser levels use fewer
//! points, and their heights differ by up to a twentieth of a voxel.

use crate::{
    globe::{Face, Globe, uncapping},
    vector::Complex,
    vectorised::vectorised,
    world::VOXEL_EDGE,
};
use std::ops::Range;

/// The seed of the world that a new game shows.
pub const DEFAULT_SEED: u32 = 0x4a6f_7264;

// Each noise mixes its own number into the seed.
const WARP_SEEDS: [u32; 3] = [0x68bc_21eb, 0x02e5_be93, 0x5a1d_7c39];
const BROAD_SEEDS: [u32; 2] = [0x967a_889b, 0x368c_c8b7];
const RIDGE_SEED: u32 = 0x4f1b_bcdc;
const DETAIL_SEED: u32 = 0xb529_7a4d;

/// How a noise is evaluated, in binary logarithms.
#[derive(Clone, Copy)]
struct Wave {
    /// The wavelength in voxels.
    length: u32,
    /// The third power of the points along that with which the curves stray from the heights by
    /// a tenth of a full-size voxel. They get eight times as far from them with half the points.
    precision: u32,
}
const WARP_WAVE: Wave = Wave {
    length: 15,
    precision: 19,
};
const BROAD_WAVES: [Wave; 2] = [
    Wave {
        length: 15,
        precision: 20,
    },
    Wave {
        length: 14,
        precision: 18,
    },
];
const RIDGE_WAVE: Wave = Wave {
    length: 13,
    precision: 20,
};
const DETAIL_WAVE: Wave = Wave {
    length: 11,
    precision: 16,
};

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
pub const MINIMUM_HEIGHT: f32 = BASE_HEIGHT - HIGHEST_NOISE * (BROAD_AMPLITUDE + DETAIL_AMPLITUDE);
pub const MAXIMUM_HEIGHT: f32 =
    BASE_HEIGHT + HIGHEST_NOISE * (BROAD_AMPLITUDE + DETAIL_AMPLITUDE) + RIDGE_AMPLITUDE;

/// The height of columns that have no ground at all.
pub const NO_GROUND: f32 = -((1u32 << 28) as f32);

/// Columns along each edge of a block.
pub const BLOCK_EDGE: usize = 256;

/// A square of columns on a face, whose voxels have an edge of 2^`level` full-size ones.
/// Blocks are counted along x and z from the lowest corner of the face, and those at the
/// other edges may reach beyond it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub face: Face,
    pub level: u32,
    pub position: [i64; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Terrain {
    pub seed: u32,
    pub globe: Globe,
}
impl Terrain {
    /// Writes the surface heights of a block in voxels, row by row along x, each for the middle
    /// of a column. O(BLOCK_EDGE^2).
    pub fn heights(self, block: Block, out: &mut [f32]) {
        self.part_heights(Part::new(block), out);
    }
    /// Writes the heights of part of a block, of which `out` begins with the first column.
    /// O(BLOCK_EDGE * part.size), and that for each of O(log(part.size)) smaller parts if a
    /// corner of the cube is close by.
    fn part_heights(self, part: Part, out: &mut [f32]) {
        let patch = Patch::new(self.globe, part);
        if patch.reaches(part) {
            self.row_heights(&patch, part, 0..part.size, out);
            return;
        }
        for [x, z] in [[0, 0], [1, 0], [0, 1], [1, 1]] {
            let first = (z * BLOCK_EDGE + x) * part.size / 2;
            self.part_heights(part.quarter([x, z]), &mut out[first..]);
        }
    }
    /// Writes the heights of some rows of a part. O(BLOCK_EDGE * rows).
    fn row_heights(self, patch: &Patch, part: Part, rows: Range<usize>, out: &mut [f32]) {
        if part.size <= LANES {
            evaluate_few(self.seed, patch, part, rows, out);
        } else {
            evaluate_many(self.seed, patch, part, rows, out);
        }
    }

    /// Surface height, in voxels, of a full-size column on a face, counted from its lowest
    /// corner: exactly that in the column's block. O(BLOCK_EDGE).
    pub fn height(self, face: Face, column: [i64; 2]) -> f32 {
        let edge = BLOCK_EDGE as i64;
        let position = column.map(|axis| axis.div_euclid(edge));
        let [mut x, mut z] = column.map(|axis| axis.rem_euclid(edge) as usize);
        let mut part = Part::new(Block {
            face,
            level: 0,
            position,
        });
        let mut patch = Patch::new(self.globe, part);
        while !patch.reaches(part) {
            let half = part.size / 2;
            part = part.quarter([x / half, z / half]);
            patch = Patch::new(self.globe, part);
            (x, z) = (x % half, z % half);
        }
        let mut heights = [0.0; BLOCK_EDGE];
        self.row_heights(&patch, part, z..z + 1, &mut heights);
        heights[x]
    }
}

/// A square of columns that are 2^`stride_shift` voxels apart.
#[derive(Clone, Copy)]
struct Part {
    face: Face,
    stride_shift: u32,
    /// The lowest corner, in full-size voxels from that of the face.
    origin: [i64; 2],
    size: usize,
}
impl Part {
    /// All of a block.
    fn new(block: Block) -> Self {
        Self {
            face: block.face,
            stride_shift: block.level,
            origin: (block.position).map(|axis| axis * (BLOCK_EDGE as i64) << block.level),
            size: BLOCK_EDGE,
        }
    }
    /// The lower or upper half along x and z.
    fn quarter(self, [x, z]: [usize; 2]) -> Self {
        let size = self.size / 2;
        let step = |half: usize| ((half * size) as i64) << self.stride_shift;
        Self {
            origin: [self.origin[0] + step(x), self.origin[1] + step(z)],
            size,
            ..self
        }
    }
    /// Voxels from the middle of the part to its outermost columns.
    fn radius(self) -> f64 {
        (self.size - 1) as f64
            * f64::from(1u32 << self.stride_shift)
            * std::f64::consts::FRAC_1_SQRT_2
    }
}

vectorised! {
fn evaluate_many(seed: u32, patch: &Patch, part: Part, rows: Range<usize>, out: &mut [f32]) {
    evaluate::<BLOCK_EDGE>(seed, patch, part, rows, out);
}
}
vectorised! {
fn evaluate_few(seed: u32, patch: &Patch, part: Part, rows: Range<usize>, out: &mut [f32]) {
    evaluate::<LANES>(seed, patch, part, rows, out);
}
}
/// Writes the heights of some rows of a part, each with `N` columns, of which it may use fewer.
/// O(rows * N).
#[inline(always)]
fn evaluate<const N: usize>(
    seed: u32,
    patch: &Patch,
    part: Part,
    rows: Range<usize>,
    out: &mut [f32],
) {
    let columns = Points::columns(part);
    let noise = |salt, wave| Noise::<N>::new(seed ^ salt, wave, patch, columns, part.stride_shift);
    let mut noises = [
        noise(BROAD_SEEDS[0], BROAD_WAVES[0]),
        noise(BROAD_SEEDS[1], BROAD_WAVES[1]),
        noise(RIDGE_SEED, RIDGE_WAVE),
        noise(DETAIL_SEED, DETAIL_WAVE),
    ];
    let mut places =
        (noises.each_ref()).map(|noise| Places::new(seed, patch, noise.points, part.stride_shift));
    // Noises with the same points share their places: those of the first one.
    let owner = [0, 1, 2, 3].map(|i| {
        let is_same = |other: &Noise<N>| !other.is_flat && other.points == noises[i].points;
        noises.iter().position(is_same).unwrap_or(i)
    });

    for noise in &mut noises {
        noise.skip_to(rows.start);
    }
    let mut values = [[0.0; N]; 4];
    for (row, out) in rows.zip(out.chunks_mut(BLOCK_EDGE)) {
        for i in 0..noises.len() {
            while owner[i] == i && noises[i].is_short_of(row) {
                let places = places[i].row(noises[i].count);
                for k in i..noises.len() {
                    if owner[k] == i && !noises[k].is_flat {
                        noises[k].push(places);
                    }
                }
            }
            noises[i].row(row, &mut values[i]);
        }
        let [broad_low, broad_high, ridge, detail] = &values;
        let mut heights = [0.0; N];
        for i in 0..N {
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
        out[..part.size].copy_from_slice(&heights[..part.size]);
    }
}
vectorised! {
/// The [`solid_top`] of every height, with the same condition. O(heights).
pub fn solid_tops(heights: &[f32], level: u32, out: &mut [i32]) {
    for (top, height) in out.iter_mut().zip(heights) {
        *top = solid_top(*height, level);
    }
}
}

/// Where the grid around the middle of a part is in space.
struct Patch {
    /// The middle, in voxels from the lowest corner of the face.
    middle: [f64; 2],
    cap: Cap,
    /// From voxels to a point in the plane that touches the sphere in the middle, if voxels are
    /// square everywhere.
    terms: [Complex; PATCH_TERMS],
    /// How many of such voxels from the middle the terms are good for.
    reach: f64,
    /// Terms that make a difference to the places of a noise.
    count: usize,
    /// Along x, up, and along z there, as long as the planet's radius in voxels.
    axes: [[f64; 3]; 3],
}
/// The cap around the corner of the cube that is closest to a patch.
struct Cap {
    /// Of the corner, in voxels from the middle of the patch.
    place: [f64; 2],
    radius: f64,
    /// How much further away from the corner the middle would be if voxels were square everywhere.
    stretch: f64,
    /// Whether any place that matters for the patch lies inside.
    is_near: bool,
}
impl Cap {
    /// How much longer ways can be than on the grid if voxels were square, up to some voxels
    /// from the middle of the patch.
    fn stretch(&self, reach: f64) -> f64 {
        let closest = (self.place[0].hypot(self.place[1]) - reach).max(0.0) / self.radius;
        uncapping(closest * closest)
    }
    /// Takes places, in voxels from the middle of the patch, to where they would be if voxels
    /// were square everywhere. O(N).
    #[inline(always)]
    fn remove<const N: usize>(&self, xs: &mut [f64; N], zs: &mut [f64; N]) {
        let [corner_x, corner_z] = self.place;
        let share = 1.0 / (self.radius * self.radius);
        for i in 0..N {
            let (x, z) = (xs[i] - corner_x, zs[i] - corner_z);
            let stretch = uncapping((x * x + z * z) * share);
            xs[i] = xs[i] * stretch + corner_x * (self.stretch - stretch);
            zs[i] = zs[i] * stretch + corner_z * (self.stretch - stretch);
        }
    }
}
const PATCH_TERMS: usize = 16;
/// The part of the way to the closest corner of the cube that the terms are good for. A
/// place at the end of it is wrong by less than a millionth of its distance.
const PATCH_REACH: f64 = 0.45;
/// Points for curves lie outside of a part, no further than this many times its radius.
const PATCH_EXTENT: f64 = 8.0;
impl Patch {
    fn new(globe: Globe, part: Part) -> Self {
        let half = (part.size as i64) << part.stride_shift;
        let middle = part.origin.map(|axis| axis as f64 + half as f64 * 0.5);
        let from_middle = middle.map(|axis| axis - globe.edge as f64 * 0.5);
        let tile = part.face.tile();
        let chart = globe.chart(tile, globe.direction(tile, from_middle));
        let radius = globe.radius / VOXEL_EDGE;
        let corner = globe.corner(from_middle);
        let mut cap = Cap {
            place: [corner[0] - from_middle[0], corner[1] - from_middle[1]],
            radius: globe.cap(),
            stretch: 1.0,
            is_near: false,
        };
        cap.stretch = cap.stretch(0.0);
        let extent = PATCH_EXTENT * part.radius();
        cap.is_near = cap.stretch(extent) > 1.0;
        // Each term adds this much less than the one before.
        let ratio = extent * cap.stretch(extent) / chart.reach();
        let count = (-24.0 / ratio.log2()).ceil() as usize + 1;
        Self {
            middle,
            cap,
            reach: PATCH_REACH * chart.reach(),
            terms: chart.inward(),
            count: if ratio < 1.0 {
                count.min(PATCH_TERMS)
            } else {
                PATCH_TERMS
            },
            axes: chart.axes.map(|axis| axis.map(|part| part * radius)),
        }
    }
    /// Whether the terms are good for all columns of the part.
    fn reaches(&self, part: Part) -> bool {
        self.is_good_for(part.radius())
    }
    /// Whether the terms are good up to some voxels from the middle.
    fn is_good_for(&self, radius: f64) -> bool {
        radius * self.cap.stretch(radius) <= self.reach
    }
    /// Where a row of points is, in voxels from the middle of the planet. O(PATCH_TERMS * N).
    #[inline(always)]
    fn places<const N: usize>(&self, points: Points, row: usize) -> [[f64; N]; 3] {
        let stride = points.stride();
        let first = points.first[0] - self.middle[0];
        let mut xs = [0.0; N];
        for (i, x) in xs.iter_mut().enumerate() {
            *x = first + i as f64 * stride;
        }
        let mut zs = [points.first[1] + row as f64 * stride - self.middle[1]; N];
        if self.cap.is_near {
            self.cap.remove(&mut xs, &mut zs);
        }
        // The point in the plane, one term after the other.
        let (mut real, mut imaginary) = ([0.0; N], [0.0; N]);
        for term in self.terms[..self.count].iter().rev() {
            for i in 0..N {
                let (x, z) = (xs[i], zs[i]);
                let (a, b) = (real[i] + term[0], imaginary[i] + term[1]);
                (real[i], imaginary[i]) = (a * x - b * z, a * z + b * x);
            }
        }
        let mut places = [[0.0; N]; 3];
        let [x, up, z] = &self.axes;
        for i in 0..N {
            let square = real[i] * real[i] + imaginary[i] * imaginary[i];
            let share = 1.0 / (1.0 + square);
            let along_x = 2.0 * real[i] * share;
            let upwards = (1.0 - square) * share;
            let along_z = 2.0 * imaginary[i] * share;
            for axis in 0..3 {
                places[axis][i] = along_x * x[axis] + upwards * up[axis] + along_z * z[axis];
            }
        }
        places
    }
}

/// A square of places where a noise is evaluated: `first + index * 2^stride_shift` on both
/// axes, in voxels from the lowest corner of the face.
#[derive(Clone, Copy, PartialEq)]
struct Points {
    first: [f64; 2],
    stride_shift: u32,
    size: usize,
}
impl Points {
    /// The middles of a part's columns.
    fn columns(part: Part) -> Self {
        let half = f64::from(1u32 << part.stride_shift) * 0.5;
        Self {
            first: part.origin.map(|axis| axis as f64 + half),
            stride_shift: part.stride_shift,
            size: part.size,
        }
    }
    fn stride(self) -> f64 {
        f64::from(1u32 << self.stride_shift)
    }
    /// Those further apart that curves through these need. The curve through the first
    /// column starts one point before it.
    fn around(self, stride_shift: u32) -> Self {
        let stride = f64::from(1u32 << stride_shift);
        let first = self
            .first
            .map(|axis| ((axis / stride).floor() - 1.0) * stride);
        let mut points = Self {
            first,
            stride_shift,
            size: 0,
        };
        points.size = [0, 1]
            .map(|axis| points.before(self, axis, self.size - 1).0 as usize + 4)
            .into_iter()
            .fold(0, usize::max);
        points
    }
    /// The first of the four points along an axis around another set's point, and how far that
    /// is on the way from the second of them to the third.
    #[inline(always)]
    fn before(self, others: Self, axis: usize, index: usize) -> (u32, f32) {
        let start = (others.first[axis] - self.first[axis]) * (1.0 / self.stride());
        let step = others.stride() / self.stride();
        // Exact, as all of these are short binary fractions.
        let place = start + index as f64 * step - 1.0;
        let first = place as u32;
        (first, (place - f64::from(first)) as f32)
    }
}

/// Binary logarithm of the voxels along the shortest wavelength that a level shows.
const FEWEST_VOXELS_SHIFT: u32 = 2;

/// A gradient noise over a square of points. Its rows have to be asked for in order.
struct Noise<const N: usize> {
    seed: u32,
    wavelength_shift: u32,
    /// The voxels are so large that they would only show it at random places, so that it is
    /// left out.
    is_flat: bool,
    /// Where its values are wanted.
    wanted: Points,
    /// Where it is evaluated: the same unless points further apart are enough.
    points: Points,
    curves: Option<Curves<N>>,
    /// The last four rows of points, with curves already followed to everything wanted.
    rows: [[f32; N]; 4],
    /// Rows of points evaluated so far.
    count: usize,
}
/// For each wanted point of a row, the first of the four points that shape the curve through
/// it, and their weights.
struct Curves<const N: usize> {
    first: [u32; N],
    weights: [[f32; N]; 4],
}
impl<const N: usize> Noise<N> {
    /// O(N).
    #[inline(always)]
    fn new(seed: u32, wave: Wave, patch: &Patch, wanted: Points, level: u32) -> Self {
        let mut noise = Self {
            seed,
            wavelength_shift: wave.length,
            is_flat: wave.length < level + FEWEST_VOXELS_SHIFT,
            wanted,
            points: wanted,
            curves: None,
            rows: [[0.0; N]; 4],
            count: 0,
        };
        if noise.is_flat {
            return noise;
        }
        let stride_shift = wave.length - wave.precision.saturating_sub(level).div_ceil(3);
        if stride_shift <= wanted.stride_shift {
            return noise;
        }
        let points = wanted.around(stride_shift);
        let last = (points.size - 1) as f64 * points.stride();
        let furthest = |axis: usize| {
            let first = points.first[axis] - patch.middle[axis];
            first.abs().max((first + last).abs())
        };
        if !patch.is_good_for(furthest(0).hypot(furthest(1))) {
            return noise;
        }
        noise.points = points;
        // Arrays of their own let the loop vectorise.
        let (mut first, mut weights) = ([0; N], [[0.0; N]; 4]);
        let [w0, w1, w2, w3] = &mut weights;
        for i in 0..wanted.size {
            let share;
            (first[i], share) = points.before(wanted, 0, i);
            [w0[i], w1[i], w2[i], w3[i]] = curve_weights(share);
        }
        noise.curves = Some(Curves { first, weights });
        noise
    }

    /// The first and the last row of points that a wanted row needs.
    #[inline(always)]
    fn needed(&self, row: usize) -> [usize; 2] {
        match self.curves {
            Some(_) => {
                let first = self.points.before(self.wanted, 1, row).0 as usize;
                [first, first + 3]
            }
            None => [row; 2],
        }
    }
    /// Leaves out rows of points that no wanted row from this one on needs.
    #[inline(always)]
    fn skip_to(&mut self, row: usize) {
        self.count = self.count.max(self.needed(row)[0]);
    }
    /// Whether a wanted row needs more rows of points.
    #[inline(always)]
    fn is_short_of(&self, row: usize) -> bool {
        self.count <= self.needed(row)[1] && !self.is_flat
    }

    /// Evaluates the next row of points, at places in space. O(N).
    #[inline(always)]
    fn push(&mut self, places: &[[f64; N]; 3]) {
        let mut known = [0.0; N];
        for start in (0..self.points.size).step_by(LANES) {
            let lanes = start..start + LANES;
            let places = (places.each_ref()).map(|axis| axis[lanes.clone()].try_into().unwrap());
            let values = gradient_noise(places, self.wavelength_shift, self.seed);
            known[lanes].copy_from_slice(&values);
        }
        let row = &mut self.rows[self.count % 4];
        self.count += 1;
        let Some(Curves { first, weights }) = &self.curves else {
            *row = known;
            return;
        };
        let [w0, w1, w2, w3] = weights;
        for i in 0..N {
            let at = |step: usize| known[(first[i] as usize + step) % N];
            row[i] = (w0[i] * at(0) + w1[i] * at(1)) + (w2[i] * at(2) + w3[i] * at(3));
        }
    }

    /// Values in a wanted row that is not short of points. O(N).
    #[inline(always)]
    fn row(&self, row: usize, out: &mut [f32; N]) {
        if self.curves.is_none() {
            *out = self.rows[row % 4];
            return;
        }
        let (first, share) = self.points.before(self.wanted, 1, row);
        let [w0, w1, w2, w3] = curve_weights(share);
        let [r0, r1, r2, r3] = [0, 1, 2, 3].map(|i| &self.rows[(first as usize + i) % 4]);
        for i in 0..N {
            out[i] = (w0 * r0[i] + w1 * r1[i]) + (w2 * r2[i] + w3 * r3[i]);
        }
    }
}

/// Weights of four points in a row for a place between the middle two. The curve is a
/// Catmull-Rom spline: it passes through every point without a kink.
#[inline(always)]
fn curve_weights(t: f32) -> [f32; 4] {
    [
        t * (t * (1.0 - 0.5 * t) - 0.5),
        1.0 + t * t * (1.5 * t - 2.5),
        t * (0.5 + t * (2.0 - 1.5 * t)),
        t * t * (0.5 * t - 0.5),
    ]
}

/// Where the points of a square are in space, each moved some way by three noises before
/// others are looked up there. The rows have to be asked for in order.
struct Places<'a, const N: usize> {
    patch: &'a Patch,
    points: Points,
    warps: [Noise<N>; 3],
    row: Option<usize>,
    /// Along the three axes of space, in voxels.
    places: [[f64; N]; 3],
}
impl<'a, const N: usize> Places<'a, N> {
    /// O(N).
    #[inline(always)]
    fn new(seed: u32, patch: &'a Patch, points: Points, level: u32) -> Self {
        let warp = |salt| Noise::new(seed ^ salt, WARP_WAVE, patch, points, level);
        Self {
            patch,
            points,
            warps: WARP_SEEDS.map(warp),
            row: None,
            places: [[0.0; N]; 3],
        }
    }

    /// O(N).
    #[inline(always)]
    fn row(&mut self, row: usize) -> &[[f64; N]; 3] {
        if self.row != Some(row) {
            assert!(self.row < Some(row), "the noises of older rows are gone");
            self.row = Some(row);
            self.places = self.patch.places(self.points, row);
            // All three have the same points.
            for warp in &mut self.warps {
                warp.skip_to(row);
            }
            while self.warps[0].is_short_of(row) {
                let Noise { points, count, .. } = self.warps[0];
                let places = if points == self.points {
                    self.places
                } else {
                    self.patch.places(points, count)
                };
                for warp in &mut self.warps {
                    warp.push(&places);
                }
            }
            for (warp, places) in self.warps.iter().zip(&mut self.places) {
                let mut moved = [0.0; N];
                warp.row(row, &mut moved);
                for (place, moved) in places.iter_mut().zip(moved) {
                    *place += f64::from(moved * WARP_AMPLITUDE);
                }
            }
        }
        &self.places
    }
}
/// Places evaluated together: two registers on the widest CPUs.
const LANES: usize = 32;
type Lanes = [f32; LANES];

/// The cells of a lattice that places are in, and how far they are on the way through them.
#[inline(always)]
fn split(places: [f64; LANES], scale: f64) -> ([i32; LANES], Lanes) {
    let (mut cells, mut fractions) = ([0; LANES], [0.0; LANES]);
    for i in 0..LANES {
        let place = places[i] * scale;
        let cell = place.floor();
        // SAFETY: no planet is as large as 2^30 cells.
        cells[i] = unsafe { cell.to_int_unchecked() };
        fractions[i] = (place - cell) as f32;
    }
    (cells, fractions)
}

/// Three-dimensional gradient noise on a lattice of 2^`shift` voxels, up to
/// [`HIGHEST_NOISE`] and down to its opposite. O(LANES).
#[inline(always)]
fn gradient_noise([x, y, z]: [[f64; LANES]; 3], shift: u32, seed: u32) -> Lanes {
    let scale = 1.0 / f64::from(1u32 << shift);
    let (cells_x, x) = split(x, scale);
    let (cells_y, y) = split(y, scale);
    let (cells_z, z) = split(z, scale);
    // What the gradients of the eight corners contribute: right, then up, then forward.
    let mut parts = [[0.0f32; LANES]; 8];
    for right in 0..2 {
        let mut hashes = [0u32; LANES];
        for i in 0..LANES {
            hashes[i] = avalanche(seed ^ (cells_x[i] + right) as u32);
        }
        for up in 0..2 {
            let mut hashes = hashes;
            for i in 0..LANES {
                hashes[i] = avalanche(hashes[i] ^ (cells_y[i] + up) as u32);
            }
            for forward in 0..2 {
                let part = &mut parts[(right + 2 * up + 4 * forward) as usize];
                for i in 0..LANES {
                    let hash = avalanche(hashes[i] ^ (cells_z[i] + forward) as u32);
                    let (x, y, z) = (x[i] - right as f32, y[i] - up as f32, z[i] - forward as f32);
                    part[i] = NOISE_SCALE * gradient_dot(hash, x, y, z);
                }
            }
        }
    }
    for (half, places) in [(4, z), (2, y), (1, x)] {
        for k in 0..half {
            for i in 0..LANES {
                parts[k][i] = lerp(parts[k][i], parts[k + half][i], quintic(places[i]));
            }
        }
    }
    parts[0]
}
/// Most values lie within 0.3 of zero then, as the heights are made for.
const NOISE_SCALE: f32 = 1.13;
/// Without the factor above, the noise stays below 1.037.
const HIGHEST_NOISE: f32 = 1.037 * NOISE_SCALE;

#[inline(always)]
fn avalanche(mut value: u32) -> u32 {
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846c_a68b);
    value ^ (value >> 16)
}
/// Dot product with one of twelve gradients, from the middle of a cube to its edges.
#[inline(always)]
fn gradient_dot(hash: u32, x: f32, y: f32, z: f32) -> f32 {
    let negate = |value: f32, bit: u32| f32::from_bits(value.to_bits() ^ (bit & 1) << 31);
    // Three bits choose the axis that is left out, two the signs of the others.
    let axis = (hash >> 2 & 0xffff) * 3 >> 16;
    let a = if axis == 0 { y } else { x };
    let b = if axis == 2 { y } else { z };
    negate(a, hash) + negate(b, hash >> 1)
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
/// does not lie above the surface. The height must be one that the terrain can have: only
/// then does the result fit an integer.
#[inline(always)]
pub fn solid_top(height: f32, level: u32) -> i32 {
    let voxels = height * (1.0 / (1u32 << level) as f32) + 0.5;
    // SAFETY: the terrain envelope keeps every height within [`MAXIMUM_HEIGHT`] voxels of zero.
    unsafe { voxels.floor().to_int_unchecked() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::{Vector, unit};

    fn terrain() -> Terrain {
        Terrain {
            seed: DEFAULT_SEED,
            globe: Globe::new(6_371_000.0),
        }
    }
    fn top() -> Face {
        Face::of([0.0, 1.0, 0.0])
    }

    /// The generator's definition written out for one direction.
    fn reference(terrain: Terrain, direction: Vector, level: u32) -> f64 {
        let noise = |place: Vector, wave: Wave, salt: u32| {
            if wave.length < level + 2 {
                return 0.0;
            }
            let place = place.map(|axis| axis / f64::from(1u32 << wave.length));
            let mut value = 0.0;
            for corner in 0..8 {
                let mut hash = terrain.seed ^ salt;
                let mut weight = 1.0;
                let mut way = [0.0; 3];
                for i in 0..3 {
                    let step = f64::from(corner >> i & 1);
                    let cell = place[i].floor() + step;
                    hash = avalanche(hash ^ cell as i32 as u32);
                    way[i] = place[i] - cell;
                    let near = 1.0 - way[i].abs();
                    weight *= near * near * near * (near * (near * 6.0 - 15.0) + 10.0);
                }
                let axes = [[1, 2], [0, 2], [0, 1]][(((hash >> 2) & 0xffff) * 3 >> 16) as usize];
                let sign = |bit: u32| if hash >> bit & 1 == 0 { 1.0 } else { -1.0 };
                value += weight * (sign(0) * way[axes[0]] + sign(1) * way[axes[1]]);
            }
            value * f64::from(NOISE_SCALE)
        };
        let place = direction.map(|axis| axis * terrain.globe.radius / VOXEL_EDGE);
        let warped = [0, 1, 2]
            .map(|i| place[i] + f64::from(WARP_AMPLITUDE) * noise(place, WARP_WAVE, WARP_SEEDS[i]));
        let broad: f64 = (0..2)
            .map(|i| f64::from(BROAD_SHARES[i]) * noise(warped, BROAD_WAVES[i], BROAD_SEEDS[i]))
            .sum();
        let ridge = 1.0 - noise(warped, RIDGE_WAVE, RIDGE_SEED).abs();
        let [begin, end] = RIDGE_ONSET.map(f64::from);
        let mask = ((broad - begin) / (end - begin)).clamp(0.0, 1.0);
        let mask = mask * mask * (3.0 - 2.0 * mask);
        f64::from(BASE_HEIGHT)
            + broad * f64::from(BROAD_AMPLITUDE)
            + ridge * ridge * mask * f64::from(RIDGE_AMPLITUDE)
            + noise(warped, DETAIL_WAVE, DETAIL_SEED) * f64::from(DETAIL_AMPLITUDE)
    }
    /// The direction of the middle of a block's column.
    fn direction(globe: Globe, block: Block, column: [usize; 2]) -> Vector {
        let stride = f64::from(1u32 << block.level);
        let place = [0, 1].map(|axis| {
            let column = block.position[axis] * BLOCK_EDGE as i64 + column[axis] as i64;
            (column as f64 + 0.5) * stride - globe.edge as f64 * 0.5
        });
        globe.direction(block.face.tile(), place)
    }

    #[test]
    fn heights_match_the_reference_on_every_level_and_close_to_corners() {
        let terrain = terrain();
        let mut heights = vec![0.0; BLOCK_EDGE * BLOCK_EDGE];
        for level in 0..16 {
            let last = (terrain.globe.edge >> level) / BLOCK_EDGE as i64;
            for position in [[last / 2, last / 3], [0, 0], [last - 1, 1], [0, last / 2]] {
                for face in [top(), Face::of([-1.0, 0.0, 0.0])] {
                    let block = Block {
                        face,
                        level,
                        position,
                    };
                    terrain.heights(block, &mut heights);
                    let mut worst = 0.0f64;
                    for (i, height) in heights.iter().enumerate().step_by(211) {
                        let column = [i % BLOCK_EDGE, i / BLOCK_EDGE];
                        let direction = direction(terrain.globe, block, column);
                        let expected = reference(terrain, direction, level);
                        worst = worst.max((f64::from(*height) - expected).abs());
                        assert!((MINIMUM_HEIGHT..=MAXIMUM_HEIGHT).contains(height));
                    }
                    let voxel = f64::from(1u32 << level);
                    assert!(worst < 0.2 * voxel, "{block:?}: {} voxels", worst / voxel);
                }
            }
        }
    }

    #[test]
    fn surfaces_go_on_across_the_edges_of_faces() {
        let terrain = terrain();
        let globe = terrain.globe;
        // Whole faces have no whole number of these blocks, so the last one reaches further.
        let (level, edge) = (15, globe.edge >> 15);
        let last = edge / BLOCK_EDGE as i64;
        let inside = (edge % BLOCK_EDGE as i64) as usize;
        assert_eq!(inside, 64);
        for level in [level, 4, 0] {
            let position = [(globe.edge >> level) / BLOCK_EDGE as i64, last / 2];
            let block = Block {
                face: top(),
                level,
                position,
            };
            let mut heights = vec![0.0; BLOCK_EDGE * BLOCK_EDGE];
            terrain.heights(block, &mut heights);
            for i in (0..heights.len()).step_by(311) {
                let column = [i % BLOCK_EDGE, i / BLOCK_EDGE];
                let direction = direction(globe, block, column);
                let is_beyond = Face::of(unit(direction)) != top();
                assert_eq!(is_beyond, level < 15 || column[0] >= inside);
                let expected = reference(terrain, direction, level);
                let error = (f64::from(heights[i]) - expected).abs();
                assert!(error < 0.2 * f64::from(1u32 << level));
            }
        }
    }

    #[test]
    fn single_columns_have_the_height_that_they_have_in_their_block() {
        let terrain = terrain();
        let mut heights = vec![0.0; BLOCK_EDGE * BLOCK_EDGE];
        for position in [[0, 0], [70_000, 123_456]] {
            let face = Face::of([0.0, 0.0, 1.0]);
            terrain.heights(
                Block {
                    face,
                    level: 0,
                    position,
                },
                &mut heights,
            );
            for (i, height) in heights.iter().enumerate().step_by(613) {
                let column = [0, 1].map(|axis| {
                    position[axis] * 256 + [i % BLOCK_EDGE, i / BLOCK_EDGE][axis] as i64
                });
                assert_eq!(terrain.height(face, column).to_bits(), height.to_bits());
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
