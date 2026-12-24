//! How enclosed every place near the camera is, for the light that comes from all around.
//!
//! A pyramid of cubes around the camera, one per [`SCALES`], holds the share of space
//! that is solid, each with texels twice as large as the one before. The renderer keeps
//! them as wrapping 3D textures and fills them from the loaded voxels in blocks of
//! [`BLOCK`]^3 texels; this module decides which blocks that takes. Only solid and empty
//! space count, so caves, buildings, and edits need nothing of their own.

use crate::{
    globe::{Globe, Map},
    world::SECTOR_EDGE,
};

pub const SCALES: usize = 14;
/// Texels along each edge of a cube.
pub const CUBE_EDGE: u32 = 128;
const BLOCK: i64 = 8;
/// Blocks along each edge of a cube.
const BLOCKS: i64 = CUBE_EDGE as i64 / BLOCK;
/// Blocks filled per frame, which bounds the work.
pub const JOBS: usize = 256;
/// Blocks filled per frame that no pixel needs yet. A cube's side has 256, and filling it at
/// once would make that frame late.
const EARLY_JOBS: usize = 32;
/// Blocks the camera may drift from a cube's centre before the cube follows.
const SLACK: f64 = 1.0;
/// Texels around the camera that a complete cube always covers, less one for filtering.
const REACH: f32 = ((BLOCKS / 2 - SLACK as i64) * BLOCK - 1) as f32;
/// Voxels of a full-size level along the edge of the smallest texel.
const SMALLEST_TEXEL: i64 = 4;

/// Of a sector on the [`Map`](crate::globe::Map), in sectors of its level: x, y, z.
pub type SectorPosition = [i64; 3];
/// A box of sectors on the map that are loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelBox {
    pub minimum: SectorPosition,
    /// Sectors along each axis.
    pub size: [i64; 3],
}
/// Sectors that a cube can need on each side of the one that the camera is in.
pub const NEEDED: i64 = {
    let cells = (BLOCKS / 2 + SLACK as i64) * BLOCK * (SMALLEST_TEXEL << 2) + (SMALLEST_TEXEL << 2);
    (cells + SECTOR_EDGE as i64 - 1) / SECTOR_EDGE as i64
};

/// A block to fill: its first cell on the map or on a face of the cube, and its first texel.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FillJob {
    pub cell: [i32; 3],
    pub texel: u32,
    /// How the map lies on the face that it shows there.
    pub turn: u32,
}

/// Where a cube is, as the shaders see it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScaleUniform {
    /// The camera's position in texels of the wrapping texture.
    camera: [f32; 3],
    /// Texels in every direction from the camera that are filled.
    reach: f32,
}

/// One bit for each block of a cube, by its place in the wrapping texture.
type Mask = [u64; (BLOCKS * BLOCKS * BLOCKS) as usize / 64];

struct Scale {
    /// The level whose voxels are counted, and how many of them span a texel. Four times
    /// finer than a texel's own size where possible, which keeps their steps invisible.
    level: usize,
    cells: i64,
    /// Lowest block of the cube.
    origin: [i64; 3],
    loaded: Option<LevelBox>,
    /// Blocks that hold nothing, or the contents of another place.
    missing: Mask,
    /// Blocks whose voxels have changed.
    outdated: Mask,
}

pub struct Openness {
    scales: [Scale; SCALES],
    /// The one that says what the blocks are filled with.
    map: Option<Map>,
    /// Offsets of a cube's blocks, nearest to its centre first.
    order: Vec<[i64; 3]>,
    is_unfinished: bool,
}
impl Default for Openness {
    /// O(blocks * log blocks), where blocks are those of one cube.
    fn default() -> Self {
        let mut order: Vec<_> = offsets().collect();
        order.sort_by_key(|offset| {
            let from_centre = offset.map(|axis| 2 * axis + 1 - BLOCKS);
            from_centre.iter().map(|axis| axis * axis).sum::<i64>()
        });
        Self {
            scales: std::array::from_fn(Scale::new),
            map: None,
            order,
            is_unfinished: false,
        }
    }
}
impl Openness {
    /// Goes over to another map. Blocks where it shows something else than the one before are filled
    /// again. O(blocks of every cube) if it is another one, and otherwise O(1).
    pub fn change_map(&mut self, globe: Globe, map: Map) {
        let Some(before) = self.map.replace(map).filter(|before| *before != map) else {
            return;
        };
        for scale in &mut self.scales {
            let edge = globe.edge >> scale.level;
            for block in scale.blocks() {
                // No block lies in two squares.
                let square = [0, 2].map(|i| (block[i] * BLOCK * scale.cells).div_euclid(edge));
                if before.tile(square) != map.tile(square) {
                    set(&mut scale.outdated, block, true);
                }
            }
        }
    }

    /// Follows the camera, in full-size voxels, and returns the blocks to fill before the next
    /// frame, grouped by scale. `loaded` gives a box around the camera that is loaded of a level, and
    /// `replaced` lists the sectors that have changed.
    /// O(blocks of every cube that moves or is incomplete + blocks that take part in each
    /// replaced sector + jobs * log jobs).
    pub fn advance(
        &mut self,
        camera: [f64; 3],
        loaded: impl Fn(usize) -> Option<LevelBox>,
        replaced: &[(usize, SectorPosition)],
    ) -> Vec<(usize, FillJob)> {
        for scale in &mut self.scales {
            scale.follow(scale.in_blocks(camera), loaded(scale.level));
            for (level, sector) in replaced {
                if *level == scale.level {
                    scale.outdate(*sector);
                }
            }
        }
        // Empty blocks first: outdated ones still look nearly right.
        let mut jobs = Vec::new();
        self.is_unfinished = false;
        for is_outdated in [false, true] {
            for (index, scale) in self.scales.iter_mut().enumerate() {
                self.is_unfinished |= scale.pick(index, is_outdated, &self.order, &mut jobs);
            }
        }
        jobs.sort_by_key(|(scale, _)| *scale);
        jobs
    }

    /// Whether the last call of [`Self::advance`] left blocks for the next one.
    pub fn is_unfinished(&self) -> bool {
        self.is_unfinished
    }

    /// Describes the cubes for a camera position in full-size voxels, once the jobs are done.
    /// O(blocks of every incomplete cube).
    pub fn uniform(&self, camera: [f64; 3]) -> [ScaleUniform; SCALES] {
        std::array::from_fn(|index| {
            let scale = &self.scales[index];
            let blocks = scale.in_blocks(camera);
            let edge = f64::from(CUBE_EDGE);
            ScaleUniform {
                camera: blocks.map(|axis| (axis * BLOCK as f64).rem_euclid(edge) as f32),
                reach: scale.reach(blocks),
            }
        })
    }
}
impl Scale {
    fn new(index: usize) -> Self {
        // The three finest scales all count full-size voxels.
        let level = level(index) as usize;
        Self {
            level,
            cells: SMALLEST_TEXEL << (index - level),
            origin: [0; 3],
            loaded: None,
            missing: [!0; _],
            outdated: [0; _],
        }
    }

    /// Converts a position from full-size voxels to blocks.
    fn in_blocks(&self, position: [f64; 3]) -> [f64; 3] {
        let edge = ((self.cells * BLOCK) << self.level) as f64;
        position.map(|axis| axis / edge)
    }

    /// Whether a block lies inside the loaded box, with a texel to spare around it.
    fn can_fill(&self, block: [i64; 3]) -> bool {
        self.loaded.is_some_and(|loaded| {
            let size = loaded.size;
            (0..3).all(|i| {
                let [first, end] =
                    [0, size[i]].map(|sectors| (loaded.minimum[i] + sectors) * SECTOR_EDGE as i64);
                let start = block[i] * BLOCK * self.cells;
                start - self.cells >= first && start + (BLOCK + 1) * self.cells <= end
            })
        })
    }

    fn blocks(&self) -> impl Iterator<Item = [i64; 3]> + use<> {
        let origin = self.origin;
        offsets().map(move |offset| std::array::from_fn(|i| origin[i] + offset[i]))
    }

    /// Moves the cube to a camera position in blocks, over what is loaded now.
    /// O(1), and O(blocks) when the cube or the loaded box moves.
    fn follow(&mut self, camera: [f64; 3], loaded: Option<LevelBox>) {
        let half = BLOCKS as f64 / 2.0;
        let is_near = (0..3).all(|i| (camera[i] - self.origin[i] as f64 - half).abs() <= SLACK);
        if is_near && self.loaded == loaded {
            return;
        }
        let before = self.origin;
        if !is_near {
            self.origin = camera.map(|axis| (axis - half).round() as i64);
        }
        self.loaded = loaded;
        for block in self.blocks() {
            let was_inside = (0..3).all(|i| (0..BLOCKS).contains(&(block[i] - before[i])));
            if !was_inside || !self.can_fill(block) {
                set(&mut self.missing, block, true);
            }
        }
    }

    /// Marks the blocks that a changed sector takes part in. O(those blocks).
    fn outdate(&mut self, sector: SectorPosition) {
        let edge = SECTOR_EDGE as i64;
        let block = BLOCK * self.cells;
        let range = |i: usize| {
            let first = (sector[i] * edge - self.cells).div_euclid(block);
            let last = ((sector[i] + 1) * edge + self.cells - 1).div_euclid(block);
            first.max(self.origin[i])..=last.min(self.origin[i] + BLOCKS - 1)
        };
        for z in range(2) {
            for y in range(1) {
                for x in range(0) {
                    set(&mut self.outdated, [x, y, z], true);
                }
            }
        }
    }

    /// Adds jobs for missing or outdated blocks while there is room, and returns whether
    /// some are left. O(blocks) if any block needs a job.
    fn pick(
        &mut self,
        index: usize,
        is_outdated: bool,
        order: &[[i64; 3]],
        jobs: &mut Vec<(usize, FillJob)>,
    ) -> bool {
        // A copy, because jobs clear bits of the original. They never clear one that this
        // loop has yet to reach.
        let mask = if is_outdated {
            self.outdated
        } else {
            self.missing
        };
        if self.loaded.is_none() || mask.iter().all(|word| *word == 0) {
            return false;
        }
        let mut is_unfinished = false;
        for offset in order {
            let block: [i64; 3] = std::array::from_fn(|i| self.origin[i] + offset[i]);
            if !is_set(&mask, block) || !self.can_fill(block) {
                continue;
            }
            if jobs.len() == JOBS {
                return true;
            }
            // The outermost blocks matter only once the camera has moved a block further.
            let is_early = offset.iter().any(|axis| [0, BLOCKS - 1].contains(axis));
            if is_early && jobs.len() >= EARLY_JOBS {
                is_unfinished = true;
                continue;
            }
            let first = |i: usize| (block[i] * BLOCK * self.cells) as i32;
            let texel = block.map(|axis| (axis.rem_euclid(BLOCKS) * BLOCK) as u32);
            jobs.push((
                index,
                FillJob {
                    cell: std::array::from_fn(first),
                    texel: texel[0] | texel[1] << 8 | texel[2] << 16,
                    turn: 0,
                },
            ));
            set(&mut self.missing, block, false);
            set(&mut self.outdated, block, false);
        }
        is_unfinished
    }

    /// Texels in every direction from a camera position, in blocks, without a gap.
    /// O(blocks) while some are missing.
    fn reach(&self, camera: [f64; 3]) -> f32 {
        if self.missing.iter().all(|word| *word == 0) {
            return REACH;
        }
        self.blocks()
            .filter(|block| is_set(&self.missing, *block))
            .map(|block| {
                let gap = |i: usize| {
                    let start = block[i] as f64 - camera[i];
                    start.max(-1.0 - start).max(0.0)
                };
                (gap(0).max(gap(1)).max(gap(2)) * BLOCK as f64) as f32 - 1.0
            })
            .fold(REACH, f32::min)
            .max(0.0)
    }
}

/// The level whose voxels a scale counts.
pub fn level(scale: usize) -> u32 {
    scale.saturating_sub(2) as u32
}

/// A cube's blocks, counted from its lowest one: x fastest, then y.
fn offsets() -> impl Iterator<Item = [i64; 3]> {
    (0..BLOCKS * BLOCKS * BLOCKS).map(|i| [i % BLOCKS, i / BLOCKS % BLOCKS, i / BLOCKS / BLOCKS])
}

/// The word and bit of a block.
fn place(block: [i64; 3]) -> (usize, u32) {
    let [x, y, z] = block.map(|axis| axis.rem_euclid(BLOCKS) as usize);
    let index = (z * BLOCKS as usize + y) * BLOCKS as usize + x;
    (index / 64, index as u32 % 64)
}
fn is_set(mask: &Mask, block: [i64; 3]) -> bool {
    let (word, bit) = place(block);
    mask[word] >> bit & 1 == 1
}
fn set(mask: &mut Mask, block: [i64; 3], value: bool) {
    let (word, bit) = place(block);
    mask[word] = mask[word] & !(1 << bit) | u64::from(value) << bit;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::{self, fields};
    use std::collections::HashMap;

    #[test]
    fn cubes_and_jobs_match_the_shaders() {
        glsl::assert_constants(&[
            ("scale_count", SCALES as f64),
            ("cube_edge", CUBE_EDGE.into()),
            ("smallest_texel", SMALLEST_TEXEL as f64),
        ]);
        let scale = fields!(ScaleUniform: camera, reach);
        assert_eq!(glsl::layout("Scale"), (scale, size_of::<ScaleUniform>()));
        let job = fields!(FillJob: cell, texel, turn);
        assert_eq!(glsl::layout("OpennessJob"), (job, size_of::<FillJob>()));
    }

    /// A loaded box of 20 sectors around a position in full-size voxels.
    fn around(camera: [f64; 3], level: usize) -> LevelBox {
        let sector = ((SECTOR_EDGE as i64) << level) as f64;
        LevelBox {
            minimum: camera.map(|axis| (axis / sector).round() as i64 - 10),
            size: [20, 52, 20],
        }
    }

    /// Carries out jobs: remembers which cells of the world every block holds.
    #[derive(Default)]
    struct Texture(HashMap<(usize, u32), [i64; 3]>);
    impl Texture {
        fn fill(&mut self, jobs: &[(usize, FillJob)]) {
            assert!(jobs.len() <= JOBS);
            for (index, job) in jobs {
                self.0.insert((*index, job.texel), job.cell.map(i64::from));
            }
        }

        /// Checks every block that the reach claims to be filled.
        fn assert_covers(&self, openness: &Openness, camera: [f64; 3]) {
            for (index, scale) in openness.scales.iter().enumerate() {
                let camera = scale.in_blocks(camera);
                let reach = f64::from(scale.reach(camera)) / BLOCK as f64;
                for block in scale.blocks() {
                    let is_needed = (0..3).all(|i| {
                        let start = block[i] as f64 - camera[i];
                        start < reach && start + 1.0 > -reach
                    });
                    if !is_needed || reach == 0.0 {
                        continue;
                    }
                    let texel = block.map(|axis| (axis.rem_euclid(BLOCKS) * BLOCK) as u32);
                    let texel = texel[0] | texel[1] << 8 | texel[2] << 16;
                    let cell = block.map(|axis| axis * BLOCK * scale.cells);
                    assert_eq!(
                        self.0.get(&(index, texel)),
                        Some(&cell),
                        "{index} {block:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn cubes_fill_up_and_follow_the_camera() {
        let mut openness = Openness::default();
        let mut texture = Texture::default();
        let mut camera = [-19752.5, 1232.0, 1580246.4];
        let advance = |openness: &mut Openness, texture: &mut Texture, camera| {
            let jobs = openness.advance(camera, |level| Some(around(camera, level)), &[]);
            texture.fill(&jobs);
            jobs.len()
        };
        let nearly_complete = |scale: &ScaleUniform| scale.reach > REACH - 9.0;
        for _ in 0..200 {
            advance(&mut openness, &mut texture, camera);
            texture.assert_covers(&openness, camera);
        }
        // What is left lies on the outside, which takes its time.
        assert!(openness.uniform(camera).iter().all(nearly_complete));
        assert!(openness.is_unfinished());
        while openness.is_unfinished() {
            assert!(advance(&mut openness, &mut texture, camera) <= EARLY_JOBS);
        }
        for _ in 0..150 {
            // Three times sprinting speed at 60 frames per second.
            camera = [camera[0] + 3.2, camera[1] - 0.8, camera[2] - 4.0];
            advance(&mut openness, &mut texture, camera);
            texture.assert_covers(&openness, camera);
            assert!(openness.uniform(camera).iter().all(nearly_complete));
        }
    }

    #[test]
    fn hidden_levels_and_changed_sectors_are_filled_again() {
        let camera = [80.0, 96.0, 112.0];
        let mut openness = Openness::default();
        let settle = |openness: &mut Openness, replaced: &[(usize, SectorPosition)], hidden| {
            let loaded = |level| (Some(level) != hidden).then(|| around(camera, level));
            let mut count = openness.advance(camera, loaded, replaced).len();
            while openness.is_unfinished() {
                count += openness.advance(camera, loaded, &[]).len();
            }
            count
        };
        let blocks = (BLOCKS * BLOCKS * BLOCKS) as usize;
        assert_eq!(settle(&mut openness, &[], Some(4)), (SCALES - 1) * blocks);
        assert_eq!(openness.uniform(camera)[6].reach, 0.0);
        assert_eq!(settle(&mut openness, &[], None), blocks);
        assert_eq!(openness.uniform(camera)[6].reach, REACH);
        assert_eq!(settle(&mut openness, &[], None), 0);

        // A sector spans two blocks of level 3's scale, and touches one on either side.
        assert_eq!(settle(&mut openness, &[(3, [0, 0, 0])], None), 64);
        assert_eq!(openness.uniform(camera)[5].reach, REACH);
        assert_eq!(settle(&mut openness, &[(3, [900, 0, 0])], None), 0);
    }

    #[test]
    fn what_the_map_lays_elsewhere_is_filled_again() {
        let globe = Globe::new(1_000_000.0, 11);
        // On either side of the line from the middle of a face to one of its corners.
        let mut map = Map::new(globe, [0.7, 1.0, 0.69]);
        let camera = |map: &mut Map, direction| {
            let [x, z] = map.follow(globe, direction);
            [x, 0.0, z]
        };
        let start = camera(&mut map, [0.99, 1.0, 0.98]);
        let mut openness = Openness::default();
        openness.change_map(globe, map);
        let settle = |openness: &mut Openness, camera| {
            let mut jobs = Vec::new();
            loop {
                jobs.extend(openness.advance(camera, |level| Some(around(camera, level)), &[]));
                if !openness.is_unfinished() {
                    return jobs;
                }
            }
        };
        assert!(!settle(&mut openness, start).is_empty());
        let before = map;
        camera(&mut map, [0.98, 1.0, 0.99]);
        assert_eq!(before.square, map.square);
        openness.change_map(globe, map);
        let jobs = settle(&mut openness, start);
        assert!(!jobs.is_empty());
        for (scale, job) in jobs {
            let edge = globe.edge >> level(scale);
            let square = [0, 2].map(|i| i64::from(job.cell[i]).div_euclid(edge));
            assert_ne!(before.tile(square), map.tile(square));
            // It touches the one that the camera is in only at a corner.
            assert_eq!(square, map.square.map(|axis| axis + 1));
        }
        openness.change_map(globe, map);
        assert!(settle(&mut openness, start).is_empty());
    }
}
