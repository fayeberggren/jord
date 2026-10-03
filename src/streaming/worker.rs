use super::*;
use std::{
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread::{self, JoinHandle},
    time::Instant,
};

struct Request {
    view: StreamingView,
    feedback: Vec<u32>,
    maximum_jobs: usize,
    feedback_is_current: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct StreamingView {
    pub camera: Camera,
    pub framebuffer_generation: u64,
}

/// A table, payload moves, and builds are published together.
/// Preparing the next table never writes GPU-visible memory.
pub(crate) struct PreparedScene {
    pub table: Vec<GpuPageEntry>,
    pub builds: PageBuilds,
    pub root_count: usize,
    pub surface_range: [f32; 2],
    pub view: StreamingView,
    pub settled: bool,
    pub cpu_ms: [f64; 2],
    pub audit: Option<Audit>,
    keys: Vec<PageKey>,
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
            && self.view.camera.position == previous.view.camera.position
            && self.anchor == previous.anchor
    }

    pub fn reanchor(&mut self, camera: &Camera) -> bool {
        let anchor = HorizontalAnchor {
            x: camera.position[0],
            z: camera.position[2],
        };
        if self.anchor == anchor {
            return false;
        }
        let coordinates = WorldCoordinateSystem::default();
        const MINIMUM_PAGES_PER_WORKER: usize = 16_384;
        let maximum_workers = if self.table.len() < 2 * MINIMUM_PAGES_PER_WORKER {
            1
        } else {
            thread::available_parallelism().map_or(1, |count| count.get().min(4))
        };
        let workers = (self.table.len() / MINIMUM_PAGES_PER_WORKER).clamp(1, maximum_workers);
        if workers == 1 {
            for (entry, key) in self.table.iter_mut().zip(&self.keys) {
                reanchor_page(entry, *key, &coordinates, anchor);
            }
        } else {
            let chunk_size = self.table.len().div_ceil(workers);
            thread::scope(|scope| {
                let mut chunks = self
                    .table
                    .chunks_mut(chunk_size)
                    .zip(self.keys.chunks(chunk_size));
                let (caller_entries, caller_keys) = chunks.next().unwrap();
                for (entries, keys) in chunks {
                    let coordinates = &coordinates;
                    scope.spawn(move || {
                        for (entry, key) in entries.iter_mut().zip(keys) {
                            reanchor_page(entry, *key, coordinates, anchor);
                        }
                    });
                }
                for (entry, key) in caller_entries.iter_mut().zip(caller_keys) {
                    reanchor_page(entry, *key, &coordinates, anchor);
                }
            });
        }
        self.anchor = anchor;
        true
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
                while let Ok(request) = input.recv() {
                    let result = (|| {
                        let start = Instant::now();
                        let builds = stream.prepare(
                            &request.view.camera,
                            &request.feedback,
                            diagnostics,
                            request.maximum_jobs,
                        )?;
                        let prepare_ms = start.elapsed().as_secs_f64() * 1000.0;
                        let start = Instant::now();
                        let table = stream.page_table(&request.view.camera);
                        let table_ms = start.elapsed().as_secs_f64() * 1000.0;
                        Ok(PreparedScene {
                            table,
                            settled: request.feedback_is_current
                                && !builds.table_changed
                                && builds.jobs.is_empty()
                                && stream.residency.request_count() == 0,
                            builds,
                            root_count: stream.roots.len(),
                            surface_range: stream.surface_elevation_range(),
                            view: request.view,
                            cpu_ms: [prepare_ms, table_ms],
                            keys: stream.gpu_keys.clone(),
                            anchor: HorizontalAnchor {
                                x: request.view.camera.position[0],
                                z: request.view.camera.position[2],
                            },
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

    pub fn request(
        &mut self,
        view: StreamingView,
        feedback: Vec<u32>,
        maximum_jobs: usize,
        feedback_is_current: bool,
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
            Err(TryRecvError::Disconnected) => Err("Terrain worker stopped unexpectedly".into()),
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
        worker.request(view(camera), vec![], 64, false).unwrap();
        let mut publication = worker.results.recv().unwrap().unwrap();
        let bounds = logical_bounds_in_metres(publication.keys[0]);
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
            for (i, key) in publication.keys.iter().enumerate() {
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
        worker.request(view(camera), vec![], 64, false).unwrap();
        let mut publication = wait(&mut worker);
        let original_table = publication.table.clone();
        let original_keys = publication.keys.clone();
        publication.table = original_table
            .iter()
            .copied()
            .cycle()
            .take(65_537)
            .collect();
        publication.keys = original_keys.iter().copied().cycle().take(65_537).collect();
        let mut serial = publication.table.clone();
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
            for (entry, key) in serial.iter_mut().zip(&publication.keys) {
                reanchor_page(entry, *key, &coordinates, anchor);
            }
            assert!(publication.reanchor(&moved));
            assert_eq!(bytes(&publication.table), bytes(&serial));
            assert_eq!(publication.anchor, anchor);
            assert!(!publication.reanchor(&moved));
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
            table: stream.page_table(&camera),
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
            cpu_ms: [0.0; 2],
            audit: None,
            keys: stream.gpu_keys.clone(),
            anchor: HorizontalAnchor {
                x: camera.position[0],
                z: camera.position[2],
            },
        };
        let full_table = publication.table.clone();
        let full_keys = publication.keys.clone();
        for count in [8192, 32_768, 65_537, count] {
            publication.table = full_table[..count].to_vec();
            publication.keys = full_keys[..count].to_vec();
            let mut times = Vec::new();
            let mut serial_times = Vec::new();
            let mut serial = publication.table.clone();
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
                        for (entry, key) in serial.iter_mut().zip(&publication.keys) {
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
            .request(view(Camera::new(600.0, 0.0)), vec![], 64, false)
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
                .request(view(camera), feedback.clone(), 32, false)
                .unwrap();
            assert!(worker.is_pending());
            let builds = reference.prepare(&camera, &feedback, false, 32).unwrap();
            let expected = reference.page_table(&camera);
            let actual = wait(&mut worker);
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
    fn table_matching_rejects_previous_render_reanchoring_and_height_changes() {
        let camera = Camera::new(40.0, 0.0);
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        worker.request(view(camera), vec![], 64, false).unwrap();
        let mut previous = wait(&mut worker);
        let mut turned = camera;
        turned.yaw = std::f32::consts::PI;
        turned.pitch = 1.5;
        worker
            .request(view(turned), vec![0; previous.table.len()], 64, true)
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
            .request(view(lowered), vec![0; next.table.len()], 64, true)
            .unwrap();
        let lower = wait(&mut worker);
        assert!(!lower.builds.table_changed);
        assert!(!lower.table_matches_previous(&next));
        assert_ne!(lower.keys, next.keys, "Height changes root ordering");
    }

    #[test]
    fn stale_view_feedback_cannot_mark_generation_settled() {
        let camera = Camera::new(600.0, 0.0);
        let mut worker = StreamingWorker::new(
            PageStreamer::new(World::default(), test_config(256), 64),
            false,
        )
        .unwrap();
        worker.request(view(camera), vec![], 64, false).unwrap();
        let first = wait(&mut worker);
        assert!(!first.settled);
        let resized = StreamingView {
            camera,
            framebuffer_generation: 2,
        };
        worker
            .request(resized, vec![0; first.table.len()], 64, false)
            .unwrap();
        let stale = wait(&mut worker);
        assert!(stale.builds.jobs.is_empty());
        assert!(!stale.settled);
        worker
            .request(resized, vec![0; stale.table.len()], 64, true)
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
        worker.request(view(camera), feedback, 64, true).unwrap();
        let publication = wait(&mut worker);
        assert!(publication.keys.contains(&joining));
        assert_eq!(publication.table.len(), previous.len() + 1);
        assert!(publication.builds.jobs.is_empty());
        assert!(publication.builds.table_changed);
        assert!(!publication.settled);
        worker
            .request(view(camera), vec![0; publication.table.len()], 64, true)
            .unwrap();
        assert!(wait(&mut worker).settled);
    }
}
