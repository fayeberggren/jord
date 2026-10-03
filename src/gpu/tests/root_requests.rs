use super::{
    Gpu, PageStreamer, RenderParameters, request_without_presenting_with_x_limit,
    timed_request_without_presenting,
};
use crate::{camera::Camera, gpu_data::layout, voxel_hierarchy::PageKey};
use ash::vk;
use std::collections::BTreeMap;

struct RequestPipelines<'a> {
    gpu: &'a mut Gpu,
    production: vk::Pipeline,
    reference: vk::Pipeline,
    queries: vk::QueryPool,
}

impl Drop for RequestPipelines<'_> {
    fn drop(&mut self) {
        if self.gpu.in_flight {
            let _ = self.gpu.wait_idle();
        }
        self.gpu.requests = self.production;
        self.gpu.request_cache.invalidate();
        // SAFETY: The owned fence completed or cleanup waited for idle. This
        // guard owns the reference and its query pool; production belongs to Gpu.
        unsafe {
            self.gpu
                .context
                .device
                .destroy_pipeline(self.reference, None);
            if self.queries != vk::QueryPool::null() {
                self.gpu
                    .context
                    .device
                    .destroy_query_pool(self.queries, None);
            }
        }
    }
}

pub(super) fn compare(
    gpu: &mut Gpu,
    stream: &mut PageStreamer,
    camera: Camera,
    parameters: RenderParameters,
) {
    assert!(!gpu.in_flight && gpu.mode == 0);
    let reference = gpu
        .create_request_pipeline_from(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/page_requests.reference.comp.spv"
        )))
        .unwrap();
    let production = gpu.requests;
    let mut comparison = RequestPipelines {
        gpu,
        production,
        reference,
        queries: vk::QueryPool::null(),
    };
    // SAFETY: The guard retains this device and owns the dedicated two-query
    // pool, including cleanup if a later comparison fails.
    comparison.queries = unsafe {
        comparison
            .gpu
            .context
            .device
            .create_query_pool(
                &vk::QueryPoolCreateInfo::default()
                    .query_type(vk::QueryType::TIMESTAMP)
                    .query_count(2),
                None,
            )
            .unwrap()
    };
    let original_roots = stream.roots.clone();
    assert!(original_roots.len() > 1);
    let snapshot = stream.page_table(&camera);
    assert_eq!(
        snapshot.len(),
        101_800,
        "Root request benchmark requires the fixed 101800-page native scene"
    );
    let payloads: BTreeMap<PageKey, u32> = stream
        .gpu_keys
        .iter()
        .copied()
        .zip(snapshot.iter().map(|page| page.data[0]))
        .collect();
    let mut subtree_sizes = vec![0; original_roots.len()];
    for start in 0..snapshot.len() {
        let mut ancestor = start as u32;
        for _ in 0..=crate::voxel_hierarchy::MAXIMUM_LOD {
            if ancestor == crate::gpu_data::INVALID_PAGE {
                break;
            }
            let page = &snapshot[ancestor as usize];
            if page.data[2] & 1 != 0 {
                subtree_sizes[ancestor as usize] += 1;
                break;
            }
            ancestor = page.data[3];
        }
    }
    let retained_root = subtree_sizes
        .iter()
        .enumerate()
        .min_by_key(|(_, size)| **size)
        .unwrap()
        .0;
    let subset_roots = vec![stream.gpu_keys[retained_root]];
    let mut full_masks = None;
    for case in 0..8 {
        stream.roots = match case {
            0 | 3 | 4 | 7 => original_roots.clone(),
            1 | 5 => subset_roots.clone(),
            2 | 6 => Vec::new(),
            _ => unreachable!(),
        };
        let mut changed_camera = camera;
        if (4..=6).contains(&case) {
            changed_camera.position[0] += 123.456;
            changed_camera.position[2] -= 78.901;
            changed_camera.position[1] += 10.0;
            changed_camera.yaw = std::f32::consts::PI;
            changed_camera.pitch = 1.5;
            changed_camera.fov += 5.0;
        }
        let table = stream.page_table(&changed_camera);
        assert_eq!(
            table.len(),
            snapshot.len(),
            "Root selection changed residency"
        );
        for (key, page) in stream.gpu_keys.iter().zip(&table) {
            assert_eq!(
                page.data[0], payloads[key],
                "Root selection or reanchoring moved payload {key:?}"
            );
        }
        let disconnected = table
            .iter()
            .filter(|page| page.data[2] & layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32 == 0)
            .count();
        if matches!(case, 1 | 2 | 5 | 6) {
            assert!(
                disconnected > original_roots.len(),
                "Fixture must disconnect cached descendants, not only root entries"
            );
        }
        let mut changed = parameters;
        changed.root_count = stream.roots.len() as u32;
        changed.camera_position[1] = changed_camera.position[1] as f32;
        changed.camera_yaw_radians = changed_camera.yaw;
        changed.camera_pitch_radians = changed_camera.pitch;
        changed.vertical_fov_degrees = changed_camera.fov;
        comparison.gpu.upload(&table, &[], &[]).unwrap();
        comparison.gpu.requests = reference;
        let expected =
            timed_request_without_presenting(comparison.gpu, changed, comparison.queries).0;
        comparison.gpu.requests = production;
        let actual =
            timed_request_without_presenting(comparison.gpu, changed, comparison.queries).0;
        assert_eq!(actual, expected, "Root request masks differ in case {case}");
        let split = request_without_presenting_with_x_limit(comparison.gpu, changed, 31);
        assert_eq!(
            split, actual,
            "Split request dispatch changed masks in case {case}"
        );
        comparison.gpu.requests = reference;
        let split_reference = request_without_presenting_with_x_limit(comparison.gpu, changed, 31);
        assert_eq!(
            split_reference, expected,
            "Split parent-walk dispatch changed masks in case {case}"
        );
        comparison.gpu.requests = production;
        for (page, mask) in table.iter().zip(&actual) {
            if page.data[2] & layout::PAGE_FLAG_CURRENT_ROOT_REACHABLE as u32 == 0 {
                assert_eq!(
                    *mask, 0,
                    "Disconnected page requested children in case {case}"
                );
            }
        }
        if matches!(case, 2 | 6) {
            assert!(actual.iter().all(|mask| *mask == 0));
        }
        if case == 0 {
            assert!(actual.iter().any(|mask| *mask != 0));
            full_masks = Some(actual);
        } else if matches!(case, 3 | 7) {
            assert_eq!(
                &actual,
                full_masks.as_ref().unwrap(),
                "Restoring current roots changed the full-scene request masks"
            );
        }
        eprintln!(
            "GPU root request parity: case {case}, {} masks, {} roots, {disconnected} disconnected cached pages; ordinary and 31-group-X split masks matched",
            table.len(),
            stream.roots.len()
        );
    }

    // Restore both root membership and camera anchor before measuring. Each
    // request dispatch uses this immutable table and the unchanged GPU payloads.
    assert_eq!(stream.roots, original_roots);
    let restored = stream.page_table(&camera);
    assert_eq!(
        crate::gpu_data::bytes(&restored),
        crate::gpu_data::bytes(&snapshot)
    );
    comparison.gpu.upload(&restored, &[], &[]).unwrap();
    let expected = full_masks.unwrap();
    let mut parent_walk = Vec::with_capacity(8);
    let mut reachable_flag = Vec::with_capacity(8);
    let mut paired_difference = Vec::with_capacity(4);
    let mut quartet = [0.0; 4];
    for frame in 0..24 {
        let position = frame % 4;
        let pipeline = [reference, production, production, reference][position];
        comparison.gpu.requests = pipeline;
        let (masks, elapsed) =
            timed_request_without_presenting(comparison.gpu, parameters, comparison.queries);
        assert_eq!(
            masks, expected,
            "Timed root request masks differ at frame {frame}"
        );
        if frame < 8 {
            continue;
        }
        quartet[position] = elapsed;
        if pipeline == reference {
            parent_walk.push(elapsed);
        } else {
            reachable_flag.push(elapsed);
        }
        if position == 3 {
            paired_difference.push((quartet[1] + quartet[2]) / (quartet[0] + quartet[3]) - 1.0);
        }
    }
    // Verify both paths again after their timed interleaving.
    for pipeline in [reference, production] {
        comparison.gpu.requests = pipeline;
        let actual =
            timed_request_without_presenting(comparison.gpu, parameters, comparison.queries).0;
        assert_eq!(actual, expected, "Root request masks changed after timing");
    }
    let median = |values: &mut [f64]| {
        values.sort_by(f64::total_cmp);
        let middle = values.len() / 2;
        (values[middle - 1] + values[middle]) * 0.5
    };
    eprintln!(
        "GPU root requests: parent walk median {:.3} ms, current-root flag median {:.3} ms, paired ABBA relative difference {:+.2}%, 8 observations per path after 4 warmups, {} resident pages; request-only, rendering and generation excluded",
        median(&mut parent_walk),
        median(&mut reachable_flag),
        median(&mut paired_difference) * 100.0,
        snapshot.len()
    );
}
