use crate::{
    camera::Camera,
    gpu::Result,
    gpu_data::*,
    residency::*,
    terrain::{self, constants::*},
    voxel_hierarchy::*,
    voxel_traversal::logical_bounds_in_metres,
    world::*,
    world_coordinates::*,
};
use std::{collections::BTreeSet, sync::Arc};
mod budget;
mod worker;
pub(crate) use budget::{FrameCost, GenerationBudget, PayloadWork};
pub(crate) use worker::{PreparedScene, StreamingView, StreamingWorker};
struct CachedGeometry {
    key: PageKey,
    revision: u64,
    entry: GpuPageEntry,
}
pub struct PageStreamer {
    pub world: Arc<World>,
    pub coordinates: WorldCoordinateSystem,
    pub residency: ResidencyCache,
    pub roots: Vec<PageKey>,
    pub gpu_keys: Vec<PageKey>,
    pub frame: u64,
    pub audited_page: Option<PageKey>,
    resident_root_count: usize,
    job_budget: usize,
    geometry: Vec<Option<CachedGeometry>>,
    geometry_context: Option<(HorizontalAnchor, f64)>,
}
pub struct PageBuilds {
    pub jobs: Vec<GpuGenerationJob>,
    pub edits: Vec<GpuSparseEdit>,
    pub payload_moves: Vec<Vec<PayloadMove>>,
    pub table_changed: bool,
}
fn split(value: i64) -> [u32; 2] {
    [value as u32, ((value as u64) >> 32) as u32]
}
fn affects(p: VoxelCoordinate, b: VoxelBounds) -> bool {
    b.expanded().contains(p)
}
impl PageStreamer {
    pub fn new(world: World, config: ResidencyConfig, job_budget: usize) -> Self {
        Self {
            world: Arc::new(world),
            coordinates: WorldCoordinateSystem::default(),
            residency: ResidencyCache::new(config),
            roots: Vec::new(),
            gpu_keys: Vec::new(),
            frame: 0,
            audited_page: None,
            resident_root_count: 0,
            job_budget,
            geometry: Vec::new(),
            geometry_context: None,
        }
    }
    fn generated_height_range(&self) -> [f64; 2] {
        if self.world.terrain_generation() == TerrainGeneration::Procedural {
            [
                MINIMUM_HEIGHT_VOXELS as f64 * VOXEL_EDGE_LENGTH,
                MAXIMUM_HEIGHT_VOXELS as f64 * VOXEL_EDGE_LENGTH,
            ]
        } else {
            [0.0, 0.0]
        }
    }
    pub fn resident_root_count(&self) -> usize {
        self.resident_root_count
    }
    fn surface_elevation_range_f64(&self) -> [f64; 2] {
        let [mut min, mut max] = self.generated_height_range();
        for p in self.world.edits().keys() {
            min = min.min((p.y as f64 - 1.0) * VOXEL_EDGE_LENGTH);
            max = max.max((p.y as f64 + 2.0) * VOXEL_EDGE_LENGTH);
        }
        if self.world.terrain_generation() != TerrainGeneration::Procedural {
            min = -self.coordinates.planet_radius();
        }
        [min - VOXEL_EDGE_LENGTH, max + VOXEL_EDGE_LENGTH]
    }
    pub fn surface_elevation_range(&self) -> [f32; 2] {
        let [min, max] = self.surface_elevation_range_f64();
        let mut lo = min as f32;
        if f64::from(lo) > min {
            lo = lo.next_down();
        }
        let mut hi = max as f32;
        if f64::from(hi) < max {
            hi = hi.next_up();
        }
        [lo, hi]
    }
    fn select_roots(&self, camera: &Camera) -> Vec<PageKey> {
        let a = HorizontalAnchor {
            x: camera.position[0],
            z: camera.position[2],
        };
        let h = camera.position[1];
        let [min, max] = self.generated_height_range();
        let elevations = self.surface_elevation_range_f64();
        let visible = self
            .coordinates
            .visible_surface_radius(h, elevations[1], elevations[0]);
        let budget = 64
            .min(self.residency.capacity() / 4)
            .min(self.job_budget)
            .max(1);
        let mut lod = 0;
        while lod < MAXIMUM_LOD {
            let width = 2.0f64.powi(lod as i32);
            let across = (2.0 * visible / width).ceil() + 3.0;
            let vertical = ((max - min) / width).ceil() + 2.0;
            if across * across * vertical <= budget as f64 {
                break;
            }
            lod += 1;
        }
        let width = 2.0f64.powi(lod as i32);
        let rounding = 8.0 * f64::EPSILON * a.x.abs().max(a.z.abs()).max(visible);
        let radius = visible + VOXEL_EDGE_LENGTH + rounding;
        let axis = |p: f64| (p / width).floor() as i64;
        let mut roots = BTreeSet::new();
        for z in axis(a.z - radius)..=axis(a.z + radius) {
            for x in axis(a.x - radius)..=axis(a.x + radius) {
                for y in axis(min)..=axis(max) {
                    let key = PageKey { lod, x, y, z };
                    if self.coordinates.might_be_visible(
                        a,
                        h,
                        logical_bounds_in_metres(key),
                        elevations,
                    ) {
                        roots.insert(key);
                    }
                }
            }
        }
        let page_voxels = page_edge_voxels(lod);
        for p in self.world.edits().keys() {
            let key = PageKey {
                lod,
                x: p.x.div_euclid(page_voxels),
                y: p.y.div_euclid(page_voxels),
                z: p.z.div_euclid(page_voxels),
            };
            if self
                .coordinates
                .might_be_visible(a, h, logical_bounds_in_metres(key), elevations)
            {
                roots.insert(key);
            }
        }
        if roots.is_empty() {
            roots.insert(PageKey {
                lod,
                x: axis(a.x),
                y: axis((min + max) * 0.5),
                z: axis(a.z),
            });
        }
        roots.into_iter().collect()
    }
    fn description(&self, key: PageKey, parent: ParentLink) -> ResidentPageDescription {
        let generator = WorldGenerator::new(&self.world);
        let flags = self.page_flags(
            key,
            self.world
                .edits()
                .keys()
                .any(|p| affects(*p, page_bounds(key))),
        );
        ResidentPageDescription {
            key,
            payload: if flags & layout::PAGE_FLAG_HEIGHT_SAMPLES as u32 != 0 {
                PagePayload::ProceduralHeights {
                    seed: self.world.world_seed(),
                }
            } else if flags & layout::PAGE_FLAG_PACKED_COLUMNS as u32 != 0 {
                PagePayload::PackedColumns
            } else {
                PagePayload::ColumnMasks
            },
            revision: generator.revision_for(page_bounds(key)),
            child_revisions: if key.lod > 0 {
                child_page_keys(key).map(|c| generator.revision_for(page_bounds(c)))
            } else {
                [0; 8]
            },
            parent,
        }
    }
    pub fn prepare(
        &mut self,
        camera: &Camera,
        feedback: &[u32],
        diagnostics: bool,
        maximum_jobs: usize,
    ) -> Result<PageBuilds> {
        let previous_table_revision = self.residency.table_revision();
        self.frame += 1;
        self.residency.begin_frame(ResidencyFocus {
            voxel_x: camera.position[0] / VOXEL_EDGE_LENGTH,
            voxel_z: camera.position[2] / VOXEL_EDGE_LENGTH,
        });
        assert_eq!(feedback.len(), self.gpu_keys.len());
        for (parent, mask) in self.gpu_keys.iter().copied().zip(feedback.iter().copied()) {
            if mask & (1 << 31) != 0 {
                self.residency.touch(parent);
            }
            if parent.lod == 0 || mask & 255 == 0 {
                continue;
            }
            for (i, child) in child_page_keys(parent).into_iter().enumerate() {
                if mask & (1 << i) != 0 {
                    self.residency.touch(child);
                    self.residency.submit_request(child);
                }
            }
        }
        let roots = self.select_roots(camera);
        let mut descriptions = Vec::with_capacity(roots.len());
        for key in &roots {
            self.residency.touch(*key);
            descriptions.push(self.description(*key, ParentLink::default()));
        }
        if !self.residency.publish(&descriptions) {
            return Err("Page pool cannot retain visible roots".into());
        }
        let roots_changed = self.roots != roots;
        self.roots = roots;
        let maximum_jobs = maximum_jobs.min(self.job_budget);
        // Each batch consumes queued requests once, including aliases and
        // rejected pages. Shared payloads leave generation allowance for later batches.
        while self.residency.request_count() > 0 {
            let budget = maximum_jobs.saturating_sub(self.residency.pending_payload_build_count());
            if budget == 0 {
                break;
            }
            let requests = self.residency.take_generation_jobs(budget);
            let descriptions: Vec<_> = requests
                .into_iter()
                .filter(|k| !self.residency.contains(*k) && self.residency.contains(k.parent()))
                .map(|k| {
                    self.description(
                        k,
                        ParentLink {
                            parent: Some(k.parent()),
                            child_ordinal: k.child_ordinal() as u8,
                        },
                    )
                })
                .collect();
            self.residency.admit(&descriptions);
        }
        self.audited_page = None;
        let payload_builds = self.residency.take_payload_builds();
        let mut jobs = Vec::with_capacity(payload_builds.len());
        let mut edits = Vec::new();
        for build in payload_builds {
            let key = build.key;
            let bounds = page_bounds(key);
            let x = split(bounds.minimum.x);
            let y = split(bounds.minimum.y);
            let z = split(bounds.minimum.z);
            let revision = build.revision;
            let first = edits.len();
            let (flags, procedural, seed) = match build.payload {
                PagePayload::ProceduralHeights { seed } => (
                    (1 << 5) | layout::PAGE_FLAG_HEIGHT_SAMPLES as u32,
                    true,
                    seed,
                ),
                PagePayload::PackedColumns | PagePayload::ColumnMasks => {
                    for (p, v) in self
                        .world
                        .edits()
                        .iter()
                        .filter(|(p, _)| affects(**p, bounds))
                    {
                        if edits.len() >= EDIT_CAPACITY {
                            return Err("Sparse edit queue is full".into());
                        }
                        let x = split(p.x);
                        let y = split(p.y);
                        let z = split(p.z);
                        edits.push(GpuSparseEdit {
                            x_y: [x[0], x[1], y[0], y[1]],
                            z_value: [z[0], z[1], *v as u32, 0],
                        });
                    }
                    let mut flags = self.page_flags(key, edits.len() != first)
                        & !(layout::PAGE_FLAG_HEIGHT_SAMPLES | layout::PAGE_FLAG_PACKED_COLUMNS)
                            as u32;
                    if build.payload == PagePayload::PackedColumns {
                        flags |= layout::PAGE_FLAG_PACKED_COLUMNS as u32;
                    }
                    (
                        flags,
                        self.world.terrain_generation() == TerrainGeneration::Procedural,
                        self.world.world_seed(),
                    )
                }
            };
            let audit = diagnostics
                && self.frame.is_multiple_of(60)
                && key.lod == 0
                && !matches!(build.payload, PagePayload::ProceduralHeights { .. })
                && self.audited_page.is_none();
            if audit {
                self.audited_page = Some(key);
            }
            jobs.push(GpuGenerationJob {
                page: [
                    flags,
                    build.payload_word_offset.word(),
                    key.lod,
                    u32::from(procedural),
                ],
                origin_xz: [x[0], x[1], z[0], z[1]],
                origin_y_revision: [y[0], y[1], revision as u32, (revision >> 32) as u32],
                edits: [
                    first as u32,
                    (edits.len() - first) as u32,
                    seed,
                    u32::from(audit),
                ],
            });
        }
        Ok(PageBuilds {
            jobs,
            edits,
            payload_moves: self.residency.take_payload_moves(),
            table_changed: roots_changed
                || self.residency.table_revision() != previous_table_revision,
        })
    }
    fn geometry(&self, source: &PageTableEntry, anchor: HorizontalAnchor) -> GpuPageEntry {
        let bounds = page_bounds(source.key);
        let edited = self.world.edits().keys().any(|p| affects(*p, bounds));
        let flags = self.page_flags(source.key, edited);
        let edge = (cell_edge_voxels(source.key.lod) as f64 * VOXEL_EDGE_LENGTH) as f32;
        let omitted = terrain::terrain_lod_omitted_error_metres(source.key.lod);
        let error = if source.key.lod == 0 || flags & ((1 << 1) | (1 << 2)) != 0 {
            0.0
        } else {
            omitted + edge * (3.0f32).sqrt()
        };
        let logical = logical_bounds_in_metres(source.key);
        let b = self.coordinates.orient_brick(anchor, logical);
        let vec4 = |v: Vec3d, w: f64| [v.x as f32, v.y as f32, v.z as f32, w as f32];
        GpuPageEntry {
            centre_and_curvature_error: vec4(b.frame.centre, b.curvature_error),
            x_axis_and_half_extent: vec4(b.frame.x_axis, b.half_extent.x),
            y_axis_and_half_extent: vec4(b.frame.y_axis, b.half_extent.y),
            z_axis_and_half_extent: vec4(b.frame.z_axis, b.half_extent.z),
            metrics: [
                error,
                omitted,
                terrain::terrain_lod_surface_uncertainty_metres(source.key.lod),
                f32::from_bits(source.key.child_ordinal() as u32),
            ],
            logical_bounds: [
                (logical.minimum.x - anchor.x) as f32,
                (logical.minimum.z - anchor.z) as f32,
                (logical.maximum.x - logical.minimum.x) as f32,
                logical.maximum.y as f32,
            ],
            data: [
                source.payload_word_offset.word(),
                source.key.lod,
                flags,
                INVALID_PAGE,
            ],
            child_indices_0_to_3: [INVALID_PAGE; 4],
            child_indices_4_to_7: [INVALID_PAGE; 4],
        }
    }
    fn page_flags(&self, key: PageKey, edited: bool) -> u32 {
        let bounds = page_bounds(key);
        let procedural = self.world.terrain_generation() == TerrainGeneration::Procedural;
        let uniform = procedural
            && bounds.maximum.y - 1 <= (MINIMUM_HEIGHT_VOXELS - 0.5).floor() as i64
            && !edited;
        let empty = (!procedural
            || bounds.minimum.y > (MAXIMUM_HEIGHT_VOXELS - 0.5).floor() as i64)
            && !edited;
        let heights = key.lod > 0 && procedural && !uniform && !empty && !edited;
        let packed = !edited
            && !heights
            && bounds
                .minimum
                .y
                .checked_sub(cell_edge_voxels(key.lod))
                .is_some();
        (u32::from(empty) << 1)
            | (u32::from(uniform) << 2)
            | (u32::from(edited) << 3)
            | (u32::from(procedural) << 5)
            | (u32::from(heights) * layout::PAGE_FLAG_HEIGHT_SAMPLES as u32)
            | (u32::from(packed) * layout::PAGE_FLAG_PACKED_COLUMNS as u32)
    }
    pub fn page_table(&mut self, camera: &Camera) -> Vec<GpuPageEntry> {
        let table = self.residency.page_table();
        let mut order = Vec::with_capacity(table.len());
        order.extend(
            self.roots
                .iter()
                .filter_map(|key| table.binary_search_by_key(key, |p| p.key).ok()),
        );
        // Equal-distance roots retain canonical key order, including duplicate
        // root inputs. Non-roots keep the residency table's canonical order.
        order.sort_unstable();
        order.dedup();
        let distance = |key| {
            let b = logical_bounds_in_metres(key);
            let p = camera.position;
            (p[0] - p[0].clamp(b.minimum.x, b.maximum.x)).powi(2)
                + (p[1] - p[1].clamp(b.minimum.y, b.maximum.y)).powi(2)
                + (p[2] - p[2].clamp(b.minimum.z, b.maximum.z)).powi(2)
        };
        order.sort_by(|a, b| distance(table[*a].key).total_cmp(&distance(table[*b].key)));
        let resident_roots = order.len();
        self.resident_root_count = resident_roots;
        let mut indices = vec![INVALID_PAGE; table.len()];
        self.gpu_keys.clear();
        self.gpu_keys.reserve(table.len());
        for (i, index) in order.iter().enumerate() {
            let source = &table[*index];
            if indices.len() <= source.resident_slot {
                assert!(source.resident_slot < self.residency.capacity());
                indices.resize(source.resident_slot + 1, INVALID_PAGE);
            }
            indices[source.resident_slot] = i as u32;
            self.gpu_keys.push(source.key);
        }
        for (index, source) in table.iter().enumerate() {
            if indices.len() <= source.resident_slot {
                assert!(source.resident_slot < self.residency.capacity());
                indices.resize(source.resident_slot + 1, INVALID_PAGE);
            }
            if indices[source.resident_slot] == INVALID_PAGE {
                indices[source.resident_slot] = order.len() as u32;
                order.push(index);
                self.gpu_keys.push(source.key);
            }
        }
        if self.geometry.len() < indices.len() {
            self.geometry.resize_with(indices.len(), || None);
        }
        let anchor = HorizontalAnchor {
            x: camera.position[0],
            z: camera.position[2],
        };
        let radius = self.coordinates.planet_radius();
        if self.geometry_context != Some((anchor, radius)) {
            if self
                .geometry_context
                .is_some_and(|(_, previous_radius)| previous_radius == radius)
            {
                // Reanchor every cached slot, including temporarily evicted pages
                // that may return with the same key and revision.
                for cached in self.geometry.iter_mut().flatten() {
                    reanchor_page(&mut cached.entry, cached.key, &self.coordinates, anchor);
                }
            } else {
                self.geometry.iter_mut().for_each(|p| *p = None);
            }
            self.geometry_context = Some((anchor, radius));
        }
        let mut output = Vec::with_capacity(table.len());
        for (i, index) in order.iter().enumerate() {
            let source = &table[*index];
            let slot = source.resident_slot;
            if self.geometry[slot]
                .as_ref()
                .is_none_or(|g| g.key != source.key || g.revision != source.revision)
            {
                self.geometry[slot] = Some(CachedGeometry {
                    key: source.key,
                    revision: source.revision,
                    entry: self.geometry(source, anchor),
                });
            }
            let mut entry = self.geometry[slot].as_ref().unwrap().entry;
            // Compaction changes the address without changing page geometry or revision.
            entry.data[0] = source.payload_word_offset.word();
            if i < resident_roots {
                entry.data[2] |= 1 | layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32;
            }
            entry.data[3] = source.parent_slot.map_or(INVALID_PAGE, |s| indices[s]);
            for (ordinal, slot) in source.child_slots.iter().enumerate() {
                let index = slot.map_or(INVALID_PAGE, |s| indices[s]);
                if ordinal < 4 {
                    entry.child_indices_0_to_3[ordinal] = index;
                } else {
                    entry.child_indices_4_to_7[ordinal - 4] = index;
                }
            }
            output.push(entry);
        }
        // Non-roots retain canonical LOD-ascending order. Validated parents
        // have LOD + 1, so they are later in this suffix or in the seeded prefix.
        for index in (resident_roots..output.len()).rev() {
            let parent = output[index].data[3];
            if parent != INVALID_PAGE {
                let parent = parent as usize;
                debug_assert!(parent < resident_roots || parent > index);
                let reachable =
                    output[parent].data[2] & layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32;
                output[index].data[2] |= reachable;
            }
        }
        output
    }
    pub fn audit_surface_pages(&self, camera: &Camera, radius: i64) -> (usize, usize) {
        if self.world.terrain_generation() != TerrainGeneration::Procedural || radius <= 0 {
            return (0, 0);
        }
        let px = (camera.position[0] / VOXEL_EDGE_LENGTH).floor() as i64;
        let pz = (camera.position[2] / VOXEL_EDGE_LENGTH).floor() as i64;
        let mut resident = 0;
        for z in -radius..radius {
            for x in -radius..radius {
                let x = px.div_euclid(16) + x;
                let z = pz.div_euclid(16) + z;
                let height = terrain::terrain_height_voxels(
                    terrain::split_coordinate(x * 16 + 8),
                    terrain::split_coordinate(z * 16 + 8),
                    self.world.world_seed(),
                );
                resident += usize::from(self.residency.contains(PageKey {
                    lod: 0,
                    x,
                    y: ((height - 0.5).floor() as i64).div_euclid(16),
                    z,
                }));
            }
        }
        (resident, (radius * radius * 4) as usize)
    }
}

pub(crate) fn audit_voxels(world: &World, page: Option<PageKey>, words: &[u32]) -> Option<usize> {
    let origin = page_bounds(page?).minimum;
    let mut mismatches = 0;
    for z in 0..HEIGHT_GRID_EDGE {
        for x in 0..HEIGHT_GRID_EDGE {
            let mask = words[DIAGNOSTIC_WORDS + x + z * HEIGHT_GRID_EDGE];
            for y in 0..HEIGHT_GRID_EDGE {
                let (Some(vx), Some(vy), Some(vz)) = (
                    origin.x.checked_add(x as i64 - 1),
                    origin.y.checked_add(y as i64 - 1),
                    origin.z.checked_add(z as i64 - 1),
                ) else {
                    continue;
                };
                let p = VoxelCoordinate {
                    x: vx,
                    y: vy,
                    z: vz,
                };
                if (world.voxel_at(p) == Voxel::Solid) != (mask & (1 << y) != 0) {
                    mismatches += 1;
                    if mismatches <= 8 {
                        eprintln!("Jord page mismatch: {},{},{}", p.x, p.y, p.z);
                    }
                }
            }
        }
    }
    Some(mismatches)
}

fn reanchor_page(
    entry: &mut GpuPageEntry,
    key: PageKey,
    coordinates: &WorldCoordinateSystem,
    anchor: HorizontalAnchor,
) {
    let logical = logical_bounds_in_metres(key);
    let frame = coordinates.tangent_frame(anchor, (logical.minimum + logical.maximum) * 0.5);
    let vec3 = |v: Vec3d| [v.x as f32, v.y as f32, v.z as f32];
    // Page bounds and planet radius stay fixed for a publication. Its initialized
    // extents, curvature error, width, and top elevation do not depend on anchor.
    entry.centre_and_curvature_error[..3].copy_from_slice(&vec3(frame.centre));
    entry.x_axis_and_half_extent[..3].copy_from_slice(&vec3(frame.x_axis));
    entry.y_axis_and_half_extent[..3].copy_from_slice(&vec3(frame.y_axis));
    entry.z_axis_and_half_extent[..3].copy_from_slice(&vec3(frame.z_axis));
    entry.logical_bounds[0] = (logical.minimum.x - anchor.x) as f32;
    entry.logical_bounds[1] = (logical.minimum.z - anchor.z) as f32;
}

#[cfg(test)]
fn test_config(capacity: usize) -> ResidencyConfig {
    ResidencyConfig {
        resident_page_capacity: capacity,
        payload_slab_capacity: capacity,
        request_capacity: capacity * 8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn height_refinement_feedback(stream: &mut PageStreamer, camera: &Camera) -> Vec<u32> {
        stream.page_table(camera);
        stream
            .gpu_keys
            .iter()
            .map(|&parent| {
                if !stream.roots.contains(&parent) {
                    return 1 << 31;
                }
                child_page_keys(parent)
                    .into_iter()
                    .enumerate()
                    .filter(|(_, child)| {
                        stream.page_flags(*child, false) & layout::PAGE_FLAG_HEIGHT_SAMPLES as u32
                            != 0
                    })
                    .fold(1 << 31, |mask, (ordinal, _)| mask | (1 << ordinal))
            })
            .collect()
    }

    #[test]
    fn shared_height_refinement_fills_the_unique_payload_budget() {
        let camera = Camera::new(40.0, 0.0);
        let mut stream = PageStreamer::new(World::default(), test_config(512), 64);
        stream.prepare(&camera, &[], false, 64).unwrap();
        let feedback = height_refinement_feedback(&mut stream, &camera);
        let before = stream.residency.resident_count();
        let builds = stream.prepare(&camera, &feedback, false, 8).unwrap();
        assert_eq!(builds.jobs.len(), 8);
        let offsets: BTreeSet<_> = builds.jobs.iter().map(|job| job.page[1]).collect();
        assert_eq!(offsets.len(), 8, "Each payload has one generation job");
        assert!(stream.residency.resident_count() - before > 8);
        assert!(stream.residency.page_table_is_revision_consistent());
    }

    #[test]
    fn cached_height_aliases_drain_the_finite_refinement_queue() {
        let camera = Camera::new(40.0, 0.0);
        let mut stream = PageStreamer::new(World::default(), test_config(512), 64);
        stream.prepare(&camera, &[], false, 64).unwrap();
        let cached: Vec<_> = stream
            .roots
            .iter()
            .flat_map(|&parent| child_page_keys(parent))
            .filter(|child| {
                child.y < 0
                    && stream.page_flags(*child, false) & layout::PAGE_FLAG_HEIGHT_SAMPLES as u32
                        != 0
            })
            .map(|key| {
                stream.description(
                    key,
                    ParentLink {
                        parent: Some(key.parent()),
                        child_ordinal: key.child_ordinal() as u8,
                    },
                )
            })
            .collect();
        assert!(cached.len() > 8);
        assert_eq!(stream.residency.admit(&cached).len(), cached.len());
        assert_eq!(stream.residency.take_payload_builds().len(), cached.len());
        let feedback = height_refinement_feedback(&mut stream, &camera);
        let before = stream.residency.resident_count();
        let builds = stream.prepare(&camera, &feedback, false, 1).unwrap();
        assert!(builds.jobs.is_empty());
        assert_eq!(stream.residency.resident_count() - before, cached.len());
        assert_eq!(stream.residency.request_count(), 0);
        assert!(stream.residency.page_table_is_revision_consistent());
    }

    #[test]
    fn unshared_refinement_respects_both_job_limits() {
        let camera = Camera::new(40.0, 0.0);
        for (job_budget, maximum_jobs) in [(8, 64), (64, 8)] {
            let mut stream = PageStreamer::new(
                World::new(TerrainGeneration::Empty, 0),
                test_config(512),
                job_budget,
            );
            stream.prepare(&camera, &[], false, 0).unwrap();
            stream.page_table(&camera);
            let feedback = vec![(1 << 31) | 255; stream.gpu_keys.len()];
            let before = stream.residency.resident_count();
            let builds = stream
                .prepare(&camera, &feedback, false, maximum_jobs)
                .unwrap();
            assert_eq!(builds.jobs.len(), 8);
            assert_eq!(stream.residency.resident_count() - before, 8);
            assert!(stream.residency.page_table_is_revision_consistent());
        }
    }

    #[test]
    fn visible_roots_publish_atomically_with_no_refinement_budget() {
        let camera = Camera::new(40.0, 0.0);
        let mut stream = PageStreamer::new(World::default(), test_config(512), 64);
        let builds = stream.prepare(&camera, &[], false, 0).unwrap();
        assert_eq!(stream.roots.len(), 8);
        assert_eq!(builds.jobs.len(), 4);
        assert!(
            stream
                .roots
                .iter()
                .all(|key| stream.residency.contains(*key))
        );
    }

    fn reference_page_table(
        stream: &PageStreamer,
        camera: &Camera,
    ) -> (Vec<PageKey>, Vec<GpuPageEntry>) {
        let roots: BTreeSet<_> = stream.roots.iter().copied().collect();
        let (mut table, rest): (Vec<_>, Vec<_>) = stream
            .residency
            .page_table()
            .into_iter()
            .partition(|page| roots.contains(&page.key));
        let distance = |key| {
            let b = logical_bounds_in_metres(key);
            camera
                .position
                .iter()
                .zip([
                    [b.minimum.x, b.maximum.x],
                    [b.minimum.y, b.maximum.y],
                    [b.minimum.z, b.maximum.z],
                ])
                .map(|(p, [min, max])| (p - p.clamp(min, max)).powi(2))
                .sum::<f64>()
        };
        table.sort_by(|a, b| distance(a.key).total_cmp(&distance(b.key)));
        let resident_roots = table.len();
        table.extend(rest);
        let mut indices = vec![INVALID_PAGE; stream.residency.capacity()];
        for (index, source) in table.iter().enumerate() {
            indices[source.resident_slot] = index as u32;
        }
        let anchor = HorizontalAnchor {
            x: camera.position[0],
            z: camera.position[2],
        };
        let mut output: Vec<GpuPageEntry> = table
            .iter()
            .enumerate()
            .map(|(index, source)| {
                // Recompute geometry so this also checks the production cache.
                let mut entry = stream.geometry(source, anchor);
                entry.data[2] |= u32::from(index < resident_roots);
                entry.data[3] = source
                    .parent_slot
                    .map_or(INVALID_PAGE, |slot| indices[slot]);
                for (ordinal, slot) in source.child_slots.iter().enumerate() {
                    let child = slot.map_or(INVALID_PAGE, |slot| indices[slot]);
                    if ordinal < 4 {
                        entry.child_indices_0_to_3[ordinal] = child;
                    } else {
                        entry.child_indices_4_to_7[ordinal - 4] = child;
                    }
                }
                entry
            })
            .collect();
        // Independently reproduce the old request shader's bounded parent walk.
        // Follow the emitted root flags, including the duplicate-root prefix.
        let reachable: Vec<_> = (0..output.len())
            .map(|start| {
                let mut index = start as u32;
                for _ in 0..=MAXIMUM_LOD {
                    if index == INVALID_PAGE {
                        break;
                    }
                    let page = &output[index as usize];
                    if page.data[2] & 1 != 0 {
                        return true;
                    }
                    index = page.data[3];
                }
                false
            })
            .collect();
        for (page, reachable) in output.iter_mut().zip(reachable) {
            if reachable {
                page.data[2] |= layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32;
            }
        }
        (table.iter().map(|page| page.key).collect(), output)
    }

    #[test]
    fn current_root_reachability_matches_parent_walk_across_root_and_link_changes() {
        let mut stream = PageStreamer::new(World::default(), test_config(8), 8);
        let mut camera = Camera::new(40.0, 0.0);
        assert!(stream.page_table(&camera).is_empty());
        let root = PageKey {
            lod: 3,
            x: -2,
            y: -1,
            z: -3,
        };
        let child = child_page_keys(root)[7];
        let leaf = child_page_keys(child)[0];
        let cached = PageKey { x: 20, ..root };
        let cached_child = child_page_keys(cached)[3];
        let linked = |stream: &PageStreamer, key: PageKey, parent: PageKey| {
            stream.description(
                key,
                ParentLink {
                    parent: Some(parent),
                    child_ordinal: key.child_ordinal() as u8,
                },
            )
        };
        let pages = [
            stream.description(root, ParentLink::default()),
            linked(&stream, child, root),
            linked(&stream, leaf, child),
            stream.description(cached, ParentLink::default()),
            linked(&stream, cached_child, cached),
        ];
        assert!(stream.residency.publish(&pages));
        let check = |stream: &mut PageStreamer, camera: &Camera| {
            let (keys, expected) = reference_page_table(stream, camera);
            let actual = stream.page_table(camera);
            assert_eq!(stream.gpu_keys, keys);
            assert_eq!(bytes(&actual), bytes(&expected));
            assert!(stream.residency.page_table_is_revision_consistent());
        };
        for roots in [
            vec![],
            vec![root],
            vec![child],
            vec![cached],
            vec![root, root],
        ] {
            stream.roots = roots;
            check(&mut stream, &camera);
        }
        stream.roots = vec![child];
        let promoted = stream.description(child, ParentLink::default());
        assert!(stream.residency.publish(&[promoted]));
        check(&mut stream, &camera);
        let reattached = linked(&stream, child, root);
        assert!(stream.residency.publish(&[reattached]));
        check(&mut stream, &camera);
        stream.roots = vec![root];
        check(&mut stream, &camera);
        camera.position = [-16.25, 40.0, -24.125];
        check(&mut stream, &camera);
        stream.roots.clear();
        check(&mut stream, &camera);
    }

    #[test]
    fn current_root_reachability_matches_parent_walk_at_maximum_depth() {
        let capacity = MAXIMUM_LOD as usize + 1;
        let mut stream = PageStreamer::new(World::default(), test_config(capacity), capacity);
        let mut key = PageKey {
            lod: MAXIMUM_LOD,
            x: -1,
            y: 0,
            z: -1,
        };
        stream.roots = vec![key];
        let mut pages = vec![stream.description(key, ParentLink::default())];
        while key.lod > 0 {
            let parent = key;
            key = child_page_keys(parent)[0];
            pages.push(stream.description(
                key,
                ParentLink {
                    parent: Some(parent),
                    child_ordinal: 0,
                },
            ));
        }
        assert!(stream.residency.publish(&pages));
        let camera = Camera::new(40.0, 0.0);
        for roots in [stream.roots.clone(), vec![]] {
            stream.roots = roots;
            let (_, expected) = reference_page_table(&stream, &camera);
            assert_eq!(bytes(&stream.page_table(&camera)), bytes(&expected));
        }
    }

    #[test]
    fn ordered_table_matches_partition_across_cache_and_link_changes() {
        let mut stream = PageStreamer::new(World::default(), test_config(6), 6);
        let roots = [-1, 0].map(|x| PageKey {
            lod: 1,
            x,
            y: 0,
            z: 0,
        });
        stream.roots = roots.into_iter().rev().collect();
        let mut pages: Vec<_> = roots
            .into_iter()
            .map(|key| stream.description(key, ParentLink::default()))
            .collect();
        for root in roots {
            for (ordinal, key) in child_page_keys(root).into_iter().enumerate().take(2) {
                pages.push(stream.description(
                    key,
                    ParentLink {
                        parent: Some(root),
                        child_ordinal: ordinal as u8,
                    },
                ));
            }
        }
        assert!(stream.residency.publish(&pages));
        let check = |stream: &mut PageStreamer, camera: &Camera| {
            let (keys, expected) = reference_page_table(stream, camera);
            let actual = stream.page_table(camera);
            assert_eq!(stream.gpu_keys, keys);
            assert_eq!(bytes(&actual), bytes(&expected));
        };
        let mut camera = Camera::new(0.0, 0.0);
        camera.position = [0.0; 3];
        for _ in 0..2 {
            check(&mut stream, &camera);
            assert_eq!(&stream.gpu_keys[..2], &roots);
        }
        // Duplicate root keys must retain the old set membership and tie order.
        stream.roots.push(roots[1]);
        check(&mut stream, &camera);
        stream.roots.pop();
        for [x, y, z] in [
            [0.125, 10.0, -0.0625],
            [-2.0, 0.0, 0.0],
            [1e12, 40.0, -1e12],
            [-1e12, -40.0, 1e12],
            [0.0; 3],
        ] {
            camera.position = [x, y, z];
            check(&mut stream, &camera);
        }
        let before = stream.residency.page_table();
        let replacement = child_page_keys(roots[1])[2];
        let replacement = stream.description(
            replacement,
            ParentLink {
                parent: Some(roots[1]),
                child_ordinal: 2,
            },
        );
        assert!(stream.residency.publish(&[replacement]));
        let removed = before
            .iter()
            .find(|page| !stream.residency.contains(page.key))
            .unwrap();
        assert_eq!(
            stream.residency.resident_slot(replacement.key),
            Some(removed.resident_slot)
        );
        check(&mut stream, &camera);

        let edited = page_bounds(replacement.key).minimum;
        let world = Arc::get_mut(&mut stream.world).unwrap();
        let value = if world.voxel_at(edited) == Voxel::Solid {
            Voxel::Air
        } else {
            Voxel::Solid
        };
        assert!(world.set_voxel(edited, value));
        let table = stream.residency.page_table();
        let revised: Vec<_> = table
            .iter()
            .map(|page| {
                let parent = page.parent_slot.map(|slot| {
                    table
                        .iter()
                        .find(|entry| entry.resident_slot == slot)
                        .unwrap()
                        .key
                });
                stream.description(
                    page.key,
                    ParentLink {
                        parent,
                        child_ordinal: page.key.child_ordinal() as u8,
                    },
                )
            })
            .collect();
        assert!(stream.residency.publish(&revised));
        check(&mut stream, &camera);
        check(&mut stream, &camera);
        // Shape is anchor-independent only while the planet radius is fixed.
        stream.coordinates = WorldCoordinateSystem::new(EARTH_MEAN_RADIUS * 0.5);
        camera.position[0] += 0.125;
        check(&mut stream, &camera);
    }

    #[test]
    fn packed_columns_exclude_wrapped_vertical_borders() {
        let stream = PageStreamer::new(World::default(), test_config(8), 8);
        for lod in [0, 1, 16, 30] {
            let minimum_y = i64::MIN / (RENDER_BRICK_EDGE * cell_edge_voxels(lod));
            for (y, packed) in [(minimum_y, false), (minimum_y + 1, true)] {
                let flags = stream.page_flags(PageKey { lod, x: 0, y, z: 0 }, false);
                assert_eq!(flags & layout::PAGE_FLAG_PACKED_COLUMNS as u32 != 0, packed);
            }
        }
    }

    #[test]
    fn million_slot_geometry_cache_starts_unallocated() {
        let mut stream = PageStreamer::new(
            World::default(),
            ResidencyConfig {
                resident_page_capacity: 1_000_000,
                payload_slab_capacity: 200_000,
                request_capacity: 1_000_000,
            },
            64,
        );
        assert_eq!(stream.residency.capacity(), 1_000_000);
        assert!(stream.geometry.is_empty());
        assert_eq!(stream.geometry.capacity(), 0);
        let camera = Camera::new(40.0, 0.0);
        let (_, expected) = reference_page_table(&stream, &camera);
        assert_eq!(bytes(&stream.page_table(&camera)), bytes(&expected));
        let parent = stream.description(
            PageKey {
                lod: 1,
                x: 0,
                y: 0,
                z: 0,
            },
            ParentLink::default(),
        );
        let child = stream.description(
            child_page_keys(parent.key)[0],
            ParentLink {
                parent: Some(parent.key),
                child_ordinal: 0,
            },
        );
        assert!(stream.residency.publish(&[parent, child]));
        stream.roots = vec![parent.key];
        let (keys, expected) = reference_page_table(&stream, &camera);
        assert_eq!(bytes(&stream.page_table(&camera)), bytes(&expected));
        assert_eq!(stream.gpu_keys, keys);
        assert_eq!(stream.geometry.len(), 2);
    }

    #[test]
    fn sparse_table_matches_full_capacity_reference_after_eviction_and_slot_reuse() {
        let mut stream = PageStreamer::new(
            World::new(TerrainGeneration::Empty, 0),
            ResidencyConfig {
                resident_page_capacity: 10,
                payload_slab_capacity: 2,
                request_capacity: 10,
            },
            10,
        );
        let fillers: Vec<_> = (0..8)
            .map(|x| {
                stream.description(
                    PageKey {
                        lod: 0,
                        x,
                        y: 0,
                        z: 0,
                    },
                    ParentLink::default(),
                )
            })
            .collect();
        assert!(stream.residency.publish(&fillers));
        let parent = stream.description(
            PageKey {
                lod: 1,
                x: 100,
                y: 0,
                z: 0,
            },
            ParentLink::default(),
        );
        let child = stream.description(
            child_page_keys(parent.key)[0],
            ParentLink {
                parent: Some(parent.key),
                child_ordinal: 0,
            },
        );
        assert!(stream.residency.publish(&[parent]));
        assert!(stream.residency.publish(&[child]));
        stream.roots = fillers
            .iter()
            .map(|page| page.key)
            .chain([parent.key])
            .collect();
        let camera = Camera::new(40.0, 0.0);
        let check = |stream: &mut PageStreamer| {
            let (keys, expected) = reference_page_table(stream, &camera);
            assert_eq!(bytes(&stream.page_table(&camera)), bytes(&expected));
            assert_eq!(stream.gpu_keys, keys);
            assert!(stream.residency.page_table_is_revision_consistent());
        };
        check(&mut stream);

        let full = [parent, child].map(|page| ResidentPageDescription {
            payload: PagePayload::ColumnMasks,
            ..page
        });
        assert!(stream.residency.publish(&full));
        assert_eq!(stream.residency.resident_count(), 2);
        assert_eq!(stream.residency.resident_slot(parent.key), Some(8));
        assert_eq!(stream.residency.resident_slot(child.key), Some(9));
        stream.roots = vec![parent.key];
        check(&mut stream);
        check(&mut stream);

        let newcomer = stream.description(
            PageKey {
                x: -1,
                ..fillers[0].key
            },
            ParentLink::default(),
        );
        assert!(stream.residency.publish(&[newcomer]));
        assert!(!stream.residency.contains(child.key));
        assert_eq!(stream.residency.resident_slot(newcomer.key), Some(0));
        stream.roots.push(newcomer.key);
        check(&mut stream);
        assert!(stream.residency.publish(&[child]));
        assert_eq!(stream.residency.resident_slot(child.key), Some(1));
        check(&mut stream);
    }

    #[test]
    fn reanchored_geometry_matches_fresh_table_after_temporarily_unused_slots_return() {
        let mut stream = PageStreamer::new(
            World::default(),
            ResidencyConfig {
                resident_page_capacity: 5,
                payload_slab_capacity: 1,
                request_capacity: 40,
            },
            5,
        );
        let pages: Vec<_> = (0..5)
            .map(|x| {
                stream.description(
                    PageKey {
                        lod: 0,
                        x,
                        y: 0,
                        z: 0,
                    },
                    ParentLink::default(),
                )
            })
            .collect();
        let mut camera = Camera::new(40.0, 0.0);
        assert!(stream.residency.publish(&pages[..2]));
        stream.roots = pages[..2].iter().map(|page| page.key).collect();
        let (_, expected) = reference_page_table(&stream, &camera);
        assert_eq!(bytes(&stream.page_table(&camera)), bytes(&expected));
        assert_eq!(stream.geometry.len(), 2);

        assert!(stream.residency.publish(&pages));
        stream.roots = pages.iter().map(|page| page.key).collect();
        let (_, expected) = reference_page_table(&stream, &camera);
        let initial = stream.page_table(&camera);
        assert_eq!(bytes(&initial), bytes(&expected));
        assert_eq!(stream.geometry.len(), 5);
        let allocation = stream.geometry.as_ptr();
        assert_eq!(bytes(&stream.page_table(&camera)), bytes(&initial));
        assert_eq!(stream.geometry.as_ptr(), allocation);

        let mut full = pages[0];
        full.payload = PagePayload::ColumnMasks;
        full.revision += 1;
        assert!(stream.residency.publish(&[full]));
        assert_eq!(stream.residency.resident_count(), 1);
        stream.roots = vec![full.key];
        camera.position[0] += 32.0;
        camera.position[2] -= 16.0;
        stream.page_table(&camera);
        assert_eq!(stream.geometry.len(), 5);

        assert!(stream.residency.publish(&pages));
        stream.roots = pages.iter().map(|page| page.key).collect();
        let (keys, expected) = reference_page_table(&stream, &camera);
        let actual = stream.page_table(&camera);
        assert_eq!(stream.gpu_keys, keys);
        assert_eq!(bytes(&actual), bytes(&expected));
        assert_eq!(stream.geometry.len(), 5);
        assert_eq!(stream.geometry.as_ptr(), allocation);

        let mut replacement = full;
        replacement.key.x = 10;
        replacement.revision += 1;
        assert!(stream.residency.publish(&[replacement]));
        let slot = stream.residency.resident_slot(replacement.key).unwrap();
        assert!(
            slot < stream.geometry.len(),
            "Replacement reuses a cached slot"
        );
        stream.roots = vec![replacement.key];
        let (_, expected) = reference_page_table(&stream, &camera);
        assert_eq!(bytes(&stream.page_table(&camera)), bytes(&expected));
        let cached = stream.geometry[slot].as_ref().unwrap();
        assert_eq!(cached.key, replacement.key);
        assert_eq!(cached.revision, replacement.revision);
    }

    #[test]
    fn page_payload_matches_the_surface_or_voxel_traversal_path() {
        let stream = PageStreamer::new(World::default(), test_config(8), 8);
        for (lod, y, edited, heights) in [
            (0, 0, false, false),
            (4, 0, false, true),
            (4, -32, false, false),
            (4, 64, false, false),
            (4, 0, true, false),
            (4, -32, true, false),
            (4, 64, true, false),
        ] {
            let flags = stream.page_flags(PageKey { lod, x: 0, y, z: 0 }, edited);
            assert_eq!(
                flags & layout::PAGE_FLAG_HEIGHT_SAMPLES as u32 != 0,
                heights
            );
            assert_eq!(
                flags & layout::PAGE_FLAG_PACKED_COLUMNS as u32 != 0,
                !edited && !heights
            );
        }
        let empty = PageStreamer::new(World::new(TerrainGeneration::Empty, 0), test_config(8), 8);
        for edited in [false, true] {
            let flags = empty.page_flags(
                PageKey {
                    lod: 4,
                    x: 0,
                    y: 0,
                    z: 0,
                },
                edited,
            );
            assert_eq!(flags & layout::PAGE_FLAG_HEIGHT_SAMPLES as u32, 0);
            assert_eq!(
                flags & layout::PAGE_FLAG_PACKED_COLUMNS as u32 != 0,
                !edited
            );
        }
    }
}
