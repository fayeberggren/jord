use crate::{
    terrain::constants::*,
    world::{TerrainGeneration, Voxel, VoxelCoordinate, World},
    world_coordinates::VOXEL_EDGE_LENGTH,
};
use std::collections::{BTreeMap, BTreeSet};

pub const RENDER_BRICK_EDGE: i64 = 16;
pub const RENDER_BRICK_CELL_COUNT: usize = 4096;
pub const MAXIMUM_LOD: u32 = 30;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PageKey {
    pub lod: u32,
    pub x: i64,
    pub y: i64,
    pub z: i64,
}
impl PageKey {
    pub fn parent(self) -> Self {
        assert!(self.lod < MAXIMUM_LOD);
        Self {
            lod: self.lod + 1,
            x: self.x.div_euclid(2),
            y: self.y.div_euclid(2),
            z: self.z.div_euclid(2),
        }
    }
    pub fn child_ordinal(self) -> usize {
        (self.x.rem_euclid(2) | (self.y.rem_euclid(2) << 1) | (self.z.rem_euclid(2) << 2)) as usize
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoxelBounds {
    pub minimum: VoxelCoordinate,
    pub maximum: VoxelCoordinate,
}
impl VoxelBounds {
    pub fn contains(self, p: VoxelCoordinate) -> bool {
        p.x >= self.minimum.x
            && p.x < self.maximum.x
            && p.y >= self.minimum.y
            && p.y < self.maximum.y
            && p.z >= self.minimum.z
            && p.z < self.maximum.z
    }
    pub fn expanded(self) -> Self {
        Self {
            minimum: VoxelCoordinate {
                x: self.minimum.x.saturating_sub(1),
                y: self.minimum.y.saturating_sub(1),
                z: self.minimum.z.saturating_sub(1),
            },
            maximum: VoxelCoordinate {
                x: self.maximum.x.saturating_add(1),
                y: self.maximum.y.saturating_add(1),
                z: self.maximum.z.saturating_add(1),
            },
        }
    }
    fn split(self) -> [Self; 8] {
        let lo = [self.minimum.x, self.minimum.y, self.minimum.z];
        let hi = [self.maximum.x, self.maximum.y, self.maximum.z];
        let mid = std::array::from_fn::<_, 3, _>(|axis| lo[axis] + (hi[axis] - lo[axis]) / 2);
        std::array::from_fn(|i| {
            let min =
                std::array::from_fn::<_, 3, _>(|a| if i & (1 << a) != 0 { mid[a] } else { lo[a] });
            let max =
                std::array::from_fn::<_, 3, _>(|a| if i & (1 << a) != 0 { hi[a] } else { mid[a] });
            Self {
                minimum: VoxelCoordinate {
                    x: min[0],
                    y: min[1],
                    z: min[2],
                },
                maximum: VoxelCoordinate {
                    x: max[0],
                    y: max[1],
                    z: max[2],
                },
            }
        })
    }
    fn shifted(self, face: VoxelFace) -> Option<Self> {
        let edge = self.maximum.x.checked_sub(self.minimum.x)?;
        let mut delta = [0; 3];
        delta[face as usize / 2] = if face as usize & 1 == 0 {
            edge.checked_neg()?
        } else {
            edge
        };
        let shift = |p: VoxelCoordinate| -> Option<VoxelCoordinate> {
            Some(VoxelCoordinate {
                x: p.x.checked_add(delta[0])?,
                y: p.y.checked_add(delta[1])?,
                z: p.z.checked_add(delta[2])?,
            })
        };
        Some(Self {
            minimum: shift(self.minimum)?,
            maximum: shift(self.maximum)?,
        })
    }
}
pub fn cell_edge_voxels(lod: u32) -> i64 {
    assert!(lod <= MAXIMUM_LOD, "LOD exceeds logical coordinate range");
    1i64 << lod
}
pub fn page_edge_voxels(lod: u32) -> i64 {
    16 * cell_edge_voxels(lod)
}
pub fn page_bounds(key: PageKey) -> VoxelBounds {
    let edge = page_edge_voxels(key.lod);
    let axis = |v: i64| v.checked_mul(edge).expect("Page coordinate overflow");
    let minimum = VoxelCoordinate {
        x: axis(key.x),
        y: axis(key.y),
        z: axis(key.z),
    };
    VoxelBounds {
        minimum,
        maximum: VoxelCoordinate {
            x: minimum.x.checked_add(edge).expect("Page bound overflow"),
            y: minimum.y.checked_add(edge).expect("Page bound overflow"),
            z: minimum.z.checked_add(edge).expect("Page bound overflow"),
        },
    }
}
pub fn child_page_keys(parent: PageKey) -> [PageKey; 8] {
    assert!(parent.lod > 0, "LOD0 has no children");
    let x = parent.x.checked_mul(2).expect("Child coordinate overflow");
    let y = parent.y.checked_mul(2).expect("Child coordinate overflow");
    let z = parent.z.checked_mul(2).expect("Child coordinate overflow");
    std::array::from_fn(|i| PageKey {
        lod: parent.lod - 1,
        x: x + (i & 1) as i64,
        y: y + ((i >> 1) & 1) as i64,
        z: z + ((i >> 2) & 1) as i64,
    })
}
pub const fn mip_dimensions() -> [u32; 5] {
    [16, 8, 4, 2, 1]
}
pub const fn mip_sample_count() -> usize {
    4096 + 512 + 64 + 8 + 1
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::large_enum_variant,
    reason = "Keep fixed octants inline without allocating for each reference traversal node"
)]
pub enum HierarchyPayload {
    Empty,
    Uniform(Voxel),
    Mixed([PageKey; 8]),
    DenseLeaf(Box<[Voxel]>),
}
#[derive(Clone, Debug)]
pub struct HierarchyNode {
    pub key: PageKey,
    pub revision: u64,
    pub payload: HierarchyPayload,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum VoxelFace {
    NegativeX,
    PositiveX,
    NegativeY,
    PositiveY,
    NegativeZ,
    PositiveZ,
}
pub const FACES: [VoxelFace; 6] = [
    VoxelFace::NegativeX,
    VoxelFace::PositiveX,
    VoxelFace::NegativeY,
    VoxelFace::PositiveY,
    VoxelFace::NegativeZ,
    VoxelFace::PositiveZ,
];
impl VoxelFace {
    fn opposite(self) -> Self {
        FACES[(self as usize) ^ 1]
    }
}
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub enum FilteredCellFlag {
    ExactEmpty = 1,
    ExactUniform = 2,
    AppearanceVariation = 4,
    HighContrast = 8,
    UnboundedVisualError = 16,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct FilteredCell {
    pub premultiplied_rgba: u32,
    pub geometric_error: f32,
    pub packed_face_coverage: u32,
    pub metadata: u32,
}
const _: () = assert!(std::mem::size_of::<FilteredCell>() == 16);
#[derive(Clone, Debug)]
pub struct FilteredPage {
    pub key: PageKey,
    pub revision: u64,
    pub child_revisions: [u64; 8],
    pub cells: Box<[FilteredCell]>,
}
pub struct EditInvalidation {
    pub world_revision: u64,
    pub pages: Vec<PageKey>,
}
pub fn cell_occupancy(c: &FilteredCell) -> u8 {
    c.metadata as u8
}
pub fn cell_emissive_importance(c: &FilteredCell) -> u8 {
    (c.metadata >> 8) as u8
}
pub fn face_coverage(c: &FilteredCell, f: VoxelFace) -> u8 {
    ((c.packed_face_coverage >> (f as u32 * 4)) & 15) as u8
}
pub fn cell_has_flag(c: &FilteredCell, f: FilteredCellFlag) -> bool {
    c.metadata & (u32::from(f as u8) << 16) != 0
}
pub fn make_exact_empty_cell() -> FilteredCell {
    FilteredCell {
        metadata: 1 << 16,
        ..Default::default()
    }
}
pub fn make_exact_uniform_cell(mask: u8) -> FilteredCell {
    let mut faces = 0;
    for f in 0..6 {
        if mask & (1 << f) != 0 {
            faces |= 15 << (f * 4);
        }
    }
    FilteredCell {
        premultiplied_rgba: if mask == 0 { 0 } else { u32::MAX },
        geometric_error: 0.0,
        packed_face_coverage: faces,
        metadata: 255 | (2 << 16),
    }
}
pub fn reduce_filtered_children(children: &[FilteredCell; 8], edge: f32) -> FilteredCell {
    let mut sum = 0u32;
    let mut min = 255u8;
    let mut max = 0u8;
    let mut emissive = 0u8;
    let mut error = 0.0f32;
    let (mut inherited_variation, mut unbounded, mut empty, mut uniform) =
        (false, false, true, true);
    let mut colours = [0u64; 4];
    let mut colour_weight = 0u64;
    for c in children {
        let occupancy = cell_occupancy(c);
        sum += occupancy as u32;
        min = min.min(occupancy);
        max = max.max(occupancy);
        emissive = emissive.max(cell_emissive_importance(c));
        error = error.max(c.geometric_error);
        inherited_variation |= cell_has_flag(c, FilteredCellFlag::AppearanceVariation);
        unbounded |= cell_has_flag(c, FilteredCellFlag::UnboundedVisualError);
        empty &= cell_has_flag(c, FilteredCellFlag::ExactEmpty);
        uniform &= cell_has_flag(c, FilteredCellFlag::ExactUniform);
        let weight: u64 = FACES.iter().map(|f| face_coverage(c, *f) as u64).sum();
        colour_weight += weight;
        for (channel, total) in colours.iter_mut().enumerate() {
            *total += ((c.premultiplied_rgba >> (channel * 8)) & 255) as u64 * weight;
        }
    }
    let mut packed = 0;
    for (face, f) in FACES.iter().enumerate() {
        let bit = 1 << (face / 2);
        let side = if face & 1 == 0 { 0 } else { bit };
        let mut total = 0u32;
        for i in 0..8 {
            if i & bit == side {
                let front = face_coverage(&children[i], *f) as u32;
                let behind = face_coverage(&children[i ^ bit], *f) as u32;
                total += front + ((15 - front) * behind + 7) / 15;
            }
        }
        packed |= ((total + 2) / 4) << (face * 4);
    }
    let mut colour = 0u32;
    for (channel, total) in colours.iter().enumerate() {
        colour |= (total.checked_div(colour_weight).unwrap_or(0) as u32) << (channel * 8);
    }
    let variation = inherited_variation || min != max;
    let mut flags = u32::from(empty) | if uniform && min == 255 { 2 } else { 0 };
    if variation {
        flags |= 4 | 8;
    }
    if unbounded || (!inherited_variation && min != max) {
        flags |= 16;
    }
    FilteredCell {
        premultiplied_rgba: colour,
        geometric_error: error
            + if variation {
                edge * (3.0f32).sqrt()
            } else {
                0.0
            },
        packed_face_coverage: packed,
        metadata: ((sum + 4) / 8) | ((emissive as u32) << 8) | (flags << 16),
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Classification {
    Empty,
    Uniform,
    Mixed,
}
pub struct WorldGenerator<'a> {
    world: &'a World,
}
pub(crate) fn horizontal_range(bounds: VoxelBounds) -> std::ops::Range<VoxelCoordinate> {
    VoxelCoordinate {
        x: bounds.minimum.x,
        y: i64::MIN,
        z: i64::MIN,
    }..VoxelCoordinate {
        x: bounds.maximum.x,
        y: i64::MIN,
        z: i64::MIN,
    }
}
impl<'a> WorldGenerator<'a> {
    pub fn new(world: &'a World) -> Self {
        Self { world }
    }
    fn classify(&self, b: VoxelBounds) -> Classification {
        if b.maximum.x - b.minimum.x == 1
            && b.maximum.y - b.minimum.y == 1
            && b.maximum.z - b.minimum.z == 1
        {
            return if self.world.voxel_at(b.minimum) == Voxel::Air {
                Classification::Empty
            } else {
                Classification::Uniform
            };
        }
        let mut result = Classification::Empty;
        if self.world.terrain_generation() == TerrainGeneration::Procedural {
            if b.maximum.y - 1 <= (MINIMUM_HEIGHT_VOXELS - 0.5).floor() as i64 {
                result = Classification::Uniform;
            } else if b.minimum.y <= (MAXIMUM_HEIGHT_VOXELS - 0.5).floor() as i64 {
                return Classification::Mixed;
            }
        }
        let expected = if result == Classification::Uniform {
            Voxel::Solid
        } else {
            Voxel::Air
        };
        if self
            .world
            .edits()
            .range(horizontal_range(b))
            .any(|(p, v)| b.contains(*p) && *v != expected)
        {
            Classification::Mixed
        } else {
            result
        }
    }
    fn has_adjacent_edit(&self, b: VoxelBounds) -> bool {
        let expanded = b.expanded();
        self.world
            .edits()
            .range(horizontal_range(expanded))
            .any(|(p, _)| expanded.contains(*p) && !b.contains(*p))
    }
    pub fn revision_for(&self, b: VoxelBounds) -> u64 {
        if self.world.change_revisions().is_empty() {
            return 1;
        }
        let b = b.expanded();
        self.world
            .change_revisions()
            .range(horizontal_range(b))
            .filter(|(p, _)| b.contains(**p))
            .map(|(_, r)| *r)
            .max()
            .unwrap_or(1)
    }
    pub fn exact_node(&self, key: PageKey) -> HierarchyNode {
        let b = page_bounds(key);
        let mut c = self.classify(b);
        if c == Classification::Uniform && self.has_adjacent_edit(b) {
            c = Classification::Mixed;
        }
        let payload = match c {
            Classification::Empty => HierarchyPayload::Empty,
            Classification::Uniform => HierarchyPayload::Uniform(Voxel::Solid),
            Classification::Mixed if key.lod > 0 => HierarchyPayload::Mixed(child_page_keys(key)),
            Classification::Mixed => HierarchyPayload::DenseLeaf(
                (0..4096)
                    .map(|i| {
                        self.world.voxel_at(VoxelCoordinate {
                            x: b.minimum.x + i % 16,
                            y: b.minimum.y + (i / 16) % 16,
                            z: b.minimum.z + i / 256,
                        })
                    })
                    .collect(),
            ),
        };
        HierarchyNode {
            key,
            revision: self.revision_for(b),
            payload,
        }
    }
    fn air_coverage_on_face(&self, b: VoxelBounds, lod: u32, face: VoxelFace) -> u8 {
        match self.classify(b) {
            Classification::Empty => return 15,
            Classification::Uniform => return 0,
            Classification::Mixed => {}
        }
        if lod == 0 {
            return 15;
        }
        let bit = 1 << (face as usize / 2);
        let side = if face as usize & 1 == 0 { 0 } else { bit };
        let sum: u32 = b
            .split()
            .iter()
            .enumerate()
            .filter(|(i, _)| i & bit == side)
            .map(|(_, c)| self.air_coverage_on_face(*c, lod - 1, face) as u32)
            .sum();
        ((sum + 2) / 4) as u8
    }
    fn filter_cell(&self, b: VoxelBounds, lod: u32) -> FilteredCell {
        match self.classify(b) {
            Classification::Empty => make_exact_empty_cell(),
            Classification::Uniform => {
                let coverages = FACES.map(|f| {
                    b.shifted(f)
                        .map_or(0, |neighbor| self.air_coverage_on_face(neighbor, lod, f.opposite()))
                });
                let mask = coverages
                    .iter()
                    .enumerate()
                    .fold(0, |m, (i, c)| m | if *c != 0 { 1 << i } else { 0 });
                let mut cell = make_exact_uniform_cell(mask);
                cell.packed_face_coverage = coverages
                    .iter()
                    .enumerate()
                    .fold(0, |m, (i, c)| m | ((*c as u32) << (i * 4)));
                cell
            }
            Classification::Mixed => {
                assert!(lod > 0);
                reduce_filtered_children(
                    &b.split().map(|c| self.filter_cell(c, lod - 1)),
                    (cell_edge_voxels(lod - 1) as f64 * VOXEL_EDGE_LENGTH) as f32,
                )
            }
        }
    }
    pub fn filtered_page(&self, key: PageKey) -> FilteredPage {
        let b = page_bounds(key);
        let edge = cell_edge_voxels(key.lod);
        let child_revisions = if key.lod > 0 {
            child_page_keys(key).map(|c| self.revision_for(page_bounds(c)))
        } else {
            [0; 8]
        };
        let cells = (0..4096)
            .map(|i| {
                let minimum = VoxelCoordinate {
                    x: b.minimum.x + (i % 16) * edge,
                    y: b.minimum.y + ((i / 16) % 16) * edge,
                    z: b.minimum.z + (i / 256) * edge,
                };
                self.filter_cell(
                    VoxelBounds {
                        minimum,
                        maximum: VoxelCoordinate {
                            x: minimum.x + edge,
                            y: minimum.y + edge,
                            z: minimum.z + edge,
                        },
                    },
                    key.lod,
                )
            })
            .collect();
        FilteredPage {
            key,
            revision: self.revision_for(b),
            child_revisions,
            cells,
        }
    }
}
pub struct LodBuilder<'a> {
    world: &'a mut World,
    cache: BTreeMap<PageKey, FilteredPage>,
}
impl<'a> LodBuilder<'a> {
    pub fn new(world: &'a mut World) -> Self {
        Self {
            world,
            cache: BTreeMap::new(),
        }
    }
    pub fn filtered_page(&mut self, key: PageKey) -> &FilteredPage {
        let generator = WorldGenerator::new(self.world);
        let revision = generator.revision_for(page_bounds(key));
        if self.cache.get(&key).is_none_or(|p| p.revision != revision) {
            self.cache.insert(key, generator.filtered_page(key));
        }
        &self.cache[&key]
    }
    pub fn edit(&mut self, p: VoxelCoordinate, v: Voxel) -> EditInvalidation {
        let mut pages = BTreeSet::new();
        if self.world.set_voxel(p, v) {
            for lod in 0..=MAXIMUM_LOD {
                let edge = page_edge_voxels(lod);
                // Match VoxelBounds::expanded() (26-neighbor 1-voxel border).
                for dx in -1..=1 {
                    let Some(x) = p.x.checked_add(dx) else {
                        continue;
                    };
                    let px = x.div_euclid(edge);
                    for dy in -1..=1 {
                        let Some(y) = p.y.checked_add(dy) else {
                            continue;
                        };
                        let py = y.div_euclid(edge);
                        for dz in -1..=1 {
                            let Some(z) = p.z.checked_add(dz) else {
                                continue;
                            };
                            pages.insert(PageKey {
                                lod,
                                x: px,
                                y: py,
                                z: z.div_euclid(edge),
                            });
                        }
                    }
                }
            }
        }
        for key in &pages {
            self.cache.remove(key);
        }
        EditInvalidation {
            world_revision: self.world.revision(),
            pages: pages.into_iter().collect(),
        }
    }
    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }
}
pub fn page_revisions_are_compatible(
    parent: &FilteredPage,
    child: &FilteredPage,
    ordinal: usize,
) -> bool {
    parent.key.lod > 0
        && ordinal < 8
        && child_page_keys(parent.key)[ordinal] == child.key
        && parent.child_revisions[ordinal] == child.revision
}
