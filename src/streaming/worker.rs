use super::*;
use std::{
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread::{self, JoinHandle},
    time::Instant,
};

struct Request {
    camera: Camera,
    feedback: Vec<u32>,
}

/// A table and all builds that make its physical slots valid are published together.
/// Preparing the next table never writes GPU-visible memory.
pub(crate) struct PreparedScene {
    pub table: Vec<GpuPageEntry>,
    pub builds: PageBuilds,
    pub root_count: usize,
    pub surface_range: [f32; 2],
    pub camera: Camera,
    pub pending_requests: usize,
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
    pub fn reanchor(&mut self, camera: &Camera) -> bool {
        let anchor = HorizontalAnchor {
            x: camera.position[0],
            z: camera.position[2],
        };
        if self.anchor == anchor {
            return false;
        }
        let coordinates = WorldCoordinateSystem::default();
        for (entry, key) in self.table.iter_mut().zip(&self.keys) {
            reanchor_page(entry, *key, &coordinates, anchor);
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
                        let builds =
                            stream.prepare(&request.camera, &request.feedback, diagnostics)?;
                        let prepare_ms = start.elapsed().as_secs_f64() * 1000.0;
                        let start = Instant::now();
                        let table = stream.page_table(&request.camera);
                        let table_ms = start.elapsed().as_secs_f64() * 1000.0;
                        Ok(PreparedScene {
                            table,
                            builds,
                            root_count: stream.roots.len(),
                            surface_range: stream.surface_elevation_range(),
                            camera: request.camera,
                            pending_requests: stream.residency.request_count(),
                            cpu_ms: [prepare_ms, table_ms],
                            keys: stream.gpu_keys.clone(),
                            anchor: HorizontalAnchor {
                                x: request.camera.position[0],
                                z: request.camera.position[2],
                            },
                            audit: diagnostics.then(|| Audit {
                                surface_8: stream.audit_surface_pages(&request.camera, 8),
                                surface_16: stream.audit_surface_pages(&request.camera, 16),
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

    pub fn request(&mut self, camera: Camera, feedback: Vec<u32>) -> Result<()> {
        assert!(
            !self.pending,
            "Only one unpublished terrain batch is allowed"
        );
        self.requests
            .as_ref()
            .expect("Worker is not shut down")
            .send(Request { camera, feedback })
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

    #[test]
    fn publication_reanchors_exactly_like_a_synchronous_table() {
        let camera = Camera::new(600.0, 0.0);
        let mut reference = PageStreamer::new(World::default(), 256, 64);
        reference.prepare(&camera, &[], false).unwrap();
        reference.page_table(&camera);
        let mut worker =
            StreamingWorker::new(PageStreamer::new(World::default(), 256, 64), false).unwrap();
        worker.request(camera, vec![]).unwrap();
        let mut publication = worker.results.recv().unwrap().unwrap();
        let mut moved = camera;
        moved.position[0] += 123.456;
        moved.position[2] -= 78.901;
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

    #[test]
    fn dropping_worker_with_an_unconsumed_publication_does_not_block() {
        let mut worker =
            StreamingWorker::new(PageStreamer::new(World::default(), 256, 64), false).unwrap();
        worker.request(Camera::new(600.0, 0.0), vec![]).unwrap();
        drop(worker);
    }

    #[test]
    fn background_publications_match_serial_slot_reuse_and_feedback() {
        let mut camera = Camera::new(600.0, 0.0);
        let mut reference = PageStreamer::new(World::default(), 96, 32);
        let mut worker =
            StreamingWorker::new(PageStreamer::new(World::default(), 96, 32), false).unwrap();
        let mut feedback = Vec::new();
        for generation in 0..20 {
            camera.position[0] += generation as f64;
            worker.request(camera, feedback.clone()).unwrap();
            assert!(worker.is_pending());
            let builds = reference.prepare(&camera, &feedback, false).unwrap();
            let expected = reference.page_table(&camera);
            let start = Instant::now();
            let actual = loop {
                if let Some(scene) = worker.poll().unwrap() {
                    break scene;
                }
                assert!(start.elapsed().as_secs() < 5, "Worker did not publish");
                thread::yield_now();
            };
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
}
