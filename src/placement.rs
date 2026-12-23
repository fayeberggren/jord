//! Which ground the sectors of the flat map show.

use crate::{
    globe::{Face, Globe, Map},
    sector::SectorColumn,
    terrain::{BLOCK_EDGE, Block},
    world::SECTOR_EDGE,
};
use std::ops::Range;

/// From the columns of a block, or of a part of it, to those of a sector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    first: [i64; 2],
    /// A step along the block's x and z.
    steps: [[i64; 2]; 2],
}
impl Placement {
    /// Along x and z, counted from the sector's lowest corner. O(1).
    #[inline(always)]
    pub fn column(&self, [x, z]: [i64; 2]) -> [i64; 2] {
        let Self { first, steps } = self;
        [0, 1].map(|axis| first[axis] + x * steps[0][axis] + z * steps[1][axis])
    }
    /// The same for a part that starts at a column of the block.
    pub fn part(&self, start: [i64; 2]) -> Self {
        Self {
            first: self.column(start),
            ..*self
        }
    }
}

/// The columns of a sector that show part of a block.
#[derive(Clone, Debug)]
pub struct Piece {
    pub block: Block,
    /// Along the block's x and z.
    pub columns: [Range<i64>; 2],
    pub placement: Placement,
}
impl Piece {
    /// The sector shows the whole block as it is.
    pub fn is_whole(&self) -> bool {
        let edge = BLOCK_EDGE as i64;
        self.columns == [0..edge, 0..edge]
            && self.placement
                == Placement {
                    first: [0; 2],
                    steps: [[1, 0], [0, 1]],
                }
    }
}

/// The squares of a map that a column of sectors is part of: a single one, unless the column
/// lies on the edge of a face or the planet is small. O(squares).
fn squares(globe: Globe, column: SectorColumn) -> impl Iterator<Item = [i64; 2]> {
    let edge = globe.edge >> column.level;
    let sector = SECTOR_EDGE as i64;
    let [across, down] = [column.x, column.z].map(|axis| {
        (axis * sector).div_euclid(edge)..=(axis * sector + sector - 1).div_euclid(edge)
    });
    down.flat_map(move |z| across.clone().map(move |x| [x, z]))
}
/// Whether two maps show the same in a column of sectors. O(squares that it is part of).
pub fn is_shown_alike(globe: Globe, maps: [&Map; 2], column: SectorColumn) -> bool {
    squares(globe, column).all(|square| maps[0].tile(square) == maps[1].tile(square))
}

/// Whether a column of sectors shows some ground, and whether it does so everywhere.
/// O(squares that it is part of).
pub fn is_shown(globe: Globe, map: &Map, column: SectorColumn) -> [bool; 2] {
    squares(globe, column).fold([false, true], |[some, all], square| {
        let is_shown = map.tile(square).is_some();
        [some || is_shown, all && is_shown]
    })
}

/// What a column of sectors shows: a single block on large planets. Columns that no piece has
/// are out of sight. O(pieces).
pub fn pieces(globe: Globe, map: &Map, column: SectorColumn) -> Vec<Piece> {
    let edge = globe.edge >> column.level;
    let sector = SECTOR_EDGE as i64;
    let first = [column.x, column.z].map(|axis| axis * sector);
    let mut pieces = Vec::new();
    for square in squares(globe, column) {
        let Some(tile) = map.tile(square) else {
            continue;
        };
        // The part of the square that lies in the sector, and the same on the face.
        let corner = square.map(|axis| axis * edge);
        let start = [0, 1].map(|i| (first[i] - corner[i]).max(0));
        let last = [0, 1].map(|i| (first[i] + sector - corner[i]).min(edge) - 1);
        let ends = [start, last].map(|column| tile.kept(edge, column));
        let columns = [0, 1].map(|i| ends[0][i].min(ends[1][i])..ends[0][i].max(ends[1][i]) + 1);
        let blocks = |i: usize| {
            let Range { start, end } = columns[i];
            start.div_euclid(sector)..=(end - 1).div_euclid(sector)
        };
        for position in blocks(1).flat_map(|z| blocks(0).map(move |x| [x, z])) {
            let origin = position.map(|axis| axis * sector);
            let place = |[x, z]: [i64; 2]| {
                let shown = tile.shown(edge, [origin[0] + x, origin[1] + z]);
                [0, 1].map(|i| corner[i] + shown[i] - first[i])
            };
            let [zero, x, z] = [[0, 0], [1, 0], [0, 1]].map(place);
            pieces.push(Piece {
                block: Block {
                    face: tile.face(),
                    level: column.level,
                    position,
                },
                columns: [0, 1].map(|i| {
                    let Range { start, end } = columns[i];
                    (start - origin[i]).max(0)..(end - origin[i]).min(sector)
                }),
                placement: Placement {
                    first: zero,
                    steps: [x, z].map(|step| [step[0] - zero[0], step[1] - zero[1]]),
                },
            });
        }
    }
    pieces
}

/// The columns of sectors that show a full-size column of a face at a level. O(1).
pub fn columns_with(
    globe: Globe,
    map: &Map,
    face: Face,
    column: [i64; 2],
    level: u32,
) -> impl Iterator<Item = SectorColumn> {
    let edge = globe.edge >> level;
    let column = column.map(|axis| axis >> level);
    (map.tiles())
        .filter(move |(_, tile)| tile.face() == face)
        .map(move |(square, tile)| {
            let shown = tile.shown(edge, column);
            let [x, z] =
                [0, 1].map(|i| (square[i] * edge + shown[i]).div_euclid(SECTOR_EDGE as i64));
            SectorColumn { level, x, z }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::unit;

    #[test]
    fn pieces_cover_every_column_that_can_be_seen_once() {
        for (radius, levels) in [(30.0, 0..4), (3000.0, 5..8)] {
            let globe = Globe::new(radius, 8);
            // Close to a corner, so that sectors show parts of three faces.
            let map = Map::new(globe, unit([0.52, 0.6, 0.55]));
            for level in levels {
                let edge = globe.edge >> level;
                let reach = (2 * edge / SECTOR_EDGE as i64 + 1).min(6);
                let places = -reach..reach;
                for [x, z] in places
                    .clone()
                    .flat_map(|z| places.clone().map(move |x| [x, z]))
                {
                    let column = SectorColumn { level, x, z };
                    let mut shown = vec![None; SECTOR_EDGE * SECTOR_EDGE];
                    for piece in pieces(globe, &map, column) {
                        let [xs, zs] = piece.columns.clone();
                        for [i, j] in zs.flat_map(|j| xs.clone().map(move |i| [i, j])) {
                            let place = piece.placement.column([i, j]);
                            let index = place[1] as usize * SECTOR_EDGE + place[0] as usize;
                            let kept = [0, 1].map(|k| piece.block.position[k] * 256 + [i, j][k]);
                            assert!(kept.iter().all(|axis| (0..edge).contains(axis)));
                            assert_eq!(shown[index].replace((piece.block.face, kept)), None);
                        }
                    }
                    for (index, shown) in shown.into_iter().enumerate().step_by(37) {
                        let column = [
                            x * 256 + (index % 256) as i64,
                            z * 256 + (index / 256) as i64,
                        ];
                        let square = column.map(|axis| axis.div_euclid(edge));
                        let expected = map.tile(square).map(|tile| {
                            let inside = column.map(|axis| axis.rem_euclid(edge));
                            (tile.face(), tile.kept(edge, inside))
                        });
                        assert_eq!(shown, expected);
                        if let Some((face, kept)) = shown {
                            let full = kept.map(|axis| (axis << level) + (1 << level) / 2);
                            let found: Vec<_> =
                                columns_with(globe, &map, face, full, level).collect();
                            assert!(found.contains(&SectorColumn { level, x, z }));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn neighbouring_columns_of_the_map_are_neighbours_on_the_planet() {
        let globe = Globe::new(300.0, 0);
        let map = Map::new(globe, unit([0.9, 1.0, 0.2]));
        let place = |column: [i64; 2]| {
            let square = column.map(|axis| axis.div_euclid(globe.edge));
            let tile = map.tile(square)?;
            let inside = column.map(|axis| axis.rem_euclid(globe.edge) as f64 + 0.5);
            let from_middle = inside.map(|axis| axis - globe.edge as f64 / 2.0);
            Some(globe.direction(tile, from_middle))
        };
        // Along a row that crosses the closest edge and the one after it.
        let z = globe.edge / 3;
        let mut last = place([0, z]).unwrap();
        for x in 1..globe.edge * 5 / 2 {
            let next = place([x, z]).unwrap();
            let step = crate::vector::length([0, 1, 2].map(|i| next[i] - last[i]));
            let voxels = step * globe.radius * 16.0;
            assert!((0.6..1.1).contains(&voxels), "{x}: {voxels}");
            last = next;
        }
    }
}
