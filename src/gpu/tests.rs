use crate::{
    gpu::{Acquire, Gpu, SurfaceContext},
    gpu_data::{GpuGenerationJob, RenderParameters},
    lod_policy::MAXIMUM_ERROR_PIXELS,
    residency::ResidencyConfig,
    streaming::PageStreamer,
    world::World,
};
use std::{collections::BTreeMap, sync::atomic::AtomicBool, time::Instant};
mod banked_payloads;
mod growth;
mod root_requests;

mod column_edits;

#[test]
fn buffer_placement_matches_gpu_upload_and_cpu_readback_access() {
    use super::{BufferMemory, buffer_memory_type};
    use ash::vk::{MemoryPropertyFlags as F, MemoryType};
    let host = F::HOST_VISIBLE | F::HOST_COHERENT;
    let types = [
        F::DEVICE_LOCAL,
        host,
        host | F::DEVICE_LOCAL,
        host | F::HOST_CACHED,
    ]
    .map(|property_flags| MemoryType {
        property_flags,
        heap_index: 0,
    });
    assert_eq!(
        buffer_memory_type(&types, 15, BufferMemory::Upload),
        Some(2)
    );
    assert_eq!(
        buffer_memory_type(&types, 15, BufferMemory::Readback),
        Some(3)
    );
    assert_eq!(
        buffer_memory_type(&types, 15, BufferMemory::Device),
        Some(0)
    );
    assert_eq!(buffer_memory_type(&types, 3, BufferMemory::Upload), Some(1));
    assert_eq!(buffer_memory_type(&types, 1, BufferMemory::Upload), None);
}

#[test]
#[ignore = "opens a Vulkan window; requires an accelerated agent realm and an external timeout"]
fn generation_feedback_is_identical_when_looking_behind_and_up() {
    run_loaded_scene_checks(LoadedSceneChecks::Full);
}

#[test]
#[ignore = "opens a Vulkan window; requires fragment subgroup arithmetic, an accelerated agent realm, and an external timeout"]
fn coherent_hierarchy_matches_production_with_sparse_edits() {
    run_loaded_scene_checks(LoadedSceneChecks::Coherent);
}

#[test]
#[ignore = "opens a Vulkan window; requires fragment subgroup arithmetic, an accelerated agent realm, and an external timeout"]
fn cached_parent_masks_match_uncached_traversal() {
    run_loaded_scene_checks(LoadedSceneChecks::CachedMasks);
}

#[test]
#[ignore = "opens a Vulkan window; requires an accelerated agent realm and an external timeout"]
fn root_reachability_requests_match_parent_walk() {
    run_loaded_scene_checks(LoadedSceneChecks::RootRequests);
}

#[test]
#[ignore = "opens a native Vulkan window; requires an accelerated agent realm and an external timeout"]
fn capacity_growth_preserves_loaded_terrain() {
    run_loaded_scene_checks(LoadedSceneChecks::Growth);
}

#[test]
#[ignore = "opens a native Vulkan window; requires an accelerated agent realm and an external timeout"]
fn banked_payloads_preserve_loaded_terrain() {
    run_loaded_scene_checks(LoadedSceneChecks::Banked);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoadedSceneChecks {
    Full,
    Coherent,
    RootRequests,
    CachedMasks,
    Growth,
    Banked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RenderShader {
    Production,
    Independent,
    UncachedMasks,
}

impl RenderShader {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Production => include_bytes!(concat!(env!("OUT_DIR"), "/scene.frag.spv")),
            Self::Independent => {
                include_bytes!(concat!(env!("OUT_DIR"), "/scene.reference.frag.spv"))
            }
            Self::UncachedMasks => {
                include_bytes!(concat!(env!("OUT_DIR"), "/scene.uncached-mask.frag.spv"))
            }
        }
    }
}

pub(super) struct TestWindow {
    window: Option<(glfw::Glfw, glfw::PWindow)>,
    headless_extent: (u32, u32),
}

impl TestWindow {
    pub(super) fn open(width: u32, height: u32) -> (SurfaceContext, Self) {
        if std::env::var_os("JORD_HEADLESS_GPU_TEST").is_some() {
            (
                SurfaceContext::new_headless().unwrap(),
                Self {
                    window: None,
                    headless_extent: (width, height),
                },
            )
        } else {
            let mut glfw = glfw::init(glfw::fail_on_errors).unwrap();
            glfw.window_hint(glfw::WindowHint::ClientApi(glfw::ClientApiHint::NoApi));
            glfw.window_hint(glfw::WindowHint::Decorated(false));
            let (window, _) = glfw
                .create_window(width, height, "Jord", glfw::WindowMode::Windowed)
                .unwrap();
            let surface = SurfaceContext::new(&glfw, &window).unwrap();
            (
                surface,
                Self {
                    window: Some((glfw, window)),
                    headless_extent: (width, height),
                },
            )
        }
    }

    pub(super) fn poll(&mut self) {
        if let Some((glfw, window)) = self.window.as_mut() {
            glfw.poll_events();
            assert!(!window.should_close(), "GPU test window closed early");
        }
    }

    pub(super) fn framebuffer_size(&mut self) -> Option<(u32, u32)> {
        if let Some((glfw, window)) = self.window.as_mut() {
            glfw.poll_events();
            assert!(!window.should_close(), "GPU test window closed early");
            let (w, h) = window.get_framebuffer_size();
            (w > 0 && h > 0).then_some((w as u32, h as u32))
        } else {
            Some(self.headless_extent)
        }
    }

    pub(super) fn close(&mut self) {
        if let Some((_, window)) = self.window.as_mut() {
            window.set_should_close(true);
        }
    }
}

fn run_loaded_scene_checks(checks: LoadedSceneChecks) {
    let reference_shader = match checks {
        LoadedSceneChecks::Full
        | LoadedSceneChecks::RootRequests
        | LoadedSceneChecks::Growth
        | LoadedSceneChecks::Banked => RenderShader::Production,
        LoadedSceneChecks::Coherent => RenderShader::Independent,
        LoadedSceneChecks::CachedMasks => RenderShader::UncachedMasks,
    };
    let (surface, mut window) = TestWindow::open(1280, 720);
    let mut gpu = Gpu::new(
        surface,
        0,
        if matches!(
            checks,
            LoadedSceneChecks::Growth | LoadedSceneChecks::Banked
        ) {
            super::Diagnostics::Timing
        } else {
            super::Diagnostics::Traversal
        },
    )
    .unwrap();
    let mut world = World::default();
    let camera = crate::renderer::initial_camera(&world, None, -15.0f32.to_radians());
    if reference_shader != RenderShader::Production
        || matches!(
            checks,
            LoadedSceneChecks::Growth | LoadedSceneChecks::Banked
        )
    {
        use crate::{
            terrain::{split_coordinate, terrain_height_voxels},
            voxel_hierarchy::RENDER_BRICK_EDGE,
            world::{Voxel, VoxelCoordinate},
            world_coordinates::VOXEL_EDGE_LENGTH,
        };
        let [x, y, z] = camera
            .position
            .map(|axis| (axis / VOXEL_EDGE_LENGTH).floor() as i64);
        let maximum_height = (-3..=3)
            .map(|dx| {
                terrain_height_voxels(
                    split_coordinate(x + dx),
                    split_coordinate(z + 2 * RENDER_BRICK_EDGE),
                    world.world_seed(),
                )
            })
            .fold(f32::NEG_INFINITY, f32::max);
        let minimum_y = (maximum_height - 0.5).floor() as i64 + 4;
        let boundary_y = ((y - 8).max(minimum_y) + RENDER_BRICK_EDGE - 1)
            .div_euclid(RENDER_BRICK_EDGE)
            * RENDER_BRICK_EDGE;
        // A pole crosses a Y page boundary and its overhang crosses X.
        // Both sit ahead of the default camera, above procedural terrain.
        for dy in -3..=3 {
            assert!(world.set_voxel(
                VoxelCoordinate {
                    x,
                    y: boundary_y + dy,
                    z: z + 2 * RENDER_BRICK_EDGE,
                },
                Voxel::Solid,
            ));
        }
        for dx in [-3, -2, -1, 1, 2, 3] {
            assert!(world.set_voxel(
                VoxelCoordinate {
                    x: x + dx,
                    y: boundary_y + 3,
                    z: z + 2 * RENDER_BRICK_EDGE,
                },
                Voxel::Solid,
            ));
        }
        // Remove surface voxels on both sides of nearby X/Z page boundaries.
        for (dx, dz) in [(-1, 47), (0, 47), (-1, 48), (0, 48)] {
            let height = terrain_height_voxels(
                split_coordinate(x + dx),
                split_coordinate(z + dz),
                world.world_seed(),
            );
            assert!(world.set_voxel(
                VoxelCoordinate {
                    x: x + dx,
                    y: (height - 0.5).floor() as i64,
                    z: z + dz,
                },
                Voxel::Air,
            ));
        }
        assert_eq!(world.edits().len(), 17);
    }
    // Keep the same loaded scene when comparing page-storage layouts. The
    // device allocation still uses the production memory budget and page size.
    let tested_capacity = gpu.capacity.min(gpu.payload_slab_capacity).min(101_800);
    let config = ResidencyConfig {
        resident_page_capacity: tested_capacity,
        payload_slab_capacity: tested_capacity,
        ..gpu.residency_config()
    };
    let mut stream = PageStreamer::new(world, config, gpu.job_budget);
    let stop = AtomicBool::new(false);
    let started = Instant::now();
    let mut feedback = Vec::new();
    let mut checked = 0;
    let mut last_parameters = None;
    let mut generated_jobs: BTreeMap<u32, GpuGenerationJob> = BTreeMap::new();
    for frame in 0..72 {
        assert!(
            started.elapsed().as_secs() < 20,
            "GPU streaming test exceeded its time budget"
        );
        let builds = stream
            .prepare(&camera, &feedback, true, gpu.job_budget)
            .unwrap();
        let table = stream.page_table(&camera);
        let range = stream.surface_elevation_range();
        let index = loop {
            let Some((width, height)) = window.framebuffer_size() else {
                continue;
            };
            if gpu.extent.width != width || gpu.extent.height != height {
                assert!(gpu.resize(width, height).unwrap());
            }
            match gpu.acquire().unwrap() {
                Acquire::Image { index, .. } => break index,
                Acquire::Resize => {
                    assert!(gpu.resize(width, height).unwrap());
                }
                Acquire::Timeout => continue,
            }
        };
        gpu.upload(&table, &builds.jobs, &builds.edits).unwrap();
        for moves in &builds.payload_moves {
            let relocated: Vec<_> = moves
                .iter()
                .filter_map(|m| {
                    generated_jobs
                        .remove(&m.source_word)
                        .map(|job| (m.destination_word, job))
                })
                .collect();
            for (destination, mut job) in relocated {
                job.page[1] = destination;
                generated_jobs.insert(destination, job);
            }
        }
        for job in &builds.jobs {
            generated_jobs.insert(job.page[1], *job);
        }
        let mut parameters = RenderParameters {
            camera_position: [0.0, camera.position[1] as f32, 0.0, 0.0],
            camera_yaw_radians: camera.yaw,
            camera_pitch_radians: camera.pitch,
            aspect_ratio: gpu.extent.width as f32 / gpu.extent.height as f32,
            vertical_fov_degrees: camera.fov,
            framebuffer_height: gpu.extent.height as f32,
            maximum_projected_error_pixels: MAXIMUM_ERROR_PIXELS as f32,
            page_count: table.len() as u32,
            root_count: stream.roots.len() as u32,
            frame_index: frame,
            page_capacity: gpu.capacity as u32,
            planet_radius: stream.coordinates.planet_radius() as f32,
            minimum_surface_elevation: range[0],
            maximum_surface_elevation: range[1],
        };
        gpu.submit(index, builds.jobs.len(), &builds.payload_moves, parameters)
            .unwrap();
        gpu.wait(&stop).unwrap();
        last_parameters = Some(parameters);
        assert_eq!(
            gpu.diagnostics().unwrap().0[11],
            0,
            "Cached traversal differs from the uncached reference at frame {frame}"
        );
        feedback = gpu.feedback(table.len());
        parameters.camera_yaw_radians = std::f32::consts::PI;
        parameters.camera_pitch_radians = 1.5;
        let opposite = request_without_presenting(&mut gpu, parameters);
        assert_eq!(
            feedback, opposite,
            "Generation changed with viewing direction at frame {frame}"
        );
        checked += table.len();
        if builds.jobs.is_empty() && !builds.table_changed && frame > 0 {
            break;
        }
    }
    let coverage = stream.audit_surface_pages(&camera, 16);
    assert_eq!(
        coverage,
        (1024, 1024),
        "Terrain around the player was not generated"
    );
    assert!(checked > 100_000);
    let parameters = last_parameters.unwrap();
    let counters = gpu.diagnostics().unwrap().0;
    eprintln!(
        "GPU traversal work: {} sampled rays, {} page intersections, {} DDA cells, {} hierarchy descents",
        counters[4], counters[0], counters[1], counters[2]
    );
    eprintln!(
        "GPU residency: {} requested children still missing at {} resident pages",
        feedback
            .iter()
            .map(|mask| (mask & 255).count_ones())
            .sum::<u32>(),
        parameters.page_count
    );
    let packed_table = stream.page_table(&camera);
    if checks == LoadedSceneChecks::Banked {
        banked_payloads::compare(&mut gpu, &packed_table, parameters, &stop);
        assert!(
            started.elapsed().as_secs() < 28,
            "Native bank comparison and loading exceeded twenty-eight seconds"
        );
        window.close();
        return;
    }
    if checks == LoadedSceneChecks::Growth {
        growth::compare(&mut gpu, &packed_table, parameters, &stop);
        assert!(
            started.elapsed().as_secs() < 20,
            "Native growth and loading exceeded twenty seconds"
        );
        window.close();
        return;
    }
    if checks == LoadedSceneChecks::RootRequests {
        root_requests::compare(&mut gpu, &mut stream, camera, parameters);
        // Restore the default current roots and present their production view.
        // The request-only intervals above contain no rendering or generation.
        window.poll();
        let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
            panic!("Framebuffer changed during root-reachability capture");
        };
        gpu.upload(&packed_table, &[], &[]).unwrap();
        gpu.submit(index, 0, &[], parameters).unwrap();
        assert!(gpu.wait(&stop).unwrap());
        wait_for_realm_capture(0);
        eprintln!(
            "GPU root requests: native {}x{}, {:.3} s",
            gpu.extent.width,
            gpu.extent.height,
            started.elapsed().as_secs_f64()
        );
        window.close();
        return;
    }
    if reference_shader != RenderShader::Production {
        let edited_pages = packed_table
            .iter()
            .filter(|page| page.data[2] & (1 << 3) != 0)
            .count();
        assert!(
            edited_pages > 0,
            "No edited pages reached the loaded GPU scene"
        );
        assert!(
            packed_table
                .iter()
                .filter(|page| page.data[2] & (1 << 3) != 0)
                .all(|page| {
                    page.data[2]
                        & (crate::gpu_data::layout::PAGE_FLAG_HEIGHT_SAMPLES
                            | crate::gpu_data::layout::PAGE_FLAG_PACKED_COLUMNS)
                            as u32
                        == 0
                }),
            "Sparse edits did not produce private column masks"
        );
        eprintln!(
            "GPU coherent fixture: 17 sparse edits, {edited_pages} edited resident pages, comparison {reference_shader:?}"
        );
        gpu.mode = 6;
        // SAFETY: Loading completed and this test owns the pipeline.
        unsafe {
            gpu.context.device.destroy_pipeline(gpu.graphics, None);
        }
        gpu.graphics = ash::vk::Pipeline::null();
        gpu.create_graphics_pipeline().unwrap();
        for (view, (height_delta, yaw, pitch)) in [
            (0.0, camera.yaw, camera.pitch),
            (4.0, std::f32::consts::FRAC_PI_2, -1.0),
            (-1.0, std::f32::consts::PI, -0.35),
            (1.0, camera.yaw, -1.5),
        ]
        .into_iter()
        .enumerate()
        {
            let mut changed = parameters;
            changed.camera_position[1] += height_delta;
            changed.camera_yaw_radians = yaw;
            changed.camera_pitch_radians = pitch;
            eprintln!(
                "GPU coherent fixed view {view}: height {:.3}, yaw {yaw:.3}, pitch {pitch:.3}, comparison {reference_shader:?}",
                changed.camera_position[1]
            );
            compare_render_modes(
                &mut gpu,
                &mut window,
                &packed_table,
                changed,
                &stop,
                (0, if view == 0 { 16 } else { usize::MAX }, reference_shader),
            );
        }
        eprintln!(
            "GPU coherent fixture: four fixed native views passed in {:.3} s, comparison {reference_shader:?}",
            started.elapsed().as_secs_f64()
        );
        window.close();
        return;
    }
    let mut unpacked_table = packed_table.clone();
    let mut unpacked_jobs = Vec::new();
    let mut shadow_word = tested_capacity * crate::gpu_data::layout::PAGE_WORD_COUNT;
    for page in &mut unpacked_table {
        let flag = crate::gpu_data::layout::PAGE_FLAG_PACKED_COLUMNS as u32;
        if page.data[2] & flag == 0 {
            continue;
        }
        assert!(
            shadow_word + crate::gpu_data::layout::PAGE_WORD_COUNT
                <= gpu.payload_slab_capacity * crate::gpu_data::layout::PAGE_WORD_COUNT,
            "Unpacked comparison exceeds the test page pool"
        );
        let mut job = generated_jobs[&page.data[0]];
        assert_eq!(job.edits[1], 0);
        job.page[0] &= !flag;
        job.page[1] = shadow_word as u32;
        job.edits[3] = 0;
        unpacked_jobs.push(job);
        page.data[0] = shadow_word as u32;
        page.data[2] &= !flag;
        shadow_word += crate::gpu_data::layout::PAGE_WORD_COUNT;
    }
    let mut empty_parameters = parameters;
    empty_parameters.page_count = 0;
    empty_parameters.root_count = 0;
    for jobs in unpacked_jobs.chunks(gpu.job_budget) {
        let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
            panic!("Framebuffer changed while building the unpacked reference");
        };
        gpu.upload(&[], jobs, &[]).unwrap();
        gpu.submit(index, jobs.len(), &[], empty_parameters)
            .unwrap();
        gpu.wait(&stop).unwrap();
    }
    // ABBA quartets compare exact column representations, quadrant bounds paths,
    // and ignored intersection outputs. Terrain, camera, and framebuffer stay
    // fixed, and measured frames are generation-free.
    for (comparison, (mode, packed)) in [
        (0, true),
        (0, false),
        (0, false),
        (0, true),
        (10, true),
        (0, true),
        (0, true),
        (10, true),
        (11, true),
        (0, true),
        (0, true),
        (11, true),
        (6, true),
    ]
    .into_iter()
    .enumerate()
    {
        gpu.mode = mode;
        gpu.diagnostics = super::Diagnostics::Timing;
        // SAFETY: The preceding frame is complete and the test owns this pipeline.
        unsafe {
            gpu.context.device.destroy_pipeline(gpu.graphics, None);
        }
        gpu.graphics = ash::vk::Pipeline::null();
        gpu.create_graphics_pipeline().unwrap();
        let mut measured = Vec::new();
        for _ in 0..4 {
            window.poll();
            let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
                panic!("Framebuffer changed during the controlled renderer comparison");
            };
            gpu.upload(
                if packed {
                    &packed_table
                } else {
                    &unpacked_table
                },
                &[],
                &[],
            )
            .unwrap();
            gpu.submit(index, 0, &[], parameters).unwrap();
            gpu.wait(&stop).unwrap();
            measured.push(gpu.timings().unwrap()[0]);
            if mode == 6 {
                assert_eq!(
                    gpu.diagnostics().unwrap().0[11],
                    0,
                    "Full-pixel traversal state or blended hit differs from the uncached reference"
                );
            }
        }
        measured.sort_by(f64::total_cmp);
        eprintln!(
            "GPU page search: mode {mode}, packed {packed}, median {:.3} ms, {} resident pages, native {}x{}",
            (measured[1] + measured[2]) * 0.5,
            parameters.page_count,
            gpu.extent.width,
            gpu.extent.height
        );
        if mode != 6 {
            wait_for_realm_capture(comparison);
        }
    }
    for comparison in [
        (14, 12, RenderShader::Production),
        (16, 13, RenderShader::Production),
        (0, 16, RenderShader::Independent),
    ] {
        compare_render_modes(
            &mut gpu,
            &mut window,
            &packed_table,
            parameters,
            &stop,
            comparison,
        );
    }
    super::replay::compare_page_replay(&mut gpu, parameters).unwrap();
    compare_cached_requests(&mut gpu, &mut window, parameters, &stop);
    // Keep the loaded pages fixed while testing other directions and a new
    // camera-relative anchor. Mode 6 also checks 15,625 synthetic box rays and
    // horizontal bounds and quadrant masks, including parallel directions and
    // clipped intervals.
    for (x, z, yaw, pitch) in [
        (0.0, 0.0, std::f32::consts::PI, -0.5),
        (0.0, 0.0, -std::f32::consts::FRAC_PI_2, 1.5),
        (123.456, -78.901, std::f32::consts::FRAC_PI_2, -1.5),
    ] {
        let mut moved = camera;
        moved.position[0] += x;
        moved.position[2] += z;
        let table = stream.page_table(&moved);
        let mut moved_parameters = parameters;
        moved_parameters.camera_yaw_radians = yaw;
        moved_parameters.camera_pitch_radians = pitch;
        let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
            panic!("Framebuffer changed during the traversal edge-case check");
        };
        gpu.upload(&table, &[], &[]).unwrap();
        gpu.submit(index, 0, &[], moved_parameters).unwrap();
        gpu.wait(&stop).unwrap();
        assert_eq!(
            gpu.diagnostics().unwrap().0[11],
            0,
            "Traversal state or blended hit differs after camera rotation or reanchoring"
        );
    }
    eprintln!(
        "GPU streaming: {checked} page masks matched across opposite views; surrounding pages {}/{}; native {}x{}; {:.3} s",
        coverage.0,
        coverage.1,
        gpu.extent.width,
        gpu.extent.height,
        started.elapsed().as_secs_f64()
    );
    audit_page_payloads(&mut gpu, &mut window, parameters, &stop);
    audit_payload_relocation(&mut gpu, &mut window, parameters, &stop);
    window.close();
}

pub(super) fn wait_for_realm_capture(comparison: usize) {
    let Some(directory) = std::env::var_os("JORD_GPU_CAPTURE_DIRECTORY") else {
        return;
    };
    // Hold one completed fixed-scene frame for each representation/search path.
    // The realm runner captures it before allowing the next submission.
    if ![0, 1, 2, 4, 8, 12, 13, 14, 15, 16].contains(&comparison) {
        return;
    }
    let directory = std::path::PathBuf::from(directory);
    std::fs::write(directory.join(format!("ready-{comparison}")), []).unwrap();
    let acknowledged = directory.join(format!("captured-{comparison}"));
    let deadline = Instant::now() + std::time::Duration::from_secs(3);
    while !acknowledged.exists() {
        assert!(
            Instant::now() < deadline,
            "Realm did not acknowledge frame capture {comparison} within three seconds"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn compare_render_modes(
    gpu: &mut Gpu,
    window: &mut TestWindow,
    table: &[crate::gpu_data::GpuPageEntry],
    parameters: RenderParameters,
    stop: &AtomicBool,
    (reference_mode, capture_index, reference_shader): (u32, usize, RenderShader),
) {
    use ash::vk;

    struct TimingPipelines<'a> {
        gpu: &'a mut Gpu,
        original_graphics: vk::Pipeline,
        original_mode: u32,
        original_diagnostics: super::Diagnostics,
        temporary: [vk::Pipeline; 4],
    }
    impl Drop for TimingPipelines<'_> {
        fn drop(&mut self) {
            if self.gpu.in_flight {
                let _ = self.gpu.wait_idle();
            }
            self.gpu.graphics = self.original_graphics;
            self.gpu.mode = self.original_mode;
            self.gpu.diagnostics = self.original_diagnostics;
            // SAFETY: Every measured frame has completed, or cleanup waited
            // for idle. Only this guard owns the temporary pipelines.
            unsafe {
                for pipeline in self.temporary {
                    if pipeline != vk::Pipeline::null() {
                        self.gpu.context.device.destroy_pipeline(pipeline, None);
                    }
                }
            }
        }
    }

    assert!(!gpu.in_flight && gpu.mode == 6);
    let original_graphics = gpu.graphics;
    let original_mode = gpu.mode;
    let original_diagnostics = gpu.diagnostics;
    let mut comparison = TimingPipelines {
        gpu,
        original_graphics,
        original_mode,
        original_diagnostics,
        temporary: [vk::Pipeline::null(); 4],
    };
    for (index, mode) in [reference_mode, 0].into_iter().enumerate() {
        comparison.gpu.mode = mode;
        comparison.gpu.diagnostics = super::Diagnostics::Timing;
        comparison.gpu.graphics = vk::Pipeline::null();
        let shader = if index == 0 {
            reference_shader
        } else {
            RenderShader::Production
        };
        comparison
            .gpu
            .create_graphics_pipeline_from(shader.bytes())
            .unwrap();
        comparison.temporary[index] = comparison.gpu.graphics;
    }

    let mut reference = Vec::with_capacity(24);
    let mut production = Vec::with_capacity(24);
    let mut paired_difference = Vec::with_capacity(12);
    let mut quartet = [0.0; 4];
    // Two warmup quartets give each pipeline four frames. Keep each measured
    // pair adjacent; bound alternate shader comparisons to four quartets.
    let measured_quartets = match reference_shader {
        RenderShader::Production => 12,
        RenderShader::Independent | RenderShader::UncachedMasks => 4,
    };
    for frame in 0..(8 + measured_quartets * 4) {
        let position = frame % 4;
        let pipeline = [0, 1, 1, 0][position];
        comparison.gpu.mode = [reference_mode, 0][pipeline];
        comparison.gpu.graphics = comparison.temporary[pipeline];
        window.poll();
        let Acquire::Image { index, .. } = comparison.gpu.acquire().unwrap() else {
            panic!("Framebuffer changed during the interleaved interval comparison");
        };
        comparison.gpu.upload(table, &[], &[]).unwrap();
        comparison.gpu.submit(index, 0, &[], parameters).unwrap();
        assert!(
            comparison.gpu.wait(stop).unwrap(),
            "Interleaved interval comparison was interrupted"
        );
        if frame < 8 {
            continue;
        }
        let elapsed = comparison.gpu.timings().unwrap()[0];
        assert!(elapsed.is_finite() && elapsed > 0.0);
        quartet[position] = elapsed;
        if pipeline == 0 {
            reference.push(elapsed);
        } else {
            production.push(elapsed);
        }
        if frame == 8 {
            match reference_shader {
                RenderShader::Production => wait_for_realm_capture(capture_index),
                RenderShader::Independent | RenderShader::UncachedMasks => {
                    if capture_index == 16 {
                        wait_for_realm_capture(0);
                    }
                }
            }
        }
        if position == 3 {
            paired_difference.push((quartet[1] + quartet[2]) / (quartet[0] + quartet[3]) - 1.0);
        }
    }
    let median = |values: &mut [f64]| {
        values.sort_by(f64::total_cmp);
        let middle = values.len() / 2;
        (values[middle - 1] + values[middle]) * 0.5
    };
    eprintln!(
        "GPU render modes: reference {reference_mode} shader {reference_shader:?} median {:.3} ms, production 0 median {:.3} ms, paired ABBA relative difference {:+.2}%, {} frames per mode, native {}x{}",
        median(&mut reference),
        median(&mut production),
        median(&mut paired_difference) * 100.0,
        reference.len(),
        comparison.gpu.extent.width,
        comparison.gpu.extent.height
    );
    let (parity_shaders, capture_shader): (&[RenderShader], RenderShader) = match reference_shader {
        RenderShader::Production => (&[], RenderShader::Production),
        RenderShader::Independent => (&[RenderShader::Production], RenderShader::Production),
        RenderShader::UncachedMasks => (
            &[RenderShader::Production, RenderShader::UncachedMasks],
            RenderShader::Production,
        ),
    };
    for (shader_index, &shader) in parity_shaders.iter().enumerate() {
        comparison.gpu.mode = 6;
        comparison.gpu.graphics = vk::Pipeline::null();
        comparison
            .gpu
            .create_graphics_pipeline_from(shader.bytes())
            .unwrap();
        comparison.temporary[2 + shader_index] = comparison.gpu.graphics;
        for (view, (yaw, pitch)) in [
            (
                parameters.camera_yaw_radians,
                parameters.camera_pitch_radians,
            ),
            (std::f32::consts::FRAC_PI_2, -1.0),
            (std::f32::consts::PI, 0.35),
        ]
        .into_iter()
        .enumerate()
        {
            let mut changed = parameters;
            changed.camera_yaw_radians = yaw;
            changed.camera_pitch_radians = pitch;
            let Acquire::Image { index, .. } = comparison.gpu.acquire().unwrap() else {
                panic!("Framebuffer changed during {shader:?} traversal parity");
            };
            comparison.gpu.upload(table, &[], &[]).unwrap();
            comparison.gpu.submit(index, 0, &[], changed).unwrap();
            assert!(comparison.gpu.wait(stop).unwrap());
            assert_eq!(
                comparison.gpu.diagnostics().unwrap().0[11],
                0,
                "{shader:?} traversal changed exact Hit bits, lineage, or completion at view {view}"
            );
            if view == 0 && shader == capture_shader {
                wait_for_realm_capture(capture_index);
            }
        }
        eprintln!(
            "GPU {shader:?} hierarchy: full fine/coarse/blended Hit bit parity, lineage and completion at three native views"
        );
    }
    if reference_shader == RenderShader::Independent {
        comparison.gpu.mode = 6;
        comparison.gpu.graphics = vk::Pipeline::null();
        comparison
            .gpu
            .create_graphics_pipeline_from(RenderShader::Independent.bytes())
            .unwrap();
        comparison.temporary[3] = comparison.gpu.graphics;
        let Acquire::Image { index, .. } = comparison.gpu.acquire().unwrap() else {
            panic!("Framebuffer changed during independent scalar traversal parity");
        };
        comparison.gpu.upload(table, &[], &[]).unwrap();
        comparison.gpu.submit(index, 0, &[], parameters).unwrap();
        assert!(comparison.gpu.wait(stop).unwrap());
        assert_eq!(
            comparison.gpu.diagnostics().unwrap().0[11],
            0,
            "Independent optimized traversal differs from the scalar reference"
        );
        eprintln!("GPU independent hierarchy: full-pixel scalar traversal parity");
    }
}

fn compare_cached_requests(
    gpu: &mut Gpu,
    window: &mut TestWindow,
    parameters: RenderParameters,
    stop: &AtomicBool,
) {
    use ash::vk::Handle;
    let mut reference = None;
    let mut forced = Vec::with_capacity(8);
    let mut reused = Vec::with_capacity(8);
    // Keep the existing full-state diagnostic renderer fixed. These intervals
    // measure the request pass only, not production rendering or total FPS.
    for frame in 0..20 {
        let cached = [false, true, true, false][frame % 4];
        gpu.upload(&[], &[], &[]).unwrap();
        if !cached {
            gpu.request_cache.invalidate();
        }
        assert_eq!(
            gpu.request_cache
                .needs_dispatch(parameters, gpu.requests.as_raw()),
            !cached
        );
        window.poll();
        let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
            panic!("Framebuffer changed during the request-cache comparison");
        };
        gpu.submit(index, 0, &[], parameters).unwrap();
        assert!(gpu.wait(stop).unwrap());
        let feedback = gpu.feedback(parameters.page_count as usize);
        if let Some(reference) = &reference {
            assert_eq!(reference, &feedback, "Cached generation masks changed");
        } else {
            reference = Some(feedback);
        }
        assert_eq!(gpu.diagnostics().unwrap().0[11], 0);
        if frame >= 4 {
            let timings = gpu.timings().unwrap();
            let request_ms = (timings[1] - timings[2]).max(0.0);
            if cached {
                reused.push(request_ms);
            } else {
                forced.push(request_ms);
            }
        }
        if frame == 5 {
            wait_for_realm_capture(15);
        }
    }
    for (yaw, pitch) in [(std::f32::consts::PI, -0.5), (0.0, 1.5)] {
        let mut rotated = parameters;
        rotated.camera_yaw_radians = yaw;
        rotated.camera_pitch_radians = pitch;
        gpu.upload(&[], &[], &[]).unwrap();
        assert!(
            !gpu.request_cache
                .needs_dispatch(rotated, gpu.requests.as_raw())
        );
        let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
            panic!("Framebuffer changed during the cached rotation check");
        };
        gpu.submit(index, 0, &[], rotated).unwrap();
        assert!(gpu.wait(stop).unwrap());
        assert_eq!(
            reference.as_ref().unwrap(),
            &gpu.feedback(parameters.page_count as usize)
        );
        assert_eq!(gpu.diagnostics().unwrap().0[11], 0);
    }
    for mut changed in [parameters; 2].into_iter().enumerate().map(|(i, mut p)| {
        if i == 0 {
            p.camera_position[1] += 10.0;
        } else {
            p.vertical_fov_degrees += 5.0;
        }
        p
    }) {
        changed.frame_index += 1;
        let fresh = request_without_presenting(gpu, changed);
        assert!(
            gpu.request_cache
                .needs_dispatch(changed, gpu.requests.as_raw())
        );
        let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
            panic!("Framebuffer changed during request-cache invalidation checks");
        };
        gpu.upload(&[], &[], &[]).unwrap();
        gpu.submit(index, 0, &[], changed).unwrap();
        assert!(gpu.wait(stop).unwrap());
        assert_eq!(fresh, gpu.feedback(changed.page_count as usize));
        assert_eq!(gpu.diagnostics().unwrap().0[11], 0);
    }
    let median = |samples: &mut [f64]| {
        samples.sort_by(f64::total_cmp);
        (samples[3] + samples[4]) * 0.5
    };
    eprintln!(
        "GPU request cache: {} unchanged masks, forced request-pass median {:.3} ms, cached {:.3} ms, 8 observations per path; yaw/pitch reuse and height/FOV invalidation passed; diagnostic rendering excluded",
        parameters.page_count,
        median(&mut forced),
        median(&mut reused),
    );
}

fn audit_page_payloads(
    gpu: &mut Gpu,
    window: &mut TestWindow,
    mut parameters: RenderParameters,
    stop: &AtomicBool,
) {
    use crate::{
        gpu_data::{DIAGNOSTIC_WORDS, GpuGenerationJob, GpuSparseEdit, HEIGHT_GRID_EDGE, layout},
        terrain::{constants::DEFAULT_WORLD_SEED, split_coordinate, terrain_height_voxels},
        world::{TerrainGeneration, Voxel, VoxelCoordinate},
    };
    let split = |v: i64| [v as u32, (v >> 32) as u32];
    parameters.page_count = 0;
    parameters.root_count = 0;
    let height_flag = layout::PAGE_FLAG_HEIGHT_SAMPLES as u32;
    let packed_flag = layout::PAGE_FLAG_PACKED_COLUMNS as u32;
    let surface_origin = |x, z| {
        let height =
            terrain_height_voxels(split_coordinate(x), split_coordinate(z), DEFAULT_WORLD_SEED);
        [x, ((height - 0.5).floor() as i64).div_euclid(16) * 16, z]
    };
    // All three payload kinds, negative/high coordinates, full/empty/partial
    // columns, and sparse edits on the interior and border.
    let cases = [
        (0, 0, TerrainGeneration::Procedural, [-16, 0, -16]),
        (0, 0, TerrainGeneration::Procedural, [0, -8192, 0]),
        (0, 0, TerrainGeneration::Procedural, [0, 16384, 0]),
        (0, 0, TerrainGeneration::Empty, [0, 0, 0]),
        (4, 0, TerrainGeneration::Procedural, [-256, 0, -256]),
        (4, 0, TerrainGeneration::Empty, [0, 0, 0]),
        (
            4,
            height_flag,
            TerrainGeneration::Procedural,
            [-256, 0, -256],
        ),
        (
            4,
            height_flag,
            TerrainGeneration::Procedural,
            [1i64 << 40, 0, -(1i64 << 40)],
        ),
        (
            4,
            height_flag,
            TerrainGeneration::Procedural,
            [-256, -2048, -256],
        ),
        (
            4,
            height_flag,
            TerrainGeneration::Procedural,
            [-256, 2304, -256],
        ),
        (0, packed_flag, TerrainGeneration::Procedural, [0, -8192, 0]),
        (0, packed_flag, TerrainGeneration::Procedural, [0, 16384, 0]),
        (0, packed_flag, TerrainGeneration::Empty, [0, 0, 0]),
        (
            4,
            packed_flag,
            TerrainGeneration::Procedural,
            [-256, 0, -256],
        ),
        (
            0,
            packed_flag,
            TerrainGeneration::Procedural,
            surface_origin(1536, -2560),
        ),
        (
            0,
            packed_flag,
            TerrainGeneration::Procedural,
            surface_origin(-1536, 2560),
        ),
        (
            0,
            packed_flag,
            TerrainGeneration::Procedural,
            surface_origin(1i64 << 40, -(1i64 << 40)),
        ),
    ];
    let mut height_payloads = BTreeMap::new();
    for (case, (lod, flags, generator, origin)) in cases.into_iter().enumerate() {
        let heights = flags == height_flag;
        let edge = 1i64 << lod;
        let mut world = World::new(generator, DEFAULT_WORLD_SEED);
        let mut edits = Vec::new();
        if flags == 0 {
            for cell in [[-1, 0, -1], [3, 4, 5]] {
                let p = VoxelCoordinate {
                    x: origin[0] + cell[0] * edge,
                    y: origin[1] + cell[1] * edge,
                    z: origin[2] + cell[2] * edge,
                };
                let value = if world.voxel_at(p) == Voxel::Solid {
                    Voxel::Air
                } else {
                    Voxel::Solid
                };
                world.set_voxel(p, value);
                let [xl, xh] = split(p.x);
                let [yl, yh] = split(p.y);
                let [zl, zh] = split(p.z);
                edits.push(GpuSparseEdit {
                    x_y: [xl, xh, yl, yh],
                    z_value: [zl, zh, value as u32, 0],
                });
            }
        }
        let [xl, xh] = split(origin[0]);
        let [yl, yh] = split(origin[1]);
        let [zl, zh] = split(origin[2]);
        let job = GpuGenerationJob {
            page: [
                flags,
                0,
                lod,
                u32::from(generator == TerrainGeneration::Procedural),
            ],
            origin_xz: [xl, xh, zl, zh],
            origin_y_revision: [yl, yh, case as u32, 1],
            edits: [0, edits.len() as u32, DEFAULT_WORLD_SEED, 1],
        };
        window.poll();
        let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
            panic!("Framebuffer changed during the page-payload audit");
        };
        gpu.upload(&[], &[job], &edits).unwrap();
        gpu.submit(index, 1, &[], parameters).unwrap();
        gpu.wait(stop).unwrap();
        let words = gpu.diagnostics().unwrap().0;
        for z in 0..HEIGHT_GRID_EDGE {
            for x in 0..HEIGHT_GRID_EDGE {
                let px = origin[0] + (x as i64 - 1) * edge;
                let pz = origin[2] + (z as i64 - 1) * edge;
                let expected = if heights {
                    terrain_height_voxels(
                        split_coordinate(px),
                        split_coordinate(pz),
                        DEFAULT_WORLD_SEED,
                    )
                    .to_bits()
                } else {
                    (0..HEIGHT_GRID_EDGE).fold(0u32, |mask, y| {
                        let p = VoxelCoordinate {
                            x: px,
                            y: origin[1] + (y as i64 - 1) * edge,
                            z: pz,
                        };
                        mask | (u32::from(world.voxel_at(p) == Voxel::Solid) << y)
                    })
                };
                let actual = words[DIAGNOSTIC_WORDS + x + z * HEIGHT_GRID_EDGE];
                if heights {
                    // The original GPU generator already differs by up to two
                    // ULPs here from scalar CPU arithmetic. Storage preserves
                    // all 32 bits; this comparison allows arithmetic rounding.
                    let actual = f32::from_bits(actual);
                    let expected = f32::from_bits(expected);
                    assert!(
                        (actual - expected).abs() <= 4.0 * f32::EPSILON * expected.abs().max(1.0),
                        "Height mismatch at {origin:?}, column {x},{z}: {actual} != {expected}"
                    );
                } else {
                    assert_eq!(
                        actual, expected,
                        "Voxel mask mismatch: LOD {lod}, origin {origin:?}, column {x},{z}"
                    );
                }
            }
        }
        if heights {
            let payload = read_payload_words(gpu, 0, layout::PAGE_WORD_COUNT, stop);
            let key = (lod, origin[0], origin[2]);
            if let Some(previous) = height_payloads.insert(key, payload.clone()) {
                assert_eq!(
                    payload, previous,
                    "All height samples and quadrant bounds must be bit-identical across page Y and revision"
                );
            }
        }
    }
    eprintln!(
        "GPU page payloads: packed columns, edited masks, and full-precision heights passed CPU-reference checks in all {} cases",
        cases.len()
    );
}

fn audit_payload_relocation(
    gpu: &mut Gpu,
    window: &mut TestWindow,
    mut parameters: RenderParameters,
    stop: &AtomicBool,
) {
    use crate::{
        gpu_data::layout,
        residency::payload::{PageStorage, PayloadAllocator},
        terrain::{constants::DEFAULT_WORLD_SEED, split_coordinate, terrain_height_voxels},
    };
    assert!(gpu.payload_slab_capacity >= 3);
    parameters.page_count = 0;
    parameters.root_count = 0;
    let mut allocator = PayloadAllocator::new(3);
    let packed: Vec<_> = (0..15).map(|owner| (owner, PageStorage::Packed)).collect();
    assert!(allocator.allocate(&packed).unwrap().is_empty());
    let jobs: Vec<_> = packed
        .iter()
        .map(|&(owner, _)| {
            let x = owner as i64 * 1280 - 8960;
            let z = owner as i64 * -1536 + 6144;
            let height =
                terrain_height_voxels(split_coordinate(x), split_coordinate(z), DEFAULT_WORLD_SEED);
            let y = ((height - 0.5).floor() as i64).div_euclid(16) * 16;
            GpuGenerationJob {
                page: [
                    layout::PAGE_FLAG_PACKED_COLUMNS as u32,
                    allocator.offset(owner).unwrap().word(),
                    0,
                    1,
                ],
                origin_xz: [x as u32, (x >> 32) as u32, z as u32, (z >> 32) as u32],
                origin_y_revision: [y as u32, (y >> 32) as u32, 0, 0],
                edits: [0, 0, DEFAULT_WORLD_SEED, 0],
            }
        })
        .collect();
    window.poll();
    let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
        panic!("Framebuffer changed during payload-relocation generation");
    };
    gpu.upload(&[], &jobs, &[]).unwrap();
    gpu.submit(index, jobs.len(), &[], parameters).unwrap();
    gpu.wait(stop).unwrap();
    let original: Vec<_> = [0, 10]
        .into_iter()
        .map(|owner| {
            (
                owner,
                read_payload_words(
                    gpu,
                    allocator.offset(owner).unwrap().word(),
                    layout::PACKED_PAGE_WORD_COUNT,
                    stop,
                ),
            )
        })
        .collect();
    for owner in 0..15 {
        if owner % layout::PACKED_PAGES_PER_SLAB != 0 {
            assert!(allocator.release(owner));
        }
    }
    let first = allocator.allocate(&[(1, PageStorage::Full)]).unwrap();
    assert_eq!(first.len(), 1);
    assert!(allocator.release(5));
    let second = allocator.allocate(&[(2, PageStorage::Full)]).unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(
        first[0].destination_word, second[0].source_word,
        "The second relocation must depend on the first copy"
    );
    // Copy both dependent batches before generation overwrites their source
    // slabs. Compare the entire payload, including all four quadrant bounds.
    let overwrites: Vec<_> = [1, 2]
        .into_iter()
        .map(|owner| GpuGenerationJob {
            page: [0, allocator.offset(owner).unwrap().word(), 0, 0],
            edits: [0, 0, DEFAULT_WORLD_SEED, 0],
            ..Default::default()
        })
        .collect();
    window.poll();
    let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
        panic!("Framebuffer changed during payload relocation");
    };
    gpu.upload(&[], &overwrites, &[]).unwrap();
    gpu.submit(index, overwrites.len(), &[first, second], parameters)
        .unwrap();
    gpu.wait(stop).unwrap();
    for (owner, expected) in original {
        let actual = read_payload_words(
            gpu,
            allocator.offset(owner).unwrap().word(),
            layout::PACKED_PAGE_WORD_COUNT,
            stop,
        );
        assert_eq!(
            actual, expected,
            "Packed payload {owner} changed during compaction and source reuse"
        );
    }
    eprintln!(
        "GPU payload relocation: dependent copy batches preserved packed columns and quadrant bounds before source-slab reuse"
    );
}

fn read_payload_words(gpu: &mut Gpu, offset: u32, count: usize, stop: &AtomicBool) -> Vec<u32> {
    use ash::vk;
    assert!(!gpu.in_flight);
    let (source, source_offset) = gpu.payload.resolve(offset, count).unwrap();
    assert!(count * 4 <= gpu.buffers.diagnostics.size);
    // SAFETY: The previous frame has completed. This test owns the queue and
    // copies an in-bounds pool range into the host-readable diagnostic buffer.
    // The transfer barrier and fence complete before its mapping is read.
    unsafe {
        let d = &gpu.context.device;
        let command = gpu.command;
        d.reset_command_buffer(command, vk::CommandBufferResetFlags::empty())
            .unwrap();
        d.begin_command_buffer(command, &vk::CommandBufferBeginInfo::default())
            .unwrap();
        d.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE)],
            &[],
            &[],
        );
        d.cmd_copy_buffer(
            command,
            source,
            gpu.buffers.diagnostics.handle,
            &[vk::BufferCopy {
                src_offset: source_offset,
                dst_offset: 0,
                size: count as u64 * 4,
            }],
        );
        d.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::HOST,
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)],
            &[],
            &[],
        );
        d.end_command_buffer(command).unwrap();
        d.reset_fences(&[gpu.fence]).unwrap();
        d.queue_submit(
            gpu.context.graphics_queue,
            &[vk::SubmitInfo::default().command_buffers(&[command])],
            gpu.fence,
        )
        .unwrap();
        gpu.in_flight = true;
    }
    gpu.wait(stop).unwrap();
    gpu.buffers.diagnostics.words(count)
}

fn request_without_presenting(gpu: &mut Gpu, parameters: RenderParameters) -> Vec<u32> {
    record_request_without_presenting(gpu, parameters, None, None).0
}

fn request_without_presenting_with_x_limit(
    gpu: &mut Gpu,
    parameters: RenderParameters,
    maximum_x: u32,
) -> Vec<u32> {
    let mut limits = gpu.context.properties.limits.max_compute_work_group_count;
    limits[0] = limits[0].min(maximum_x);
    let groups = super::dispatch::request_groups(parameters.page_count, limits).unwrap();
    assert!(
        groups[1] > 1,
        "Forced split must dispatch more than one row"
    );
    record_request_without_presenting(gpu, parameters, None, Some(limits)).0
}

fn timed_request_without_presenting(
    gpu: &mut Gpu,
    parameters: RenderParameters,
    queries: ash::vk::QueryPool,
) -> (Vec<u32>, f64) {
    let (masks, elapsed) = record_request_without_presenting(gpu, parameters, Some(queries), None);
    (masks, elapsed.unwrap())
}

fn record_request_without_presenting(
    gpu: &mut Gpu,
    parameters: RenderParameters,
    queries: Option<ash::vk::QueryPool>,
    dispatch_limits: Option<[u32; 3]>,
) -> (Vec<u32>, Option<f64>) {
    use ash::vk;
    assert!(!gpu.in_flight);
    let groups = super::dispatch::request_groups(
        parameters.page_count,
        dispatch_limits.unwrap_or(gpu.context.properties.limits.max_compute_work_group_count),
    )
    .unwrap();
    gpu.request_cache.invalidate();
    // SAFETY: The preceding frame fence has signaled. This test owns the queue,
    // buffers and command buffer. It submits only the request pass, then waits
    // and makes its writes visible before CPU readback. No second view is drawn.
    unsafe {
        let d = &gpu.context.device;
        let command = gpu.command;
        d.reset_command_buffer(command, vk::CommandBufferResetFlags::empty())
            .unwrap();
        d.begin_command_buffer(command, &vk::CommandBufferBeginInfo::default())
            .unwrap();
        if let Some(queries) = queries {
            d.cmd_reset_query_pool(command, queries, 0, 2);
        }
        d.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::HOST,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::HOST_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)],
            &[],
            &[],
        );
        d.cmd_bind_pipeline(command, vk::PipelineBindPoint::COMPUTE, gpu.requests);
        d.cmd_bind_descriptor_sets(
            command,
            vk::PipelineBindPoint::COMPUTE,
            gpu.scene_layout,
            0,
            &[gpu.descriptor_set],
            &[],
        );
        d.cmd_push_constants(
            command,
            gpu.scene_layout,
            vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE,
            0,
            crate::gpu_data::bytes(&[parameters]),
        );
        if let Some(queries) = queries {
            d.cmd_write_timestamp(command, vk::PipelineStageFlags::TOP_OF_PIPE, queries, 0);
        }
        d.cmd_dispatch(command, groups[0], groups[1], groups[2]);
        if let Some(queries) = queries {
            d.cmd_write_timestamp(command, vk::PipelineStageFlags::BOTTOM_OF_PIPE, queries, 1);
        }
        d.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::PipelineStageFlags::HOST,
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)],
            &[],
            &[],
        );
        d.end_command_buffer(command).unwrap();
        d.reset_fences(&[gpu.fence]).unwrap();
        d.queue_submit(
            gpu.context.graphics_queue,
            &[vk::SubmitInfo::default().command_buffers(&[command])],
            gpu.fence,
        )
        .unwrap();
        gpu.in_flight = true;
    }
    assert!(gpu.wait(&AtomicBool::new(false)).unwrap());
    let elapsed = queries.map(|queries| {
        let mut times = [0u64; 2];
        // SAFETY: The owned fence signaled after both request-only timestamp
        // writes. This pool is separate from presented-frame diagnostics.
        unsafe {
            gpu.context
                .device
                .get_query_pool_results(
                    queries,
                    0,
                    &mut times,
                    vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
                )
                .unwrap();
        }
        let mask = u64::MAX >> (64 - gpu.context.timestamp_bits);
        let elapsed = (times[1].wrapping_sub(times[0]) & mask) as f64
            * gpu.context.properties.limits.timestamp_period as f64
            / 1_000_000.0;
        assert!(elapsed.is_finite() && elapsed > 0.0);
        elapsed
    });
    (gpu.feedback(parameters.page_count as usize), elapsed)
}

fn render_offscreen_pixels(gpu: &mut Gpu, parameters: RenderParameters) -> Vec<[u8; 4]> {
    use ash::vk;
    assert!(!gpu.in_flight);
    let width = gpu.extent.width;
    let height = gpu.extent.height;
    let context = std::sync::Arc::clone(&gpu.context);
    let d = &context.device;
    let format = gpu.swapchain_format;
    let byte_len = (width as u64) * (height as u64) * 4;
    let readback = super::Buffer::new(
        std::sync::Arc::clone(&gpu.context),
        byte_len as usize,
        super::BufferMemory::Readback,
    )
    .unwrap();
    // SAFETY: Standalone offscreen image/view/framebuffer using gpu's live render_pass and pipeline;
    // GPU is idle on entry and we wait on the fence before reading back and destroying everything.
    unsafe {
        let image = d
            .create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
                    .extent(vk::Extent3D {
                        width,
                        height,
                        depth: 1,
                    })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(
                        vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
                    )
                    .sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .initial_layout(vk::ImageLayout::UNDEFINED),
                None,
            )
            .unwrap();
        let req = d.get_image_memory_requirements(image);
        let memory_type = super::buffer_memory_type(
            &gpu.context.memory.memory_types[..gpu.context.memory.memory_type_count as usize],
            req.memory_type_bits,
            super::BufferMemory::Device,
        )
        .unwrap();
        let memory = d
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(req.size)
                    .memory_type_index(memory_type),
                None,
            )
            .unwrap();
        d.bind_image_memory(image, memory, 0).unwrap();
        let view = d
            .create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(format)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    }),
                None,
            )
            .unwrap();
        let framebuffer = d
            .create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(gpu.render_pass)
                    .attachments(&[view])
                    .width(width)
                    .height(height)
                    .layers(1),
                None,
            )
            .unwrap();

        let command = gpu.command;
        d.reset_command_buffer(command, vk::CommandBufferResetFlags::empty())
            .unwrap();
        d.begin_command_buffer(command, &vk::CommandBufferBeginInfo::default())
            .unwrap();
        d.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::HOST,
            vk::PipelineStageFlags::FRAGMENT_SHADER,
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::HOST_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ)],
            &[],
            &[],
        );
        d.cmd_begin_render_pass(
            command,
            &vk::RenderPassBeginInfo::default()
                .render_pass(gpu.render_pass)
                .framebuffer(framebuffer)
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: gpu.extent,
                }),
            vk::SubpassContents::INLINE,
        );
        d.cmd_bind_pipeline(command, vk::PipelineBindPoint::GRAPHICS, gpu.graphics);
        d.cmd_set_viewport(
            command,
            0,
            &[vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: width as f32,
                height: height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }],
        );
        d.cmd_set_scissor(
            command,
            0,
            &[vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: gpu.extent,
            }],
        );
        d.cmd_bind_descriptor_sets(
            command,
            vk::PipelineBindPoint::GRAPHICS,
            gpu.scene_layout,
            0,
            &[gpu.descriptor_set],
            &[],
        );
        d.cmd_push_constants(
            command,
            gpu.scene_layout,
            vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE,
            0,
            crate::gpu_data::bytes(&[parameters]),
        );
        d.cmd_draw(command, 3, 1, 0, 0);
        d.cmd_end_render_pass(command);
        // render_pass finalLayout is PRESENT_SRC_KHR; transition to TRANSFER_SRC_OPTIMAL.
        d.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
                .old_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .image(image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                })],
        );
        d.cmd_copy_image_to_buffer(
            command,
            image,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            readback.handle,
            &[vk::BufferImageCopy {
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image_subresource: vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                },
                image_offset: vk::Offset3D { x: 0, y: 0, z: 0 },
                image_extent: vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                },
            }],
        );
        d.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::HOST,
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)],
            &[],
            &[],
        );
        d.end_command_buffer(command).unwrap();
        d.reset_fences(&[gpu.fence]).unwrap();
        d.queue_submit(
            gpu.context.graphics_queue,
            &[vk::SubmitInfo::default().command_buffers(&[command])],
            gpu.fence,
        )
        .unwrap();
        gpu.in_flight = true;
        assert!(gpu.wait(&AtomicBool::new(false)).unwrap());

        d.destroy_framebuffer(framebuffer, None);
        d.destroy_image_view(view, None);
        d.destroy_image(image, None);
        d.free_memory(memory, None);
    }
    let bytes = unsafe {
        std::slice::from_raw_parts(readback.mapped as *const u8, byte_len as usize)
    };
    bytes.as_chunks::<4>().0.to_vec()
}

#[test]
#[ignore = "opens a headless Vulkan surface; requires an accelerated GPU"]
fn no_black_missed_voxel_pixels_in_loaded_terrain() {
    let (surface, mut window) = TestWindow::open(1280, 720);
    let mut gpu = Gpu::new(surface, 0, super::Diagnostics::Disabled).unwrap();
    let world = World::default();
    let camera = crate::renderer::initial_camera(&world, None, -15.0f32.to_radians());
    let tested_capacity = gpu.capacity.min(gpu.payload_slab_capacity).min(101_800);
    let config = ResidencyConfig {
        resident_page_capacity: tested_capacity,
        payload_slab_capacity: tested_capacity,
        ..gpu.residency_config()
    };
    let mut stream = PageStreamer::new(world, config, gpu.job_budget);
    let stop = AtomicBool::new(false);
    let mut feedback = Vec::new();
    let mut last_parameters = None;
    for frame in 0..72 {
        let builds = stream
            .prepare(&camera, &feedback, true, gpu.job_budget)
            .unwrap();
        let table = stream.page_table(&camera);
        let range = stream.surface_elevation_range();
        let (width, height) = window.framebuffer_size().unwrap();
        if gpu.extent.width != width || gpu.extent.height != height {
            assert!(gpu.resize(width, height).unwrap());
        }
        let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
            panic!("Framebuffer changed");
        };
        gpu.upload(&table, &builds.jobs, &builds.edits).unwrap();
        let parameters = RenderParameters {
            camera_position: [0.0, camera.position[1] as f32, 0.0, 0.0],
            camera_yaw_radians: camera.yaw,
            camera_pitch_radians: camera.pitch,
            aspect_ratio: gpu.extent.width as f32 / gpu.extent.height as f32,
            vertical_fov_degrees: camera.fov,
            framebuffer_height: gpu.extent.height as f32,
            maximum_projected_error_pixels: MAXIMUM_ERROR_PIXELS as f32,
            page_count: table.len() as u32,
            root_count: stream.roots.len() as u32,
            frame_index: frame,
            page_capacity: gpu.capacity as u32,
            planet_radius: stream.coordinates.planet_radius() as f32,
            minimum_surface_elevation: range[0],
            maximum_surface_elevation: range[1],
        };
        gpu.submit(index, builds.jobs.len(), &builds.payload_moves, parameters)
            .unwrap();
        gpu.wait(&stop).unwrap();
        last_parameters = Some(parameters);
        feedback = gpu.feedback(table.len());
        if builds.jobs.is_empty() && !builds.table_changed && frame > 0 {
            break;
        }
    }
    let base_parameters = last_parameters.unwrap();
    // Views covering grazing terrain (-15 deg), sloped (-0.5 rad), and full-screen
    // downward views (-1.0, -1.5 rad) where every terrain pixel must hit solid ground.
    let views = [
        ("default_pitch_-15deg", camera.yaw, camera.pitch, 360usize),
        ("default_down_0.5", 0.3, -0.5, 360),
        ("default_down_1.0", 0.3, -1.0, 0),
        ("default_down_1.5", 0.0, -1.5, 0),
    ];
    let stride = gpu.extent.width as usize;
    for (name, yaw, pitch, min_y) in views {
        let mut params = base_parameters;
        params.camera_yaw_radians = yaw;
        params.camera_pitch_radians = pitch;
        let colour = render_offscreen_pixels(&mut gpu, params);
        let black: Vec<(usize, usize)> = colour
            .iter()
            .enumerate()
            .filter(|(i, px)| (*i / stride) >= min_y && px[0] == 0 && px[1] == 0 && px[2] == 0)
            .map(|(i, _)| (i % stride, i / stride))
            .collect();
        assert_eq!(
            black.len(),
            0,
            "View {name} rendered {} black missed-voxel pixels (first: {:?})",
            black.len(),
            &black[..black.len().min(6)]
        );
    }
    let ground_y = (crate::terrain::terrain_height_voxels(
        crate::terrain::split_coordinate(0),
        crate::terrain::split_coordinate(0),
        stream.world.world_seed(),
    ) as f64
        * crate::world_coordinates::VOXEL_EDGE_LENGTH) as f32;
    // Non-zero horizontal camera offset (lazy reanchor without rebuilding the page table)
    // must also render complete terrain with zero black missed-voxel pixels.
    {
        let mut offset_params = base_parameters;
        offset_params.camera_position[0] = 6.25;
        offset_params.camera_position[2] = -4.75;
        offset_params.camera_yaw_radians = 0.2;
        offset_params.camera_pitch_radians = -1.2;
        let colour = render_offscreen_pixels(&mut gpu, offset_params);
        let black = colour
            .iter()
            .filter(|px| px[0] == 0 && px[1] == 0 && px[2] == 0)
            .count();
        assert_eq!(
            black, 0,
            "Lazy-anchor offset horizontal view rendered {black} black missed-voxel pixels"
        );
    }
    // Underground views (inside solid voxel, just below the surface looking up, and
    // deep underground at steep/shallow/horizon pitches) must not hit buried bottom
    // faces (normal.y < -0.5 -> G < 64) or degenerate zero-normal interior faces
    // (encoded near (128, 128, 128) in mode 2).
    gpu.mode = 2;
    unsafe { gpu.context.device.destroy_pipeline(gpu.graphics, None) };
    gpu.graphics = ash::vk::Pipeline::null();
    gpu.create_graphics_pipeline().unwrap();
    for (label, dy, yaw, pitch) in [
        ("inside_solid_down", -0.15f32, 0.4f32, -0.3f32),
        ("near_surface_up", -0.45, 0.78, 1.35),
        ("deep_horizon", -10.0, 0.2, 0.0),
        ("deep_shallow_up", -10.0, 0.0, 0.35),
        ("deep_steep_up", -10.0, 0.0, 1.4),
    ] {
        let mut underground = base_parameters;
        underground.camera_position[1] = ground_y + dy;
        underground.camera_yaw_radians = yaw;
        underground.camera_pitch_radians = pitch;
        let normals = render_offscreen_pixels(&mut gpu, underground);
        let buried_bottom_hits = normals
            .iter()
            .filter(|px| (px[0] != 0 || px[1] != 0 || px[2] != 0) && px[1] < 64)
            .count();
        assert_eq!(
            buried_bottom_hits, 0,
            "Underground {label} view hit {buried_bottom_hits} buried bottom faces"
        );
        let zero_normal_hits = normals
            .iter()
            .filter(|px| {
                px[0].abs_diff(128) <= 2 && px[1].abs_diff(128) <= 2 && px[2].abs_diff(128) <= 2
            })
            .count();
        assert_eq!(
            zero_normal_hits, 0,
            "Underground {label} view hit {zero_normal_hits} zero-normal interior faces"
        );
    }
    window.close();
}
