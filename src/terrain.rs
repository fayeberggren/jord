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
    shape::Shape,
    vector::{Complex, Vector},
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
impl Wave {
    /// Whether voxels of a level are so large that they would only show the noise at random
    /// places, so that it is left out.
    const fn is_flat(self, level: u32) -> bool {
        self.length < level + FEWEST_VOXELS_SHIFT
    }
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
const MINIMUM_HEIGHT: f32 = BASE_HEIGHT - HIGHEST_NOISE * (BROAD_AMPLITUDE + DETAIL_AMPLITUDE);
const MAXIMUM_HEIGHT: f32 =
    BASE_HEIGHT + HIGHEST_NOISE * (BROAD_AMPLITUDE + DETAIL_AMPLITUDE) + RIDGE_AMPLITUDE;

/// How much of their height ridges have where the broad hills, from -1 to 1, reach `broad`.
#[inline(always)]
const fn ridge_share(broad: f32) -> f32 {
    let share = (broad - RIDGE_ONSET[0]) / (RIDGE_ONSET[1] - RIDGE_ONSET[0]);
    let share = share.clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}
/// The value of the ridges' noise for voxels too large to show them, and the mean height that
/// ridges have there, as a share of their amplitude.
const FLAT_RIDGE: f32 = 0.2283;
const MEAN_RIDGE: f32 = (1.0 - FLAT_RIDGE) * (1.0 - FLAT_RIDGE);
/// Of all ground from [`FLAT_LEVEL`] on.
const FLAT_HEIGHT: f32 = BASE_HEIGHT + ridge_share(0.0) * MEAN_RIDGE * RIDGE_AMPLITUDE;

/// How far the slopes that a level leaves out are spread around those that it shows, as in
/// [`Roughness`], for levels from [`FIRST_ROUGH_LEVEL`] on. Columns stand for the heights that the
/// level shows, from 0 on in steps of [`ROUGHNESS_STEP`] voxels: ridges are steep, and only high
/// ground has them. Measured on the terrain, as a test does again.
const ROUGHNESS: [[f32; ROUGHNESS_STEPS]; 8] = [
    [0.015, 0.017, 0.026, 0.041, 0.066, 0.103, 0.180],
    [0.030, 0.033, 0.046, 0.068, 0.104, 0.159, 0.260],
    [0.060, 0.063, 0.080, 0.109, 0.158, 0.231, 0.346],
    [0.098, 0.102, 0.128, 0.169, 0.231, 0.316, 0.406],
    [0.130, 0.138, 0.178, 0.238, 0.307, 0.384, 0.400],
    [0.139, 0.153, 0.207, 0.282, 0.353, 0.393, 0.409],
    [0.162, 0.183, 0.230, 0.295, 0.366, 0.418, 0.427],
    [0.197, 0.229, 0.256, 0.300, 0.346, 0.390, 0.390],
];
/// Finer levels leave out too little to be seen.
const FIRST_ROUGH_LEVEL: u32 = 6;
const ROUGHNESS_STEPS: usize = 7;
const ROUGHNESS_STEP: f32 = 1024.0;
/// The same for [`FLAT_LEVEL`], which leaves out all slopes at all heights. Most ground is less
/// rough than the standard deviation of all, 0.260, and some much more. This value gives the slopes
/// their true mean size instead, which decides how much a view sees of the sides of voxels.
const FLAT_ROUGHNESS: f32 = 0.247;

/// Lumps on bodies too small to be round: one noise for each doubling of the wavelength, from the
/// first of these on up to about the body's radius. Their curves suit the longest waves of the
/// largest bodies.
const LUMP_WAVE: Wave = Wave {
    length: 16,
    precision: 21,
};
const LUMP_SEED: u32 = 0x7a3c_91d5;
const MOST_LUMPS: usize = 8;
/// How high lumps are compared with their wavelength, on bodies much smaller than the radius after
/// it, in metres. The heavier a body is, the more it has flattened its lumps.
const LUMP_STEEPNESS: f64 = 0.12;
const LUMP_RADIUS: f64 = 600_000.0;

/// Planets with a smaller radius than this, in metres, have smaller hills too.
const LARGE_RADIUS: f64 = 10_000.0;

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
    seed: u32,
    globe: Globe,
    /// Binary logarithm of how many times smaller the hills are than those of large planets.
    shrink: u32,
    /// The planet as many times larger, on which the hills have their full size. Its grid is that
    /// of this planet with voxels that are so much larger.
    large: Globe,
    bulk: Option<Bulk>,
}
/// The inverse hyperbolic tangent of x is x times these times powers of its square, the last one
/// without any. That of (a - b) / (a + b) is half the logarithm of a / b.
const SERIES: [f64; 8] = [
    1.0 / 15.0,
    1.0 / 13.0,
    1.0 / 11.0,
    1.0 / 9.0,
    1.0 / 7.0,
    1.0 / 5.0,
    1.0 / 3.0,
    1.0,
];
/// What the hills stand on where that is no ball.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bulk {
    shape: Shape,
    /// Of the larger planet, in voxels.
    radius: f64,
    /// How many noises there are, and how high the first is, in voxels of that planet. Each
    /// further one is twice as high and twice as wide.
    lumps: usize,
    lump: f32,
}
impl Bulk {
    /// How far the lumps lead up and down, in voxels of the larger planet.
    fn highest_lump(self) -> f32 {
        HIGHEST_NOISE * self.lump * ((1u32 << self.lumps) - 1) as f32
    }
    /// The standard deviation of the lumps' slopes.
    fn roughness(self) -> f32 {
        let steepness = self.lump / (1u32 << LUMP_WAVE.length) as f32;
        NOISE_SLOPE * steepness * (self.lumps as f32).sqrt()
    }
    /// The height of the shape alone in a direction.
    fn height(self, direction: Vector) -> f64 {
        self.radius * self.shape.reach(direction).ln()
    }
    /// The same relative to some `middle` for many directions, which are `centre` and as much as
    /// each lane adds to that. None of them is far from it.
    #[inline(always)]
    fn heights(self, centre: Vector, middle: f64, places: [&[f32; LANES]; 3]) -> [f32; LANES] {
        // The square of the reach is the ratio of two sums of squares. Next to that of the
        // centre, its logarithm is a short series.
        let per_axis = self.shape.round([1.0; 3]).map(|axis| axis * axis);
        let reach = self.shape.reach(centre);
        let (square, base) = (reach * reach, self.height(centre) - middle);
        let mut heights = [0.0; LANES];
        for i in 0..LANES {
            let (mut real, mut round) = (0.0, 0.0);
            for axis in 0..3 {
                let along = centre[axis] + f64::from(places[axis][i]);
                real += along * along;
                round += along * along * per_axis[axis];
            }
            let round = round * square;
            let share = (real - round) / (real + round);
            let next = share * share;
            let mut series = 0.0;
            for term in SERIES {
                series = series * next + term;
            }
            heights[i] = (base + self.radius * share * series) as f32;
        }
        heights
    }
}
impl Terrain {
    /// Of a planet with some radius in metres, which is no less than two.
    pub fn new(seed: u32, radius: f64) -> Self {
        let shrink = (LARGE_RADIUS / radius).log2().ceil().max(0.0) as u32;
        let globe = Globe::new(radius, FLAT_LEVEL - 1 - shrink);
        Self {
            seed,
            globe,
            shrink,
            large: Globe {
                radius: radius * f64::from(1u32 << shrink),
                edge: globe.edge << shrink,
            },
            bulk: None,
        }
    }
    /// Of a body too small to be round, with the mean radius in metres. The grid and the way down
    /// are still those of a ball.
    pub fn irregular(seed: u32, radius: f64, shape: Shape) -> Self {
        let terrain = Self::new(seed, radius);
        let large = terrain.large.radius / VOXEL_EDGE;
        let widest = large.log2().round() as u32;
        let steepness = LUMP_STEEPNESS / (1.0 + radius / LUMP_RADIUS);
        Self {
            bulk: Some(Bulk {
                shape,
                radius: large,
                lumps: ((widest + 1 - LUMP_WAVE.length) as usize).min(MOST_LUMPS),
                lump: (steepness * f64::from(1u32 << LUMP_WAVE.length)) as f32,
            }),
            ..terrain
        }
    }
    /// What the body looks like from afar, if that is no ball in round space.
    pub fn shape(self) -> Option<Shape> {
        self.bulk.map(|bulk| bulk.shape)
    }
    pub fn globe(self) -> Globe {
        self.globe
    }
    /// How many levels show hills. The voxels of all others are too large for that.
    pub fn levels(self) -> u32 {
        FLAT_LEVEL - self.shrink
    }
    /// What a height on the larger planet is on this one.
    fn shrunk(self, height: f32) -> f32 {
        height / (1u32 << self.shrink) as f32
    }
    /// Between these heights, in voxels, lies all ground.
    pub fn range(self) -> [f64; 2] {
        let [lowest, highest] = self.relief();
        let Some(bulk) = self.bulk else {
            return [lowest, highest];
        };
        let height = |reach: f64| f64::from(self.shrunk((bulk.radius * reach.ln()) as f32));
        [
            lowest + height(bulk.shape.shortest()),
            highest + height(bulk.shape.longest()),
        ]
    }
    /// The same above its [`Self::shape`].
    pub fn relief(self) -> [f64; 2] {
        let lump = self.bulk.map_or(0.0, Bulk::highest_lump);
        [MINIMUM_HEIGHT - lump, MAXIMUM_HEIGHT + lump].map(|height| f64::from(self.shrunk(height)))
    }
    /// The height in voxels above its [`Self::shape`] of all ground on levels that show no hills.
    pub fn middle(self) -> f64 {
        f64::from(self.shrunk(FLAT_HEIGHT))
    }

    /// How long the shortest waves are that a level with hills shows, in full-size voxels.
    pub fn waves(self, level: u32) -> f32 {
        let is_shown = |wave: &Wave| !wave.is_flat(level + self.shrink);
        let shortest = [DETAIL_WAVE, RIDGE_WAVE, BROAD_WAVES[1]]
            .into_iter()
            .find(is_shown)
            .unwrap_or(BROAD_WAVES[0]);
        self.shrunk((1u32 << shortest.length) as f32)
    }

    /// How rough the ground is that a level leaves out.
    pub fn roughness(self, level: u32) -> Roughness {
        let steps = match (level + self.shrink).checked_sub(FIRST_ROUGH_LEVEL) {
            None => [0.0; _],
            Some(row) => *ROUGHNESS.get(row as usize).unwrap_or(&[FLAT_ROUGHNESS; _]),
        };
        // Heights say nothing about the hills there.
        let steps = match self.bulk {
            None => steps,
            Some(_) => [steps[(FLAT_HEIGHT / ROUGHNESS_STEP) as usize]; _],
        };
        Roughness {
            steps,
            per_voxel: (1u32 << self.shrink) as f32 / ROUGHNESS_STEP,
        }
    }

    /// That of all of the planet, as seen from where no level shows any hills.
    pub fn whole_roughness(self) -> f32 {
        let hills = self.roughness(self.levels()).at(self.middle() as f32);
        hills.hypot(self.bulk.map_or(0.0, Bulk::roughness))
    }

    /// Writes the surface heights of a block in voxels, row by row along x, each for the middle
    /// of a column. Columns beyond the face may keep what they had. O(BLOCK_EDGE^2).
    pub fn heights(self, block: Block, out: &mut [f32]) {
        self.part_heights(self.enlarged(block), out);
        if self.shrink > 0 {
            for height in out {
                *height = self.shrunk(*height);
            }
        }
    }
    /// The same block of the larger planet.
    fn enlarged(self, block: Block) -> Part {
        Part::new(Block {
            level: block.level + self.shrink,
            ..block
        })
    }
    /// Writes the heights of part of a block of the larger planet, of which `out` begins with
    /// the first column. O(BLOCK_EDGE * part.size), and that for each of O(log(part.size))
    /// smaller parts if a corner of the cube is close by, or a side of the face inside.
    fn part_heights(self, part: Part, out: &mut [f32]) {
        if part.origin.iter().any(|axis| *axis >= self.large.edge) {
            return;
        }
        if let Some(patch) = self.patch(part) {
            self.row_heights(&patch, part, 0..part.size, out);
            return;
        }
        for [x, z] in [[0, 0], [1, 0], [0, 1], [1, 1]] {
            let first = (z * BLOCK_EDGE + x) * part.size / 2;
            self.part_heights(part.quarter([x, z]), &mut out[first..]);
        }
    }
    /// Where the grid of a part is in space, unless that takes several smaller parts.
    fn patch(self, part: Part) -> Option<Patch> {
        // The terms are those around the middle, which has to lie on the face.
        let edge = self.large.edge as f64;
        if part.middle().iter().any(|axis| *axis > edge) {
            return None;
        }
        Some(Patch::new(self.large, part)).filter(|patch| patch.reaches(part))
    }
    /// Writes the heights of some rows of a part. O(BLOCK_EDGE * rows).
    fn row_heights(self, patch: &Patch, part: Part, rows: Range<usize>, out: &mut [f32]) {
        if part.size <= LANES {
            evaluate_few(self, patch, part, rows, out);
        } else {
            evaluate_many(self, patch, part, rows, out);
        }
    }

    /// Surface height, in voxels, of a full-size column on a face, counted from its lowest
    /// corner: exactly that in the column's block. O(BLOCK_EDGE).
    pub fn height(self, face: Face, column: [i64; 2]) -> f32 {
        let edge = BLOCK_EDGE as i64;
        let position = column.map(|axis| axis.div_euclid(edge));
        let [mut x, mut z] = column.map(|axis| axis.rem_euclid(edge) as usize);
        let mut part = self.enlarged(Block {
            face,
            level: 0,
            position,
        });
        let mut heights = [0.0; BLOCK_EDGE];
        loop {
            if let Some(patch) = self.patch(part) {
                self.row_heights(&patch, part, z..z + 1, &mut heights);
                return self.shrunk(heights[x]);
            }
            let half = part.size / 2;
            part = part.quarter([x / half, z / half]);
            (x, z) = (x % half, z % half);
        }
    }
    /// How far from the planet's centre the ground is, in metres, in a direction of length one.
    /// O(BLOCK_EDGE).
    pub fn ground(self, direction: Vector) -> f64 {
        let (face, column) = self.globe.column(direction);
        self.globe.distance(f64::from(self.height(face, column)))
    }
}

/// How far the slopes of the ground are spread around those that a level shows: the standard
/// deviation along each axis, in metres for each metre.
pub struct Roughness {
    /// At heights some distance apart.
    steps: [f32; ROUGHNESS_STEPS],
    /// How many of these distances a voxel is.
    per_voxel: f32,
}
impl Roughness {
    /// Where the level shows ground at a height in full-size voxels. O(1).
    #[inline(always)]
    pub fn at(&self, height: f32) -> f32 {
        const LAST: usize = ROUGHNESS_STEPS - 1;
        let place = (height * self.per_voxel).clamp(0.0, LAST as f32);
        // SAFETY: the clamp keeps it in range, as heights are numbers.
        let below = unsafe { place.to_int_unchecked::<usize>() }.min(LAST - 1);
        lerp(
            self.steps[below],
            self.steps[below + 1],
            place - below as f32,
        )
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
            origin: (block.position).map(|axis| (axis * BLOCK_EDGE as i64) << block.level),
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
    /// In full-size voxels from the lowest corner of the face.
    fn middle(self) -> [f64; 2] {
        let half = (self.size as i64) << self.stride_shift;
        self.origin.map(|axis| axis as f64 + half as f64 * 0.5)
    }
    /// Voxels from the middle of the part to its outermost columns.
    fn radius(self) -> f64 {
        (self.size - 1) as f64
            * f64::from(1u32 << self.stride_shift)
            * std::f64::consts::FRAC_1_SQRT_2
    }
}

vectorised! {
fn evaluate_many(terrain: Terrain, patch: &Patch, part: Part, rows: Range<usize>, out: &mut [f32]) {
    evaluate::<BLOCK_EDGE>(terrain, patch, part, rows, out);
}
}
vectorised! {
fn evaluate_few(terrain: Terrain, patch: &Patch, part: Part, rows: Range<usize>, out: &mut [f32]) {
    evaluate::<LANES>(terrain, patch, part, rows, out);
}
}
/// Writes the heights of some rows of a part, each with `N` columns, of which it may use fewer.
/// O(rows * N).
#[inline(always)]
fn evaluate<const N: usize>(
    terrain: Terrain,
    patch: &Patch,
    part: Part,
    rows: Range<usize>,
    out: &mut [f32],
) {
    let Terrain { seed, bulk, .. } = terrain;
    let columns = Points::columns(part);
    let mut bulk = bulk.map(|bulk| Base::<N>::new(bulk, seed, patch, columns, part.stride_shift));
    let noise = |salt, wave| Noise::<N>::new(seed ^ salt, wave, patch, columns, part.stride_shift);
    let mut noises = [
        noise(BROAD_SEEDS[0], BROAD_WAVES[0]),
        noise(BROAD_SEEDS[1], BROAD_WAVES[1]),
        noise(RIDGE_SEED, RIDGE_WAVE),
        noise(DETAIL_SEED, DETAIL_WAVE),
    ];
    let mut places = (noises.each_ref())
        .map(|noise| Warped::new(seed, patch, noise.curved.points, part.stride_shift));
    // Noises with the same points share their places: those of the first one.
    let owner = [0, 1, 2, 3].map(|i| {
        let is_same = |other: &Noise<N>| {
            !other.curved.is_flat && other.curved.points == noises[i].curved.points
        };
        noises.iter().position(is_same).unwrap_or(i)
    });

    if noises[2].curved.is_flat {
        noises[2].curved.rows = [[FLAT_RIDGE; N]; 4];
    }

    for noise in &mut noises {
        noise.curved.skip_to(rows.start);
    }
    if let Some(bulk) = &mut bulk {
        bulk.curved.skip_to(rows.start);
    }
    let mut values = [[0.0; N]; 4];
    for (row, out) in rows.zip(out.chunks_mut(BLOCK_EDGE)) {
        for i in 0..noises.len() {
            while owner[i] == i && noises[i].curved.is_short_of(row) {
                let places = places[i].row(noises[i].curved.count);
                for k in i..noises.len() {
                    if owner[k] == i && !noises[k].curved.is_flat {
                        noises[k].push(places);
                    }
                }
            }
            noises[i].curved.row(row, &mut values[i]);
        }
        let [broad_low, broad_high, ridge, detail] = &values;
        let mut heights = [0.0; N];
        for i in 0..N {
            let broad = BROAD_SHARES[0] * broad_low[i] + BROAD_SHARES[1] * broad_high[i];
            let ridge = 1.0 - ridge[i].abs();
            heights[i] = BASE_HEIGHT
                + broad * BROAD_AMPLITUDE
                + ridge * ridge * ridge_share(broad) * RIDGE_AMPLITUDE
                + detail[i] * DETAIL_AMPLITUDE;
        }
        if let Some(bulk) = &mut bulk {
            bulk.add_to(row, &mut heights);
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
    /// The most voxels from the middle to a point for curves.
    extent: f64,
    /// From shares of that to a point in the plane that touches the sphere in the middle, if
    /// voxels are square everywhere.
    terms: [[f32; 2]; PATCH_TERMS],
    /// How many of such voxels from the middle the terms are good for.
    reach: f64,
    /// Terms that make a difference to the places of a noise.
    count: usize,
    /// In space, in voxels from the middle of the planet.
    centre: [f64; 3],
    /// Along x, up, and along z there, as long as the planet's diameter in voxels.
    axes: [[f32; 3]; 3],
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
        let middle = part.middle();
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
        // Smaller parts than a column need no more either.
        let extent = (PATCH_EXTENT * part.radius()).max(1.0);
        cap.is_near = cap.stretch(extent) > 1.0;
        // Each term adds this much less than the one before.
        let ratio = extent * cap.stretch(extent) / chart.reach();
        let count = (-24.0 / ratio.log2()).ceil() as usize + 1;
        let mut share = 1.0;
        let terms = chart.inward().map(|term: Complex| {
            share *= extent;
            term.map(|part| (part * share) as f32)
        });
        Self {
            middle,
            cap,
            extent,
            reach: PATCH_REACH * chart.reach(),
            terms,
            count: if ratio < 1.0 {
                count.min(PATCH_TERMS)
            } else {
                PATCH_TERMS
            },
            centre: chart.axes[1].map(|part| part * radius),
            axes: (chart.axes).map(|axis| axis.map(|part| (part * radius * 2.0) as f32)),
        }
    }
    /// Whether the terms are good for all columns of the part.
    fn reaches(&self, part: Part) -> bool {
        self.is_good_for(part.radius())
    }
    /// Whether they are for some points.
    fn covers(&self, points: Points) -> bool {
        let last = (points.size - 1) as f64 * points.stride();
        let [x, z] = [0, 1].map(|axis| {
            let first = points.first[axis] - self.middle[axis];
            first.abs().max((first + last).abs())
        });
        self.is_good_for(x.hypot(z))
    }
    /// Whether the terms are good up to some voxels from the middle.
    fn is_good_for(&self, radius: f64) -> bool {
        radius * self.cap.stretch(radius) <= self.reach
    }
    /// Where a row of points is in space, in voxels from the centre. O(PATCH_TERMS * N).
    #[inline(always)]
    fn places<const N: usize>(&self, points: Points, row: usize) -> Places<N> {
        let first = points.first[0] - self.middle[0];
        let stride = points.stride();
        let z = points.first[1] + row as f64 * stride - self.middle[1];
        let share = self.extent.recip();
        let (mut xs, mut zs) = ([0.0; N], [(z * share) as f32; N]);
        if self.cap.is_near {
            let (mut wide_xs, mut wide_zs) = ([0.0; N], [z; N]);
            for (i, x) in wide_xs.iter_mut().enumerate() {
                *x = first + i as f64 * stride;
            }
            self.cap.remove(&mut wide_xs, &mut wide_zs);
            for i in 0..N {
                xs[i] = (wide_xs[i] * share) as f32;
                zs[i] = (wide_zs[i] * share) as f32;
            }
        } else {
            let (first, stride) = ((first * share) as f32, (stride * share) as f32);
            for (i, x) in xs.iter_mut().enumerate() {
                *x = first + i as f32 * stride;
            }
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
            let along_x = real[i] * share;
            let downwards = square * share;
            let along_z = imaginary[i] * share;
            for axis in 0..3 {
                places[axis][i] = along_x * x[axis] - downwards * up[axis] + along_z * z[axis];
            }
        }
        places
    }
}
/// Points in space along its three axes, in voxels from the centre of a patch.
type Places<const N: usize> = [[f32; N]; 3];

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
/// From this level on, voxels are too large to show any hills.
pub const FLAT_LEVEL: u32 = BROAD_WAVES[0].length - FEWEST_VOXELS_SHIFT + 1;

/// Values over a square of columns that follow smooth curves through known ones at points further
/// apart. Rows have to be asked for in order.
struct Curved<const N: usize> {
    /// As [`Wave::is_flat`]. No point is ever needed then.
    is_flat: bool,
    /// Where values are wanted.
    wanted: Points,
    /// Where they have to be known: the same unless points further apart are enough.
    points: Points,
    curves: Option<Curves<N>>,
    /// The last four rows of points, with curves already followed to everything wanted.
    rows: [[f32; N]; 4],
    /// Rows of points known so far.
    count: usize,
}
/// For each wanted point of a row, the first of the four points that shape the curve through
/// it, and their weights.
struct Curves<const N: usize> {
    first: [u32; N],
    weights: [[f32; N]; 4],
}
impl<const N: usize> Curved<N> {
    /// O(N).
    #[inline(always)]
    fn new(wave: Wave, patch: &Patch, wanted: Points, level: u32) -> Self {
        let mut curved = Self {
            is_flat: wave.is_flat(level),
            wanted,
            points: wanted,
            curves: None,
            rows: [[0.0; N]; 4],
            count: 0,
        };
        if curved.is_flat {
            return curved;
        }
        // As far apart as the curves allow, or as the patch does.
        let widest = wave.length - wave.precision.saturating_sub(level).div_ceil(3);
        let Some(points) = (wanted.stride_shift + 1..=widest)
            .rev()
            .map(|stride_shift| wanted.around(stride_shift))
            .find(|points| patch.covers(*points))
        else {
            return curved;
        };
        curved.points = points;
        // Arrays of their own let the loop vectorise.
        let (mut first, mut weights) = ([0; N], [[0.0; N]; 4]);
        let [w0, w1, w2, w3] = &mut weights;
        for i in 0..wanted.size {
            let share;
            (first[i], share) = points.before(wanted, 0, i);
            [w0[i], w1[i], w2[i], w3[i]] = curve_weights(share);
        }
        curved.curves = Some(Curves { first, weights });
        curved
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

    /// Takes the values in the next row of points. O(N).
    #[inline(always)]
    fn push(&mut self, known: [f32; N]) {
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

/// A gradient noise over a square of columns.
struct Noise<const N: usize> {
    lattice: Lattice,
    curved: Curved<N>,
}
impl<const N: usize> Noise<N> {
    /// O(N).
    #[inline(always)]
    fn new(seed: u32, wave: Wave, patch: &Patch, wanted: Points, level: u32) -> Self {
        Self {
            lattice: Lattice::around(patch.centre, wave.length, seed),
            curved: Curved::new(wave, patch, wanted, level),
        }
    }
    /// Evaluates the next row of points, at places in space. O(N).
    #[inline(always)]
    fn push(&mut self, places: &Places<N>) {
        let mut known = [0.0; N];
        for start in (0..self.curved.points.size).step_by(LANES) {
            let values = self.lattice.noises(lanes(places, start));
            known[start..start + LANES].copy_from_slice(&values);
        }
        self.curved.push(known);
    }
}

/// The heights of a [`Bulk`] over a square of columns.
struct Base<'a, const N: usize> {
    bulk: Bulk,
    patch: &'a Patch,
    lumps: [Option<Lattice>; MOST_LUMPS],
    /// A height close by, which leaves small numbers for the curves.
    middle: f32,
    curved: Curved<N>,
}
impl<'a, const N: usize> Base<'a, N> {
    /// O(N).
    #[inline(always)]
    fn new(bulk: Bulk, seed: u32, patch: &'a Patch, wanted: Points, level: u32) -> Self {
        let lump = |index: usize| {
            let wave = Wave {
                length: LUMP_WAVE.length + index as u32,
                ..LUMP_WAVE
            };
            let seed = seed ^ LUMP_SEED.rotate_left(index as u32);
            (index < bulk.lumps && !wave.is_flat(level))
                .then(|| Lattice::around(patch.centre, wave.length, seed))
        };
        Self {
            bulk,
            patch,
            lumps: std::array::from_fn(lump),
            middle: bulk.height(patch.centre).round() as f32,
            curved: Curved::new(LUMP_WAVE, patch, wanted, level),
        }
    }
    /// Adds the heights of a row. O(N).
    #[inline(always)]
    fn add_to(&mut self, row: usize, heights: &mut [f32; N]) {
        while self.curved.is_short_of(row) {
            let points = self.curved.points;
            let places = self.patch.places::<N>(points, self.curved.count);
            let mut known = [0.0; N];
            for start in (0..points.size).step_by(LANES) {
                let values = self.heights(lanes(&places, start));
                known[start..start + LANES].copy_from_slice(&values);
            }
            self.curved.push(known);
        }
        let mut values = [0.0; N];
        self.curved.row(row, &mut values);
        for (height, value) in heights.iter_mut().zip(values) {
            *height += self.middle + value;
        }
    }
    /// Above the middle, at places in voxels from the centre of the patch. O(lumps).
    #[inline(always)]
    fn heights(&self, places: [&[f32; LANES]; 3]) -> [f32; LANES] {
        let middle = f64::from(self.middle);
        let mut heights = self.bulk.heights(self.patch.centre, middle, places);
        let mut highest = self.bulk.lump;
        for lattice in &self.lumps {
            if let Some(lattice) = lattice {
                for (height, value) in heights.iter_mut().zip(lattice.noises(places)) {
                    *height += highest * value;
                }
            }
            highest *= 2.0;
        }
        heights
    }
}
/// Some of the places of a row.
#[inline(always)]
fn lanes<const N: usize>(places: &Places<N>, start: usize) -> [&[f32; LANES]; 3] {
    let lanes = start..start + LANES;
    (places.each_ref()).map(|axis| axis[lanes.clone()].try_into().unwrap())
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
struct Warped<'a, const N: usize> {
    patch: &'a Patch,
    points: Points,
    warps: [Noise<N>; 3],
    row: Option<usize>,
    places: Places<N>,
}
impl<'a, const N: usize> Warped<'a, N> {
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
    fn row(&mut self, row: usize) -> &Places<N> {
        if self.row != Some(row) {
            assert!(self.row < Some(row), "the noises of older rows are gone");
            self.row = Some(row);
            self.places = self.patch.places(self.points, row);
            // All three have the same points.
            for warp in &mut self.warps {
                warp.curved.skip_to(row);
            }
            while self.warps[0].curved.is_short_of(row) {
                let Curved { points, count, .. } = self.warps[0].curved;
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
                warp.curved.row(row, &mut moved);
                for (place, moved) in places.iter_mut().zip(moved) {
                    *place += moved * WARP_AMPLITUDE;
                }
            }
        }
        &self.places
    }
}
/// Points evaluated together: a register on the widest CPUs.
const LANES: usize = 16;

/// A lattice in space for a noise.
struct Lattice {
    /// Cells for each voxel.
    scale: f32,
    /// The cell that the centre of a patch is in, along each axis multiplied with its factor.
    cell: [u32; 3],
    /// How far the centre is on the way through that cell.
    start: [f32; 3],
    seed: u32,
}
/// What the numbers of cells along each axis are multiplied with, so that they fill other bits.
const FACTORS: [u32; 3] = [0x9e37_79b1, 0x85eb_ca77, 0xc2b2_ae3d];
impl Lattice {
    /// Cells of 2^`shift` voxels.
    fn around(centre: [f64; 3], shift: u32, seed: u32) -> Self {
        let scale = 1.0 / f64::from(1u32 << shift);
        let places = centre.map(|axis| axis * scale);
        let [x, y, z] = places.map(|place| place.floor() as i32 as u32);
        Self {
            scale: scale as f32,
            cell: [
                x.wrapping_mul(FACTORS[0]),
                y.wrapping_mul(FACTORS[1]),
                z.wrapping_mul(FACTORS[2]),
            ],
            start: places.map(|place| (place - place.floor()) as f32),
            seed,
        }
    }

    /// The noise at some places.
    #[inline(always)]
    fn noises(&self, [xs, ys, zs]: [&[f32; LANES]; 3]) -> [f32; LANES] {
        let mut values = [0.0; LANES];
        for i in 0..LANES {
            values[i] = self.noise(xs[i], ys[i], zs[i]);
        }
        values
    }
    /// Three-dimensional gradient noise at a place in voxels from the centre, up to
    /// [`HIGHEST_NOISE`] and down to its opposite. Without closures and loops, so that it
    /// vectorises.
    #[inline(always)]
    fn noise(&self, x: f32, y: f32, z: f32) -> f32 {
        let x = self.start[0] + x * self.scale;
        let y = self.start[1] + y * self.scale;
        let z = self.start[2] + z * self.scale;
        let (cell_x, cell_y, cell_z) = (x.floor(), y.floor(), z.floor());
        let (x0, y0, z0) = (x - cell_x, y - cell_y, z - cell_z);
        let (x1, y1, z1) = (x0 - 1.0, y0 - 1.0, z0 - 1.0);
        // Each corner's number is made of one part for each axis.
        let (left, right) = ends(cell_x, self.cell[0], FACTORS[0]);
        let (lower, upper) = ends(cell_y, self.cell[1], FACTORS[1]);
        let (back, front) = ends(cell_z, self.cell[2], FACTORS[2]);
        let (left, right) = (left ^ self.seed, right ^ self.seed);
        let (u, v, w) = (quintic(x0), quintic(y0), quintic(z0));
        let lower_back = lerp(
            gradient_dot(avalanche(left ^ lower ^ back), x0, y0, z0),
            gradient_dot(avalanche(right ^ lower ^ back), x1, y0, z0),
            u,
        );
        let upper_back = lerp(
            gradient_dot(avalanche(left ^ upper ^ back), x0, y1, z0),
            gradient_dot(avalanche(right ^ upper ^ back), x1, y1, z0),
            u,
        );
        let lower_front = lerp(
            gradient_dot(avalanche(left ^ lower ^ front), x0, y0, z1),
            gradient_dot(avalanche(right ^ lower ^ front), x1, y0, z1),
            u,
        );
        let upper_front = lerp(
            gradient_dot(avalanche(left ^ upper ^ front), x0, y1, z1),
            gradient_dot(avalanche(right ^ upper ^ front), x1, y1, z1),
            u,
        );
        let back = lerp(lower_back, upper_back, v);
        let front = lerp(lower_front, upper_front, v);
        NOISE_SCALE * lerp(back, front, w)
    }
}
/// The numbers of both ends of a cell along an axis.
#[inline(always)]
fn ends(cell: f32, start: u32, factor: u32) -> (u32, u32) {
    // SAFETY: no patch is as large as 2^30 cells.
    let cell: i32 = unsafe { cell.to_int_unchecked() };
    let low = start.wrapping_add((cell as u32).wrapping_mul(factor));
    (low, low.wrapping_add(factor))
}
/// Most values lie within 0.3 of zero then, as the heights are made for.
const NOISE_SCALE: f32 = 1.13;
/// Without the factor above, the noise stays below 1.037.
const HIGHEST_NOISE: f32 = 1.037 * NOISE_SCALE;
/// The standard deviation of how much it changes along any way of one wavelength.
const NOISE_SLOPE: f32 = 0.795;

/// Spreads every bit over all others.
#[inline(always)]
fn avalanche(value: u32) -> u32 {
    let value = (value ^ (value >> 15)).wrapping_mul(0x27d4_eb2d);
    value ^ (value >> 15)
}
/// Dot product with one of twelve gradients, from the middle of a cube to its edges.
#[inline(always)]
fn gradient_dot(hash: u32, x: f32, y: f32, z: f32) -> f32 {
    // Three bits choose the axis that is left out, two the signs of the others.
    let axis = ((hash >> 2 & 0xffff) * 3) >> 16;
    let a = if axis == 0 { y } else { x };
    let b = if axis == 2 { y } else { z };
    negated(a, hash) + negated(b, hash >> 1)
}
/// The opposite if the lowest bit is set.
#[inline(always)]
fn negated(value: f32, bit: u32) -> f32 {
    f32::from_bits(value.to_bits() ^ bit << 31)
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
    // SAFETY: all heights of the terrain lie between [`NO_GROUND`] and [`MAXIMUM_HEIGHT`].
    unsafe { voxels.floor().to_int_unchecked() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::EARTH_RADIUS;

    fn terrain() -> Terrain {
        Terrain::new(DEFAULT_SEED, EARTH_RADIUS)
    }
    fn top() -> Face {
        Face::of([0.0, 1.0, 0.0])
    }

    /// The generator's definition written out for one direction.
    fn reference(terrain: Terrain, direction: Vector, level: u32) -> f64 {
        let level = level + terrain.shrink;
        let noise = |place: Vector, wave: Wave, salt: u32| {
            if wave.length < level + 2 {
                return 0.0;
            }
            let place = place.map(|axis| axis / f64::from(1u32 << wave.length));
            let mut value = 0.0;
            for corner in 0..8 {
                let mut number = terrain.seed ^ salt;
                let mut weight = 1.0;
                let mut way = [0.0; 3];
                for i in 0..3 {
                    let step = f64::from(corner >> i & 1);
                    let cell = place[i].floor() + step;
                    number ^= (cell as i32 as u32).wrapping_mul(FACTORS[i]);
                    way[i] = place[i] - cell;
                    let near = 1.0 - way[i].abs();
                    weight *= near * near * near * (near * (near * 6.0 - 15.0) + 10.0);
                }
                let hash = avalanche(number);
                let axes = [[1, 2], [0, 2], [0, 1]][(((hash >> 2 & 0xffff) * 3) >> 16) as usize];
                let sign = |bit: u32| if hash >> bit & 1 == 0 { 1.0 } else { -1.0 };
                value += weight * (sign(0) * way[axes[0]] + sign(1) * way[axes[1]]);
            }
            value * f64::from(NOISE_SCALE)
        };
        let place = direction.map(|axis| axis * terrain.large.radius / VOXEL_EDGE);
        let warped = [0, 1, 2]
            .map(|i| place[i] + f64::from(WARP_AMPLITUDE) * noise(place, WARP_WAVE, WARP_SEEDS[i]));
        let broad: f64 = (0..2)
            .map(|i| f64::from(BROAD_SHARES[i]) * noise(warped, BROAD_WAVES[i], BROAD_SEEDS[i]))
            .sum();
        let ridge = 1.0 - noise(warped, RIDGE_WAVE, RIDGE_SEED).abs();
        let [begin, end] = RIDGE_ONSET.map(f64::from);
        let ridge = if RIDGE_WAVE.length < level + 2 {
            1.0 - f64::from(FLAT_RIDGE)
        } else {
            ridge
        };
        let mask = ((broad - begin) / (end - begin)).clamp(0.0, 1.0);
        let mask = mask * mask * (3.0 - 2.0 * mask);
        let bulk = terrain.bulk.map_or(0.0, |bulk| {
            let lumps = (0..bulk.lumps as u32).map(|index| {
                let wave = Wave {
                    length: LUMP_WAVE.length + index,
                    ..LUMP_WAVE
                };
                let highest = f64::from(bulk.lump) * f64::from(1u32 << index);
                highest * noise(place, wave, LUMP_SEED.rotate_left(index))
            });
            bulk.height(direction) + lumps.sum::<f64>()
        });
        let height = bulk
            + f64::from(BASE_HEIGHT)
            + broad * f64::from(BROAD_AMPLITUDE)
            + ridge * ridge * mask * f64::from(RIDGE_AMPLITUDE)
            + noise(warped, DETAIL_WAVE, DETAIL_SEED) * f64::from(DETAIL_AMPLITUDE);
        height / f64::from(1u32 << terrain.shrink)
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
    fn the_noise_is_as_high_and_as_steep_as_its_users_expect() {
        let lattice = Lattice::around([1.5e7, -2.2e7, 3.1e7], RIDGE_WAVE.length, 77);
        let count = 400_000u32;
        let mean = |value: &dyn Fn([f32; 3]) -> f32| {
            let places =
                (0..count).map(|i| FACTORS.map(|factor| (i.wrapping_mul(factor) >> 8) as f32));
            places.map(|place| f64::from(value(place))).sum::<f64>() / f64::from(count)
        };
        let ridge = mean(&|[x, y, z]| (1.0 - lattice.noise(x, y, z).abs()).powi(2));
        assert!((ridge - f64::from(MEAN_RIDGE)).abs() < 0.002, "{ridge}");
        let step = 0.01 / lattice.scale;
        let slope = mean(&|[x, y, z]| {
            ((lattice.noise(x + step, y, z) - lattice.noise(x, y, z)) / 0.01).powi(2)
        });
        let slope = slope.sqrt() / f64::from(NOISE_SLOPE);
        assert!((slope - 1.0).abs() < 0.01, "{slope}");
    }

    /// Over blocks spread over the planet, the mean square of the slopes along x and z that a level
    /// shows, the same with those that it leaves out, and the mean size of those that it shows.
    /// O(blocks * BLOCK_EDGE^2).
    fn slopes(terrain: Terrain, level: u32, blocks: i64) -> [f64; 3] {
        let across = (terrain.globe.edge >> level) / BLOCK_EDGE as i64;
        let roughness = terrain.roughness(level);
        let mut heights = vec![0.0; BLOCK_EDGE * BLOCK_EDGE];
        let mut sum = [0.0; 3];
        for i in 0..blocks {
            let block = Block {
                face: [top(), Face::of([1.0, 0.0, 0.0])][(i % 2) as usize],
                level,
                position: [i * 7919 % across, i * 104_729 % across],
            };
            terrain.heights(block, &mut heights);
            // Slopes are in metres for each metre, but voxels are not everywhere as wide as high.
            let [left, right] = [100, 101].map(|x| direction(terrain.globe, block, [x, 100]));
            let apart: f64 = (0..3).map(|axis| (left[axis] - right[axis]).powi(2)).sum();
            let run = 6.0 * apart.sqrt() * terrain.globe.radius / VOXEL_EDGE;
            for tile in 0..(BLOCK_EDGE / 4).pow(2) {
                // As `fit_tiles` in surface.rs.
                let first = (tile / (BLOCK_EDGE / 4) * BLOCK_EDGE + tile % (BLOCK_EDGE / 4)) * 4;
                let at = |x: usize, z: usize| f64::from(heights[first + z * BLOCK_EDGE + x]);
                let x = (at(3, 1) + at(3, 2) - at(0, 1) - at(0, 2)) / run;
                let z = (at(1, 3) + at(2, 3) - at(1, 0) - at(2, 0)) / run;
                let height = (at(1, 1) + at(2, 1) + at(1, 2) + at(2, 2)) / 4.0;
                let shown = (x * x + z * z) / 2.0;
                sum[0] += shown;
                sum[1] += shown + f64::from(roughness.at(height as f32)).powi(2);
                sum[2] += (x.abs() + z.abs()) / 2.0;
            }
        }
        sum.map(|sum| sum / (blocks as usize * (BLOCK_EDGE / 4).pow(2)) as f64)
    }

    #[test]
    fn levels_are_as_much_rougher_as_the_slopes_that_they_leave_out() {
        let terrain = terrain();
        let last = terrain.levels();
        // Finer levels show rarer places in as many blocks.
        for (level, blocks, expected) in [
            (last - 9, 1000, 1.0),
            (last - 6, 200, 0.87),
            (last - 5, 100, 0.70),
            (last - 4, 100, 0.47),
            (last - 3, 100, 0.32),
            (last - 2, 100, 0.20),
            (last - 1, 100, 0.08),
            (last, 1, 0.0),
        ] {
            let [shown, whole, size] = slopes(terrain, level, blocks);
            let [shown, whole] = [shown, whole].map(|square| square / 0.260f64.powi(2));
            assert!((shown - expected).abs() < 0.03, "level {level}: {shown}");
            if level < last {
                assert!((whole - 1.0).abs() < 0.03, "level {level}: {whole}");
            }
            if level == last - 9 {
                // The mean size of values with a standard deviation of 1 is the root of 2 / pi.
                let spread = size / std::f64::consts::FRAC_2_PI.sqrt();
                assert!(
                    (spread / f64::from(FLAT_ROUGHNESS) - 1.0).abs() < 0.03,
                    "{spread}"
                );
            }
        }
    }

    #[test]
    fn smaller_planets_are_as_rough_as_the_large_ones_they_come_from() {
        let [large, small] =
            [EARTH_RADIUS, 1000.0].map(|radius| Terrain::new(DEFAULT_SEED, radius));
        let scale = (1u32 << small.shrink) as f32;
        for level in 0..=small.levels() {
            let enlarged = level + small.shrink;
            for height in [0.0, 100.0, 1500.0, 9000.0] {
                let expected = large.roughness(enlarged).at(height);
                assert_eq!(small.roughness(level).at(height / scale), expected);
            }
            assert_eq!(small.waves(level) * scale, large.waves(enlarged));
        }
    }

    #[test]
    fn levels_show_waves_of_a_few_voxels_and_more() {
        let terrain = terrain();
        for level in 0..=terrain.levels() {
            let waves = terrain.waves(level);
            assert!(waves >= terrain.waves(level.saturating_sub(1)));
            let is_shortest_of_all = waves == terrain.waves(0);
            assert!(
                is_shortest_of_all || level == terrain.levels() || waves >= (4u32 << level) as f32
            );
        }
    }

    #[test]
    fn heights_match_the_reference_on_every_level_and_close_to_corners() {
        let terrain = terrain();
        let mut heights = vec![0.0; BLOCK_EDGE * BLOCK_EDGE];
        for level in 0..=terrain.levels() {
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
    fn planets_of_every_size_have_hills_in_proportion() {
        for (radius, levels, highest) in [
            (2.0, 1, 0.071),
            (20.0, 5, 1.14),
            (300.0, 8, 9.1),
            (2000.0, 11, 73.1),
            (9999.0, 13, 292.5),
            (10_000.0, 14, 585.0),
            (1e6, 14, 585.0),
        ] {
            let terrain = Terrain::new(DEFAULT_SEED, radius);
            assert_eq!(terrain.levels(), levels);
            let [lowest, summit] = terrain.range();
            assert!(
                (summit * VOXEL_EDGE / highest - 1.0).abs() < 0.01,
                "{summit}"
            );
            // The grids are the same, but for the size of their voxels.
            let globe = terrain.globe();
            assert_eq!(terrain.large.edge, globe.edge << terrain.shrink);
            for level in 0..=levels {
                let edge = (globe.edge >> level) as usize;
                // The last block of a side, which reaches beyond the face.
                let position = [(edge - 1) / BLOCK_EDGE, edge / 2 / BLOCK_EDGE];
                let block = Block {
                    face: top(),
                    level,
                    position: position.map(|axis| axis as i64),
                };
                let mut heights = vec![f32::NAN; BLOCK_EDGE * BLOCK_EDGE];
                terrain.heights(block, &mut heights);
                let mut spread = [f64::INFINITY, f64::NEG_INFINITY];
                for (i, height) in heights.iter().enumerate() {
                    let column = [i % BLOCK_EDGE, i / BLOCK_EDGE];
                    let height = f64::from(*height);
                    if (0..2).any(|axis| position[axis] * BLOCK_EDGE + column[axis] >= edge) {
                        continue;
                    }
                    assert!(
                        lowest <= height && height <= summit,
                        "{radius} {level}: {height}"
                    );
                    spread = [spread[0].min(height), spread[1].max(height)];
                    if i % 31 == 0 {
                        let expected = reference(terrain, direction(globe, block, column), level);
                        let voxel = f64::from(1u32 << level);
                        assert!((height - expected).abs() < 0.05 * voxel);
                    }
                }
                // Hills are gone where levels end, and not before.
                assert_eq!(
                    spread[1] - spread[0] < 1e-3,
                    level == levels,
                    "{radius} {level}"
                );
            }
        }
    }

    #[test]
    fn irregular_bodies_have_their_hills_on_top_of_their_shape() {
        for radius in [250.0, 6200.0, 90_000.0, 264_600.0] {
            let (shape, _) = Shape::of([1.2, 0.75, 1.05]);
            let terrain = Terrain::irregular(DEFAULT_SEED, radius, shape);
            let globe = terrain.globe();
            let [lowest, highest] = terrain.range();
            assert!(globe.distance(lowest) > 1.5 * globe.core());
            for level in 0..=terrain.levels() {
                let last = (globe.edge >> level) / BLOCK_EDGE as i64;
                for position in [[last / 2, last / 3], [0, 0], [0, last / 2]] {
                    for face in [top(), Face::of([-1.0, 0.0, 0.0])] {
                        let block = Block {
                            face,
                            level,
                            position,
                        };
                        let mut heights = vec![f32::NAN; BLOCK_EDGE * BLOCK_EDGE];
                        terrain.heights(block, &mut heights);
                        for (i, height) in heights.iter().enumerate().step_by(211) {
                            let column = [i % BLOCK_EDGE, i / BLOCK_EDGE];
                            let edge = globe.edge >> level;
                            if (0..2).any(|axis| {
                                position[axis] * BLOCK_EDGE as i64 + column[axis] as i64 >= edge
                            }) {
                                continue;
                            }
                            let height = f64::from(*height);
                            assert!((lowest..=highest).contains(&height));
                            let direction = direction(globe, block, column);
                            let expected = reference(terrain, direction, level);
                            let voxel = f64::from(1u32 << level);
                            let error = (height - expected).abs() / voxel;
                            assert!(error < 0.2, "{radius} {block:?}: {error} voxels");
                        }
                    }
                }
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
