//! The form in which columns of ground are stored.
//!
//! A column holds all sectors above each other that have a surface, as `u64` words that hold no
//! absolute addresses, so they can live anywhere:
//!
//! ```text
//! head   = [count of rows | count of poses, 0]
//! row    = height in sectors | where its tree is, or AIR or SOLID     from the lowest one up
//! pose   = one Pose for each piece of a chunk that rays can meet
//! bend   = one Bend for each pose that needs it
//! tree   = as in tree.rs, whose word offsets count from its own first word
//! ```
//!
//! Each row also stands for all above it up to the next one, so air and solid ground take no
//! memory however high they are. The first row is lower than anything.

use crate::{
    bits::set_bits,
    pose::{Bend, Bounds, Fit, Pose},
    sector::{ColumnBuilder, SectorContent},
    surface::{LEAF_EDGE, Slab},
    tree::{NODE_WORDS, child_position, node_words},
    vector::{Vector, length, sum},
    world::{CHUNK_EDGE, SECTOR_EDGE},
};

/// Words before the rows.
pub const HEAD_WORDS: usize = 2;
pub const POSE_WORDS: usize = size_of::<Pose>() / 8;
const BEND_WORDS: usize = size_of::<Bend>() / 8;
/// What rows without a tree have in its place.
pub const AIR: u32 = 0;
pub const SOLID: u32 = 1;
const CHUNKS: i64 = (SECTOR_EDGE / CHUNK_EDGE) as i64;

/// What a finished column is besides its words.
#[derive(Clone, Debug, PartialEq)]
pub struct Extent {
    pub poses: u32,
    /// Where the first one is, as word offset.
    pub first_pose: u32,
    /// A ball around everything that rays can meet, in metres from the planet's centre.
    pub middle: Vector,
    pub radius: f64,
    /// The lowest and the end of the highest row of cells with a surface that was generated.
    pub surface: [i32; 2],
}

/// Reusable working memory for putting columns together.
#[derive(Default)]
pub struct ColumnWriter {
    /// Heights in sectors, with what is there. Trees are where they begin among all trees.
    rows: Vec<(i32, Row)>,
    trees: Vec<u64>,
    poses: Vec<Pose>,
    bends: Vec<Bend>,
    /// For the bounds of the column: the middle of each piece, and how far it reaches from there.
    balls: Vec<(Vector, f64)>,
    words: Vec<u64>,
}
#[derive(Clone, Copy)]
enum Row {
    Air,
    Solid,
    Tree(usize),
}
impl ColumnWriter {
    /// Builds all sectors of a column that have a surface, and returns its words.
    /// [`ColumnBuilder::build`] for each of them, and O(words + poses).
    pub fn write(&mut self, mut column: ColumnBuilder) -> (&[u64], Extent) {
        self.rows.clear();
        self.trees.clear();
        self.poses.clear();
        self.bends.clear();
        self.balls.clear();
        let surface = column.surface();
        // The node of chunks that are solid all through comes first.
        let solid = node_words([!0, 0], 0, &Slab::NONE, 0);
        self.trees.extend(solid);
        self.rows.push((i32::MIN, Row::Solid));
        for y in column.rows() {
            let row = match column.build(y) {
                SectorContent::Air => Row::Air,
                SectorContent::Solid => Row::Solid,
                SectorContent::Tree(words) => {
                    self.trees.extend(words);
                    Row::Tree(self.trees.len() - words.len())
                }
            };
            self.rows.push((y as i32, row));
            // What follows, unless that is the next row.
            let end = (y + 1) * SECTOR_EDGE as i64;
            let is_below = end <= i64::from(surface[0]);
            self.rows
                .push((y as i32 + 1, if is_below { Row::Solid } else { Row::Air }));
            self.place(&column, y, row);
        }
        // Of rows that begin at the same height, the last one counts.
        let count = self.rows.len();
        let mut kept = 0;
        for index in 0..count {
            if index + 1 == count || self.rows[index + 1].0 > self.rows[index].0 {
                self.rows[kept] = self.rows[index];
                kept += 1;
            }
        }
        self.rows.truncate(kept);
        let extent = self.extent(surface);
        self.assemble();
        (&self.words, extent)
    }

    /// Finds the pieces of a sector that rays can meet, and where they are. O(pieces).
    fn place(&mut self, column: &ColumnBuilder, y: i64, row: Row) {
        let (start, contents) = match row {
            Row::Air => return,
            Row::Solid => (0, [!0, 0]),
            Row::Tree(start) => (start, [self.trees[start], self.trees[start + 1]]),
        };
        let [occupied, mixed] = contents;
        let grid = column.grid();
        for child in set_bits(occupied) {
            let [cx, cy, cz] = child_position(child as usize);
            let is_mixed = mixed >> child & 1 == 1;
            let chunk = [cx as i64, y * CHUNKS + cy as i64, cz as i64];
            let is_changed = column.is_changed(chunk);
            if !is_mixed && !is_changed {
                continue;
            }
            // Word offsets among all trees; what comes before them is not known yet.
            let node = if is_mixed {
                let rank = (mixed & ((1 << child) - 1)).count_ones() as usize;
                start + NODE_WORDS * (1 + rank)
            } else {
                0
            };
            let edge = CHUNK_EDGE as i64;
            let bottom = chunk[1] * edge;
            let mut bounds = column.inside([cx, cz]);
            if !is_changed {
                let [low, high] = (column.chunk_surface([cx, cz]))
                    .map(|row| (i64::from(row) - bottom).clamp(0, edge) as u32);
                // Whole leaves: a ray that gets out of the ground beside this chunk knows from an
                // empty leaf that it is in the air, and otherwise finds that out in the box.
                bounds.least[1] = low & !(LEAF_EDGE as u32 - 1);
                bounds.most[1] = high.next_multiple_of(LEAF_EDGE as u32);
            }
            if (0..3).any(|axis| bounds.least[axis] >= bounds.most[axis]) {
                continue;
            }
            let [x, z] = column.origin();
            let inside = [chunk[0] * edge, bottom, chunk[2] * edge].map(|axis| axis as i32);
            let origin = [x + chunk[0] * edge, bottom, z + chunk[2] * edge];
            let Self {
                poses,
                bends,
                balls,
                ..
            } = self;
            grid.pieces(origin, bounds, &mut |bounds: Bounds, fit: &Fit, is_bent| {
                let mut bend = 0;
                if is_bent {
                    bends.push(Bend::from(fit));
                    bend = bends.len() as u32;
                }
                poses.push(Pose::new(
                    fit,
                    bounds,
                    inside,
                    grid.level,
                    [start as u32, node as u32, bend],
                ));
                balls.push((fit.middle, fit.reach(bounds)));
            });
        }
    }

    /// O(poses).
    fn extent(&self, surface: [i32; 2]) -> Extent {
        let share = 1.0 / self.balls.len().max(1) as f64;
        let middle = (self.balls.iter()).fold([0.0; 3], |middle, (ball, _)| {
            sum([(1.0, middle), (share, *ball)])
        });
        let radius = (self.balls.iter())
            .map(|(ball, reach)| length(sum([(1.0, *ball), (-1.0, middle)])) + reach)
            .fold(0.0, f64::max);
        Extent {
            poses: self.poses.len() as u32,
            first_pose: (HEAD_WORDS + self.rows.len()) as u32,
            middle,
            radius,
            surface,
        }
    }

    /// Puts everything in one place. O(words).
    fn assemble(&mut self) {
        let poses_start = HEAD_WORDS + self.rows.len();
        let bends_start = poses_start + self.poses.len() * POSE_WORDS;
        let trees_start = bends_start + self.bends.len() * BEND_WORDS;
        for pose in &mut self.poses {
            pose.node += trees_start as u32;
            pose.tree += trees_start as u32;
            if pose.bend > 0 {
                pose.bend = (bends_start + (pose.bend as usize - 1) * BEND_WORDS) as u32;
            }
        }
        let words = &mut self.words;
        words.clear();
        words.extend([self.rows.len() as u64 | (self.poses.len() as u64) << 32, 0]);
        words.extend(self.rows.iter().map(|(y, row)| {
            let tree = match row {
                Row::Air => AIR,
                Row::Solid => SOLID,
                Row::Tree(start) => (trees_start + start) as u32,
            };
            u64::from(*y as u32) | u64::from(tree) << 32
        }));
        extend_with(words, &self.poses);
        extend_with(words, &self.bends);
        words.extend(&self.trees);
    }
}
/// Appends plain data without padding to words. O(words).
fn extend_with<T: Copy>(words: &mut Vec<u64>, data: &[T]) {
    const { assert!(size_of::<T>().is_multiple_of(8)) };
    let bytes = size_of_val(data);
    let start = words.len();
    words.resize(start + bytes / 8, 0);
    // SAFETY: both are as long, and any bits make a number.
    unsafe {
        let to = words[start..].as_mut_ptr().cast::<u8>();
        std::ptr::copy_nonoverlapping(data.as_ptr().cast::<u8>(), to, bytes);
    }
}

/// What a stored column has at a height in sectors: the words of its tree, or whether it is solid.
/// O(rows).
#[cfg(test)]
pub fn row_at(words: &[u64], y: i64) -> Result<&[u64], bool> {
    let count = words[0] as u32 as usize;
    let rows = &words[HEAD_WORDS..][..count];
    let row = (rows.iter().rev())
        .find(|row| i64::from(**row as u32 as i32) <= y)
        .expect("the first row is lower than anything");
    match (row >> 32) as u32 {
        AIR => Err(false),
        SOLID => Err(true),
        tree => Ok(&words[tree as usize..]),
    }
}
