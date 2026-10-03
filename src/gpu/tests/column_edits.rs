use super::{audit_page_payloads, read_payload_words, wait_for_realm_capture};
use crate::{
    gpu::{Acquire, Diagnostics, Gpu, SurfaceContext},
    gpu_data::{GpuGenerationJob, GpuSparseEdit, RenderParameters, layout},
    lod_policy::MAXIMUM_ERROR_PIXELS,
    terrain::constants::DEFAULT_WORLD_SEED,
    world_coordinates::EARTH_MEAN_RADIUS,
};
use ash::vk;
use std::sync::atomic::AtomicBool;

struct GenerationPipelines<'a> {
    gpu: &'a mut Gpu,
    production: vk::Pipeline,
    reference: vk::Pipeline,
}

impl Drop for GenerationPipelines<'_> {
    fn drop(&mut self) {
        if self.gpu.in_flight {
            let _ = self.gpu.wait_idle();
        }
        self.gpu.compute = self.production;
        // SAFETY: Completed submissions or the idle wait leave no command
        // using this pipeline. This guard owns only the reference pipeline.
        unsafe {
            self.gpu
                .context
                .device
                .destroy_pipeline(self.reference, None);
        }
    }
}

#[test]
#[ignore = "opens a native Vulkan window; requires an accelerated agent realm and an external timeout"]
fn column_edit_generation_matches_independent_rows() {
    const REFERENCE: &[u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/page_build.reference.comp.spv"));
    let mut glfw = glfw::init(glfw::fail_on_errors).unwrap();
    glfw.window_hint(glfw::WindowHint::ClientApi(glfw::ClientApiHint::NoApi));
    glfw.window_hint(glfw::WindowHint::Decorated(false));
    let (mut window, _) = glfw
        .create_window(2560, 1440, "Jord", glfw::WindowMode::Windowed)
        .unwrap();
    let mut gpu = Gpu::new(
        SurfaceContext::new(&glfw, &window).unwrap(),
        0,
        Diagnostics::Timing,
    )
    .unwrap();
    glfw.poll_events();
    let (width, height) = window.get_framebuffer_size();
    gpu.resize(width as u32, height as u32).unwrap();
    assert_eq!((gpu.extent.width, gpu.extent.height), (2560, 1440));
    assert!(gpu.payload_slab_capacity >= 6);
    let parameters = RenderParameters {
        camera_position: [0.0, 128.0, 0.0, 0.0],
        aspect_ratio: gpu.extent.width as f32 / gpu.extent.height as f32,
        vertical_fov_degrees: 60.0,
        framebuffer_height: gpu.extent.height as f32,
        maximum_projected_error_pixels: MAXIMUM_ERROR_PIXELS as f32,
        page_capacity: gpu.capacity as u32,
        planet_radius: EARTH_MEAN_RADIUS as f32,
        minimum_surface_elevation: -244.0,
        maximum_surface_elevation: 532.0,
        ..RenderParameters::default()
    };
    let stop = AtomicBool::new(false);
    audit_page_payloads(&mut gpu, &mut glfw, &mut window, parameters, &stop);
    let production = gpu.compute;
    let reference = gpu.create_generation_pipeline_from(REFERENCE).unwrap();
    let mut pipelines = GenerationPipelines {
        gpu: &mut gpu,
        production,
        reference,
    };

    let mut cases = 0;
    for lod in [0, 4, 12, 19, 30] {
        let edge = 1i64 << lod;
        for generator in [0, 1] {
            for origin in [
                [-16 * edge, -16 * edge, -32 * edge],
                [1i64 << 40, 0, -(1i64 << 40)],
                [-(1i64 << 40), -(1i64 << 40), 1i64 << 40],
            ] {
                let (edits, first, count) = parity_edits(origin, edge);
                let job = generation_job(origin, lod, generator, 0, 0, first, count);
                pipelines.gpu.compute = pipelines.reference;
                generate(
                    pipelines.gpu,
                    &mut glfw,
                    &mut window,
                    &[job],
                    &edits,
                    parameters,
                    &stop,
                );
                let expected = read_payload_words(pipelines.gpu, 0, layout::PAGE_WORD_COUNT, &stop);
                pipelines.gpu.compute = pipelines.production;
                generate(
                    pipelines.gpu,
                    &mut glfw,
                    &mut window,
                    &[job],
                    &edits,
                    parameters,
                    &stop,
                );
                let actual = read_payload_words(pipelines.gpu, 0, layout::PAGE_WORD_COUNT, &stop);
                assert_eq!(
                    actual, expected,
                    "Column-edit payload differs from independent rows: LOD {lod}, generator {generator}, origin {origin:?}"
                );
                cases += 1;
            }
        }
    }
    eprintln!(
        "GPU column edits: {cases} independent cases, {} exact payload words per case including quadrant bounds, native {}x{}",
        layout::PAGE_WORD_COUNT,
        pipelines.gpu.extent.width,
        pipelines.gpu.extent.height
    );
    compare_generation_cost(&mut pipelines, &mut glfw, &mut window, parameters, &stop);
    wait_for_realm_capture(0);
    window.set_should_close(true);
}

fn split(value: i64) -> [u32; 2] {
    [value as u32, (value >> 32) as u32]
}

fn sparse_edit(position: [i64; 3], solid: bool) -> GpuSparseEdit {
    let [xl, xh] = split(position[0]);
    let [yl, yh] = split(position[1]);
    let [zl, zh] = split(position[2]);
    GpuSparseEdit {
        x_y: [xl, xh, yl, yh],
        z_value: [zl, zh, u32::from(solid), 0],
    }
}

fn generation_job(
    origin: [i64; 3],
    lod: u32,
    generator: u32,
    flags: u32,
    word_offset: u32,
    edit_offset: u32,
    edit_count: u32,
) -> GpuGenerationJob {
    let [xl, xh] = split(origin[0]);
    let [yl, yh] = split(origin[1]);
    let [zl, zh] = split(origin[2]);
    GpuGenerationJob {
        page: [flags, word_offset, lod, generator],
        origin_xz: [xl, xh, zl, zh],
        origin_y_revision: [yl, yh, 0, 1],
        edits: [edit_offset, edit_count, DEFAULT_WORLD_SEED, 0],
    }
}

fn parity_edits(origin: [i64; 3], edge: i64) -> (Vec<GpuSparseEdit>, u32, u32) {
    let position = |cell: [i64; 3]| std::array::from_fn(|axis| origin[axis] + cell[axis] * edge);
    // This matching prefix must be ignored by the job's nonzero edit offset.
    let mut edits = vec![sparse_edit(position([3, -1, 5]), true)];
    let first = edits.len() as u32;
    if edge > 1 {
        let mut off_grid = position([3, 0, 5]);
        off_grid[1] += 1;
        edits.push(sparse_edit(off_grid, false));
    }
    for row in 0..18 {
        let cell = [3, row - 1, 5];
        let solid = row % 2 != 0;
        edits.push(sparse_edit(position(cell), solid));
        // Opposite-valued duplicates exercise the earliest-match contract.
        edits.push(sparse_edit(position(cell), !solid));
        for [x, z] in [[-1, -1], [-1, 16], [16, -1], [16, 16]] {
            edits.push(sparse_edit(position([x, row - 1, z]), solid));
        }
    }
    for cell in [
        [3, -2, 5],
        [3, 17, 5],
        [-2, 0, 5],
        [17, 0, 5],
        [3, 0, -2],
        [3, 0, 17],
    ] {
        edits.push(sparse_edit(position(cell), true));
    }
    let count = edits.len() as u32 - first;
    // The first record beyond the job's edit range must also be ignored.
    edits.push(sparse_edit(position([4, -1, 5]), true));
    (edits, first, count)
}

fn generate(
    gpu: &mut Gpu,
    glfw: &mut glfw::Glfw,
    window: &mut glfw::PWindow,
    jobs: &[GpuGenerationJob],
    edits: &[GpuSparseEdit],
    parameters: RenderParameters,
    stop: &AtomicBool,
) -> f64 {
    glfw.poll_events();
    assert!(!window.should_close());
    let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
        panic!("Framebuffer changed during the column-edit comparison");
    };
    gpu.upload(&[], jobs, edits).unwrap();
    gpu.submit(index, jobs.len(), &[], parameters).unwrap();
    assert!(
        gpu.wait(stop).unwrap(),
        "Column-edit comparison interrupted"
    );
    let elapsed = gpu.timings().unwrap()[2];
    assert!(elapsed.is_finite() && elapsed > 0.0);
    elapsed
}

fn compare_generation_cost(
    pipelines: &mut GenerationPipelines<'_>,
    glfw: &mut glfw::Glfw,
    window: &mut glfw::PWindow,
    parameters: RenderParameters,
    stop: &AtomicBool,
) {
    let lod = 19;
    let edge = 1i64 << lod;
    let origin = [-16 * edge, 0, -16 * edge];
    let edits: Vec<_> = (0..653)
        .map(|index| {
            sparse_edit(
                [
                    origin[0] + (index % 16) * edge,
                    (index / 256) * edge,
                    origin[2] + ((index / 16) % 16) * edge,
                ],
                index % 2 != 0,
            )
        })
        .collect();
    let jobs: Vec<_> = (0..6)
        .map(|page| {
            let flags = if page < 4 {
                layout::PAGE_FLAG_HEIGHT_SAMPLES as u32
            } else {
                0
            };
            let mut page_origin = origin;
            page_origin[1] = -(page as i64 % 2) * 16 * edge;
            generation_job(
                page_origin,
                lod,
                1,
                flags,
                (page * layout::PAGE_WORD_COUNT) as u32,
                0,
                edits.len() as u32,
            )
        })
        .collect();
    let mut measured = [Vec::with_capacity(8), Vec::with_capacity(8)];
    let mut paired_difference = Vec::with_capacity(4);
    let mut quartet = [0.0; 4];
    // Two warmup quartets give each pipeline four frames. Four measured
    // quartets keep adjacent pairs and give each pipeline eight observations.
    for frame in 0..24 {
        let position = frame % 4;
        let pipeline = [0, 1, 1, 0][position];
        pipelines.gpu.compute = [pipelines.reference, pipelines.production][pipeline];
        let elapsed = generate(pipelines.gpu, glfw, window, &jobs, &edits, parameters, stop);
        if frame < 8 {
            continue;
        }
        measured[pipeline].push(elapsed);
        quartet[position] = elapsed;
        if position == 3 {
            paired_difference.push((quartet[1] + quartet[2]) / (quartet[0] + quartet[3]) - 1.0);
        }
    }
    // Readback uses separate submissions after timing. Each copy fits the
    // existing one-page diagnostic buffer and includes all quadrant bounds.
    let mut expected = Vec::with_capacity(jobs.len());
    for pipeline in [pipelines.reference, pipelines.production] {
        pipelines.gpu.compute = pipeline;
        generate(pipelines.gpu, glfw, window, &jobs, &edits, parameters, stop);
        for (page, job) in jobs.iter().enumerate() {
            let payload =
                read_payload_words(pipelines.gpu, job.page[1], layout::PAGE_WORD_COUNT, stop);
            if pipeline == pipelines.reference {
                expected.push(payload);
            } else {
                assert_eq!(
                    payload, expected[page],
                    "Stress generation changed payload words on page {page}"
                );
            }
        }
    }
    let reference = median(&mut measured[0]);
    let production = median(&mut measured[1]);
    eprintln!(
        "GPU column-edit generation: LOD {lod}, 4 height pages and 2 full pages, {} edits per job, {} exact stress payload words; independent rows median {reference:.5} ms, production median {production:.5} ms, median difference {:+.2}%, paired ABBA difference {:+.2}%, 8 observations per pipeline after 4 warmups, native {}x{}",
        edits.len(),
        jobs.len() * layout::PAGE_WORD_COUNT,
        (production / reference - 1.0) * 100.0,
        median(&mut paired_difference) * 100.0,
        pipelines.gpu.extent.width,
        pipelines.gpu.extent.height
    );
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    (values[middle - 1] + values[middle]) * 0.5
}
