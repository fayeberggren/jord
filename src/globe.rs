//! The shape of a planet, and the grid that its voxels stand in.
//!
//! Picture a cube whose six faces are divided into cells and blown up into a sphere. The cells
//! stay square, and rows of cells cross the cube's edges without a bend. Only at the cube's
//! eight corners do three faces meet where a plane has four. Square cells would become ever
//! narrower towards them, so inside a circle around each corner, its cap, the grid is spaced out
//! again, at the price of cells that are up to a third longer one way than the other.
//!
//! A [`Tile`] is a face together with a way to lie. A [`Chart`] describes the grid around one
//! place, whichever faces it covers.

use crate::{
    vector::{
        Complex, Vector, cross, divide, dot, length, multiply, power, scaled, series,
        square_length, sum, turned, unit,
    },
    world::{CHUNK_EDGE, VOXEL_EDGE},
};
use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2};

/// Metres along a cube's edge for each metre of the planet's radius. Half of all cells are
/// wider than they are high then, and most others are nearly as wide.
const EDGE_SHARE: f64 = 1.501;
/// Into how many equal parts of 2^n voxels an edge can be divided at least, unless coarse voxels
/// call for larger ones. With as few, voxels are up to a hundredth wider or narrower.
const FEWEST_STEPS: f64 = 64.0;

// Seen from the middle of a face, a direction is the point z = tan(angle / 2) in the plane,
// turned by where it lies. On the grid it is w, with dw = (1 + 14 z^4 + z^8)^(-1/4) dz. Seen
// from a corner in the same way it is t, and dw = CORNER_SCALE t^(-1/4) (1 + CORNER_SHARE t^3
// - t^6)^(-1/4) dt, counted towards the middle of the face.
const TERMS: usize = 20;
const MIDDLE: [f64; TERMS] = integral(14.0, 1.0, 4.0, 1.0);
const CORNER: [f64; TERMS] = integral(CORNER_SHARE, -1.0, 3.0, 0.75);
const CORNER_SHARE: f64 = 1.75 * SQRT_2;
const CORNER_SCALE: f64 = 0.717_594_443_942_244_7;
/// From the middle of a face to a corner, as z and as w.
const CORNER_Z: f64 = 0.517_638_090_205_041_5;
const CORNER_W: f64 = 0.575_136_967_944_938;
/// From the middle of a face to an edge, as w.
const HALF_EDGE_W: f64 = CORNER_W * FRAC_1_SQRT_2;
/// As z and as w: places no further from the middle of a face are seen from there, others from
/// a corner. Each new term is then at most an eighth of the one before.
const MIDDLE_REACH: f64 = 0.3;

/// The terms c for which the sum of c[n] x^(step n + offset) grows by x^(offset - 1)
/// (1 + first x^step + second x^(2 step))^(-1/4) dx. O(TERMS).
const fn integral(first: f64, second: f64, step: f64, offset: f64) -> [f64; TERMS] {
    let mut terms = [1.0; TERMS];
    let mut n = 1;
    while n < TERMS {
        let before = if n > 1 { terms[n - 2] } else { 0.0 };
        let k = n as f64;
        terms[n] = -(first * (k - 0.75) * terms[n - 1] + second * (k - 1.5) * before) / k;
        n += 1;
    }
    n = 0;
    while n < TERMS {
        terms[n] /= step * n as f64 + offset;
        n += 1;
    }
    terms
}

/// How far the cap around a corner reaches, as a share of the cube's edge.
const CAP_SHARE: f64 = 0.1;

/// Where a way from a corner leads on the grid, if the cells were square everywhere, and the cap
/// reaches as far as `cap`. Straight lines through the corner stay so. O(1).
fn capped(way: Complex, cap: f64) -> Complex {
    let share = square_length(way) / (cap * cap);
    if share >= 1.0 {
        return way;
    }
    scaled(way, (share * (3.0 - share * (3.0 - share))).powf(1.0 / 6.0))
}
/// What [`capped`] has to be multiplied with to undo it, from the square of its length as a share
/// of that of the cap. O(1), without branches.
#[inline(always)]
pub fn uncapping(share: f64) -> f64 {
    /// By Newton's method, which has little to do as the function is nearly a straight line.
    const STEPS: usize = 4;
    let share = share.clamp(1e-200, 1.0);
    let goal = share.sqrt() * share.sqrt().sqrt();
    let mut found = goal;
    for _ in 0..STEPS {
        let square = 3.0 - found * (3.0 - found);
        let root = square.sqrt().sqrt();
        let slope = root * (1.0 + 0.25 * found * (2.0 * found - 3.0) / square);
        found -= (found * root - goal) / slope;
    }
    (found / share).sqrt()
}
fn uncapped(way: Complex, cap: f64) -> Complex {
    scaled(way, uncapping(square_length(way) / (cap * cap)))
}

/// Which corner a place on a face is closest to, as the direction from the face's middle.
fn diagonal([x, y]: Complex) -> Complex {
    [FRAC_1_SQRT_2.copysign(x), FRAC_1_SQRT_2.copysign(y)]
}
/// The place w of a point z. O(TERMS).
fn flattened(z: Complex) -> Complex {
    if square_length(z) <= MIDDLE_REACH * MIDDLE_REACH {
        let square = multiply(z, z);
        return multiply(z, series(&MIDDLE, multiply(square, square)));
    }
    let diagonal = diagonal(z);
    let [along, across] = divide(z, diagonal);
    let t = divide(
        [CORNER_Z - along, -across],
        [1.0 + CORNER_Z * along, CORNER_Z * across],
    );
    let to_corner = scaled(from_corner(t), -1.0);
    multiply([CORNER_W + to_corner[0], to_corner[1]], diagonal)
}
/// The way w from a corner to a point t around it. O(TERMS).
fn from_corner(t: Complex) -> Complex {
    let cube = multiply(multiply(t, t), t);
    scaled(
        multiply(power(t, 0.75), series(&CORNER, cube)),
        CORNER_SCALE,
    )
}
/// The point z of a place w: undoes [`flattened`] by Newton's method. O(TERMS).
fn rounded(w: Complex) -> Complex {
    /// Doubles the right digits each time, from at least one.
    const STEPS: usize = 5;
    if square_length(w) <= MIDDLE_REACH * MIDDLE_REACH {
        let mut z = w;
        for _ in 0..STEPS {
            let square = multiply(z, z);
            let fourth = multiply(square, square);
            let [found, slope] = [
                multiply(z, series(&MIDDLE, fourth)),
                power(series(&[1.0, 14.0, 1.0], fourth), 0.25),
            ];
            let rest = multiply([w[0] - found[0], w[1] - found[1]], slope);
            z = [z[0] + rest[0], z[1] + rest[1]];
        }
        return z;
    }
    let diagonal = diagonal(w);
    let [along, across] = divide(w, diagonal);
    let way = [CORNER_W - along, -across];
    if way == [0.0; 2] {
        return scaled(diagonal, CORNER_Z);
    }
    let mut t = power(scaled(way, 0.75 / CORNER_SCALE), 4.0 / 3.0);
    for _ in 0..STEPS {
        let found = from_corner(t);
        let cube = multiply(multiply(t, t), t);
        let slope = multiply(
            power(t, 0.25),
            power(series(&[1.0, CORNER_SHARE, -1.0], cube), 0.25),
        );
        let rest = multiply([way[0] - found[0], way[1] - found[1]], slope);
        t = [t[0] + rest[0] / CORNER_SCALE, t[1] + rest[1] / CORNER_SCALE];
    }
    let z = divide(
        [CORNER_Z - t[0], -t[1]],
        [1.0 + CORNER_Z * t[0], CORNER_Z * t[1]],
    );
    multiply(z, diagonal)
}

/// One of the cube's six faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Face(u8);
impl Face {
    pub const ALL: [Self; 6] = [Self(0), Self(1), Self(2), Self(3), Self(4), Self(5)];
    pub fn index(self) -> usize {
        self.0.into()
    }
    /// The face that a direction from the planet's centre leads through.
    pub fn of(direction: Vector) -> Self {
        let sizes = direction.map(f64::abs);
        let axis = (0..3)
            .max_by(|a, b| sizes[*a].total_cmp(&sizes[*b]))
            .expect("there are three axes");
        Self((2 * axis + usize::from(direction[axis] < 0.0)) as u8)
    }
    /// The face in the way that its voxels are counted: from its lowest corner along x and z.
    pub fn tile(self) -> Tile {
        let axis = usize::from(self.0 / 2);
        let sign = if self.0.is_multiple_of(2) { 1 } else { -1 };
        let unit = |axis: usize, sign| {
            let mut unit = [0; 3];
            unit[axis % 3] = sign;
            unit
        };
        Tile {
            up: unit(axis, sign),
            x: unit(axis + 2, 1),
            z: unit(axis + 1, sign),
        }
    }
}

/// A face, and which way it lies: the axes of space, or their opposites, that are up in the
/// middle of the face and that x and z grow along there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub up: [i8; 3],
    pub x: [i8; 3],
    pub z: [i8; 3],
}
impl Tile {
    pub fn face(self) -> Face {
        Face::of(self.up.map(f64::from))
    }
    /// Where a square that shows the face in this way has a column of the face. Both are counted
    /// from the lowest corner, of `edge` columns along x and z.
    pub fn shown(self, edge: i64, column: [i64; 2]) -> [i64; 2] {
        Self::moved(self.face().tile(), self, edge, column)
    }
    /// Undoes [`Self::shown`].
    pub fn kept(self, edge: i64, column: [i64; 2]) -> [i64; 2] {
        Self::moved(self, self.face().tile(), edge, column)
    }
    fn moved(from: Self, to: Self, edge: i64, column: [i64; 2]) -> [i64; 2] {
        // Twice the way from the middle, so that it is a whole number.
        let [x, z] = column.map(|axis| 2 * axis + 1 - edge);
        (from.turn_to(to)).map(|row| (x * row[0] + z * row[1] + edge - 1) / 2)
    }
    /// How ways along x and z of this tile lead along those of another that shows the same face.
    pub fn turn_to(self, to: Self) -> [[i64; 2]; 2] {
        let along = |a: [i8; 3], b: [i8; 3]| (0..3).map(|i| i64::from(a[i] * b[i])).sum::<i64>();
        [to.x, to.z].map(|axis| [along(self.x, axis), along(self.z, axis)])
    }
    /// The tile that continues this one one step along x or z.
    pub fn next(self, [x, z]: [i64; 2]) -> Self {
        let Self {
            up,
            x: along_x,
            z: along_z,
        } = self;
        let opposite = |axis: [i8; 3]| axis.map(|part| -part);
        match [x, z] {
            [1, 0] => Self {
                up: along_x,
                x: opposite(up),
                z: along_z,
            },
            [-1, 0] => Self {
                up: opposite(along_x),
                x: up,
                z: along_z,
            },
            [0, 1] => Self {
                up: along_z,
                x: along_x,
                z: opposite(up),
            },
            _ => Self {
                up: opposite(along_z),
                x: along_x,
                z: up,
            },
        }
    }
    /// A direction as the point z in the plane around the middle of the face.
    fn project(self, direction: Vector) -> Complex {
        let [x, up, z] = [self.x, self.up, self.z].map(|axis| dot(axis.map(f64::from), direction));
        [x / (1.0 + up), z / (1.0 + up)]
    }
    /// Undoes [`Self::project`].
    fn raise(self, z: Complex) -> Vector {
        raised(z, [self.x, self.up, self.z].map(|axis| axis.map(f64::from)))
    }
}
/// The direction of a point in the plane that touches the sphere at `up`, whose axes are `x`
/// and `z`.
fn raised(point: Complex, [x, up, z]: [Vector; 3]) -> Vector {
    let square = square_length(point);
    let share = 1.0 / (1.0 + square);
    sum([
        (2.0 * point[0] * share, x),
        ((1.0 - square) * share, up),
        (2.0 * point[1] * share, z),
    ])
}

/// How close to a corner of the cube places can be told from it, as a share of the radius. On
/// Earth that is a tenth of a millimetre.
const CLOSEST: f64 = 1e-11;

/// The eight corners of the cube, in directions of length one.
fn corners() -> [Vector; 8] {
    let axis = 3.0f64.sqrt().recip();
    std::array::from_fn(|i| [0, 1, 2].map(|bit| if i >> bit & 1 == 0 { axis } else { -axis }))
}

/// The same direction, unless it leads right to a corner: then one just beside that. An eye
/// cannot tell the two apart.
pub fn beside_corner(direction: Vector) -> Vector {
    let is_right_there =
        |corner: &Vector| length(sum([(1.0, *corner), (-1.0, direction)])) < CLOSEST;
    corners()
        .into_iter()
        .find(is_right_there)
        .map_or(direction, |corner| {
            unit(sum([
                (1.0, corner),
                (CLOSEST, cross(corner, [1.0, 0.0, 0.0])),
            ]))
        })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Globe {
    /// Of the surface at height zero, in metres.
    pub radius: f64,
    /// Voxels along an edge of the cube.
    pub edge: i64,
}
impl Globe {
    /// A planet whose faces are a whole number of chunks wide, and of voxels of every level up
    /// to the `coarsest`.
    pub fn new(radius: f64, coarsest: u32) -> Self {
        let ideal = EDGE_SHARE * radius / VOXEL_EDGE;
        // On large planets, faces are a whole number of sectors wide too, so that most of these
        // show a single block of the terrain.
        let step = (ideal / FEWEST_STEPS).log2().floor().exp2();
        let step = step.max(f64::from(1u32 << coarsest)).max(CHUNK_EDGE as f64);
        Self {
            radius,
            edge: ((ideal / step).round().max(1.0) * step) as i64,
        }
    }

    /// How close to the planet's centre there are voxels, in metres. They would become ever smaller
    /// further down.
    pub fn core(self) -> f64 {
        0.25 * self.radius
    }

    /// Height in voxels of a distance from the planet's centre in metres.
    pub fn height(self, distance: f64) -> f64 {
        self.radius / VOXEL_EDGE * ((distance - self.radius) / self.radius).ln_1p()
    }
    /// Undoes [`Self::height`].
    pub fn distance(self, height: f64) -> f64 {
        self.radius + self.radius * (height * VOXEL_EDGE / self.radius).exp_m1()
    }

    /// The column of a face that a column beside another face, or on it, is. No further away than
    /// a face is wide, and not across a corner. O(1).
    pub fn beside(self, face: Face, [x, z]: [i64; 2]) -> (Face, [i64; 2]) {
        let square = [x, z].map(|axis| axis.div_euclid(self.edge));
        let tile = match square {
            [0, 0] => return (face, [x, z]),
            [_, 0] | [0, _] => face.tile().next(square),
            _ => face.tile().next([square[0], 0]).next([0, square[1]]),
        };
        let inside = [x, z].map(|axis| axis.rem_euclid(self.edge));
        (tile.face(), tile.kept(self.edge, inside))
    }

    /// Voxels along a face for each unit of w.
    fn scale(self) -> f64 {
        self.edge as f64 * 0.5 / HALF_EDGE_W
    }
    /// How far the cap around each corner reaches, in voxels.
    pub fn cap(self) -> f64 {
        CAP_SHARE * self.edge as f64
    }
    /// The corner of a tile that is closest to a place, both in voxels from its middle.
    pub fn corner(self, place: [f64; 2]) -> [f64; 2] {
        place.map(|axis| (0.5 * self.edge as f64).copysign(axis))
    }
    /// Where a place on a tile would be if cells were square everywhere, in voxels from its
    /// middle.
    fn uncapped(self, place: [f64; 2]) -> [f64; 2] {
        let corner = self.corner(place);
        added(
            corner,
            uncapped(added(place, scaled(corner, -1.0)), self.cap()),
        )
    }
    /// Where a direction meets a tile, in voxels along x and z from its middle. O(TERMS).
    pub fn locate(self, tile: Tile, direction: Vector) -> [f64; 2] {
        let place = scaled(flattened(tile.project(direction)), self.scale());
        let corner = self.corner(place);
        added(
            corner,
            capped(added(place, scaled(corner, -1.0)), self.cap()),
        )
    }
    /// The face that a direction leads through, and the column of full-size voxels there, counted
    /// from the face's lowest corner. O(TERMS).
    pub fn column(self, direction: Vector) -> (Face, [i64; 2]) {
        let face = Face::of(direction);
        let half = self.edge as f64 / 2.0;
        let column = (self.locate(face.tile(), direction))
            .map(|axis| ((axis + half).floor() as i64).clamp(0, self.edge - 1));
        (face, column)
    }
    /// The direction of a place on a tile, in voxels along x and z from its middle. O(TERMS).
    pub fn direction(self, tile: Tile, place: [f64; 2]) -> Vector {
        tile.raise(rounded(scaled(self.uncapped(place), self.scale().recip())))
    }

    /// The grid around a direction that leads through a tile, or close to it.
    pub fn chart(self, tile: Tile, direction: Vector) -> Chart {
        let up = tile.up.map(f64::from);
        let [x, z] = [tile.x, tile.z].map(|axis| turned(axis.map(f64::from), up, direction));
        // The grid is turned against the plane by the angle of dw / dz.
        let point = tile.project(direction);
        let square = multiply(point, point);
        let fourth = multiply(square, square);
        // The two factors of 1 + 14 z^4 + z^8, neither of which is negative on the face.
        let [near, far] = [7.0 - 48.0f64.sqrt(), 7.0 + 48.0f64.sqrt()]
            .map(|root| fourth[1].atan2(fourth[0] + root));
        let (sine, cosine) = (-0.25 * (near + far)).sin_cos();
        let axes = [
            sum([(cosine, x), (-sine, z)]),
            direction,
            sum([(sine, x), (cosine, z)]),
        ];
        // The width grows with the distances to all corners.
        let mut width = 1.5f64.sqrt() * self.radius / self.scale();
        let corners = corners().map(|corner| {
            // Differences stay exact close to a corner.
            let way = sum([(1.0, corner), (-1.0, direction)]);
            let square = dot(way, way).max(CLOSEST * CLOSEST);
            width *= square.powf(0.125);
            [
                2.0 * dot(way, axes[0]) / square,
                -2.0 * dot(way, axes[2]) / square,
            ]
        });
        Chart {
            axes,
            width,
            radius: self.radius,
            corners,
        }
    }
}

/// The grid around a place.
///
/// Seen from there, a direction is the point tan(angle / 2) in the plane, turned by where it
/// lies. On the grid it is some voxels along x and z away. Each of the two is a power series
/// of the other, as far as the closest corner of the cube. All of this is about a grid whose
/// cells are square even in the caps around corners, unless something else is said.
pub struct Chart {
    /// Directions at the place: along x, up, and along z.
    pub axes: [Vector; 3],
    /// Metres across a voxel at height zero.
    pub width: f64,
    radius: f64,
    /// The reciprocals of the points where the cube's corners lie.
    corners: [Complex; 8],
}
impl Chart {
    /// Of the first term from points to voxels.
    fn scale(&self) -> f64 {
        2.0 * self.radius / self.width
    }
    /// How far the first term alone would lead to the closest corner, in voxels.
    pub fn reach(&self) -> f64 {
        let closest = (self.corners.iter().copied().map(square_length)).fold(0.0, f64::max);
        self.scale() / closest.sqrt()
    }
    /// The terms from the first power on that lead from a point to voxels. O(N^2).
    #[cfg(test)]
    fn outward<const N: usize>(&self) -> [Complex; N] {
        let scale = self.scale();
        self.relative().map(|term| scaled(term, scale))
    }
    /// The terms of [`Self::outward`] for a grid whose first term is one. O(N^2).
    fn relative<const N: usize>(&self) -> [Complex; N] {
        // The slope is the product of (1 - point * corner)^(-1/4) over the corners, and its
        // logarithm the sum of their powers.
        let mut powers = [[0.0; 2]; N];
        for corner in self.corners {
            let mut power = [1.0, 0.0];
            for sum in &mut powers[1..] {
                power = multiply(power, corner);
                *sum = [sum[0] + power[0], sum[1] + power[1]];
            }
        }
        let mut terms = [[0.0; 2]; N];
        terms[0] = [1.0, 0.0];
        for n in 1..N {
            for k in 1..=n {
                let part = scaled(multiply(powers[k], terms[n - k]), 0.25 / n as f64);
                terms[n] = [terms[n][0] + part[0], terms[n][1] + part[1]];
            }
        }
        for (n, term) in terms.iter_mut().enumerate() {
            *term = scaled(*term, 1.0 / (n + 1) as f64);
        }
        terms
    }
    /// The terms from the first power on that lead from voxels to a point. O(N^3).
    pub fn inward<const N: usize>(&self) -> [Complex; N] {
        let outward = self.relative::<N>();
        let mut share = 1.0;
        std::array::from_fn(|index| {
            // Lagrange's inversion: the term of the power n is that of n - 1 in
            // (outward(x) / x)^(-n), divided by n.
            let n = index + 1;
            let mut power = [[0.0; 2]; N];
            power[0] = [1.0, 0.0];
            for m in 1..n {
                for k in 1..=m {
                    let factor = -((k * n + m - k) as f64) / m as f64;
                    let part = scaled(multiply(outward[k], power[m - k]), factor);
                    power[m] = [power[m][0] + part[0], power[m][1] + part[1]];
                }
            }
            share /= self.scale();
            scaled(power[index], share / n as f64)
        })
    }
}

fn added(a: Complex, b: Complex) -> Complex {
    [a[0] + b[0], a[1] + b[1]]
}

/// How the planet is rolled out into the flat map that is loaded and drawn.
///
/// The map consists of squares as large as a face, each of which shows one. The camera is above
/// one of them, and every place it can see lies on the map where the straight way there leads.
/// Around a corner of the cube there are only three faces for four squares: the one opposite
/// the camera shows what follows on the side that the camera is closer to, and where it would
/// show the other side, no straight way leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Map {
    /// The square below the camera, and what it shows.
    pub square: [i64; 2],
    pub tile: Tile,
    /// The step to the square that the camera is closest to.
    side: [i64; 2],
}
impl Map {
    pub fn new(globe: Globe, direction: Vector) -> Self {
        let tile = Face::of(beside_corner(direction)).tile();
        let mut map = Self {
            square: [0; 2],
            tile,
            side: [1, 0],
        };
        map.follow(globe, direction);
        map
    }
    /// The map around the middle of a face, which its square 0, 0 shows as its own voxels count.
    pub fn around(face: Face) -> Self {
        Self {
            square: [0; 2],
            tile: face.tile(),
            side: [1, 0],
        }
    }
    /// Goes along with the camera, and returns its place on the map in voxels. The place never
    /// jumps unless the camera does so by a quarter of the planet. O(TERMS).
    pub fn follow(&mut self, globe: Globe, direction: Vector) -> [f64; 2] {
        let direction = beside_corner(direction);
        let up = Face::of(direction).tile().up;
        if up != self.tile.up {
            let step = STEPS
                .into_iter()
                .find(|step| self.tile.next(*step).up == up);
            match step {
                Some(step) => {
                    self.tile = self.tile.next(step);
                    self.square = [self.square[0] + step[0], self.square[1] + step[1]];
                }
                None => self.tile = Face::of(direction).tile(),
            }
        }
        let place = globe.locate(self.tile, direction);
        let is_along_x = place[0].abs() >= place[1].abs();
        let sign = |axis: f64| if axis < 0.0 { -1 } else { 1 };
        self.side = if is_along_x {
            [sign(place[0]), 0]
        } else {
            [0, sign(place[1])]
        };
        let edge = globe.edge;
        std::array::from_fn(|i| (self.square[i] * edge + edge / 2) as f64 + place[i])
    }
    /// What a square shows, or `None` if the camera could not see it from any height. Where
    /// hills are high for the planet's size, someone low might see their tops there. O(1).
    pub fn tile(&self, square: [i64; 2]) -> Option<Tile> {
        let [x, z] = [square[0] - self.square[0], square[1] - self.square[1]];
        let [side_x, side_z] = self.side;
        // Steps towards the closest square, and at right angles to that.
        let along = x * side_x + z * side_z;
        let across = z * side_x - x * side_z;
        let widest = if along == 0 { 2 } else { 1 };
        if !(-1..=2).contains(&along) || across.abs() > widest {
            return None;
        }
        let steps = |tile: Tile, count: i64, [x, z]: [i64; 2]| {
            let step = [x * count.signum(), z * count.signum()];
            (0..count.abs()).fold(tile, |tile, _| tile.next(step))
        };
        // Straight ways lead across the closest edge first if they lead that way at all.
        let first = along.clamp(0, 1);
        let tile = steps(self.tile, first, self.side);
        let tile = steps(tile, across, [-side_z, side_x]);
        Some(steps(tile, along - first, self.side))
    }
    /// Which straight ways from the camera's place in space get to a square that touches the one
    /// below it only at a corner: those on this side of a plane through both. Others get to what it
    /// shows through the square beside. `None` for all other squares. O(1).
    pub fn beyond(&self, square: [i64; 2], camera: Vector) -> Option<Vector> {
        let [x, z] = [square[0] - self.square[0], square[1] - self.square[1]];
        if x.abs() != 1 || z.abs() != 1 || self.tile(square).is_none() {
            return None;
        }
        let corner = |x: i64, z: i64| {
            let Tile {
                up,
                x: along_x,
                z: along_z,
            } = self.tile;
            let part = |i: usize| [up, along_x, along_z].map(|axis| f64::from(axis[i]));
            [0, 1, 2].map(|i| dot(part(i), [1.0, x as f64, z as f64]))
        };
        // As in `tile`: ways lead across the closest edge first if they lead that way at all.
        let is_closest = x * self.side[0] + z * self.side[1] == 1;
        let is_first_along_x = (self.side[0] != 0) == is_closest;
        let ends = [corner(x, -z), corner(-x, z)];
        let [first, other] = if is_first_along_x {
            ends
        } else {
            [ends[1], ends[0]]
        };
        let plane = unit(cross(corner(x, z), unit(camera)));
        let is_right = dot(plane, first) > dot(plane, other);
        Some(if is_right {
            plane
        } else {
            plane.map(|axis| -axis)
        })
    }
    /// The squares that show anything, with that. O(1).
    pub fn tiles(&self) -> impl Iterator<Item = ([i64; 2], Tile)> {
        (-2..=2).flat_map(move |z| {
            (-2..=2).filter_map(move |x| {
                let square = [self.square[0] + x, self.square[1] + z];
                self.tile(square).map(|tile| (square, tile))
            })
        })
    }
}
/// To the squares beside one: on its lower and upper side along x, and then along z.
pub const STEPS: [[i64; 2]; 4] = [[-1, 0], [1, 0], [0, -1], [0, 1]];

#[cfg(test)]
mod tests {
    use super::*;

    /// Directions spread evenly over the sphere.
    fn directions(count: usize) -> impl Iterator<Item = Vector> {
        (0..count).map(move |i| {
            let up = 1.0 - (2.0 * i as f64 + 1.0) / count as f64;
            let (sine, cosine) = (i as f64 * 2.399_963_229_728_653).sin_cos();
            let side = (1.0 - up * up).sqrt();
            [side * cosine, up, side * sine]
        })
    }
    fn apart(a: [f64; 2], b: [f64; 2]) -> f64 {
        square_length([a[0] - b[0], a[1] - b[1]]).sqrt()
    }

    #[test]
    fn places_on_faces_and_directions_lead_to_each_other() {
        let globe = Globe::new(6_371_000.0, 13);
        assert_eq!(globe.edge, 73 << 21);
        let half = globe.edge as f64 / 2.0;
        for direction in directions(20_000) {
            let tile = Face::of(direction).tile();
            let place = globe.locate(tile, direction);
            assert!(place.iter().all(|axis| axis.abs() < half));
            let found = globe.direction(tile, place);
            assert!((0..3).all(|i| (found[i] - direction[i]).abs() < 4e-15));
        }
        for corner in corners() {
            let tile = Face::of(corner).tile();
            let place = globe.locate(tile, corner);
            assert!(place.iter().all(|axis| (axis.abs() - half).abs() < 1e-3));
            let found = globe.direction(tile, place.map(|axis| half.copysign(axis)));
            assert!((0..3).all(|i| (found[i] - corner[i]).abs() < 1e-15));
        }
        // The edges of faces are straight, and the two formulas agree where one takes over.
        for i in 0..=100 {
            let share = f64::from(i) / 100.0;
            let edge = unit([1.0, 1.0, share]);
            let place = globe.locate(Face::of([0.0, 1.0, 0.0]).tile(), edge);
            assert!((place[0] - half).abs() < 1e-3, "{place:?}");
            let (sine, cosine) = (share * 1.57).sin_cos();
            let [below, above] =
                [0.3 - 1e-15, 0.3 + 1e-15].map(|reach| flattened([reach * cosine, reach * sine]));
            assert!(apart(below, above) < 1e-14);
        }
    }

    #[test]
    fn caps_can_be_undone() {
        for i in 0..=1100 {
            let way = scaled([0.6, -0.8], f64::from(i) * 1e-3);
            let found = uncapped(capped(way, 1.0), 1.0);
            assert!(apart(found, way) < 1e-14, "{way:?} {found:?}");
        }
    }

    #[test]
    fn charts_describe_the_grid_around_them() {
        for radius in [30.0, 3000.0, 6_371_000.0] {
            let globe = Globe::new(radius, 4);
            for direction in directions(500) {
                let tile = Face::of(direction).tile();
                let place = globe.uncapped(globe.locate(tile, direction));
                let chart = globe.chart(tile, direction);
                let [x, up, z] = chart.axes;
                assert!(length(sum([(1.0, cross(up, z)), (-1.0, x)])) < 1e-14);
                let reach = chart.reach();
                let (outward, inward) = (chart.outward::<12>(), chart.inward::<12>());
                for i in 0..8 {
                    let (sine, cosine) = (f64::from(i) * 0.8).sin_cos();
                    let way = [cosine * reach * 0.2, sine * reach * 0.2];
                    let point = polynomial(&inward, way);
                    let back = polynomial(&outward, point);
                    assert!(apart(back, way) < 1e-8 * reach);
                    let direction = raised(point, chart.axes);
                    if Face::of(direction) == tile.face() {
                        let found = globe.uncapped(globe.locate(tile, direction));
                        let expected = [place[0] + way[0], place[1] + way[1]];
                        assert!(apart(found, expected) < 1e-8 * reach);
                    }
                }
                // Voxels are as wide as the chart says.
                let near = scaled([place[0] + 1e-3 * reach, place[1]], globe.scale().recip());
                let near = tile.raise(rounded(near));
                let width = length(sum([(1.0, near), (-1.0, direction)])) * radius / reach * 1e3;
                assert!((width / chart.width - 1.0).abs() < 1e-3);
            }
        }
    }
    fn polynomial(terms: &[Complex], a: Complex) -> Complex {
        (terms.iter().rev()).fold([0.0; 2], |sum, term| {
            multiply([sum[0] + term[0], sum[1] + term[1]], a)
        })
    }

    #[test]
    fn a_place_right_at_a_corner_is_like_one_beside_it() {
        let globe = Globe::new(6_371_000.0, 13);
        let corner = unit([1.0, -1.0, 1.0]);
        for apart in [0.0, 1e-16, 1e-14, 1e-12, 1e-9, 1e-7] {
            for direction in [corner, corner.map(|axis| -axis)] {
                let direction = unit(sum([(1.0, direction), (apart, [0.3, 0.9, 0.1])]));
                let beside = beside_corner(direction);
                assert_eq!(Map::new(globe, direction), Map::new(globe, beside));
                // Voxels are narrow there, but have some width.
                let width = globe.chart(Face::of(beside).tile(), beside).width;
                assert!(width > 1e-3 * VOXEL_EDGE, "{apart} {width}");
            }
        }
    }

    #[test]
    fn voxels_are_nearly_cubes_almost_everywhere() {
        let globe = Globe::new(6_371_000.0, 13);
        // How much shorter the shortest way across a voxel is than its height, and how much
        // longer the longest one than that.
        let sizes = |direction: Vector| {
            let tile = Face::of(direction).tile();
            let place = globe.locate(tile, direction);
            let step = |[x, z]: [f64; 2]| {
                let [before, after] = [-0.5, 0.5].map(|share| {
                    globe.direction(tile, [place[0] + share * x, place[1] + share * z])
                });
                let share = globe.radius / VOXEL_EDGE / 1024.0;
                sum([(share, after), (-share, before)])
            };
            let [x, z] = [step([1024.0, 0.0]), step([0.0, 1024.0])];
            let (mean, area) = (0.5 * (dot(x, x) + dot(z, z)), length(cross(x, z)));
            let longest = (mean + (mean * mean - area * area).max(0.0).sqrt()).sqrt();
            [area / longest, longest * longest / area]
        };
        let sizes: Vec<_> = directions(40_000).map(sizes).collect();
        let sorted = |i: usize| {
            let mut sorted: Vec<_> = sizes.iter().map(|size| size[i]).collect();
            sorted.sort_by(f64::total_cmp);
            sorted
        };
        let [widths, stretches] = [0, 1].map(sorted);
        let at = |all: &[f64], share: f64| all[(share * all.len() as f64) as usize];
        let documented = [(0.0, 0.41, 0.42), (0.01, 0.64, 0.66), (0.05, 0.78, 0.81)];
        let others = [(0.5, 1.0, 1.01), (0.9, 1.06, 1.07), (0.9999, 1.08, 1.09)];
        for (share, low, high) in documented.into_iter().chain(others) {
            let width = at(&widths, share);
            assert!((low..high).contains(&width), "{share}: {width}");
        }
        assert!(at(&stretches, 0.989) < 1.001);
        assert!(stretches.iter().all(|stretch| *stretch < 1.0 / 0.75));
    }

    #[test]
    fn heights_and_distances_lead_to_each_other() {
        let globe = Globe::new(6_371_000.0, 13);
        assert!((globe.height(globe.radius + 1.0) - 16.0).abs() < 1e-5);
        for height in [-1e8, -5e3, -0.01, 0.0, 0.3, 1e4, 1e9] {
            let found = globe.height(globe.distance(height));
            assert!((found - height).abs() <= 1e-7 + height.abs() * 1e-14);
        }
    }

    #[test]
    fn straight_ways_lead_to_what_the_map_shows() {
        let globe = Globe::new(1000.0, 4);
        let mut seen = std::collections::BTreeSet::new();
        // Where several corners are equally close, too.
        let even = [
            [0.0, 1.0, 0.0],
            [-0.3, 1.0, 0.0],
            [0.3, 0.3, -1.0],
            [1.0, 0.2, 1.0],
        ]
        .map(unit);
        for (i, direction) in even.into_iter().chain(directions(150)).enumerate() {
            let start = Map::new(globe, direction);
            assert_eq!(start.tile([0; 2]), Some(start.tile));
            assert_eq!(start.tiles().count(), 14);
            for goal in directions(150 + i % 7) {
                // As far as the horizon from any height, and a little further.
                let far = dot(direction, goal).clamp(-1.0, 1.0).acos();
                if far > 1.8 || far < 1e-3 {
                    continue;
                }
                let side = unit(sum([(1.0, goal), (-far.cos(), direction)]));
                let mut map = start;
                let mut last = map.follow(globe, direction);
                for step in 0..=400 {
                    let (sine, cosine) = (far * f64::from(step) / 400.0).sin_cos();
                    let place = map.follow(globe, sum([(cosine, direction), (sine, side)]));
                    // No faster than cells can be narrow.
                    assert!(apart(place, last) < 0.03 * globe.edge as f64);
                    last = place;
                }
                assert_eq!(
                    start.tile(map.square),
                    Some(map.tile),
                    "{direction:?} {goal:?}"
                );
                let mut steps = map.square.map(i64::abs);
                steps.sort();
                seen.insert(steps);
            }
        }
        assert_eq!(seen.len(), 5, "{seen:?}");
    }
}
