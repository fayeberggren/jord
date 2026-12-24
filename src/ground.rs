//! Tells the shaders which ground there is, and how the faces of the cube lie next to each other.

use crate::{
    camera::Camera,
    column::POSE_WORDS,
    cut::Cut,
    globe::{Face, Globe, Map, STEPS, Tile},
    openness::FillJob,
    sector::SectorColumn,
    vector::{Vector, dot, length, sum, unit},
};

/// Pieces of ground that a [`ColumnUniform`] can stand for.
pub const COLUMN_POSES: u32 = 32;

/// A column of ground that may be in view, or a part of its pieces. Matches `shaders/world.glsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnUniform {
    address: u64,
    first_pose: u32,
    pose_count: u32,
    middle: [f32; 3],
    radius: f32,
    near: f32,
    kind: u32,
    x: i32,
    z: i32,
}
/// Any column that is loaded, by a place that follows from which one it is.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KnownUniform {
    address: u64,
    kind: u32,
    x: i32,
    z: i32,
}
/// Where the camera is on a face as a square of the map shows it, and how that lies there.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EyeUniform {
    voxel: [i32; 3],
    fraction: [f32; 3],
    turn: u32,
    /// Rays on this side of a plane through the camera get to the face there. Zero for the first
    /// square of a face, where all others do.
    side: [f32; 3],
}
/// Squares of the map that may show the same face where rays get to.
pub const FACE_EYES: usize = 3;

fn kind(column: SectorColumn) -> u32 {
    column.face.index() as u32 | column.level << 3
}
/// The turn that leads from one way that a face lies to another, and the face, in one word: the four
/// numbers of its matrix, each with one added, in two bits each, and then the face.
fn packed_turn(from: Tile, to: Tile) -> u32 {
    let [[a, b], [c, d]] = from.turn_to(to);
    let parts = [a, b, c, d].map(|part| (part + 1) as u32);
    parts[0] | parts[1] << 2 | parts[2] << 4 | parts[3] << 6 | (to.face().index() as u32) << 8
}

/// What lies beside each face, on its lower and its upper side along x and then along z.
pub fn sides() -> [u32; 24] {
    std::array::from_fn(|index| {
        let tile = Face::ALL[index / 4].tile().next(STEPS[index % 4]);
        packed_turn(tile, tile.face().tile())
    })
}

/// Where a camera on the map is on each face. Behind each corner of its own face, the map shows a
/// face twice: beside its own, and beyond the other one there. Rays get to the first of them on one
/// side of the corner, and to the second one on the other. The camera is at a `place` in space.
/// O(squares of the map).
pub fn eyes(
    globe: Globe,
    map: &Map,
    camera: [f64; 3],
    place: Vector,
) -> [EyeUniform; 6 * FACE_EYES] {
    let edge = globe.edge as f64;
    let from_middle =
        |square: [i64; 2]| [0, 1].map(|i| camera[2 * i] - (square[i] as f64 + 0.5) * edge);
    let steps = |square: [i64; 2]| {
        (0..2)
            .map(|i| (square[i] - map.square[i]).abs())
            .sum::<i64>()
    };
    // Far from everything on it.
    let nowhere = |face: Face| EyeUniform {
        voxel: [1 << 30; 3],
        fraction: [0.0; 3],
        turn: packed_turn(face.tile(), face.tile()),
        side: [0.0; 3],
    };
    let mut eyes = std::array::from_fn(|index| nowhere(Face::ALL[index / FACE_EYES]));
    let mut squares: Vec<_> = map.tiles().collect();
    let away = |square| from_middle(square)[0].hypot(from_middle(square)[1]);
    squares.sort_by(|(a, _), (b, _)| {
        (steps(*a).cmp(&steps(*b))).then_with(|| away(*a).total_cmp(&away(*b)))
    });
    let mut found = [0; 6];
    for (square, tile) in squares {
        let face = tile.face();
        let count = &mut found[face.index()];
        let side = if *count == 0 {
            [0.0; 3]
        } else {
            match map.beyond(square, place) {
                Some(side) if *count < FACE_EYES => side.map(|axis| axis as f32),
                _ => continue,
            }
        };
        let way = from_middle(square);
        let [x, z] = (tile.turn_to(face.tile()))
            .map(|row| row[0] as f64 * way[0] + row[1] as f64 * way[1] + 0.5 * edge);
        let place = [x, camera[1], z];
        eyes[face.index() * FACE_EYES + *count] = EyeUniform {
            voxel: place.map(|axis| axis.floor() as i32),
            fraction: place.map(|axis| (axis - axis.floor()) as f32),
            turn: packed_turn(face.tile(), tile),
            side,
        };
        *count += 1;
    }
    eyes
}

/// The column that is shown where the camera is, and the cell of it that this is in.
pub fn own_column(cut: &Cut, face: Face, eye: &EyeUniform) -> (u64, [i32; 3]) {
    let [x, _, z] = eye.voxel.map(i64::from);
    cut.shown_at(face, [x, z])
        .map_or((0, [0; 3]), |(column, stored)| {
            let cell = eye.voxel.map(|axis| axis >> column.level);
            (stored.allocation.address(), cell)
        })
}

/// Turns a job from the map to the face that is shown there.
pub fn on_face(globe: Globe, map: &Map, level: u32, job: FillJob) -> FillJob {
    /// The shaders fill such a job with air.
    const NO_FACE: u32 = u32::MAX;
    let edge = globe.edge >> level;
    let [x, y, z] = job.cell.map(i64::from);
    let square = [x, z].map(|axis| axis.div_euclid(edge));
    match map.tile(square) {
        Some(tile) => {
            let [x, z] = tile.kept(edge, [x, z].map(|axis| axis.rem_euclid(edge)));
            FillJob {
                cell: [x, y, z].map(|axis| axis as i32),
                turn: packed_turn(tile, tile.face().tile()),
                ..job
            }
        }
        None => FillJob {
            turn: NO_FACE,
            ..job
        },
    }
}

/// Writes down all columns that are shown and may be in the image, closest first.
/// O(shown columns + visible ones * log of these).
pub fn visible(cut: &Cut, camera: &Camera, [width, height]: [u32; 2]) -> Vec<ColumnUniform> {
    // The image as four planes through the camera, which all face inwards.
    let half_height = f64::from(camera.half_height());
    let half_width = half_height * f64::from(width) / f64::from(height);
    let plane = |side: Vector, half: f64| unit(sum([(1.0, side), (half, camera.ahead)]));
    let right = camera.right();
    let opposite = |way: Vector| way.map(|axis| -axis);
    let planes = [
        camera.ahead,
        plane(right, half_width),
        plane(opposite(right), half_width),
        plane(camera.above, half_height),
        plane(opposite(camera.above), half_height),
    ];
    let mut found = Vec::new();
    for (column, stored) in cut.shown() {
        let extent = &stored.extent;
        let middle = sum([(1.0, extent.middle), (-1.0, camera.position)]);
        // A little more, for rounding.
        let radius = 1.001 * extent.radius + 1e-3;
        if extent.poses == 0 || planes.iter().any(|plane| dot(*plane, middle) < -radius) {
            continue;
        }
        let near = (length(middle) - radius).max(0.0) as f32;
        for first in (0..extent.poses).step_by(COLUMN_POSES as usize) {
            found.push(ColumnUniform {
                address: stored.allocation.address(),
                first_pose: extent.first_pose + first * POSE_WORDS as u32,
                pose_count: (extent.poses - first).min(COLUMN_POSES),
                middle: middle.map(|axis| axis as f32),
                radius: radius as f32,
                near,
                kind: kind(column),
                x: column.x as i32,
                z: column.z as i32,
            });
        }
    }
    found.sort_unstable_by(|a, b| a.near.total_cmp(&b.near));
    found
}

/// A table of all columns that are loaded, in which each is close to the place that
/// `column_at` in `shaders/world.glsl` looks at first. O(columns).
pub fn known(cut: &Cut) -> Vec<KnownUniform> {
    let columns = || cut.shown().chain(cut.others());
    let count = columns().count();
    let slots = (2 * count).next_power_of_two().max(2);
    let mut table = vec![KnownUniform::default(); slots];
    for (column, stored) in columns() {
        let known = KnownUniform {
            address: stored.allocation.address(),
            kind: kind(column),
            x: column.x as i32,
            z: column.z as i32,
        };
        let mut slot = known.slot() as usize % slots;
        while table[slot].address != 0 {
            slot = (slot + 1) % slots;
        }
        table[slot] = known;
    }
    table
}
impl KnownUniform {
    fn slot(&self) -> u32 {
        let scattered = self.kind.wrapping_mul(0x9e37_79b1)
            ^ (self.x as u32).wrapping_mul(0x85eb_ca77)
            ^ (self.z as u32).wrapping_mul(0xc2b2_ae3d);
        scattered ^ scattered >> 15
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        glsl::{self, fields},
        world::{CHUNK_EDGE, SECTOR_EDGE},
    };

    #[test]
    fn columns_match_the_shaders() {
        let column = fields!(
            ColumnUniform: address, first_pose, pose_count, middle, radius, near, kind, x, z
        );
        assert_eq!(glsl::layout("Column"), (column, size_of::<ColumnUniform>()));
        let known = fields!(KnownUniform: address, kind, x, z);
        assert_eq!(glsl::layout("Known"), (known, size_of::<KnownUniform>()));
        let eye = fields!(EyeUniform: voxel, fraction, turn, side);
        assert_eq!(glsl::layout("Eye"), (eye, size_of::<EyeUniform>()));
        glsl::assert_constants(&[
            ("column_poses", COLUMN_POSES.into()),
            ("sector_shift", f64::from(SECTOR_EDGE.trailing_zeros())),
            ("chunk_edge", CHUNK_EDGE as f64),
            ("face_eyes", FACE_EYES as f64),
            ("eye_count", (6 * FACE_EYES) as f64),
        ]);
    }

    /// The matrix of a turn, and its face.
    fn unpacked(turn: u32) -> ([[i64; 2]; 2], usize) {
        let part = |index: u32| i64::from(turn >> (2 * index) & 3) - 1;
        (
            [[part(0), part(1)], [part(2), part(3)]],
            (turn >> 8) as usize,
        )
    }

    #[test]
    fn turns_lead_to_what_lies_beside_a_face() {
        let globe = Globe::new(300.0, 0);
        let edge = globe.edge;
        for (index, turn) in sides().into_iter().enumerate() {
            let face = Face::ALL[index / 4];
            let ([x, z], other) = unpacked(turn);
            for along in [0, 5, edge / 3, edge - 1] {
                let column = match index % 4 {
                    0 => [-2, along],
                    1 => [edge + 1, along],
                    2 => [along, -2],
                    _ => [along, edge + 1],
                };
                // As `go_beside` in `shaders/world.glsl` does it.
                let inside = column.map(|axis: i64| 2 * axis.rem_euclid(edge) + 1 - edge);
                let found =
                    [x, z].map(|row| (row[0] * inside[0] + row[1] * inside[1] + edge - 1) >> 1);
                assert_eq!(globe.beside(face, column), (Face::ALL[other], found));
            }
        }
    }

    #[test]
    fn the_camera_is_at_the_same_place_on_its_face_and_the_map() {
        let globe = Globe::new(3000.0, 4);
        let mut map = Map::new(globe, [0.0, 1.0, 0.0]);
        for direction in [
            [0.1, 1.0, 0.3],
            [0.9, 1.0, 0.3],
            [1.0, 0.8, 0.3],
            [1.0, 0.1, 0.8],
        ] {
            let direction = unit(direction);
            let [x, z] = map.follow(globe, direction);
            let eyes = eyes(globe, &map, [x, 7.25, z], direction);
            let (face, [i, k]) = globe.column(direction);
            let eye = eyes[face.index() * FACE_EYES];
            assert_eq!(eye.voxel, [i as i32, 7, k as i32]);
            assert_eq!(eye.fraction[1], 0.25);
            let ([a, b], _) = unpacked(eye.turn);
            assert_eq!((a[0] * b[1] - a[1] * b[0]).abs(), 1);
        }
    }

    #[test]
    fn rays_get_to_the_square_of_the_map_that_the_straight_way_leads_to() {
        let globe = Globe::new(3000.0, 4);
        let spread = |count: usize| {
            (0..count).map(move |i| {
                let up = 1.0 - (2.0 * i as f64 + 1.0) / count as f64;
                let (sine, cosine) = (i as f64 * 2.399_963_229_728_653).sin_cos();
                let side = (1.0 - up * up).sqrt();
                [side * cosine, up, side * sine]
            })
        };
        let near_corners = [[1.0, 0.99, 0.97], [-0.96, 1.0, 0.9], [0.98, -0.9, -1.0]];
        let mut beyond_corners = 0;
        for camera in near_corners.map(unit).into_iter().chain(spread(40)) {
            let mut map = Map::new(globe, camera);
            let start = map.follow(globe, camera);
            let eyes = eyes(globe, &map, [start[0], 0.0, start[1]], camera);
            for goal in spread(300) {
                // Further than the horizon from any height with voxels in sight.
                let far = dot(camera, goal).clamp(-1.0, 1.0).acos();
                if !(1e-3..1.2).contains(&far) {
                    continue;
                }
                let side = unit(sum([(1.0, goal), (-far.cos(), camera)]));
                let mut way = map;
                let mut place = start;
                for step in 1..=100 {
                    let (sine, cosine) = (far * f64::from(step) / 100.0).sin_cos();
                    place = way.follow(globe, sum([(cosine, camera), (sine, side)]));
                }
                // As `eye_on` in `shaders/hit.glsl` does it.
                let (face, cell) = globe.column(goal);
                let first = face.index() * FACE_EYES;
                let is_on_side = |eye: &EyeUniform| {
                    dot(eye.side.map(f64::from), sum([(1.0, goal), (-1.0, camera)])) > 0.0
                };
                let index = (first + 1..first + FACE_EYES)
                    .rfind(|index| is_on_side(&eyes[*index]))
                    .unwrap_or(first);
                beyond_corners += usize::from(index > first);
                let eye = eyes[index];
                let ([x, z], _) = unpacked(eye.turn);
                let from_eye = [0, 1].map(|i| cell[i] - i64::from(eye.voxel[2 * i]));
                for (i, row) in [x, z].into_iter().enumerate() {
                    let found = row[0] * from_eye[0] + row[1] * from_eye[1];
                    let expected = place[i] - start[i];
                    assert!((found as f64 - expected).abs() < 3.0, "{camera:?} {goal:?}");
                }
            }
        }
        assert!(beyond_corners > 100, "{beyond_corners}");
    }
}
