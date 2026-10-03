use super::RenderParameters;

#[derive(Default)]
pub(super) struct RequestCache {
    submitted: Option<RequestKey>,
}

// page_requests.comp reads these parameters, the page table, and surface bounds
// in the payload pool. Gpu invalidates the key whenever either buffer can change.
#[derive(Clone, Copy, PartialEq, Eq)]
struct RequestKey {
    camera_position: [u32; 3],
    vertical_fov_degrees: u32,
    framebuffer_height: u32,
    maximum_projected_error_pixels: u32,
    page_count: u32,
    root_count: u32,
    planet_radius: u32,
    minimum_surface_elevation: u32,
    maximum_surface_elevation: u32,
    pipeline: u64,
}

impl RequestKey {
    fn new(parameters: RenderParameters, pipeline: u64) -> Self {
        Self {
            camera_position: std::array::from_fn(|i| parameters.camera_position[i].to_bits()),
            vertical_fov_degrees: parameters.vertical_fov_degrees.to_bits(),
            framebuffer_height: parameters.framebuffer_height.to_bits(),
            maximum_projected_error_pixels: parameters.maximum_projected_error_pixels.to_bits(),
            page_count: parameters.page_count,
            root_count: parameters.root_count,
            planet_radius: parameters.planet_radius.to_bits(),
            minimum_surface_elevation: parameters.minimum_surface_elevation.to_bits(),
            maximum_surface_elevation: parameters.maximum_surface_elevation.to_bits(),
            pipeline,
        }
    }
}

impl RequestCache {
    pub(super) fn invalidate(&mut self) {
        self.submitted = None;
    }

    pub(super) fn needs_dispatch(&self, parameters: RenderParameters, pipeline: u64) -> bool {
        self.submitted != Some(RequestKey::new(parameters, pipeline))
    }

    pub(super) fn record(&mut self, parameters: RenderParameters, pipeline: u64) {
        self.submitted = Some(RequestKey::new(parameters, pipeline));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parameters() -> RenderParameters {
        RenderParameters {
            camera_position: [1.0, 2.0, 3.0, 0.0],
            vertical_fov_degrees: 60.0,
            framebuffer_height: 1440.0,
            maximum_projected_error_pixels: 0.5,
            page_count: 100,
            root_count: 4,
            planet_radius: 1_000_000.0,
            minimum_surface_elevation: -100.0,
            maximum_surface_elevation: 2000.0,
            ..RenderParameters::default()
        }
    }

    fn pipeline() -> u64 {
        1
    }

    #[test]
    fn identical_requests_reuse_completed_feedback() {
        let mut cache = RequestCache::default();
        let parameters = parameters();
        assert!(cache.needs_dispatch(parameters, pipeline()));
        // Recording command buffers alone must not publish a cache entry.
        assert!(cache.needs_dispatch(parameters, pipeline()));
        cache.record(parameters, pipeline());
        assert!(!cache.needs_dispatch(parameters, pipeline()));
    }

    #[test]
    fn every_request_parameter_change_dispatches() {
        type Change = (&'static str, fn(&mut RenderParameters));
        let changes: &[Change] = &[
            ("camera x", |p| p.camera_position[0] += 1.0),
            ("camera y", |p| p.camera_position[1] += 1.0),
            ("camera z", |p| p.camera_position[2] += 1.0),
            ("FOV", |p| p.vertical_fov_degrees += 1.0),
            ("height", |p| p.framebuffer_height += 1.0),
            ("error", |p| p.maximum_projected_error_pixels += 1.0),
            ("page count", |p| p.page_count += 1),
            ("root count", |p| p.root_count += 1),
            ("radius", |p| p.planet_radius += 1.0),
            ("minimum elevation", |p| p.minimum_surface_elevation += 1.0),
            ("maximum elevation", |p| p.maximum_surface_elevation += 1.0),
        ];
        for (name, change) in changes {
            let original = parameters();
            let mut cache = RequestCache::default();
            cache.record(original, pipeline());
            let mut changed = original;
            change(&mut changed);
            assert!(cache.needs_dispatch(changed, pipeline()), "{name}");
            cache.record(changed, pipeline());
            assert!(!cache.needs_dispatch(changed, pipeline()), "{name}");
            assert!(cache.needs_dispatch(original, pipeline()), "{name}");
        }
    }

    #[test]
    fn view_direction_and_render_only_changes_reuse_requests() {
        type Change = (&'static str, fn(&mut RenderParameters));
        let changes: &[Change] = &[
            ("yaw", |p| p.camera_yaw_radians = 1.0),
            ("pitch", |p| p.camera_pitch_radians = 1.0),
            ("aspect", |p| p.aspect_ratio = 2.0),
            ("frame index", |p| p.frame_index = 12),
            ("page capacity", |p| p.page_capacity = 200),
            ("camera w", |p| p.camera_position[3] = 1.0),
        ];
        let original = parameters();
        let mut cache = RequestCache::default();
        cache.record(original, pipeline());
        for (name, change) in changes {
            let mut changed = original;
            change(&mut changed);
            assert!(!cache.needs_dispatch(changed, pipeline()), "{name}");
        }
    }

    #[test]
    fn replacing_request_pipeline_dispatches() {
        let parameters = parameters();
        let mut cache = RequestCache::default();
        cache.record(parameters, pipeline());
        assert!(cache.needs_dispatch(parameters, 2));
        assert!(!cache.needs_dispatch(parameters, pipeline()));
    }

    #[test]
    fn table_or_payload_mutation_invalidates_persistent_feedback() {
        let parameters = parameters();
        let mut cache = RequestCache::default();
        cache.record(parameters, pipeline());
        assert!(!cache.needs_dispatch(parameters, pipeline()));
        cache.invalidate();
        cache.invalidate();
        assert!(cache.needs_dispatch(parameters, pipeline()));
        cache.record(parameters, pipeline());
        assert!(!cache.needs_dispatch(parameters, pipeline()));
    }

    #[test]
    fn float_inputs_compare_exact_bits() {
        let mut parameters = parameters();
        parameters.camera_position[0] = 0.0;
        parameters.vertical_fov_degrees = f32::from_bits(0x7fc0_0001);
        let mut cache = RequestCache::default();
        cache.record(parameters, pipeline());
        assert!(!cache.needs_dispatch(parameters, pipeline()));
        let mut changed = parameters;
        changed.camera_position[0] = -0.0;
        assert!(cache.needs_dispatch(changed, pipeline()));
        changed = parameters;
        changed.vertical_fov_degrees = f32::from_bits(0x7fc0_0002);
        assert!(cache.needs_dispatch(changed, pipeline()));
    }
}
