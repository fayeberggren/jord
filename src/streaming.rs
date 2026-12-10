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
use std::{
    cmp::Reverse,
    collections::{BTreeSet, VecDeque},
    ops::Range,
    sync::Arc,
};
mod budget;
mod worker;
pub(crate) use budget::{FrameCost, GenerationBudget, PayloadWork};
pub(crate) use worker::{PreparedScene, StreamingView, StreamingWorker};
use worker::ReanchorGeometry;
struct CachedGeometry {
    key: PageKey,
    revision: u64,
    anchor: HorizontalAnchor,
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
    gpu_table: Vec<GpuPageEntry>,
    slot_to_gpu: Vec<u32>,
    gpu_to_slot: Vec<usize>,
    table_roots: Vec<PageKey>,
    table_anchor: Option<(HorizontalAnchor, f64)>,
    reanchor_plan: Option<Arc<ReanchorGeometry>>,
    last_dirty_ranges: Option<Vec<Range<usize>>>,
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
            gpu_table: Vec::new(),
            slot_to_gpu: Vec::new(),
            gpu_to_slot: Vec::new(),
            table_roots: Vec::new(),
            table_anchor: None,
            reanchor_plan: None,
            last_dirty_ranges: None,
        }
    }
    fn has_edit_affecting(&self, bounds: VoxelBounds) -> bool {
        if self.world.edits().is_empty() {
            return false;
        }
        let expanded = bounds.expanded();
        self.world
            .edits()
            .range(horizontal_range(expanded))
            .any(|(p, _)| expanded.contains(*p))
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
        let bounds = page_bounds(key);
        let flags = self.page_flags(key, self.has_edit_affecting(bounds));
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
            revision: generator.revision_for(bounds),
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
                    if !self.world.edits().is_empty() {
                        let expanded = bounds.expanded();
                        for (p, v) in self
                            .world
                            .edits()
                            .range(horizontal_range(expanded))
                            .filter(|(p, _)| expanded.contains(**p))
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
        let edited = self.has_edit_affecting(bounds);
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
    fn ordered_resident_roots(&self, camera: &Camera) -> Vec<PageKey> {
        let mut ordered: Vec<PageKey> = self
            .roots
            .iter()
            .copied()
            .filter(|key| self.residency.resident_slot(*key).is_some())
            .collect();
        // Equal-distance roots retain canonical key order, including duplicate root inputs.
        ordered.sort_unstable();
        ordered.dedup();
        let distance = |key| {
            let b = logical_bounds_in_metres(key);
            let p = camera.position;
            (p[0] - p[0].clamp(b.minimum.x, b.maximum.x)).powi(2)
                + (p[1] - p[1].clamp(b.minimum.y, b.maximum.y)).powi(2)
                + (p[2] - p[2].clamp(b.minimum.z, b.maximum.z)).powi(2)
        };
        ordered.sort_by(|a, b| distance(*a).total_cmp(&distance(*b)));
        ordered
    }

    fn write_entry_links(&self, entry: &mut GpuPageEntry, source: &PageTableEntry) {
        entry.data[3] = source
            .parent_slot
            .map_or(INVALID_PAGE, |s| self.slot_to_gpu[s]);
        for (ordinal, slot) in source.child_slots.iter().enumerate() {
            let index = slot.map_or(INVALID_PAGE, |s| self.slot_to_gpu[s]);
            if ordinal < 4 {
                entry.child_indices_0_to_3[ordinal] = index;
            } else {
                entry.child_indices_4_to_7[ordinal - 4] = index;
            }
        }
    }

    fn ensure_reanchor_plan(&mut self, radius: f64) -> Arc<ReanchorGeometry> {
        if let Some(plan) = &self.reanchor_plan
            && plan.matches(&self.gpu_keys, radius)
        {
            return Arc::clone(plan);
        }
        let plan = Arc::new(ReanchorGeometry::new(&self.gpu_keys, radius));
        self.reanchor_plan = Some(Arc::clone(&plan));
        plan
    }

    fn sync_gpu_table(&mut self, camera: &Camera, anchor: HorizontalAnchor) {
        let radius = self.coordinates.planet_radius();
        let ordered_roots = self.ordered_resident_roots(camera);
        let resident_roots = ordered_roots.len();
        self.resident_root_count = resident_roots;
        let dirty_slots = self.residency.take_dirty_slots();

        let can_incremental = self.table_anchor.is_some_and(|(_, r)| r == radius)
            && self.table_roots == ordered_roots
            && dirty_slots.is_some();

        if can_incremental {
            let mut dirty = dirty_slots.unwrap();
            let mut full_dirty = false;
            if self.table_anchor != Some((anchor, radius)) {
                if !self.gpu_table.is_empty() {
                    let plan = self.ensure_reanchor_plan(radius);
                    plan.reanchor(&mut self.gpu_table, anchor);
                }
                self.table_anchor = Some((anchor, radius));
                full_dirty = true;
            }
            if dirty.is_empty() {
                self.last_dirty_ranges = if full_dirty { None } else { Some(Vec::new()) };
                return;
            }
            dirty.sort_unstable();
            dirty.dedup();
            // Root eviction requires full root-prefix rebuild.
            let root_evicted = dirty.iter().any(|&slot| {
                self.residency.slot_entry(slot).is_none()
                    && slot < self.slot_to_gpu.len()
                    && (self.slot_to_gpu[slot] as usize) < resident_roots
            });
            if !root_evicted {
                let mut touched_gpu = Vec::with_capacity(dirty.len() * 2);
                // Sub-pass 1a: swap-remove evicted non-root slots.
                for &slot in &dirty {
                    if self.residency.slot_entry(slot).is_some() {
                        continue;
                    }
                    if slot >= self.slot_to_gpu.len() || self.slot_to_gpu[slot] == INVALID_PAGE {
                        continue;
                    }
                    let gpu_idx = self.slot_to_gpu[slot] as usize;
                    self.slot_to_gpu[slot] = INVALID_PAGE;
                    let last_idx = self.gpu_table.len() - 1;
                    if gpu_idx == last_idx {
                        self.gpu_table.pop();
                        self.gpu_to_slot.pop();
                        self.gpu_keys.pop();
                    } else {
                        self.gpu_table.swap_remove(gpu_idx);
                        self.gpu_to_slot.swap_remove(gpu_idx);
                        self.gpu_keys.swap_remove(gpu_idx);
                        let moved_slot = self.gpu_to_slot[gpu_idx];
                        self.slot_to_gpu[moved_slot] = gpu_idx as u32;
                        touched_gpu.push(gpu_idx);
                        // Update moved page's parent and children to point at its new dense index.
                        let moved = self.gpu_table[gpu_idx];
                        let parent_gpu = moved.data[3];
                        if parent_gpu != INVALID_PAGE {
                            let p = parent_gpu as usize;
                            let ord = moved.metrics[3].to_bits() as usize;
                            if ord < 4 {
                                self.gpu_table[p].child_indices_0_to_3[ord] = gpu_idx as u32;
                            } else {
                                self.gpu_table[p].child_indices_4_to_7[ord - 4] = gpu_idx as u32;
                            }
                            touched_gpu.push(p);
                        }
                        for child_gpu in moved
                            .child_indices_0_to_3
                            .into_iter()
                            .chain(moved.child_indices_4_to_7)
                        {
                            if child_gpu != INVALID_PAGE {
                                let c = child_gpu as usize;
                                self.gpu_table[c].data[3] = gpu_idx as u32;
                                touched_gpu.push(c);
                            }
                        }
                    }
                }
                // Sub-pass 1b: append newly admitted non-root slots without shifting existing pages.
                let mut resident_dirty: Vec<(PageTableEntry, bool)> =
                    Vec::with_capacity(dirty.len());
                for &slot in &dirty {
                    let Some(source) = self.residency.slot_entry(slot) else {
                        continue;
                    };
                    if self.slot_to_gpu.len() <= slot {
                        self.slot_to_gpu.resize(slot + 1, INVALID_PAGE);
                    }
                    let newly_appended = self.slot_to_gpu[slot] == INVALID_PAGE;
                    if newly_appended {
                        let gpu_idx = self.gpu_table.len();
                        self.slot_to_gpu[slot] = gpu_idx as u32;
                        self.gpu_to_slot.push(slot);
                        self.gpu_keys.push(source.key);
                        self.gpu_table.push(GpuPageEntry::default());
                    }
                    resident_dirty.push((source, newly_appended));
                }
                // Sub-pass 2: populate dirty entries LOD-descending so parents precede children.
                resident_dirty.sort_unstable_by_key(|(source, _)| Reverse(source.key.lod));
                let reachable_bit = layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32;
                for (source, newly_appended) in resident_dirty {
                    let slot = source.resident_slot;
                    let gpu_idx = self.slot_to_gpu[slot] as usize;
                    if self.geometry.len() <= slot {
                        self.geometry.resize_with(slot + 1, || None);
                    }
                    let mut entry = if !newly_appended
                        && self.geometry[slot].as_ref().is_some_and(|g| {
                            g.key == source.key
                                && g.revision == source.revision
                                && g.anchor == anchor
                        })
                    {
                        self.gpu_table[gpu_idx]
                    } else if let Some(cached) = self.geometry[slot]
                        .as_mut()
                        .filter(|g| g.key == source.key && g.revision == source.revision)
                    {
                        if cached.anchor != anchor {
                            reanchor_page(
                                &mut cached.entry,
                                source.key,
                                &self.coordinates,
                                anchor,
                            );
                            cached.anchor = anchor;
                        }
                        cached.entry
                    } else {
                        let built = self.geometry(&source, anchor);
                        self.geometry[slot] = Some(CachedGeometry {
                            key: source.key,
                            revision: source.revision,
                            anchor,
                            entry: built,
                        });
                        built
                    };
                    entry.data[0] = source.payload_word_offset.word();
                    entry.data[2] &= !(1 | reachable_bit);
                    if gpu_idx < resident_roots {
                        entry.data[2] |= 1 | reachable_bit;
                    } else if let Some(parent_slot) = source.parent_slot {
                        let parent_gpu = self.slot_to_gpu[parent_slot] as usize;
                        entry.data[2] |= self.gpu_table[parent_gpu].data[2] & reachable_bit;
                    }
                    self.write_entry_links(&mut entry, &source);
                    self.gpu_table[gpu_idx] = entry;
                    self.gpu_keys[gpu_idx] = source.key;
                    touched_gpu.push(gpu_idx);
                }
                self.reanchor_plan = None;
                self.geometry_context = Some((anchor, radius));
                if full_dirty {
                    self.last_dirty_ranges = None;
                } else {
                    touched_gpu.retain(|&idx| idx < self.gpu_table.len());
                    touched_gpu.sort_unstable();
                    touched_gpu.dedup();
                    let mut ranges: Vec<Range<usize>> = Vec::new();
                    for idx in touched_gpu {
                        match ranges.last_mut() {
                            Some(range) if range.end == idx => range.end += 1,
                            _ => ranges.push(idx..idx + 1),
                        }
                    }
                    self.last_dirty_ranges = Some(ranges);
                }
                return;
            }
        }

        // Full rebuild path: first frame, root change, radius change, or compaction/overflow.
        let slot_count = self.residency.slot_count();
        self.slot_to_gpu.clear();
        self.slot_to_gpu.resize(slot_count, INVALID_PAGE);
        self.gpu_to_slot.clear();
        self.gpu_keys.clear();
        let resident_count = self.residency.resident_count();
        self.gpu_to_slot.reserve(resident_count);
        self.gpu_keys.reserve(resident_count);

        for &key in &ordered_roots {
            let slot = self.residency.resident_slot(key).unwrap();
            let gpu_idx = self.gpu_to_slot.len();
            self.slot_to_gpu[slot] = gpu_idx as u32;
            self.gpu_to_slot.push(slot);
            self.gpu_keys.push(key);
        }
        for slot in 0..slot_count {
            if self.slot_to_gpu[slot] != INVALID_PAGE {
                continue;
            }
            let Some(source) = self.residency.slot_entry(slot) else {
                continue;
            };
            let gpu_idx = self.gpu_to_slot.len();
            self.slot_to_gpu[slot] = gpu_idx as u32;
            self.gpu_to_slot.push(slot);
            self.gpu_keys.push(source.key);
        }

        if self.geometry.len() < slot_count {
            self.geometry.resize_with(slot_count, || None);
        }
        let reanchor_needed = self.geometry_context != Some((anchor, radius));
        if reanchor_needed {
            if self
                .geometry_context
                .is_none_or(|(_, previous_radius)| previous_radius != radius)
            {
                self.geometry.iter_mut().for_each(|p| *p = None);
            }
            self.geometry_context = Some((anchor, radius));
        }

        self.gpu_table.clear();
        self.gpu_table.reserve(self.gpu_to_slot.len());
        let mut stale_anchor_indices: Vec<usize> = Vec::new();
        for (gpu_idx, &slot) in self.gpu_to_slot.iter().enumerate() {
            let source = self.residency.slot_entry(slot).unwrap();
            let entry_base = if let Some(cached) = self.geometry[slot]
                .as_ref()
                .filter(|g| g.key == source.key && g.revision == source.revision)
            {
                if cached.anchor != anchor {
                    stale_anchor_indices.push(gpu_idx);
                }
                cached.entry
            } else {
                let built = self.geometry(&source, anchor);
                self.geometry[slot] = Some(CachedGeometry {
                    key: source.key,
                    revision: source.revision,
                    anchor,
                    entry: built,
                });
                built
            };
            let mut entry = entry_base;
            entry.data[0] = source.payload_word_offset.word();
            entry.data[2] &= !(1 | layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32);
            if gpu_idx < resident_roots {
                entry.data[2] |= 1 | layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32;
            }
            self.write_entry_links(&mut entry, &source);
            self.gpu_table.push(entry);
        }

        if !stale_anchor_indices.is_empty() {
            if stale_anchor_indices.len() == self.gpu_table.len() {
                let plan = self.ensure_reanchor_plan(radius);
                plan.reanchor(&mut self.gpu_table, anchor);
                for (gpu_idx, &slot) in self.gpu_to_slot.iter().enumerate() {
                    if let Some(cached) = self.geometry[slot].as_mut() {
                        cached.anchor = anchor;
                        cached.entry = self.gpu_table[gpu_idx];
                    }
                }
            } else {
                for gpu_idx in stale_anchor_indices {
                    let key = self.gpu_keys[gpu_idx];
                    reanchor_page(&mut self.gpu_table[gpu_idx], key, &self.coordinates, anchor);
                    let slot = self.gpu_to_slot[gpu_idx];
                    if let Some(cached) = self.geometry[slot].as_mut() {
                        cached.anchor = anchor;
                        cached.entry = self.gpu_table[gpu_idx];
                    }
                }
            }
        }

        // Propagate current-root reachability via BFS from the root prefix.
        let reachable_bit = layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32;
        let mut queue: VecDeque<usize> = (0..resident_roots).collect();
        while let Some(parent_idx) = queue.pop_front() {
            let parent = self.gpu_table[parent_idx];
            for child in parent
                .child_indices_0_to_3
                .into_iter()
                .chain(parent.child_indices_4_to_7)
            {
                if child != INVALID_PAGE {
                    let c = child as usize;
                    if self.gpu_table[c].data[2] & reachable_bit == 0 {
                        self.gpu_table[c].data[2] |= reachable_bit;
                        queue.push_back(c);
                    }
                }
            }
        }

        self.table_roots = ordered_roots;
        self.table_anchor = Some((anchor, radius));
        self.reanchor_plan = None;
        self.last_dirty_ranges = None;
    }

    pub(crate) fn take_dirty_ranges(&mut self) -> Option<Vec<Range<usize>>> {
        self.last_dirty_ranges.take()
    }

    pub(crate) fn cached_reanchor_plan(&mut self, radius: f64) -> Arc<ReanchorGeometry> {
        self.ensure_reanchor_plan(radius)
    }

    /// Time complexity: O(D log D) on incremental admissions (`D = dirty slots`),
    /// O(N / T) on moving frames, O(N) on full root-change rebuilds.
    pub fn page_table(&mut self, camera: &Camera) -> Vec<GpuPageEntry> {
        let anchor = HorizontalAnchor {
            x: camera.position[0],
            z: camera.position[2],
        };
        self.page_table_at_anchor(camera, anchor)
    }

    /// Builds or incrementally updates the GPU page table anchored at `anchor`.
    /// Time complexity: O(D log D) on incremental admissions, O(N / T) on reanchor, O(N) on root rebuild.
    pub fn page_table_at_anchor(
        &mut self,
        camera: &Camera,
        anchor: HorizontalAnchor,
    ) -> Vec<GpuPageEntry> {
        self.sync_gpu_table(camera, anchor);
        self.gpu_table.clone()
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

    fn assert_table_matches_reference(
        stream: &mut PageStreamer,
        camera: &Camera,
    ) -> Vec<GpuPageEntry> {
        let actual = stream.page_table(camera);
        let roots: BTreeSet<_> = stream.roots.iter().copied().collect();
        let all_entries = stream.residency.page_table();
        let mut expected_roots: Vec<_> = all_entries
            .iter()
            .filter(|page| roots.contains(&page.key))
            .map(|page| page.key)
            .collect();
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
        expected_roots.sort_by(|a, b| distance(*a).total_cmp(&distance(*b)));
        let resident_roots = expected_roots.len();
        assert_eq!(actual.len(), all_entries.len());
        assert_eq!(stream.gpu_keys.len(), all_entries.len());
        assert_eq!(&stream.gpu_keys[..resident_roots], expected_roots.as_slice());
        let actual_key_set: BTreeSet<_> = stream.gpu_keys.iter().copied().collect();
        let expected_key_set: BTreeSet<_> = all_entries.iter().map(|p| p.key).collect();
        assert_eq!(actual_key_set, expected_key_set);

        let by_key: std::collections::BTreeMap<_, _> =
            all_entries.into_iter().map(|p| (p.key, p)).collect();
        let table: Vec<_> = stream.gpu_keys.iter().map(|k| by_key[k]).collect();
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
        assert_eq!(bytes(&actual), bytes(&output));
        actual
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
            assert_table_matches_reference(stream, camera);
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
            assert_table_matches_reference(&mut stream, &camera);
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
            assert_table_matches_reference(stream, camera);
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
        assert!(assert_table_matches_reference(&mut stream, &camera).is_empty());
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
        assert_table_matches_reference(&mut stream, &camera);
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
            assert_table_matches_reference(stream, &camera);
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
        assert_table_matches_reference(&mut stream, &camera);
        assert_eq!(stream.geometry.len(), 2);

        assert!(stream.residency.publish(&pages));
        stream.roots = pages.iter().map(|page| page.key).collect();
        let initial = assert_table_matches_reference(&mut stream, &camera);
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
        assert_table_matches_reference(&mut stream, &camera);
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
        assert_table_matches_reference(&mut stream, &camera);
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
