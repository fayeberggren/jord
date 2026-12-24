//! Which ground the sectors of a flat map show, and where it shows that of a face.

use crate::{
    globe::{Globe, Map},
    sector::SectorColumn,
    terrain::{BLOCK_EDGE, Block},
    world::SECTOR_EDGE,
};
use std::{collections::BTreeSet, ops::Range};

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

/// The squares of a map that a column of sectors is part of, which some sectors along x and z lead
/// to: a single one, unless the column lies on the edge of a face or the planet is small.
/// O(squares).
fn squares(globe: Globe, level: u32, sector: [i64; 2]) -> impl Iterator<Item = [i64; 2]> {
    let edge = globe.edge >> level;
    let cells = SECTOR_EDGE as i64;
    let [across, down] = sector
        .map(|axis| (axis * cells).div_euclid(edge)..=(axis * cells + cells - 1).div_euclid(edge));
    down.flat_map(move |z| across.clone().map(move |x| [x, z]))
}

/// What a column of a map's sectors shows: a single block on large planets. Columns that no piece
/// has are out of sight. O(pieces).
pub fn pieces(globe: Globe, map: &Map, level: u32, sector: [i64; 2]) -> Vec<Piece> {
    let edge = globe.edge >> level;
    let cells = SECTOR_EDGE as i64;
    let first = sector.map(|axis| axis * cells);
    let mut pieces = Vec::new();
    for square in squares(globe, level, sector) {
        let Some(tile) = map.tile(square) else {
            continue;
        };
        // The part of the square that lies in the sector, and the same on the face.
        let corner = square.map(|axis| axis * edge);
        let start = [0, 1].map(|i| (first[i] - corner[i]).max(0));
        let last = [0, 1].map(|i| (first[i] + cells - corner[i]).min(edge) - 1);
        let ends = [start, last].map(|column| tile.kept(edge, column));
        let columns = [0, 1].map(|i| ends[0][i].min(ends[1][i])..ends[0][i].max(ends[1][i]) + 1);
        let blocks = |i: usize| {
            let Range { start, end } = columns[i];
            start.div_euclid(cells)..=(end - 1).div_euclid(cells)
        };
        for position in blocks(1).flat_map(|z| blocks(0).map(move |x| [x, z])) {
            let origin = position.map(|axis| axis * cells);
            let place = |[x, z]: [i64; 2]| {
                let shown = tile.shown(edge, [origin[0] + x, origin[1] + z]);
                [0, 1].map(|i| corner[i] + shown[i] - first[i])
            };
            let [zero, x, z] = [[0, 0], [1, 0], [0, 1]].map(place);
            pieces.push(Piece {
                block: Block {
                    face: tile.face(),
                    level,
                    position,
                },
                columns: [0, 1].map(|i| {
                    let Range { start, end } = columns[i];
                    (start - origin[i]).max(0)..(end - origin[i]).min(cells)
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

/// The columns of a map's sectors that show some of a face's one. O(those).
pub fn sectors_with(globe: Globe, map: &Map, column: SectorColumn) -> BTreeSet<[i64; 2]> {
    let edge = globe.edge >> column.level;
    let cells = SECTOR_EDGE as i64;
    let first = [column.x, column.z].map(|axis| axis * cells);
    let last = first.map(|axis| (axis + cells).min(edge) - 1);
    let mut found = BTreeSet::new();
    for (square, tile) in map.tiles().filter(|(_, tile)| tile.face() == column.face) {
        let ends = [first, last].map(|column| tile.shown(edge, column));
        let [across, down] = [0, 1].map(|i| {
            let sector = |shown: i64| (square[i] * edge + shown).div_euclid(cells);
            sector(ends[0][i].min(ends[1][i]))..=sector(ends[0][i].max(ends[1][i]))
        });
        found.extend(down.flat_map(|z| across.clone().map(move |x| [x, z])));
    }
    found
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
                    let mut shown = vec![None; SECTOR_EDGE * SECTOR_EDGE];
                    for piece in pieces(globe, &map, level, [x, z]) {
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
                            let [i, j] = kept.map(|axis| axis.div_euclid(256));
                            let column = SectorColumn {
                                face,
                                level,
                                x: i,
                                z: j,
                            };
                            assert!(sectors_with(globe, &map, column).contains(&[x, z]));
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
