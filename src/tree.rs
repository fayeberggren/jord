//! The form in which sectors are stored.
//!
//! A sector is a sparse tree with 4x4x4 children per node, stored as `u64`
//! words that hold no absolute addresses, so the words can live anywhere.
//!
//! ```text
//! node  = [occupied, mixed, children and cone, planes]   children of 64, 16, 4 voxels
//! leaf  = occupancy of 4x4x4 voxels                      children of the 4-voxel nodes
//! child = y + 4x + 16z                                   bit index in every mask
//! ```
//!
//! `children` is the word offset of the first mixed child, in the lower half of its word.
//! The cone, a direction with a spread, and the two planes at right angles to it are the
//! node's [`Slab`]: on one side of it the node is solid, on the other side air, so rays
//! only have to look inside it.
//!
//! An occupied child that is not mixed is solid throughout and stores nothing.
//! Mixed children are contiguous, in bit order. A node's leaves are followed by one
//! [`Plane`] each: the flat surface whose voxels the leaf holds, from which voxels
//! smaller than a pixel are shaded. Leaves on a generated surface are stored even
//! when they are solid throughout, so that every visible one has its plane.

use crate::{
    bits::{low_bits, set_bits},
    surface::{LEAF_EDGE, Plane, SECTOR_LEAVES, SLAB_EDGES, Slab, Tile},
    vectorised::vectorised,
    world::{CHUNK_EDGE, DenseChunk, SECTOR_EDGE},
};

pub const NODE_WORDS: usize = 4;
/// Leaves along the edge of a chunk.
const LEAVES: usize = CHUNK_EDGE / LEAF_EDGE;
/// Bricks along the edge of a chunk and of a sector.
const BRICKS: usize = 4;
const SECTOR_BRICKS: usize = SECTOR_EDGE / CHUNK_EDGE * BRICKS;

/// Where a child lies in its node, counted in children along x, y, and z.
pub fn child_position(child: usize) -> [usize; 3] {
    [child >> 2 & 3, child & 3, child >> 4]
}

/// The words of a node whose middle is at the lower border of row `centre`.
#[inline(always)]
pub fn node_words(masks: [u64; 2], children: usize, slab: &Slab, centre: i32) -> [u64; NODE_WORDS] {
    let shift = (slab.row - centre) as f32 * Slab::stored_normal(slab.normal)[1];
    let [air, solid] = [slab.lowest_air + shift, slab.highest_solid + shift].map(f32::to_bits);
    let [x, z] = slab.normal.map(|axis| axis as u32 & 0xfff);
    let cone = x | z << 12 | u32::from(slab.spread) << 24;
    [
        masks[0],
        masks[1],
        children as u64 | u64::from(cone) << 32,
        u64::from(air) | u64::from(solid) << 32,
    ]
}

/// Steps in which the table holds the slabs of roots, for each voxel.
pub const TABLE_SLAB_SCALE: f32 = 128.0;

/// The slab of a tree's root in one word: the cone, then both planes rounded outwards.
/// O(1).
///
/// The planes lose nothing by staying within 256 voxels: as the normal's components add
/// up to one, no point of a sector is further than 128 from its middle along it.
pub fn root_slab(words: &[u64]) -> u64 {
    let bound = |shift: u32| f32::from_bits((words[3] >> shift) as u32) * TABLE_SLAB_SCALE;
    let [air, solid] = [bound(0).floor(), bound(32).ceil()].map(|bound| bound as i16 as u16);
    words[2] >> 32 | u64::from(air) << 32 | u64::from(solid) << 48
}

/// The generated surface as one chunk sees it.
pub struct Surface<'a> {
    /// Starts at the chunk's first tile inside a sector-wide grid.
    tiles: &'a [Tile],
    /// The same for the slabs of brick-sized tiles.
    bricks: &'a [Slab],
    chunk: &'a Slab,
    /// Row of the chunk's lowest voxel.
    bottom: i32,
    /// The chunk's voxels before edits, if it has any.
    before_edits: Option<&'a DenseChunk>,
}
impl<'a> Surface<'a> {
    /// Takes the part for the chunks at an x and z out of a sector's tiles and slabs. `bottom`
    /// is the chunk's lowest row. O(1).
    pub fn new(
        tiles: &'a [Tile],
        [bricks, chunks, _]: &'a [Vec<Slab>; SLAB_EDGES.len()],
        [x, z]: [usize; 2],
        bottom: i32,
        before_edits: Option<&'a DenseChunk>,
    ) -> Self {
        Self {
            tiles: &tiles[(z * SECTOR_LEAVES + x) * LEAVES..],
            bricks: &bricks[(z * SECTOR_BRICKS + x) * BRICKS..],
            chunk: &chunks[z * (SECTOR_BRICKS / BRICKS) + x],
            bottom,
            before_edits,
        }
    }
}

/// What a chunk's voxels come to. The words of a node belong to the tree of its sector.
pub enum Compressed {
    Air,
    Solid,
    Node([u64; NODE_WORDS]),
}

/// The lowest bit of each group of four.
const NIBBLES: u64 = 0x1111_1111_1111_1111;

vectorised! {
/// Appends the bricks and leaves of a dense chunk to `words` and returns the
/// node describing them. O(CHUNK_EDGE^2 + stored leaves).
pub fn compress(dense: &DenseChunk, surface: &Surface, words: &mut Vec<u64>) -> Compressed {
    // For each 4x4 group of columns, one flag per leaf: any voxel, all voxels.
    let mut any = [0u64; LEAVES * LEAVES];
    let mut all = [!0u64; LEAVES * LEAVES];
    for (row, columns) in dense.as_chunks::<CHUNK_EDGE>().0.iter().enumerate() {
        let first = row / LEAF_EDGE * LEAVES;
        for (group, columns) in columns.as_chunks::<LEAF_EDGE>().0.iter().enumerate() {
            any[first + group] |= columns[0] | columns[1] | columns[2] | columns[3];
            all[first + group] &= columns[0] & columns[1] & columns[2] & columns[3];
        }
    }
    for (any, all) in any.iter_mut().zip(&mut all) {
        *any |= *any >> 2;
        *any = (*any | *any >> 1) & NIBBLES;
        *all &= *all >> 2;
        *all = (*all & *all >> 1) & NIBBLES;
    }
    // Solid leaves on the surface count as mixed, which stores them.
    for (index, all) in all.iter_mut().enumerate() {
        let [low, high] = surface.tiles[index / LEAVES * SECTOR_LEAVES + index % LEAVES].rows;
        let row = |row: i32| (row - surface.bottom).clamp(0, CHUNK_EDGE as i32) as u32;
        let first = row(low) & !(LEAF_EDGE as u32 - 1);
        *all &= !(low_bits(row(high)) & !low_bits(first));
    }

    let mut occupied_bricks = 0u64;
    let mut mixed_bricks = 0u64;
    let mut bricks = [[0u64; 2]; 64];
    for (index, brick) in bricks.iter_mut().enumerate() {
        let [bx, by, bz] = child_position(index);
        let (mut occupied, mut full) = (0u64, 0u64);
        for group in 0..16 {
            let column = (bz * 4 + group / 4) * LEAVES + bx * 4 + group % 4;
            occupied |= gather(any[column] >> (16 * by)) << (4 * group);
            full |= gather(all[column] >> (16 * by)) << (4 * group);
        }
        *brick = [occupied, occupied & !full];
        occupied_bricks |= u64::from(occupied != 0) << index;
        mixed_bricks |= u64::from(occupied != 0 && full != !0) << index;
    }
    if occupied_bricks == 0 {
        return Compressed::Air;
    }
    if occupied_bricks == !0 && mixed_bricks == 0 {
        return Compressed::Solid;
    }

    // Slabs only describe the generated surface.
    let enclosed = surface.before_edits.is_none().then_some(surface);
    let nodes = words.len();
    words.resize(nodes + mixed_bricks.count_ones() as usize * NODE_WORDS, 0);
    let mut node = nodes;
    for index in set_bits(mixed_bricks) {
        let index = index as usize;
        let [bx, by, bz] = child_position(index);
        let [occupied, mixed] = bricks[index];
        let leaves = words.len();
        let slab = enclosed.map_or(&Slab::NONE, |surface| &surface.bricks[bz * SECTOR_BRICKS + bx]);
        let centre = surface.bottom + (by * 16 + 8) as i32;
        words[node..node + NODE_WORDS]
            .copy_from_slice(&node_words([occupied, mixed], leaves, slab, centre));
        node += NODE_WORDS;
        let count = mixed.count_ones() as usize;
        words.resize(leaves + 2 * count, 0);
        let place = |leaf: u32| {
            let [lx, ly, lz] = child_position(leaf as usize);
            [bx * 4 + lx, by * 4 + ly, bz * 4 + lz]
        };
        for (rank, leaf) in set_bits(mixed).enumerate() {
            let [lx, ly, lz] = place(leaf);
            words[leaves + rank] = leaf_mask(dense, [lx, ly, lz]);
            let tile = &surface.tiles[lz * SECTOR_LEAVES + lx];
            let centre = surface.bottom + (ly * LEAF_EDGE + LEAF_EDGE / 2) as i32;
            let distance = (tile.height - centre as f32) * tile.normal[1];
            words[leaves + count + rank] = Plane {
                normal: tile.normal,
                distance,
                roughness: tile.roughness,
            }
            .packed();
        }
        if let Some(before) = surface.before_edits {
            // Changed leaves no longer approximate the surface.
            for (rank, leaf) in set_bits(mixed).enumerate() {
                if words[leaves + rank] != leaf_mask(before, place(leaf)) {
                    words[leaves + count + rank] = Plane::NONE;
                }
            }
        }
    }
    let slab = enclosed.map_or(&Slab::NONE, |surface| surface.chunk);
    let centre = surface.bottom + CHUNK_EDGE as i32 / 2;
    Compressed::Node(node_words([occupied_bricks, mixed_bricks], nodes, slab, centre))
}
}

/// Occupancy of the 4x4x4 voxels at a leaf position inside a chunk.
#[inline(always)]
fn leaf_mask(dense: &DenseChunk, [x, y, z]: [usize; 3]) -> u64 {
    let mut mask = 0;
    for row in 0..LEAF_EDGE {
        for column in 0..LEAF_EDGE {
            let bits = dense[(z * LEAF_EDGE + row) * CHUNK_EDGE + x * LEAF_EDGE + column];
            mask |= (bits >> (y * LEAF_EDGE) & 0xf) << (4 * (column + 4 * row));
        }
    }
    mask
}

/// Packs bits 0, 4, 8, and 12 into the lowest four bits.
#[inline(always)]
fn gather(flags: u64) -> u64 {
    ((flags & 0x1111) * 0x1248) >> 12 & 0xf
}

/// Word offset of a mixed child of a node, whose own children are 2^`shift` voxels wide.
pub fn child_offset(node: &[u64], child: u32, shift: u32) -> usize {
    let rank = (node[1] & low_bits(child)).count_ones() as usize;
    let size = if shift == 0 { 1 } else { NODE_WORDS };
    (node[2] & 0xffff_ffff) as usize + rank * size
}

/// Lowest solid voxel and the end of the highest one in a stored sector.
/// O(nodes along its lowest and highest rows).
pub fn vertical_extent(words: &[u64]) -> [u32; 2] {
    /// Children whose y equals the lowest or highest occupied one, and that y.
    fn outermost(occupied: u64, highest: bool) -> (u64, u32) {
        let mut rows = (0..4).filter(|y| occupied & (NIBBLES << y) != 0);
        let y = if highest {
            rows.next_back()
        } else {
            rows.next()
        }
        .unwrap_or(0);
        (occupied & (NIBBLES << y), y)
    }
    fn descend(words: &[u64], node: usize, scale: u32, highest: bool) -> u32 {
        if scale == 0 {
            return outermost(words[node], highest).1 + u32::from(highest);
        }
        let [occupied, mixed] = [words[node], words[node + 1]];
        let (candidates, y) = outermost(occupied, highest);
        let inside = if candidates & !mixed != 0 {
            // A solid child reaches its own border.
            if highest { 1 << scale } else { 0 }
        } else {
            let extents = set_bits(candidates).map(|child| {
                let inner = child_offset(&words[node..], child, scale - 2);
                descend(words, inner, scale - 2, highest)
            });
            if highest {
                extents.max()
            } else {
                extents.min()
            }
            .unwrap_or(0)
        };
        (y << scale) + inside
    }
    [descend(words, 0, 6, false), descend(words, 0, 6, true)]
}

/// Reads one voxel of a stored sector: the CPU counterpart of the shader's
/// tree walk. O(tree depth).
#[cfg(test)]
pub fn tree_voxel(words: &[u64], voxel: [usize; 3]) -> bool {
    let mut node = 0;
    for scale in [6, 4, 2] {
        let child = child_index(voxel, scale);
        let [occupied, mixed] = [words[node], words[node + 1]];
        if mixed >> child & 1 == 0 {
            return occupied >> child & 1 == 1;
        }
        node = child_offset(&words[node..], child, scale - 2);
    }
    words[node] >> child_index(voxel, 0) & 1 == 1
}
#[cfg(test)]
pub fn child_index([x, y, z]: [usize; 3], scale: u32) -> u32 {
    ((y >> scale & 3) | (x >> scale & 3) << 2 | (z >> scale & 3) << 4) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl;

    #[test]
    fn the_steps_of_slabs_match_the_shaders() {
        glsl::assert_constants(&[("table_slab_scale", TABLE_SLAB_SCALE.into())]);
    }
}
