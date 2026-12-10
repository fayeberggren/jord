use super::*;
mod geometry;
pub(super) use geometry::ReanchorGeometry;
use std::{
    ops::Range,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread::{self, JoinHandle},
    time::Instant,
};

struct Request {
    view: StreamingView,
    feedback: Vec<u32>,
    maximum_jobs: usize,
    feedback_is_current: bool,
    residency_config: ResidencyConfig,
}

/// Reanchor the GPU page table only after moving this far horizontally from the
/// active anchor so frame-to-frame walking/flying avoids 100+ MB table uploads.
pub(crate) const LAZY_REANCHOR_DISTANCE_METRES: f64 = 64.0;

struct CachedTable {
    anchor: HorizontalAnchor,
    roots: Vec<PageKey>,
    planet_radius: f64,
    table: Arc<Vec<GpuPageEntry>>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct StreamingView {
    pub camera: Camera,
    pub framebuffer_generation: u64,
}

impl StreamingView {
    /// Terrain requests cover every viewing direction at a fixed position and projection.
    pub fn same_generation(self, other: Self) -> bool {
        self.camera.position.map(f64::to_bits) == other.camera.position.map(f64::to_bits)
            && self.camera.fov.to_bits() == other.camera.fov.to_bits()
            && self.framebuffer_generation == other.framebuffer_generation
    }
}

/// A table, payload moves, and builds are published together.
/// Preparing the next table never writes GPU-visible memory.
pub(crate) struct PreparedScene {
    pub table: Arc<Vec<GpuPageEntry>>,
    pub dirty_ranges: Option<Vec<Range<usize>>>,
    pub builds: PageBuilds,
    pub root_count: usize,
    pub surface_range: [f32; 2],
    pub view: StreamingView,
    pub settled: bool,
    pub capacity_limited: bool,
    pub unresolved_requests: usize,
    pub residency_config: ResidencyConfig,
    pub used_payload_units: usize,
    pub cpu_ms: [f64; 2],
    pub audit: Option<Audit>,
    geometry: Arc<ReanchorGeometry>,
    anchor: HorizontalAnchor,
}

pub(crate) struct Audit {
    pub surface_8: (usize, usize),
    pub surface_16: (usize, usize),
    pub page: Option<PageKey>,
    pub world: Arc<World>,
}

impl PreparedScene {
    /// Successive publications from one worker share table bytes only when its
    /// hierarchy, root ordering, and the renderer's current anchor are unchanged.
    pub fn table_matches_previous(&self, previous: &Self) -> bool {
        !self.builds.table_changed
            && self.anchor == previous.anchor
            && self.dirty_ranges.as_deref() == Some(&[])
    }

    /// Returns dirty GPU table ranges when `self` was built at the exact same
    /// horizontal anchor currently resident on the GPU from `previous`.
    pub fn incremental_upload_ranges(&self, previous: &Self) -> Option<&[Range<usize>]> {
        (self.anchor == previous.anchor)
            .then_some(self.dirty_ranges.as_deref())
            .flatten()
    }

    pub fn reanchor(&mut self, camera: &Camera) -> bool {
        let anchor = HorizontalAnchor {
            x: camera.position[0],
            z: camera.position[2],
        };
        if self.anchor == anchor {
            return false;
        }
        self.geometry
            .reanchor(Arc::make_mut(&mut self.table).as_mut_slice(), anchor);
        self.anchor = anchor;
        self.dirty_ranges = None;
        true
    }

    /// Reanchors only when the camera moves at least `LAZY_REANCHOR_DISTANCE_METRES`
    /// horizontally from the table's current anchor.
    pub fn reanchor_if_needed(&mut self, camera: &Camera) -> bool {
        let dx = camera.position[0] - self.anchor.x;
        let dz = camera.position[2] - self.anchor.z;
        if dx.hypot(dz) < LAZY_REANCHOR_DISTANCE_METRES {
            return false;
        }
        self.reanchor(camera)
    }

    /// Camera position in the anchor's curved world frame.
    pub fn camera_render_position(&self, camera: &Camera) -> [f32; 4] {
        if camera.position[0] == self.anchor.x && camera.position[2] == self.anchor.z {
            return [0.0, camera.position[1] as f32, 0.0, 0.0];
        }
        let coords = WorldCoordinateSystem::new(self.geometry.planet_radius());
        let pos = coords.map(
            self.anchor,
            Vec3d::new(camera.position[0], camera.position[1], camera.position[2]),
        );
        [pos.x as f32, pos.y as f32, pos.z as f32, 0.0]
    }
}

/// Exactly one request may be outstanding. Its result must be published and
/// rendered before feedback for that table is sent back to the worker.
pub(crate) struct StreamingWorker {
    requests: Option<SyncSender<Request>>,
    results: Receiver<Result<PreparedScene>>,
    thread: Option<JoinHandle<()>>,
    pending: bool,
}

impl StreamingWorker {
    pub fn new(mut stream: PageStreamer, diagnostics: bool) -> Result<Self> {
        let (requests, input) = mpsc::sync_channel::<Request>(1);
        let (output, results) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("terrain-streaming".into())
            .spawn(move || {
                let mut cached_table: Option<CachedTable> = None;
                let mut cached_geometry: Option<Arc<ReanchorGeometry>> = None;
                let mut active_anchor: Option<HorizontalAnchor> = None;
                while let Ok(request) = input.recv() {
                    let result = (|| {
                        let start = Instant::now();
                        if !stream.residency.grow(request.residency_config) {
                            return Err(
                                "Terrain residency growth requires valid, nondecreasing capacities"
                                    .into(),
                            );
                        }
                        let builds = stream.prepare(
                            &request.view.camera,
                            &request.feedback,
                            diagnostics,
                            request.maximum_jobs,
                        )?;
                        // Feedback indexes the previous publication until page_table
                        // replaces gpu_keys. Rejected admissions remain visible here
                        // even after the bounded request queue has been exhausted.
                        let unresolved_requests = stream
                            .gpu_keys
                            .iter()
                            .zip(&request.feedback)
                            .filter(|(parent, mask)| parent.lod > 0 && **mask & 255 != 0)
                            .map(|(parent, mask)| {
                                child_page_keys(*parent)
                                    .into_iter()
                                    .enumerate()
                                    .filter(|(ordinal, child)| {
                                        mask & (1 << ordinal) != 0
                                            && !stream.residency.contains(*child)
                                    })
                                    .count()
                            })
                            .sum::<usize>();
                        let no_progress = request.feedback_is_current
                            && !builds.table_changed
                            && builds.jobs.is_empty()
                            && stream.residency.request_count() == 0;
                        let prepare_ms = start.elapsed().as_secs_f64() * 1000.0;
                        let start = Instant::now();
                        let camera = &request.view.camera;
                        let planet_radius = stream.coordinates.planet_radius();
                        let anchor = match active_anchor {
                            Some(existing)
                                if (camera.position[0] - existing.x)
                                    .hypot(camera.position[2] - existing.z)
                                    < LAZY_REANCHOR_DISTANCE_METRES =>
                            {
                                existing
                            }
                            _ => {
                                let next_anchor = HorizontalAnchor {
                                    x: camera.position[0],
                                    z: camera.position[2],
                                };
                                active_anchor = Some(next_anchor);
                                next_anchor
                            }
                        };
                        let ordered_roots = stream.ordered_resident_roots(camera);
                        let reusable = !builds.table_changed
                            && cached_table.as_ref().is_some_and(|cached| {
                                cached.anchor == anchor
                                    && cached.planet_radius == planet_radius
                                    && cached.roots == ordered_roots
                            });
                        let (table, dirty_ranges) = match cached_table.as_ref().filter(|_| reusable)
                        {
                            Some(cached) => (Arc::clone(&cached.table), Some(Vec::new())),
                            None => {
                                let table = Arc::new(stream.page_table_at_anchor(camera, anchor));
                                let dirty = stream.take_dirty_ranges();
                                cached_table = Some(CachedTable {
                                    anchor,
                                    roots: ordered_roots,
                                    planet_radius,
                                    table: Arc::clone(&table),
                                });
                                (table, dirty)
                            }
                        };
                        let geometry = match cached_geometry
                            .as_ref()
                            .filter(|geometry| geometry.matches(&stream.gpu_keys, planet_radius))
                        {
                            Some(geometry) => Arc::clone(geometry),
                            None => {
                                let geometry = stream.cached_reanchor_plan(planet_radius);
                                cached_geometry = Some(Arc::clone(&geometry));
                                geometry
                            }
                        };
                        let table_ms = start.elapsed().as_secs_f64() * 1000.0;
                        Ok(PreparedScene {
                            table,
                            dirty_ranges,
                            settled: no_progress && unresolved_requests == 0,
                            capacity_limited: no_progress && unresolved_requests != 0,
                            unresolved_requests,
                            residency_config: stream.residency.config(),
                            used_payload_units: stream.residency.used_payload_units(),
                            builds,
                            root_count: stream.resident_root_count(),
                            surface_range: stream.surface_elevation_range(),
                            view: request.view,
                            cpu_ms: [prepare_ms, table_ms],
                            geometry,
                            anchor,
                            audit: diagnostics.then(|| Audit {
                                surface_8: stream.audit_surface_pages(&request.view.camera, 8),
                                surface_16: stream.audit_surface_pages(&request.view.camera, 16),
                                page: stream.audited_page,
                                world: Arc::clone(&stream.world),
                            }),
                        })
                    })();
                    let failed = result.is_err();
                    if output.send(result).is_err() || failed {
                        break;
                    }
                }
            })?;
        Ok(Self {
            requests: Some(requests),
            results,
            thread: Some(thread),
            pending: false,
        })
    }

    pub fn is_pending(&self) -> bool {
        self.pending
    }

    /// The requested capacities must already have matching active GPU buffers.
    pub fn request(
        &mut self,
        view: StreamingView,
        feedback: Vec<u32>,
        maximum_jobs: usize,
        feedback_is_current: bool,
        residency_config: ResidencyConfig,
    ) -> Result<()> {
        assert!(
            !self.pending,
            "Only one unpublished terrain batch is allowed"
        );
        self.requests
            .as_ref()
            .expect("Worker is not shut down")
            .send(Request {
                view,
                feedback,
                maximum_jobs,
                feedback_is_current,
                residency_config,
            })
            .map_err(|_| "Terrain worker stopped before receiving feedback")?;
        self.pending = true;
        Ok(())
    }

    pub fn poll(&mut self) -> Result<Option<PreparedScene>> {
        match self.results.try_recv() {
            Ok(result) => {
                self.pending = false;
                result.map(Some)
            }
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => {
                self.pending = false;
                Err("Terrain worker stopped unexpectedly".into())
            }
        }
    }
}

impl Drop for StreamingWorker {
    fn drop(&mut self) {
        // At most one result can exist, so its send cannot block on a full queue.
        // Closing input lets an idle or currently preparing worker finish and exit.
        self.requests.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_data::bytes;

    fn view(camera: Camera) -> StreamingView {
        StreamingView {
            camera,
            framebuffer_generation: 1,
        }
    }

    fn wait(worker: &mut StreamingWorker) -> PreparedScene {
        let start = Instant::now();
        loop {
            if let Some(scene) = worker.poll().unwrap() {
                return scene;
            }
            assert!(start.elapsed().as_secs() < 5, "Worker did not publish");
            thread::yield_now();
        }
    }

    fn full_hierarchy(camera: &Camera) -> (PageStreamer, PageKey, Vec<u32>) {
        let mut stream = PageStreamer::new(World::default(), test_config(256), 64);
        stream.prepare(camera, &[], false, 64).unwrap();
        let horizontal_distance = |key| {
            let bounds = page_bounds(key);
            let x = camera.position[0] / VOXEL_EDGE_LENGTH;
            let z = camera.position[2] / VOXEL_EDGE_LENGTH;
            (x - x.clamp(bounds.minimum.x as f64, bounds.maximum.x as f64)).powi(2)
                + (z - z.clamp(bounds.minimum.z as f64, bounds.maximum.z as f64)).powi(2)
        };
        let (existing, missing) = stream
            .roots
            .iter()
            .filter(|upper| upper.y == 0)
            .flat_map(|upper| {
                let lower = PageKey { y: -1, ..*upper };
                child_page_keys(*upper)
                    .into_iter()
                    .enumerate()
                    .filter(|(ordinal, _)| ordinal & 2 == 0)
                    .map(move |(ordinal, existing)| (existing, child_page_keys(lower)[ordinal | 2]))
            })
            .filter(|(existing, missing)| {
                stream.residency.contains(missing.parent())
                    && matches!(
                        stream.description(*existing, ParentLink::default()).payload,
                        PagePayload::ProceduralHeights { .. }
                    )
                    && matches!(
                        stream.description(*missing, ParentLink::default()).payload,
                        PagePayload::ProceduralHeights { .. }
                    )
            })
            .max_by(|(a, _), (b, _)| horizontal_distance(*a).total_cmp(&horizontal_distance(*b)))
            .unwrap();
        let missing_distance = horizontal_distance(missing);
        assert!(missing_distance > 0.0);
        let mut pages: Vec<_> = stream
            .roots
            .iter()
            .map(|key| stream.description(*key, ParentLink::default()))
            .collect();
        pages.push(stream.description(
            existing,
            ParentLink {
                parent: Some(existing.parent()),
                child_ordinal: existing.child_ordinal() as u8,
            },
        ));
        assert!(matches!(
            pages.last().unwrap().payload,
            PagePayload::ProceduralHeights { .. }
        ));
        assert!(matches!(
            stream.description(missing, ParentLink::default()).payload,
            PagePayload::ProceduralHeights { .. }
        ));
        let mut next_parent = 0;
        while pages.len() < 256 {
            assert!(
                next_parent < pages.len(),
                "Fixture has enough nearer descendants"
            );
            let parent = pages[next_parent].key;
            next_parent += 1;
            if parent.lod == 0 {
                continue;
            }
            for (ordinal, key) in child_page_keys(parent).into_iter().enumerate() {
                if pages.len() == 256 {
                    break;
                }
                // Distance precedes touch age in eviction order. All other
                // descendants must be nearer than this missing shared alias.
                // Its existing alias ties on distance and LOD, then wins on age.
                if horizontal_distance(key) >= missing_distance
                    || pages.iter().any(|page| page.key == key)
                {
                    continue;
                }
                pages.push(stream.description(
                    key,
                    ParentLink {
                        parent: Some(parent),
                        child_ordinal: ordinal as u8,
                    },
                ));
            }
        }
        assert!(stream.residency.publish(&pages));
        stream.residency.take_payload_builds();
        stream.residency.take_payload_moves();
        stream.page_table(camera);
        assert!(!stream.residency.contains(missing));
        let mut feedback = vec![1 << 31; stream.gpu_keys.len()];
        let parent_index = stream
            .gpu_keys
            .iter()
            .position(|key| *key == missing.parent())
            .unwrap();
        feedback[parent_index] |= 1 << missing.child_ordinal();
        (stream, missing, feedback)
    }

    #[test]
    fn exhausted_admission_capacity_does_not_mark_generation_settled() {
        let camera = Camera::new(40.0, 0.0);
        let (stream, missing, feedback) = full_hierarchy(&camera);
        let mut worker = StreamingWorker::new(stream, false).unwrap();
        worker
            .request(view(camera), feedback, 64, true, test_config(256))
            .unwrap();
        let publication = wait(&mut worker);
        assert!(!publication.geometry.keys.contains(&missing));
        assert!(!publication.builds.table_changed);
        assert!(publication.builds.jobs.is_empty());
        assert!(!publication.settled);
        assert!(publication.capacity_limited);
        assert_eq!(publication.unresolved_requests, 1);
    }

    #[test]
    fn metadata_growth_admits_height_alias_without_rebuilding_live_payloads() {
        let camera = Camera::new(40.0, 0.0);
        let (stream, missing, feedback) = full_hierarchy(&camera);
        let expected_units = stream.residency.used_payload_units();
        let previous_offsets: Vec<_> = stream
            .gpu_keys
            .iter()
            .map(|key| {
                (
                    *key,
                    stream.residency.payload_word_offset(*key).unwrap().word(),
                )
            })
            .collect();
        let mut worker = StreamingWorker::new(stream, false).unwrap();
        worker
            .request(view(camera), feedback.clone(), 64, true, test_config(256))
            .unwrap();
        let stalled = wait(&mut worker);
        assert!(stalled.capacity_limited);
        let grown_config = ResidencyConfig {
            payload_slab_capacity: 256,
            ..test_config(512)
        };
        worker
            .request(view(camera), feedback, 64, true, grown_config)
            .unwrap();
        let grown = wait(&mut worker);
        assert_eq!(grown.residency_config.resident_page_capacity, 512);
        assert_eq!(grown.residency_config.payload_slab_capacity, 256);
        assert_eq!(grown.residency_config.request_capacity, 4096);
        assert_eq!(grown.used_payload_units, expected_units);
        assert_eq!(grown.table.len(), 257);
        assert!(grown.geometry.keys.contains(&missing));
        assert!(
            grown.builds.jobs.is_empty(),
            "The admitted height payload already exists"
        );
        assert!(grown.builds.payload_moves.is_empty());
        assert!(grown.builds.table_changed);
        assert!(!grown.settled);
        assert!(!grown.capacity_limited);
        assert_eq!(grown.unresolved_requests, 0);
        for (key, offset) in previous_offsets {
            let index = grown
                .geometry
                .keys
                .iter()
                .position(|candidate| *candidate == key)
                .unwrap();
            assert_eq!(grown.table[index].data[0], offset);
        }
        worker
            .request(
                view(camera),
                vec![0; grown.table.len()],
                64,
                true,
                grown_config,
            )
            .unwrap();
        let settled = wait(&mut worker);
        assert!(settled.settled);
        assert!(!settled.capacity_limited);
        assert_eq!(bytes(&settled.table), bytes(&grown.table));
    }

    #[test]
    fn capacity_growth_preserves_an_unchanged_publication() {
        let camera = Camera::new(40.0, 0.0);
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        worker
            .request(view(camera), vec![], 64, false, test_config(256))
            .unwrap();
        let first = wait(&mut worker);
        worker
            .request(
                view(camera),
                vec![0; first.table.len()],
                64,
                true,
                test_config(256),
            )
            .unwrap();
        let previous = wait(&mut worker);
        worker
            .request(
                view(camera),
                vec![0; previous.table.len()],
                64,
                true,
                test_config(512),
            )
            .unwrap();
        let grown = wait(&mut worker);
        assert_eq!(grown.residency_config.resident_page_capacity, 512);
        assert_eq!(grown.residency_config.payload_slab_capacity, 512);
        assert_eq!(grown.used_payload_units, previous.used_payload_units);
        assert!(grown.settled);
        assert!(grown.table_matches_previous(&previous));
        assert!(Arc::ptr_eq(&grown.geometry, &previous.geometry));
        assert_eq!(bytes(&grown.table), bytes(&previous.table));
        assert!(grown.builds.jobs.is_empty());
        assert!(grown.builds.payload_moves.is_empty());
    }

    #[test]
    fn deferred_or_stale_feedback_cannot_report_capacity_limited() {
        let camera = Camera::new(40.0, 0.0);
        for (maximum_jobs, feedback_is_current) in [(0, true), (64, false)] {
            let (stream, _, feedback) = full_hierarchy(&camera);
            let mut worker = StreamingWorker::new(stream, false).unwrap();
            worker
                .request(
                    view(camera),
                    feedback,
                    maximum_jobs,
                    feedback_is_current,
                    test_config(256),
                )
                .unwrap();
            let publication = wait(&mut worker);
            assert!(!publication.settled);
            assert!(!publication.capacity_limited);
            assert_eq!(publication.unresolved_requests, 1);
        }
    }

    #[test]
    fn worker_rejects_capacity_shrink_before_preparation() {
        let camera = Camera::new(40.0, 0.0);
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        worker
            .request(view(camera), vec![], 64, false, test_config(128))
            .unwrap();
        assert!(worker.results.recv().unwrap().is_err());
    }

    #[test]
    fn generation_view_ignores_rotation_but_rendered_view_does_not() {
        let original = view(Camera::new(40.0, 0.0));
        for [yaw, pitch] in [[1.0, 0.0], [0.0, 0.5], [1.0, 0.5]] {
            let mut rotated = original;
            rotated.camera.yaw = yaw;
            rotated.camera.pitch = pitch;
            assert!(original != rotated);
            assert!(original.same_generation(rotated));
            assert!(rotated.same_generation(original));
        }
    }

    #[test]
    fn generation_view_invalidates_each_position_fov_and_resize_change() {
        let original = view(Camera::new(40.0, 0.0));
        assert!(original.same_generation(original));
        for axis in 0..3 {
            let mut moved = original;
            moved.camera.position[axis] = f64::from_bits(moved.camera.position[axis].to_bits() + 1);
            assert!(!original.same_generation(moved), "Position axis {axis}");
        }
        let mut changed_fov = original;
        changed_fov.camera.fov = f32::from_bits(changed_fov.camera.fov.to_bits() + 1);
        assert!(!original.same_generation(changed_fov));
        let mut resized = original;
        resized.framebuffer_generation += 1;
        assert!(!original.same_generation(resized));

        let mut zero = original;
        zero.camera.position = [0.0; 3];
        zero.camera.fov = 0.0;
        for axis in 0..3 {
            let mut negative_zero = zero;
            negative_zero.camera.position[axis] = -0.0;
            assert!(!zero.same_generation(negative_zero));
        }
        let mut negative_zero_fov = zero;
        negative_zero_fov.camera.fov = -0.0;
        assert!(!zero.same_generation(negative_zero_fov));
    }

    #[test]
    fn publication_reanchors_exactly_like_a_synchronous_table() {
        let camera = Camera::new(600.0, 0.0);
        let mut reference = PageStreamer::new(World::default(), test_config(256), 64);
        reference.prepare(&camera, &[], false, 64).unwrap();
        reference.page_table(&camera);
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        worker
            .request(view(camera), vec![], 64, false, test_config(256))
            .unwrap();
        let mut publication = worker.results.recv().unwrap().unwrap();
        let bounds = logical_bounds_in_metres(publication.geometry.keys[0]);
        let centre = (bounds.minimum + bounds.maximum) * 0.5;
        let mut moved = camera;
        for [x, z] in [
            [camera.position[0] + 123.456, camera.position[2] - 78.901],
            [centre.x, centre.z],
            [centre.x, centre.z + 1.0],
            [centre.x + 1.0, centre.z],
            [-0.0625, 0.0625],
            [1e12, -1e12],
            [-1e12, 1e12],
            [0.0, 0.0],
        ] {
            moved.position[0] = x;
            moved.position[2] = z;
            assert!(publication.reanchor(&moved));
            let expected = reference.page_table(&moved);
            // The worker's root order is fixed at preparation time. Compare by key.
            for (i, key) in publication.geometry.keys.iter().enumerate() {
                let j = reference.gpu_keys.iter().position(|k| k == key).unwrap();
                let mut actual = publication.table[i];
                actual.data[3] = expected[j].data[3];
                assert_eq!(bytes(&[actual]), bytes(&[expected[j]]));
            }
            assert!(!publication.reanchor(&moved));
        }
    }

    #[test]
    fn parallel_publication_reanchoring_is_bit_identical_to_serial() {
        let camera = Camera::new(600.0, 0.0);
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        worker
            .request(view(camera), vec![], 64, false, test_config(256))
            .unwrap();
        let mut publication = wait(&mut worker);
        let original_table = publication.table.clone();
        let original_keys = Arc::clone(&publication.geometry.keys);
        publication.table = Arc::new(
            original_table
                .iter()
                .copied()
                .cycle()
                .take(65_537)
                .collect(),
        );
        let keys: Vec<_> = original_keys.iter().copied().cycle().take(65_537).collect();
        publication.geometry = Arc::new(ReanchorGeometry::new(&keys, EARTH_MEAN_RADIUS));
        let mut serial = (*publication.table).clone();
        let coordinates = WorldCoordinateSystem::default();
        let mut moved = camera;
        for [x, z] in [
            [123.456, -78.901],
            [-0.0625, 0.0625],
            [1e12, -1e12],
            [0.0, 0.0],
        ] {
            moved.position[0] = x;
            moved.position[2] = z;
            let anchor = HorizontalAnchor { x, z };
            for (entry, key) in serial.iter_mut().zip(publication.geometry.keys.iter()) {
                reanchor_page(entry, *key, &coordinates, anchor);
            }
            assert!(publication.reanchor(&moved));
            assert_eq!(bytes(&publication.table), bytes(&serial));
            assert_eq!(publication.anchor, anchor);
            assert!(!publication.reanchor(&moved));
        }
    }

    #[test]
    fn publications_reuse_geometry_for_identical_ordered_keys() {
        let camera = Camera::new(40.0, 0.0);
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        worker
            .request(view(camera), vec![], 64, false, test_config(256))
            .unwrap();
        let first = wait(&mut worker);
        worker
            .request(
                view(camera),
                vec![0; first.table.len()],
                64,
                true,
                test_config(256),
            )
            .unwrap();
        let repeated = wait(&mut worker);
        assert!(Arc::ptr_eq(&first.geometry, &repeated.geometry));
        let mut moved = camera;
        moved.position[1] += 0.125;
        worker
            .request(
                view(moved),
                vec![0; repeated.table.len()],
                64,
                false,
                test_config(256),
            )
            .unwrap();
        let next = wait(&mut worker);
        assert_eq!(
            Arc::ptr_eq(&repeated.geometry, &next.geometry),
            repeated
                .geometry
                .matches(&next.geometry.keys, next.geometry.radius)
        );
    }

    #[test]
    fn publication_reanchoring_retains_the_prepared_planet_radius() {
        let radius = 97.25;
        let camera = Camera::new(40.0, 0.0);
        let stream = || {
            let mut stream = PageStreamer::new(World::default(), test_config(256), 64);
            stream.coordinates = WorldCoordinateSystem::new(radius);
            stream
        };
        let mut reference = stream();
        reference.prepare(&camera, &[], false, 64).unwrap();
        let mut worker = StreamingWorker::new(stream(), false).unwrap();
        worker
            .request(view(camera), vec![], 64, false, test_config(256))
            .unwrap();
        let mut publication = wait(&mut worker);
        assert_eq!(publication.geometry.radius, radius);
        let mut moved = camera;
        moved.position[0] += 0.125;
        moved.position[2] -= 0.0625;
        assert!(publication.reanchor(&moved));
        let expected = reference.page_table(&moved);
        for (i, key) in publication.geometry.keys.iter().enumerate() {
            let index = reference.gpu_keys.iter().position(|p| p == key).unwrap();
            assert_eq!(
                bytes(&publication.table[i..i + 1]),
                bytes(&expected[index..index + 1])
            );
        }
    }

    #[test]
    #[ignore = "bounded grouped publication CPU timing; run with --release --ignored --nocapture"]
    fn grouped_publication_reanchoring_cost() {
        for count in [101_800, 300_000] {
            let camera = Camera::new(40.0, 0.0);
            let mut stream = PageStreamer::new(World::default(), test_config(count), 2048);
            stream.prepare(&camera, &[], false, 2048).unwrap();
            let mut keys = stream.roots.clone();
            let mut parent = 0;
            while keys.len() < count {
                for child in child_page_keys(keys[parent]) {
                    if keys.len() == count {
                        break;
                    }
                    keys.push(child);
                }
                parent += 1;
            }
            keys.sort_unstable();
            drop(stream);
            let start = Instant::now();
            let geometry = Arc::new(ReanchorGeometry::new(&keys, EARTH_MEAN_RADIUS));
            let build_ms = start.elapsed().as_secs_f64() * 1000.0;
            assert!(geometry.plan_bytes() > 0);
            let scalar = geometry.without_groups();
            let mut publication = PreparedScene {
                table: Arc::new(vec![GpuPageEntry::default(); count]),
                dirty_ranges: None,
                builds: PageBuilds {
                    jobs: vec![],
                    edits: vec![],
                    payload_moves: vec![],
                    table_changed: false,
                },
                root_count: 0,
                surface_range: [0.0; 2],
                view: view(camera),
                settled: true,
                capacity_limited: false,
                unresolved_requests: 0,
                residency_config: test_config(count),
                used_payload_units: 0,
                cpu_ms: [0.0; 2],
                audit: None,
                geometry,
                anchor: HorizontalAnchor {
                    x: camera.position[0],
                    z: camera.position[2],
                },
            };
            let mut reference = (*publication.table).clone();
            let mut serial = reference.clone();
            let coordinates = WorldCoordinateSystem::default();
            let mut scalar_times = Vec::new();
            let mut serial_times = Vec::new();
            let mut grouped_times = Vec::new();
            let mut moved = camera;
            for iteration in 0..18 {
                moved.position[0] += 0.125;
                moved.position[2] -= 0.0625;
                let anchor = HorizontalAnchor {
                    x: moved.position[0],
                    z: moved.position[2],
                };
                for grouped in [iteration % 2 == 0, iteration % 2 != 0] {
                    let start = Instant::now();
                    if grouped {
                        publication.reanchor(&moved);
                        if iteration >= 3 {
                            grouped_times.push(start.elapsed().as_secs_f64() * 1000.0);
                        }
                    } else {
                        scalar.reanchor(&mut reference, anchor);
                        if iteration >= 3 {
                            scalar_times.push(start.elapsed().as_secs_f64() * 1000.0);
                        }
                    }
                }
                let start = Instant::now();
                for (entry, key) in serial.iter_mut().zip(&keys) {
                    reanchor_page(entry, *key, &coordinates, anchor);
                }
                if iteration >= 3 {
                    serial_times.push(start.elapsed().as_secs_f64() * 1000.0);
                }
                assert_eq!(bytes(&publication.table), bytes(&reference));
                assert_eq!(bytes(&publication.table), bytes(&serial));
            }
            for times in [&mut scalar_times, &mut grouped_times, &mut serial_times] {
                times.sort_by(f64::total_cmp);
            }
            eprintln!(
                "Grouped publication: {} pages, plan {:.3} ms, plan {} bytes, scratch {} bytes, serial {:.3} ms, current threads {:.3} ms, grouped {:.3} ms, full-byte equality at 18 anchors",
                count,
                build_ms,
                publication.geometry.plan_bytes(),
                publication.geometry.scratch_bytes(),
                serial_times[7],
                scalar_times[7],
                grouped_times[7]
            );
        }
    }

    #[test]
    #[ignore = "bounded full-size reanchoring timing; run with --release --ignored --nocapture"]
    fn loaded_publication_reanchoring_cost() {
        let count = 201_148;
        let root = PageKey {
            lod: 6,
            x: -1,
            y: 0,
            z: -1,
        };
        let mut pages = vec![ResidentPageDescription {
            payload: PagePayload::ColumnMasks,
            key: root,
            revision: 1,
            child_revisions: [1; 8],
            parent: ParentLink::default(),
        }];
        let mut next_parent = 0;
        while pages.len() < count {
            let parent = pages[next_parent].key;
            for (ordinal, key) in child_page_keys(parent).into_iter().enumerate() {
                if pages.len() == count {
                    break;
                }
                pages.push(ResidentPageDescription {
                    payload: PagePayload::ColumnMasks,
                    key,
                    revision: 1,
                    child_revisions: [1; 8],
                    parent: ParentLink {
                        parent: Some(parent),
                        child_ordinal: ordinal as u8,
                    },
                });
            }
            next_parent += 1;
        }
        let mut stream = PageStreamer::new(World::default(), test_config(count), 2048);
        assert!(stream.residency.publish(&pages));
        stream.roots = vec![root];
        let mut camera = Camera::new(40.0, 0.0);
        let mut publication = PreparedScene {
            table: Arc::new(stream.page_table(&camera)),
            dirty_ranges: None,
            builds: PageBuilds {
                jobs: vec![],
                edits: vec![],
                payload_moves: vec![],
                table_changed: false,
            },
            root_count: stream.roots.len(),
            surface_range: stream.surface_elevation_range(),
            view: view(camera),
            settled: true,
            capacity_limited: false,
            unresolved_requests: 0,
            residency_config: stream.residency.config(),
            used_payload_units: stream.residency.used_payload_units(),
            cpu_ms: [0.0; 2],
            audit: None,
            geometry: Arc::new(ReanchorGeometry::new(&stream.gpu_keys, EARTH_MEAN_RADIUS)),
            anchor: HorizontalAnchor {
                x: camera.position[0],
                z: camera.position[2],
            },
        };
        let full_table = (*publication.table).clone();
        let full_keys = Arc::clone(&publication.geometry.keys);
        for count in [8192, 32_768, 65_537, count] {
            publication.table = Arc::new(full_table[..count].to_vec());
            publication.geometry = Arc::new(ReanchorGeometry::new(
                &full_keys[..count],
                EARTH_MEAN_RADIUS,
            ));
            let mut times = Vec::new();
            let mut serial_times = Vec::new();
            let mut serial = (*publication.table).clone();
            let coordinates = WorldCoordinateSystem::default();
            for iteration in 0..12 {
                camera.position[0] += 0.125;
                camera.position[2] -= 0.0625;
                let anchor = HorizontalAnchor {
                    x: camera.position[0],
                    z: camera.position[2],
                };
                // Alternate order to avoid assigning every cold run to one path.
                for parallel in [iteration % 2 == 0, iteration % 2 != 0] {
                    let start = Instant::now();
                    if parallel {
                        assert!(publication.reanchor(&camera));
                        std::hint::black_box(&publication.table);
                        times.push(start.elapsed().as_secs_f64() * 1000.0);
                    } else {
                        for (entry, key) in serial.iter_mut().zip(publication.geometry.keys.iter())
                        {
                            reanchor_page(entry, *key, &coordinates, anchor);
                        }
                        std::hint::black_box(&serial);
                        serial_times.push(start.elapsed().as_secs_f64() * 1000.0);
                    }
                }
                assert_eq!(bytes(&publication.table), bytes(&serial));
            }
            times.sort_by(f64::total_cmp);
            serial_times.sort_by(f64::total_cmp);
            eprintln!(
                "Loaded publication reanchoring: parallel median {:.3} ms, serial median {:.3} ms, {} pages",
                (times[5] + times[6]) * 0.5,
                (serial_times[5] + serial_times[6]) * 0.5,
                count
            );
        }
    }

    #[test]
    fn dropping_worker_with_an_unconsumed_publication_does_not_block() {
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        worker
            .request(
                view(Camera::new(600.0, 0.0)),
                vec![],
                64,
                false,
                test_config(256),
            )
            .unwrap();
        drop(worker);
    }

    #[test]
    fn background_publications_match_serial_slot_reuse_and_feedback() {
        let mut camera = Camera::new(600.0, 0.0);
        let mut reference = PageStreamer::new(World::default(), test_config(96), 32);
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(96), 32),
            false,
        )
        .unwrap();
        let mut feedback = Vec::new();
        for generation in 0..20 {
            camera.position[0] += generation as f64;
            worker
                .request(view(camera), feedback.clone(), 32, false, test_config(96))
                .unwrap();
            assert!(worker.is_pending());
            let builds = reference.prepare(&camera, &feedback, false, 32).unwrap();
            let actual = wait(&mut worker);
            let expected = reference.page_table_at_anchor(&camera, actual.anchor);
            assert!(
                (camera.position[0] - actual.anchor.x)
                    .hypot(camera.position[2] - actual.anchor.z)
                    < LAZY_REANCHOR_DISTANCE_METRES
            );
            assert!(!worker.is_pending());
            assert_eq!(bytes(&actual.table), bytes(&expected));
            assert_eq!(bytes(&actual.builds.jobs), bytes(&builds.jobs));
            assert_eq!(bytes(&actual.builds.edits), bytes(&builds.edits));
            feedback = actual
                .table
                .iter()
                .map(|p| (1 << 31) | if p.data[1] > 0 { 255 } else { 0 })
                .collect();
        }
    }

    #[test]
    fn unchanged_publications_match_serial_tables_across_view_and_hierarchy_changes() {
        let mut camera = Camera::new(40.0, 0.0);
        let mut reference = PageStreamer::new(World::default(), test_config(256), 64);
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        let mut feedback = Vec::new();
        let mut unchanged = 0;
        let mut changed = 0;
        for iteration in 0..10 {
            match iteration {
                2 => {
                    camera.yaw = std::f32::consts::PI;
                    camera.pitch = 1.5;
                }
                4 => camera.position[1] = 0.0,
                5 => camera.position[0] += 0.125,
                _ => {}
            }
            let current_view = StreamingView {
                camera,
                framebuffer_generation: if iteration < 3 { 1 } else { 2 },
            };
            let feedback_is_current = iteration != 3;
            worker
                .request(
                    current_view,
                    feedback.clone(),
                    64,
                    feedback_is_current,
                    test_config(256),
                )
                .unwrap();
            let builds = reference.prepare(&camera, &feedback, false, 64).unwrap();
            let actual = wait(&mut worker);
            let expected = reference.page_table_at_anchor(&camera, actual.anchor);
            assert_eq!(bytes(&actual.table), bytes(&expected));
            assert_eq!(actual.geometry.keys.as_ref(), reference.gpu_keys);
            assert!(actual.view == current_view);
            assert_eq!(actual.builds.table_changed, builds.table_changed);
            assert_eq!(bytes(&actual.builds.jobs), bytes(&builds.jobs));
            assert_eq!(actual.builds.payload_moves, builds.payload_moves);
            assert_eq!(
                actual.settled,
                feedback_is_current
                    && !builds.table_changed
                    && builds.jobs.is_empty()
                    && reference.residency.request_count() == 0
                    && actual.unresolved_requests == 0
            );
            if builds.table_changed {
                changed += 1;
            } else {
                unchanged += 1;
            }
            feedback = actual
                .table
                .iter()
                .map(|page| {
                    if iteration >= 6 && page.data[1] > 0 {
                        (1 << 31) | 255
                    } else {
                        0
                    }
                })
                .collect();
        }
        assert!(unchanged >= 4);
        assert!(changed >= 2);
    }

    #[test]
    fn table_matching_rejects_previous_render_reanchoring_and_height_changes() {
        let camera = Camera::new(40.0, 0.0);
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        worker
            .request(view(camera), vec![], 64, false, test_config(256))
            .unwrap();
        let mut previous = wait(&mut worker);
        let mut turned = camera;
        turned.yaw = std::f32::consts::PI;
        turned.pitch = 1.5;
        worker
            .request(
                view(turned),
                vec![0; previous.table.len()],
                64,
                true,
                test_config(256),
            )
            .unwrap();
        let next = wait(&mut worker);
        assert!(next.table_matches_previous(&previous));
        assert_eq!(bytes(&next.table), bytes(&previous.table));

        let mut moved = camera;
        moved.position[0] += 1.0;
        moved.position[2] -= 1.0;
        assert!(previous.reanchor(&moved));
        assert!(!next.table_matches_previous(&previous));
        assert_ne!(bytes(&next.table), bytes(&previous.table));
        assert!(previous.reanchor(&camera));
        assert!(next.table_matches_previous(&previous));
        assert_eq!(bytes(&next.table), bytes(&previous.table));

        let mut lowered = camera;
        lowered.position[1] = 0.0;
        worker
            .request(
                view(lowered),
                vec![0; next.table.len()],
                64,
                true,
                test_config(256),
            )
            .unwrap();
        let lower = wait(&mut worker);
        assert!(!lower.builds.table_changed);
        assert!(!lower.table_matches_previous(&next));
        assert_ne!(
            lower.geometry.keys, next.geometry.keys,
            "Height changes root ordering"
        );
    }

    #[test]
    #[ignore = "bounded unchanged worker table timing; run with --release --ignored --nocapture"]
    fn unchanged_worker_page_table_cost() {
        let count = 101_800;
        let camera = Camera::new(40.0, 0.0);
        let mut stream = PageStreamer::new(World::default(), test_config(count), 2048);
        stream.prepare(&camera, &[], false, 2048).unwrap();
        let mut pages: Vec<_> = stream
            .roots
            .iter()
            .map(|key| stream.description(*key, ParentLink::default()))
            .collect();
        let mut next_parent = 0;
        while pages.len() < count {
            let parent = pages[next_parent].key;
            for (ordinal, key) in child_page_keys(parent).into_iter().enumerate() {
                if pages.len() == count {
                    break;
                }
                pages.push(stream.description(
                    key,
                    ParentLink {
                        parent: Some(parent),
                        child_ordinal: ordinal as u8,
                    },
                ));
            }
            next_parent += 1;
        }
        assert!(stream.residency.publish(&pages));
        stream.residency.take_payload_builds();
        let expected = stream.page_table(&camera);
        let mut rebuild_times = Vec::new();
        for _ in 0..12 {
            let start = Instant::now();
            let reference = stream.page_table(&camera);
            rebuild_times.push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(bytes(&reference), bytes(&expected));
        }
        let mut moving_rebuild_times = Vec::new();
        let mut moved = camera;
        let mut moved_reference = Vec::new();
        for _ in 0..12 {
            moved.position[0] += 0.125;
            moved.position[2] -= 0.0625;
            let start = Instant::now();
            moved_reference = stream.page_table(&moved);
            moving_rebuild_times.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        stream.page_table(&camera);
        let mut worker = StreamingWorker::new(stream, false).unwrap();
        worker
            .request(view(camera), vec![0; count], 2048, true, test_config(count))
            .unwrap();
        let first = wait(&mut worker);
        assert_eq!(bytes(&first.table), bytes(&expected));
        let cold_table_ms = first.cpu_ms[1];
        let mut times = Vec::new();
        for _ in 0..12 {
            worker
                .request(view(camera), vec![0; count], 2048, true, test_config(count))
                .unwrap();
            let publication = wait(&mut worker);
            assert!(!publication.builds.table_changed);
            assert!(publication.builds.jobs.is_empty());
            assert_eq!(bytes(&publication.table), bytes(&expected));
            times.push(publication.cpu_ms[1]);
        }
        times.sort_by(f64::total_cmp);
        let mut moving_times = Vec::new();
        let mut moved = camera;
        for iteration in 0..12 {
            moved.position[0] += 0.125;
            moved.position[2] -= 0.0625;
            worker
                .request(view(moved), vec![0; count], 2048, true, test_config(count))
                .unwrap();
            let publication = wait(&mut worker);
            assert!(!publication.builds.table_changed);
            assert!(publication.builds.jobs.is_empty());
            moving_times.push(publication.cpu_ms[1]);
            if iteration == 11 {
                // Moves under LAZY_REANCHOR_DISTANCE_METRES retain the initial anchor.
                assert_eq!(bytes(&publication.table), bytes(&expected));
            }
        }
        // Moving past LAZY_REANCHOR_DISTANCE_METRES reanchors to the new camera position.
        moved.position[0] += LAZY_REANCHOR_DISTANCE_METRES;
        let _ = moved_reference;
        worker
            .request(view(moved), vec![0; count], 2048, true, test_config(count))
            .unwrap();
        let reanchored_pub = wait(&mut worker);
        assert!(
            (moved.position[0] - reanchored_pub.anchor.x)
                .hypot(moved.position[2] - reanchored_pub.anchor.z)
                < LAZY_REANCHOR_DISTANCE_METRES
        );
        rebuild_times.sort_by(f64::total_cmp);
        moving_rebuild_times.sort_by(f64::total_cmp);
        moving_times.sort_by(f64::total_cmp);
        eprintln!(
            "Unchanged worker table: cache cold {:.3} ms, cached median {:.3} ms, rebuild median {:.3} ms, {} pages",
            cold_table_ms,
            (times[5] + times[6]) * 0.5,
            (rebuild_times[5] + rebuild_times[6]) * 0.5,
            count
        );
        eprintln!(
            "Moving worker table: cache miss median {:.3} ms, rebuild median {:.3} ms, {} pages",
            (moving_times[5] + moving_times[6]) * 0.5,
            (moving_rebuild_times[5] + moving_rebuild_times[6]) * 0.5,
            count
        );
    }

    #[test]
    #[ignore = "bounded admission table measurement; run with --release --ignored --nocapture"]
    fn dense_table_admission_patch_cost() {
        use std::{collections::HashMap, ops::Range};

        fn geometry_fields(page: &GpuPageEntry) -> [[u32; 4]; 6] {
            [
                page.centre_and_curvature_error.map(f32::to_bits),
                page.x_axis_and_half_extent.map(f32::to_bits),
                page.y_axis_and_half_extent.map(f32::to_bits),
                page.z_axis_and_half_extent.map(f32::to_bits),
                page.metrics.map(f32::to_bits),
                page.logical_bounds.map(f32::to_bits),
            ]
        }

        fn word_changed_bytes(old: u32, next: u32) -> usize {
            old.to_ne_bytes()
                .into_iter()
                .zip(next.to_ne_bytes())
                .filter(|(old, next)| old != next)
                .count()
        }

        let count = 101_800;
        let capacity = count + 64;
        let camera = Camera::new(40.0, 0.0);
        let mut stream = PageStreamer::new(World::default(), test_config(capacity), 2048);
        stream.prepare(&camera, &[], false, 2048).unwrap();
        let roots = stream.roots.clone();
        let mut pages: Vec<_> = roots
            .iter()
            .map(|key| stream.description(*key, ParentLink::default()))
            .collect();
        let mut next_parent = 0;
        while pages.len() < count {
            assert!(next_parent < pages.len(), "Fixture has enough descendants");
            let parent = pages[next_parent].key;
            next_parent += 1;
            if parent.lod == 0 {
                continue;
            }
            for (ordinal, key) in child_page_keys(parent).into_iter().enumerate() {
                if pages.len() == count {
                    break;
                }
                pages.push(stream.description(
                    key,
                    ParentLink {
                        parent: Some(parent),
                        child_ordinal: ordinal as u8,
                    },
                ));
            }
        }
        assert!(stream.residency.publish(&pages));
        stream.residency.take_payload_builds();
        stream.residency.take_payload_moves();
        // CPU image of a fresh, zero-initialized upload buffer after this table
        // has been published. No mapped-memory or GPU throughput is measured.
        let mut uploaded = stream.page_table(&camera);
        let mut uploaded_keys = stream.gpu_keys.clone();
        assert_eq!(uploaded.len(), count);

        for admission_count in [1, 32] {
            let mut feedback = vec![0; uploaded.len()];
            let mut requested = Vec::with_capacity(admission_count);
            for (index, parent) in uploaded_keys.iter().enumerate() {
                if parent.lod == 0
                    || uploaded[index].data[2] & ((1 << 1) | (1 << 2) | (1 << 4)) != 0
                    || uploaded[index].data[2] & layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32
                        == 0
                {
                    continue;
                }
                for (ordinal, child) in child_page_keys(*parent).into_iter().enumerate() {
                    if stream.residency.contains(child) {
                        continue;
                    }
                    feedback[index] |= 1 << ordinal;
                    requested.push(child);
                    if requested.len() == admission_count {
                        break;
                    }
                }
                if requested.len() == admission_count {
                    break;
                }
            }
            assert_eq!(requested.len(), admission_count);
            let previous_count = uploaded.len();
            let start = Instant::now();
            let builds = stream
                .prepare(&camera, &feedback, false, admission_count)
                .unwrap();
            let prepare_ms = start.elapsed().as_secs_f64() * 1000.0;
            assert!(builds.table_changed);
            assert!(requested.iter().all(|key| stream.residency.contains(*key)));
            assert_eq!(
                stream.residency.resident_count(),
                previous_count + admission_count
            );
            assert_eq!(stream.roots, roots);
            assert!(stream.residency.page_table_is_revision_consistent());

            let start = Instant::now();
            let next = stream.page_table(&camera);
            let rebuild_ms = start.elapsed().as_secs_f64() * 1000.0;
            let next_keys = stream.gpu_keys.clone();
            assert_eq!(next.len(), previous_count + admission_count);
            assert_eq!(next_keys.len(), next.len());
            assert_eq!(
                &uploaded_keys[..roots.len()],
                &next_keys[..roots.len()],
                "Root traversal order must remain fixed"
            );
            for (index, (key, entry)) in next_keys.iter().zip(&next).enumerate() {
                let parent = entry.data[3];
                if parent != INVALID_PAGE {
                    assert!((parent as usize) < next.len());
                    assert_eq!(next_keys[parent as usize], key.parent());
                    assert_eq!(next[parent as usize].data[1], entry.data[1] + 1);
                }
                for (ordinal, child) in entry
                    .child_indices_0_to_3
                    .iter()
                    .chain(&entry.child_indices_4_to_7)
                    .enumerate()
                {
                    if *child != INVALID_PAGE {
                        assert!((*child as usize) < next.len());
                        assert_eq!(next_keys[*child as usize], child_page_keys(*key)[ordinal]);
                        assert_eq!(next[*child as usize].data[3], index as u32);
                    }
                }
            }

            let start = Instant::now();
            let old_indices: HashMap<_, _> = uploaded_keys
                .iter()
                .enumerate()
                .map(|(index, key)| (*key, index))
                .collect();
            let zero = GpuPageEntry::default();
            let mut ranges: Vec<Range<usize>> = Vec::new();
            let mut changed_records = 0;
            let mut exact_changed_bytes = 0;
            let mut link_changed_bytes = 0;
            let mut moved_keys = 0;
            let mut geometry_changed_at_index = 0;
            let mut geometry_changed_for_key = 0;
            let mut links_changed_for_key = 0;
            let mut reachable_changed_at_index = 0;
            let mut reachable_changed_for_key = 0;
            let mut relocated_keys = 0;
            let reachable = layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32;
            for (index, (key, entry)) in next_keys.iter().zip(&next).enumerate() {
                let old = uploaded.get(index).unwrap_or(&zero);
                let old_bytes = bytes(std::slice::from_ref(old));
                let next_bytes = bytes(std::slice::from_ref(entry));
                if index >= uploaded.len() || old_bytes != next_bytes {
                    changed_records += 1;
                    match ranges.last_mut() {
                        Some(range) if range.end == index => range.end += 1,
                        _ => ranges.push(index..index + 1),
                    }
                }
                exact_changed_bytes += old_bytes
                    .iter()
                    .zip(next_bytes)
                    .filter(|(old, next)| old != next)
                    .count();
                // Parent is data[3]; the two named child arrays hold eight links.
                // Geometry uses named fields above, not a guessed byte prefix.
                link_changed_bytes += word_changed_bytes(old.data[3], entry.data[3]);
                for (old, next) in old
                    .child_indices_0_to_3
                    .iter()
                    .chain(&old.child_indices_4_to_7)
                    .zip(
                        entry
                            .child_indices_0_to_3
                            .iter()
                            .chain(&entry.child_indices_4_to_7),
                    )
                {
                    link_changed_bytes += word_changed_bytes(*old, *next);
                }
                if index < uploaded.len() {
                    geometry_changed_at_index +=
                        usize::from(geometry_fields(old) != geometry_fields(entry));
                    reachable_changed_at_index +=
                        usize::from((old.data[2] ^ entry.data[2]) & reachable != 0);
                }
                if let Some(&old_index) = old_indices.get(key) {
                    let old = &uploaded[old_index];
                    moved_keys += usize::from(old_index != index);
                    geometry_changed_for_key +=
                        usize::from(geometry_fields(old) != geometry_fields(entry));
                    links_changed_for_key += usize::from(
                        old.data[3] != entry.data[3]
                            || old.child_indices_0_to_3 != entry.child_indices_0_to_3
                            || old.child_indices_4_to_7 != entry.child_indices_4_to_7,
                    );
                    reachable_changed_for_key +=
                        usize::from((old.data[2] ^ entry.data[2]) & reachable != 0);
                    relocated_keys += usize::from(old.data[0] != entry.data[0]);
                }
            }
            let diff_ms = start.elapsed().as_secs_f64() * 1000.0;
            assert!(
                uploaded_keys
                    .iter()
                    .all(|key| stream.residency.contains(*key))
            );
            assert_eq!(
                geometry_changed_for_key, 0,
                "Fixed-anchor admission does not change old geometry"
            );
            assert_eq!(
                ranges.iter().map(|range| range.len()).sum::<usize>(),
                changed_records
            );

            let start = Instant::now();
            let mut reconstructed = uploaded.clone();
            reconstructed.resize(next.len(), GpuPageEntry::default());
            for range in &ranges {
                reconstructed[range.clone()].copy_from_slice(&next[range.clone()]);
            }
            assert_eq!(bytes(&reconstructed), bytes(&next));
            let patch_ms = start.elapsed().as_secs_f64() * 1000.0;
            let moves = builds.payload_moves.iter().flatten();
            let relocation_count = moves.clone().count();
            let relocated_words = moves
                .map(|movement| movement.word_count as u64)
                .sum::<u64>();
            eprintln!(
                "Dense admission: admitted {admission_count}, pages {} -> {}, jobs {}, roots unchanged {}, moved keys {moved_keys}, changed records {changed_records}, dirty runs {}, full table bytes {}, record-range bytes {}, exact changed bytes {exact_changed_bytes}, parent/child link changed bytes {link_changed_bytes}, new record bytes {}, geometry changes dense/key {geometry_changed_at_index}/{geometry_changed_for_key}, link changes by key {links_changed_for_key}, reachability changes dense/key {reachable_changed_at_index}/{reachable_changed_for_key}, relocated keys {relocated_keys}, payload moves {relocation_count}/{relocated_words} words, prepare {prepare_ms:.3} ms, rebuild {rebuild_ms:.3} ms, diff {diff_ms:.3} ms, reconstruction {patch_ms:.3} ms",
                previous_count,
                next.len(),
                builds.jobs.len(),
                roots.len(),
                ranges.len(),
                std::mem::size_of_val(next.as_slice()),
                changed_records * std::mem::size_of::<GpuPageEntry>(),
                admission_count * std::mem::size_of::<GpuPageEntry>(),
            );
            uploaded = next;
            uploaded_keys = next_keys;
        }
    }

    #[test]
    fn rotated_view_feedback_can_mark_generation_settled() {
        let original = view(Camera::new(600.0, 0.0));
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        worker
            .request(original, vec![], 64, false, test_config(256))
            .unwrap();
        let first = wait(&mut worker);
        assert!(!first.settled);
        let mut rotated = original;
        rotated.camera.look(100.0, 50.0);
        worker
            .request(
                rotated,
                vec![0; first.table.len()],
                64,
                original.same_generation(rotated),
                test_config(256),
            )
            .unwrap();
        assert!(wait(&mut worker).settled);
    }

    #[test]
    fn stale_view_feedback_cannot_mark_generation_settled() {
        let camera = Camera::new(600.0, 0.0);
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        worker
            .request(view(camera), vec![], 64, false, test_config(256))
            .unwrap();
        let first = wait(&mut worker);
        assert!(!first.settled);
        let resized = StreamingView {
            camera,
            framebuffer_generation: 2,
        };
        worker
            .request(
                resized,
                vec![0; first.table.len()],
                64,
                false,
                test_config(256),
            )
            .unwrap();
        let stale = wait(&mut worker);
        assert!(stale.builds.jobs.is_empty());
        assert!(!stale.settled);
        worker
            .request(
                resized,
                vec![0; stale.table.len()],
                64,
                true,
                test_config(256),
            )
            .unwrap();
        assert!(wait(&mut worker).settled);
    }

    #[test]
    fn cached_height_alias_admission_requires_another_feedback_frame() {
        let camera = Camera::new(40.0, 0.0);
        let mut stream = PageStreamer::new(World::default(), test_config(256), 64);
        stream.prepare(&camera, &[], false, 64).unwrap();
        let upper = *stream.roots.iter().find(|key| key.y == 0).unwrap();
        let lower = PageKey { y: -1, ..upper };
        assert!(stream.residency.contains(lower));
        let existing = child_page_keys(upper)[0];
        let joining = child_page_keys(lower)[2];
        let description = stream.description(
            existing,
            ParentLink {
                parent: Some(upper),
                child_ordinal: 0,
            },
        );
        assert!(matches!(
            description.payload,
            PagePayload::ProceduralHeights { .. }
        ));
        assert!(stream.residency.publish(&[description]));
        assert_eq!(stream.residency.take_payload_builds().len(), 1);
        let previous = stream.page_table(&camera);
        let mut feedback = vec![0; previous.len()];
        let parent_index = stream
            .gpu_keys
            .iter()
            .position(|key| *key == lower)
            .unwrap();
        feedback[parent_index] = 1 << 2;
        let mut worker = StreamingWorker::new(stream, false).unwrap();
        worker
            .request(view(camera), feedback, 64, true, test_config(256))
            .unwrap();
        let publication = wait(&mut worker);
        assert!(publication.geometry.keys.contains(&joining));
        assert_eq!(publication.table.len(), previous.len() + 1);
        assert!(publication.builds.jobs.is_empty());
        assert!(publication.builds.table_changed);
        assert!(!publication.settled);
        worker
            .request(
                view(camera),
                vec![0; publication.table.len()],
                64,
                true,
                test_config(256),
            )
            .unwrap();
        assert!(wait(&mut worker).settled);
    }
}
