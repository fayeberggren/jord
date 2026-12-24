//! Where pieces of ground lie in space.
//!
//! The grid that voxels stand in follows the planet, so it is bent. A piece of it is so small
//! that it is nearly straight: a [`Pose`] leads from space to its cells with a matrix. What is left
//! is a [`Bend`], which only pieces have where it could be seen: on small moons, and close to the
//! corners of the cube that the grid comes from. Where even that is not exact, pieces are divided.
//!
//! Places in space are along the axes of that cube, from the planet's centre.

use crate::{
    globe::{Globe, Tile},
    vector::{Vector, cross, dot, length, sum, unit},
    world::VOXEL_EDGE,
};

/// Steps of [`Pose::place`] for each metre.
pub const PLACE_SCALE: f64 = (1 << 24) as f64;

/// How far cells may be from where the matrix alone puts them, in cells. Coarse ones are always
/// smaller than a pixel.
const STRAIGHT: f64 = 0.002;
const STRAIGHT_COARSE: f64 = 0.1;
/// The same with the bend. A ray goes straight through a piece, so it is also as far as a ray may
/// be from its own way inside of a piece.
const LARGEST_BEND: f64 = 0.125;
const LARGEST_COARSE_BEND: f64 = 0.25;
/// And what the bend may leave.
const LARGEST_REST: f64 = 0.01;
/// Cells along an edge of a piece that is not divided any further.
const SMALLEST: u32 = 4;

/// A box of cells inside a chunk: the lowest ones, and those behind the highest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub least: [u32; 3],
    pub most: [u32; 3],
}
impl Bounds {
    fn middle(&self) -> Vector {
        [0, 1, 2].map(|axis| 0.5 * f64::from(self.least[axis] + self.most[axis]))
    }
    fn half(&self) -> Vector {
        [0, 1, 2].map(|axis| 0.5 * f64::from(self.most[axis] - self.least[axis]))
    }
    /// Both halves along an axis. O(1).
    fn divided(self, axis: usize) -> [Self; 2] {
        let middle = (self.least[axis] + self.most[axis]) / 2;
        let (mut low, mut high) = (self, self);
        low.most[axis] = middle;
        high.least[axis] = middle;
        [low, high]
    }
    /// The coordinates of a corner in one word.
    fn packed(corner: [u32; 3]) -> u32 {
        corner[0] | corner[1] << 8 | corner[2] << 16
    }
}

/// How the shaders find a piece of ground. Matches `shaders/world.glsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// The middle of the piece, in steps of 1 / [`PLACE_SCALE`] metres.
    pub place: [i64; 3],
    /// Cells along x, y, and z for each metre.
    pub cells: [[f32; 3]; 3],
    /// Word offsets in its column: of its sector's tree, of the chunk's node in that, and of the
    /// piece's [`Bend`], which is zero without any.
    pub tree: u32,
    pub node: u32,
    pub bend: u32,
    /// The chunk's lowest cell: x and z from the column's, and y above sea level.
    pub origin: [i32; 3],
    /// The [`Bounds`], x, y, and z in one byte each.
    pub least: u32,
    pub most: u32,
    /// The direction that faces along x look, as if cells were cubes, and by how much it turns
    /// around what is up there, for each cell along x and z from the middle.
    pub face_x: [f32; 3],
    pub twist: [f32; 2],
    /// The most full-size voxels that a metre can lead across, and how many upwards a rise of one
    /// metre for each along the ground is for each voxel along it.
    pub crowding: f32,
    pub steepness: f32,
}

/// From where the matrix of a [`Pose`] leads to the cell that is there. For a way u from the
/// piece's middle, that is `u - xx u.x^2 / 2 - zz u.z^2 / 2 - xz u.x u.z`, and as height widens
/// everything, `-rise u.y (u.x, u.y / 2, u.z)`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bend {
    pub xx: [f32; 3],
    pub zz: [f32; 3],
    pub xz: [f32; 3],
    pub rise: f32,
}

/// The cells of a level on one face, counted along x and z from its lowest corner and along y from
/// sea level.
#[derive(Clone, Copy)]
pub struct Grid {
    pub globe: Globe,
    pub tile: Tile,
    pub level: u32,
}
impl Grid {
    fn voxel(&self) -> f64 {
        f64::from(1u32 << self.level)
    }
    /// The direction of a place along x and z. O(TERMS) of the globe.
    fn direction(&self, [x, z]: [f64; 2]) -> Vector {
        let half = 0.5 * self.globe.edge as f64;
        (self.globe).direction(self.tile, [x, z].map(|axis| axis * self.voxel() - half))
    }
    /// Where a place on the grid is in space, in metres.
    pub fn point(&self, [x, y, z]: Vector) -> Vector {
        let distance = self.globe.distance(y * self.voxel());
        self.direction([x, z]).map(|axis| axis * distance)
    }

    /// The straight grid around a box, which its `middle` and half its size give. O(1), of which
    /// the nine directions take the most.
    pub fn fit(&self, middle: Vector, half: Vector) -> Fit {
        let [x, y, z] = middle;
        let directions: [[Vector; 3]; 3] = [-1.0, 0.0, 1.0]
            .map(|j| [-1.0, 0.0, 1.0].map(|i| self.direction([x + i * half[0], z + j * half[2]])));
        let distance = self.globe.distance(y * self.voxel());
        // By how much a cell upwards widens everything.
        let rise = self.voxel() * VOXEL_EDGE / self.globe.radius;
        let part = |parts: [(f64, [usize; 2]); 4], share: f64| {
            sum(parts.map(|(factor, [i, j])| (factor * share * distance, directions[j][i])))
        };
        let along_x = part(
            [(1.0, [2, 1]), (-1.0, [0, 1]), (0.0, [1, 1]), (0.0, [1, 1])],
            0.5 / half[0],
        );
        let along_z = part(
            [(1.0, [1, 2]), (-1.0, [1, 0]), (0.0, [1, 1]), (0.0, [1, 1])],
            0.5 / half[2],
        );
        let up = directions[1][1].map(|axis| axis * distance);
        let along_y = up.map(|axis| axis * rise);
        // The inverse of the matrix with these columns.
        let volume = dot(along_x, cross(along_y, along_z));
        let cells = [
            cross(along_y, along_z),
            cross(along_z, along_x),
            cross(along_x, along_y),
        ]
        .map(|row| row.map(|axis| axis / volume));
        let bent = |parts, share| {
            let second = part(parts, share);
            cells.map(|row| dot(row, second))
        };
        let ends = |ends: [[usize; 2]; 2], half: f64| {
            bent(
                [
                    (1.0, ends[0]),
                    (-2.0, [1, 1]),
                    (1.0, ends[1]),
                    (0.0, [1, 1]),
                ],
                1.0 / (half * half),
            )
        };
        let mut fit = Fit {
            middle: up,
            cells,
            xx: ends([[0, 1], [2, 1]], half[0]),
            zz: ends([[1, 0], [1, 2]], half[2]),
            xz: bent(
                [(1.0, [2, 2]), (-1.0, [2, 0]), (-1.0, [0, 2]), (1.0, [0, 0])],
                0.25 / (half[0] * half[2]),
            ),
            rise,
            rest: 0.0,
        };
        // What is left is greatest at the corners.
        for (i, j) in [(0, 0), (2, 0), (0, 2), (2, 2)] {
            for k in [-1.0, 1.0] {
                let corner = [
                    half[0] * (i as f64 - 1.0),
                    half[1] * k,
                    half[2] * (j as f64 - 1.0),
                ];
                let distance = self.globe.distance((y + corner[1]) * self.voxel());
                let point = directions[j][i].map(|axis| axis * distance);
                let found = fit.cell(point);
                fit.rest = (0..3).fold(fit.rest, |rest, axis| {
                    rest.max((found[axis] - corner[axis]).abs())
                });
            }
        }
        fit
    }

    /// Divides a box of a chunk, whose lowest cell is at `origin`, until each piece is as good as
    /// straight. O(pieces).
    pub fn pieces(
        &self,
        origin: [i64; 3],
        bounds: Bounds,
        found: &mut impl FnMut(Bounds, &Fit, bool),
    ) {
        let [straight, bent] = if self.level == 0 {
            [STRAIGHT, LARGEST_BEND]
        } else {
            [STRAIGHT_COARSE, LARGEST_COARSE_BEND]
        };
        let (middle, half) = (bounds.middle(), bounds.half());
        let fit = self.fit([0, 1, 2].map(|i| origin[i] as f64 + middle[i]), half);
        let parts = fit.bend(half);
        let bend = parts[0].max(parts[1]).max(parts[2]);
        // The axis along which half as much helps the most.
        let widest = (0..3)
            .filter(|axis| bounds.most[*axis] - bounds.least[*axis] > SMALLEST)
            .max_by(|a, b| parts[*a].total_cmp(&parts[*b]));
        match widest {
            Some(axis) if bend > bent || fit.rest > LARGEST_REST => {
                for part in bounds.divided(axis) {
                    self.pieces(origin, part, found);
                }
            }
            _ => found(bounds, &fit, bend > straight),
        }
    }
}

/// The straight grid around a place, and how the real one bends away from it.
#[derive(Clone, Debug)]
pub struct Fit {
    /// In metres from the planet's centre.
    pub middle: Vector,
    /// As [`Pose::cells`].
    pub cells: [Vector; 3],
    xx: Vector,
    zz: Vector,
    xz: Vector,
    rise: f64,
    /// How far the grid may be from this at the box's corners, in cells.
    pub rest: f64,
}
impl Fit {
    /// The cell at a point in space, from the middle.
    pub fn cell(&self, point: Vector) -> Vector {
        let way = sum([(1.0, point), (-1.0, self.middle)]);
        let [x, y, z] = self.cells.map(|row| dot(row, way));
        let widened = [x, 0.5 * y, z];
        [0, 1, 2].map(|i| {
            [x, y, z][i]
                - 0.5 * (self.xx[i] * x * x + self.zz[i] * z * z)
                - self.xz[i] * x * z
                - self.rise * y * widened[i]
        })
    }
    /// Metres from the middle to the furthest corner of a box around it. O(1).
    pub fn reach(&self, bounds: Bounds) -> f64 {
        let half = bounds.half();
        // In the caps around corners, x and z are not at right angles.
        const SLANT: f64 = 1.2;
        let sides = [0, 1, 2].map(|axis| half[axis] / length(self.cells[axis]));
        SLANT * length(sides)
    }
    /// The most cells that bends along each axis lead away from the straight grid, in a box of
    /// half that size. O(1).
    pub fn bend(&self, [x, y, z]: Vector) -> Vector {
        let largest = |way: Vector| way.map(f64::abs).into_iter().fold(0.0, f64::max);
        let across = largest(self.xz) * x * z;
        let widened = self.rise * y;
        [
            0.5 * largest(self.xx) * x * x + across + widened * x,
            widened * (0.5 * y + x + z),
            0.5 * largest(self.zz) * z * z + across + widened * z,
        ]
    }
}

/// How many full-size voxels a metre leads across, and how it does so differently along the ground
/// than upwards, for the rows of a matrix like [`Pose::cells`] at some level: `crowding` and
/// `steepness` of a pose. O(1).
fn crowding(cells: &[Vector; 3], voxel: f64) -> [f64; 2] {
    let [x, up, z] = cells;
    let (a, b, c) = (dot(*x, *x), dot(*x, *z), dot(*z, *z));
    let widest = 0.5 * (a + c) + (0.25 * (a - c) * (a - c) + b * b).sqrt();
    let rise = length(*up);
    let mean = (a * c - b * b).max(0.0).sqrt().sqrt();
    [widest.sqrt().max(rise) * voxel, rise / mean]
}
/// The direction that x would lead in if the cells were cubes. O(1).
fn face_x([x, up, z]: &[Vector; 3]) -> Vector {
    // Along the ground, the matrix is a turn and then a stretch, which has no turn of its own.
    let first = unit(*x);
    let second = cross(first, unit(*up));
    let (a, c, d) = (dot(*x, first), dot(*z, first), dot(*z, second));
    unit(sum([(a + d, first), (-c, second)]))
}

impl Pose {
    /// Of a piece of the chunk whose lowest cell is `origin`. The word offsets are as in the pose.
    /// O(1).
    pub fn new(
        fit: &Fit,
        bounds: Bounds,
        origin: [i32; 3],
        level: u32,
        [tree, node, bend]: [u32; 3],
    ) -> Self {
        let single = |way: Vector| way.map(|axis| axis as f32);
        let [crowding, steepness] = crowding(&fit.cells, f64::from(1u32 << level));
        Self {
            place: fit.middle.map(|axis| (axis * PLACE_SCALE).round() as i64),
            cells: fit.cells.map(single),
            tree,
            node,
            bend,
            origin,
            least: Bounds::packed(bounds.least),
            most: Bounds::packed(bounds.most),
            face_x: single(face_x(&fit.cells)),
            twist: [
                (0.5 * (fit.xx[2] - fit.xz[0])) as f32,
                (0.5 * (fit.xz[2] - fit.zz[0])) as f32,
            ],
            crowding: crowding as f32,
            steepness: steepness as f32,
        }
    }
}
impl From<&Fit> for Bend {
    fn from(fit: &Fit) -> Self {
        let single = |way: Vector| way.map(|axis| axis as f32);
        Self {
            xx: single(fit.xx),
            zz: single(fit.zz),
            xz: single(fit.xz),
            rise: fit.rise as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        globe::Face,
        glsl::{self, fields},
        world::{CHUNK_EDGE, EARTH_RADIUS, START},
    };

    const WHOLE: Bounds = Bounds {
        least: [0; 3],
        most: [CHUNK_EDGE as u32; 3],
    };
    fn grid(radius: f64, direction: Vector, level: u32) -> Grid {
        Grid {
            globe: Globe::new(radius, 13),
            tile: Face::of(direction).tile(),
            level,
        }
    }
    /// The chunk of a grid around a direction, at sea level.
    fn chunk(grid: &Grid, direction: Vector) -> [i64; 3] {
        let half = 0.5 * grid.globe.edge as f64;
        let place = grid.globe.locate(grid.tile, direction);
        let [x, z] = place.map(|axis| {
            let last = (grid.globe.edge >> grid.level) - 1;
            let cell = (((axis + half) / grid.voxel()) as i64).clamp(0, last);
            cell.div_euclid(CHUNK_EDGE as i64) * CHUNK_EDGE as i64
        });
        [x, 0, z]
    }
    /// The furthest that the cells of a chunk's pieces are from where the grid has them, and how
    /// many pieces there are. Without their bends, only for pieces that have none.
    fn error(grid: &Grid, origin: [i64; 3]) -> (f64, usize) {
        let (mut error, mut count, mut volume) = (0.0f64, 0, 0);
        grid.pieces(origin, WHOLE, &mut |bounds, fit, is_bent| {
            count += 1;
            let size = [0, 1, 2].map(|i| bounds.most[i] - bounds.least[i]);
            volume += size.iter().product::<u32>();
            for i in 0..27 {
                let share = [i % 3, i / 3 % 3, i / 9].map(|part| 0.5 * f64::from(part));
                let inside = [0, 1, 2].map(|i| share[i] * f64::from(size[i]));
                let cell =
                    [0, 1, 2].map(|i| (origin[i] + i64::from(bounds.least[i])) as f64 + inside[i]);
                let point = grid.point(cell);
                let expected = [0, 1, 2].map(|i| inside[i] - 0.5 * f64::from(size[i]));
                let way = sum([(1.0, point), (-1.0, fit.middle)]);
                let found = if is_bent {
                    fit.cell(point)
                } else {
                    fit.cells.map(|row| dot(row, way))
                };
                for i in 0..3 {
                    error = error.max((found[i] - expected[i]).abs());
                }
            }
        });
        assert_eq!(volume, (CHUNK_EDGE as u32).pow(3));
        (error, count)
    }

    #[test]
    fn poses_match_the_shaders() {
        let pose = fields!(
            Pose: place, cells, tree, node, bend, origin, least, most, face_x, twist, crowding, steepness
        );
        assert_eq!(glsl::layout("Pose"), (pose, size_of::<Pose>()));
        let bend = fields!(Bend: xx, zz, xz, rise);
        assert_eq!(glsl::layout("Bend"), (bend, size_of::<Bend>()));
    }

    #[test]
    fn pieces_are_where_the_grid_has_them() {
        // On large planets, whole chunks are straight.
        for level in [0, 5, 13] {
            let grid = grid(EARTH_RADIUS, START, level);
            let (error, count) = error(&grid, chunk(&grid, START));
            assert_eq!(count, 1, "level {level}");
            assert!(
                error < if level == 0 { 1e-4 } else { 0.09 },
                "level {level}: {error}"
            );
        }
        // Close to a corner of the cube, they are not.
        let corner = unit([1.0, 1.0 - 1e-9, 1.0 - 2e-9]);
        for (away, most) in [(0.0, 400), (1e-5, 20), (1e-4, 1)] {
            let direction = unit(sum([(1.0, corner), (away, START)]));
            let grid = grid(EARTH_RADIUS, direction, 0);
            let (error, count) = error(&grid, chunk(&grid, direction));
            assert!(count <= most, "{away}: {count} pieces");
            assert!(
                error < if away == 0.0 { 0.5 } else { 0.01 },
                "{away}: {error}"
            );
        }
        // Nor on a small moon.
        for (level, most) in [(0, 2), (3, 16), (6, 512)] {
            let grid = grid(1000.0, START, level);
            let (error, count) = error(&grid, chunk(&grid, START));
            assert!(count <= most, "level {level}: {count} pieces");
            assert!(error < 0.02, "level {level}: {error}");
        }
    }

    #[test]
    fn faces_look_along_the_grid() {
        for direction in [START, unit([1.0, 0.8, 0.9]), unit([-0.2, -1.0, 0.7])] {
            let grid = grid(EARTH_RADIUS, direction, 2);
            let origin = chunk(&grid, direction);
            let middle = origin.map(|axis| axis as f64 + 32.0);
            let fit = grid.fit(middle, [32.0; 3]);
            let pose = Pose::new(&fit, WHOLE, [0; 3], 2, [1, 1, 0]);
            let chart = grid.globe.chart(grid.tile, unit(fit.middle));
            let x = pose.face_x.map(f64::from);
            assert!(dot(x, unit(fit.middle)).abs() < 1e-6);
            // The chart knows nothing of caps, which do not turn faces by much.
            assert!(dot(x, chart.axes[0]) > 0.98, "{x:?} {:?}", chart.axes[0]);
            assert!((f64::from(pose.crowding) / 16.0 - 1.0).abs() < 0.5);
            assert!((f64::from(pose.steepness) - 1.0).abs() < 0.5);
        }
    }
}
