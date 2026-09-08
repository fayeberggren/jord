use crate::{
    gpu::{Acquire, Gpu, SurfaceContext},
    gpu_data::RenderParameters,
    lod_policy::MAXIMUM_ERROR_PIXELS,
    streaming::PageStreamer,
    world::World,
};
use std::{sync::atomic::AtomicBool, time::Instant};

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
#[ignore = "opens a Vulkan window; requires an authorized workspace and an external timeout"]
fn generation_feedback_is_identical_when_looking_behind_and_up() {
    let mut glfw = glfw::init(glfw::fail_on_errors).unwrap();
    glfw.window_hint(glfw::WindowHint::ClientApi(glfw::ClientApiHint::NoApi));
    glfw.window_hint(glfw::WindowHint::Decorated(false));
    let (mut window, _) = glfw
        .create_window(1280, 720, "Jord", glfw::WindowMode::Windowed)
        .unwrap();
    let mut gpu = Gpu::new(
        SurfaceContext::new(&glfw, &window).unwrap(),
        0,
        super::Diagnostics::Traversal,
    )
    .unwrap();
    let world = World::default();
    let camera = crate::renderer::initial_camera(&world, None, -15.0f32.to_radians());
    let mut stream = PageStreamer::new(world, gpu.capacity, gpu.job_budget);
    let stop = AtomicBool::new(false);
    let started = Instant::now();
    let mut feedback = Vec::new();
    let mut checked = 0;
    let mut last_parameters = None;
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
            glfw.poll_events();
            assert!(
                !window.should_close(),
                "GPU streaming test window closed early"
            );
            let (width, height) = window.get_framebuffer_size();
            if gpu.extent.width != width as u32 || gpu.extent.height != height as u32 {
                gpu.resize(width as u32, height as u32).unwrap();
            }
            match gpu.acquire().unwrap() {
                Acquire::Image { index, .. } => break index,
                Acquire::Resize => gpu.resize(width as u32, height as u32).unwrap(),
                Acquire::Timeout => continue,
            }
        };
        gpu.upload(&table, &builds.jobs, &builds.edits);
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
        gpu.submit(index, builds.jobs.len(), parameters).unwrap();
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
        if builds.jobs.is_empty() && frame > 0 {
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
    // Identical data, camera, framebuffer, and generation-free frames. Repeating
    // the order reduces bias from GPU clocks and shader-cache warmup.
    for mode in [0, 8, 8, 0, 6] {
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
            glfw.poll_events();
            assert!(!window.should_close());
            let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
                panic!("Framebuffer changed during the controlled renderer comparison");
            };
            gpu.upload(&[], &[], &[]);
            gpu.submit(index, 0, parameters).unwrap();
            gpu.wait(&stop).unwrap();
            measured.push(gpu.timings().unwrap()[0]);
            if mode == 6 {
                assert_eq!(
                    gpu.diagnostics().unwrap().0[11],
                    0,
                    "Full-pixel cached traversal differs from the uncached reference"
                );
            }
        }
        measured.sort_by(f64::total_cmp);
        eprintln!(
            "GPU page search: mode {mode}, median {:.3} ms, {} resident pages, native {}x{}",
            (measured[1] + measured[2]) * 0.5,
            parameters.page_count,
            gpu.extent.width,
            gpu.extent.height
        );
    }
    // Keep the loaded pages fixed while testing other directions and a new
    // camera-relative anchor. Mode 6 also checks 15,625 synthetic box rays and
    // horizontal bounds, including parallel directions and clipped intervals.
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
        gpu.upload(&table, &[], &[]);
        gpu.submit(index, 0, moved_parameters).unwrap();
        gpu.wait(&stop).unwrap();
        assert_eq!(
            gpu.diagnostics().unwrap().0[11],
            0,
            "Traversal differs after camera rotation or reanchoring"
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
    window.set_should_close(true);
}

fn request_without_presenting(gpu: &mut Gpu, parameters: RenderParameters) -> Vec<u32> {
    use ash::vk;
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
        d.cmd_dispatch(command, parameters.page_count.div_ceil(64), 1, 1);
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
    gpu.wait(&AtomicBool::new(false)).unwrap();
    gpu.feedback(parameters.page_count as usize)
}
