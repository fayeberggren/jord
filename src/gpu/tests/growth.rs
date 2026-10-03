use super::{read_payload_words, request_without_presenting, wait_for_realm_capture};
use crate::{
    gpu::{Acquire, Diagnostics, Gpu, Submission},
    gpu_data::{GpuPageEntry, RenderParameters, layout},
    residency::ResidencyConfig,
    streaming::{FrameCost, GenerationBudget, PayloadWork},
};
use ash::vk;
use std::{num::NonZeroUsize, sync::atomic::AtomicBool, time::Instant};

const MAXIMUM_COPY_BYTES: usize = 32 * 1024 * 1024;
const MAXIMUM_FRAMES: usize = 128;

pub(super) fn compare(
    gpu: &mut Gpu,
    table: &[GpuPageEntry],
    mut parameters: RenderParameters,
    stop: &AtomicBool,
) {
    let started = Instant::now();
    assert!(!gpu.in_flight && !gpu.is_growing() && gpu.mode == 0);
    assert!(gpu.extent.width >= 1280 && gpu.extent.height >= 720);
    let old = gpu.residency_config();
    let limits = gpu.context.properties.limits;
    eprintln!(
        "GPU storage limits: per-stage buffers {}, descriptor-set buffers {}, per-stage resources {}, storage offset alignment {}, allocation count {}",
        limits.max_per_stage_descriptor_storage_buffers,
        limits.max_descriptor_set_storage_buffers,
        limits.max_per_stage_resources,
        limits.min_storage_buffer_offset_alignment,
        limits.max_memory_allocation_count,
    );
    let old_pool_bytes = gpu.buffers[0].size;
    let old_handles = gpu.buffers[..3]
        .iter()
        .map(|b| b.handle)
        .collect::<Vec<_>>();
    let target = super::super::growth::next_config(
        old,
        gpu.context.properties.limits.max_storage_buffer_range,
    )
    .expect("Native growth fixture requires headroom for a larger payload pool");
    assert_eq!(
        target.payload_slab_capacity,
        old.payload_slab_capacity + old.payload_slab_capacity.div_ceil(2),
        "Native growth fixture requires the full fifty-percent payload increase"
    );
    gpu.upload(table, &[], &[]);
    let masks = request_without_presenting(gpu, parameters);
    assert!(masks.iter().any(|mask| *mask != 0));
    let samples = payload_samples(gpu, table, stop);
    check_hit_parity(gpu, table, parameters, stop);

    let mut budget = GenerationBudget::new(gpu.job_budget);
    // No refresh estimate is needed for this fixed fixture. The budget uses its
    // conservative twenty-percent policy on measured CPU plus GPU frame work.
    for _ in 0..4 {
        check_deadline(started);
        let (submission, upload_cpu_ms) = draw(gpu, parameters, 0);
        assert!(gpu.wait(stop).unwrap());
        budget.observe(frame_cost(gpu, &submission, upload_cpu_ms));
    }
    wait_for_realm_capture(0);
    gpu.begin_growth().unwrap();
    assert!(gpu.is_growing());
    assert_config(gpu.residency_config(), old);
    assert!(!gpu.poll_growth().unwrap());
    assert_config(gpu.residency_config(), old);

    let mut completed_bytes = 0usize;
    let mut copy_frames = 0usize;
    let mut frame_count = 0usize;
    let mut activated = false;
    let mut maximum_measured_work_ms = 0.0f64;
    for frame in 0..MAXIMUM_FRAMES {
        check_deadline(started);
        assert!(gpu.is_growing());
        assert_config(gpu.residency_config(), old);
        assert_eq!(
            gpu.buffers[..3]
                .iter()
                .map(|b| b.handle)
                .collect::<Vec<_>>(),
            old_handles,
            "Replacement storage became visible before activation"
        );
        let limit = budget.copy_limit((old_pool_bytes - completed_bytes).min(MAXIMUM_COPY_BYTES));
        assert!(limit <= MAXIMUM_COPY_BYTES && limit.is_multiple_of(4));
        let (submission, upload_cpu_ms) = draw(gpu, parameters, limit);
        assert!(submission.growth_copy_bytes <= limit);
        assert!(submission.growth_copy_bytes.is_multiple_of(4));
        if submission.growth_copy_bytes != 0 && copy_frames == 0 {
            assert!(
                submission.growth_copy_bytes <= 64 * 1024,
                "The first copy must use the budget's bounded calibration probe"
            );
        }
        assert_config(gpu.residency_config(), old);
        assert!(gpu.in_flight);
        assert!(gpu.is_growing());
        assert!(
            gpu.wait(stop).unwrap(),
            "Native growth fixture was interrupted"
        );
        // Completing even the final fence does not publish replacement storage.
        assert_config(gpu.residency_config(), old);
        let cost = frame_cost(gpu, &submission, upload_cpu_ms);
        let measured_work_ms = cost.render_ms + cost.publication_ms + cost.generation_ms;
        maximum_measured_work_ms = maximum_measured_work_ms.max(measured_work_ms);
        completed_bytes += submission.growth_copy_bytes;
        assert!(completed_bytes <= old_pool_bytes);
        copy_frames += usize::from(submission.growth_copy_bytes != 0);
        budget.observe(cost);
        eprintln!(
            "GPU growth frame {frame}: allowance {limit} bytes, copied {} bytes, completed {completed_bytes}/{old_pool_bytes} bytes, measured CPU+GPU work {measured_work_ms:.6} ms, payload {:.6} ms, publication {:.6} ms",
            submission.growth_copy_bytes, cost.generation_ms, cost.publication_ms
        );
        frame_count = frame + 1;
        if gpu.poll_growth().unwrap() {
            assert_eq!(
                completed_bytes, old_pool_bytes,
                "Replacement storage activated before every old payload byte completed its copy fence"
            );
            activated = true;
            break;
        }
        assert_config(gpu.residency_config(), old);
        assert!(completed_bytes < old_pool_bytes);
    }
    assert!(
        activated,
        "Native growth fixture did not finish within {MAXIMUM_FRAMES} frames"
    );
    assert!(
        copy_frames > 1,
        "Native growth fixture must exercise staged copies"
    );
    assert!(!gpu.is_growing());
    assert_config(gpu.residency_config(), target);
    assert!(
        !gpu.poll_growth().unwrap(),
        "Growth activation must be reported once"
    );
    assert!(gpu.buffers[0].size > old_pool_bytes);
    for (buffer, old_handle) in gpu.buffers[..3].iter().zip(&old_handles) {
        assert_ne!(buffer.handle, *old_handle);
    }

    check_deadline(started);
    parameters.page_capacity = gpu.capacity as u32;
    gpu.upload(table, &[], &[]);
    for (offset, expected) in &samples {
        let actual = read_payload_words(gpu, *offset, expected.len(), stop);
        assert_eq!(
            actual, *expected,
            "Retained payload bits changed at word {offset}"
        );
    }
    let restored_masks = request_without_presenting(gpu, parameters);
    assert_eq!(
        restored_masks, masks,
        "Capacity growth changed exact request masks"
    );
    check_hit_parity(gpu, table, parameters, stop);
    draw(gpu, parameters, 0);
    assert!(gpu.wait(stop).unwrap());
    wait_for_realm_capture(1);
    check_deadline(started);
    let percentiles = budget.work_percentiles_ms();
    eprintln!(
        "GPU exact growth: {} -> {} payload slabs, {} -> {} page capacity, {completed_bytes} retained pool bytes copied across {copy_frames}/{frame_count} frames, {} exact valid-payload samples, {} identical request masks, full-pixel Hit/reference parity before and after, native {}x{}, CPU+GPU work p95 {:.6} ms p99 {:.6} ms max {:.6} ms, {:.3} s; copy limits use measured prediction, not time preemption",
        old.payload_slab_capacity,
        gpu.payload_slab_capacity,
        old.resident_page_capacity,
        gpu.capacity,
        samples.len(),
        masks.len(),
        gpu.extent.width,
        gpu.extent.height,
        percentiles[0],
        percentiles[1],
        maximum_measured_work_ms,
        started.elapsed().as_secs_f64()
    );
}

fn check_deadline(started: Instant) {
    assert!(
        started.elapsed().as_secs_f64() < 20.0,
        "Native growth fixture exceeded twenty seconds"
    );
}

fn assert_config(actual: ResidencyConfig, expected: ResidencyConfig) {
    assert_eq!(
        actual.resident_page_capacity,
        expected.resident_page_capacity
    );
    assert_eq!(actual.payload_slab_capacity, expected.payload_slab_capacity);
    assert_eq!(actual.request_capacity, expected.request_capacity);
}

fn payload_samples(
    gpu: &mut Gpu,
    table: &[GpuPageEntry],
    stop: &AtomicBool,
) -> Vec<(u32, Vec<u32>)> {
    let mut samples = Vec::new();
    let mut kinds = [Vec::new(), Vec::new(), Vec::new()];
    for page in table {
        // Empty and uniform pages do not read their payload. Sample only the
        // words generated for valid height, packed-column, or full-column pages.
        if page.data[2] & ((1 << 1) | (1 << 2)) != 0 {
            continue;
        }
        let kind = if page.data[2] & layout::PAGE_FLAG_HEIGHT_SAMPLES as u32 != 0 {
            0
        } else if page.data[2] & layout::PAGE_FLAG_PACKED_COLUMNS as u32 != 0 {
            1
        } else {
            2
        };
        kinds[kind].push(page.data[0]);
    }
    assert!(!kinds[0].is_empty() && !kinds[1].is_empty());
    for (kind, offsets) in kinds.iter_mut().enumerate() {
        offsets.sort_unstable();
        offsets.dedup();
        if offsets.is_empty() {
            continue;
        }
        let count = if kind == 1 {
            layout::PACKED_PAGE_WORD_COUNT
        } else {
            layout::PAGE_WORD_COUNT
        };
        let mut selected = vec![
            offsets[0],
            offsets[offsets.len() / 2],
            *offsets.last().unwrap(),
        ];
        selected.dedup();
        for offset in selected {
            let words = read_payload_words(gpu, offset, count, stop);
            samples.push((offset, words));
        }
    }
    samples
}

fn draw(gpu: &mut Gpu, parameters: RenderParameters, copy_limit: usize) -> (Submission, f64) {
    let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
        panic!("Framebuffer changed during the native growth fixture");
    };
    let upload_started = Instant::now();
    gpu.upload(&[], &[], &[]);
    let upload_cpu_ms = upload_started.elapsed().as_secs_f64() * 1000.0;
    (
        gpu.submit(index, 0, &[], parameters, copy_limit).unwrap(),
        upload_cpu_ms,
    )
}

fn frame_cost(gpu: &Gpu, submission: &Submission, upload_cpu_ms: f64) -> FrameCost {
    let times = gpu.timings().unwrap();
    assert!(times.into_iter().all(|ms| ms.is_finite() && ms >= 0.0));
    assert!(times[0] >= times[1] && times[1] >= times[2]);
    let copying = submission.growth_copy_bytes != 0;
    let publication_cpu_ms = if copying {
        submission.terrain_command_cpu_ms
    } else {
        0.0
    };
    let render_cpu_ms = upload_cpu_ms + submission.command_cpu_ms - publication_cpu_ms;
    assert!(render_cpu_ms >= 0.0);
    let cost = FrameCost {
        render_ms: render_cpu_ms + times[0] - times[1],
        publication_ms: publication_cpu_ms + times[1] - times[2],
        generation_ms: times[2],
        terrain_publication: copying,
        work: NonZeroUsize::new(submission.growth_copy_bytes)
            .map_or(PayloadWork::None, |bytes| PayloadWork::Copy { bytes }),
    };
    let accounted = cost.render_ms + cost.publication_ms + cost.generation_ms;
    let measured = upload_cpu_ms + submission.command_cpu_ms + times[0];
    assert!(
        (accounted - measured).abs() < 0.000001,
        "Growth work accounting lost measured CPU or GPU cost"
    );
    cost
}

fn check_hit_parity(
    gpu: &mut Gpu,
    table: &[GpuPageEntry],
    parameters: RenderParameters,
    stop: &AtomicBool,
) {
    struct ParityPipeline<'a> {
        gpu: &'a mut Gpu,
        original: vk::Pipeline,
        diagnostics: Diagnostics,
        temporary: vk::Pipeline,
    }
    impl Drop for ParityPipeline<'_> {
        fn drop(&mut self) {
            if self.gpu.in_flight {
                let _ = self.gpu.wait_idle();
            }
            self.gpu.mode = 0;
            self.gpu.diagnostics = self.diagnostics;
            self.gpu.graphics = self.original;
            // SAFETY: The parity frame finished or cleanup waited for idle.
            // This guard owns only the temporary comparison pipeline.
            unsafe {
                self.gpu
                    .context
                    .device
                    .destroy_pipeline(self.temporary, None)
            };
        }
    }
    assert!(!gpu.in_flight && gpu.mode == 0);
    let original = gpu.graphics;
    let diagnostics = gpu.diagnostics;
    let mut parity = ParityPipeline {
        gpu,
        original,
        diagnostics,
        temporary: vk::Pipeline::null(),
    };
    parity.gpu.mode = 6;
    parity.gpu.diagnostics = Diagnostics::Traversal;
    parity.gpu.graphics = vk::Pipeline::null();
    parity.gpu.create_graphics_pipeline().unwrap();
    parity.temporary = parity.gpu.graphics;
    parity.gpu.upload(table, &[], &[]);
    draw(parity.gpu, parameters, 0);
    assert!(parity.gpu.wait(stop).unwrap());
    assert_eq!(
        parity.gpu.diagnostics().unwrap().0[11],
        0,
        "Native growth view changed exact fine/coarse/blended Hit bits, lineage, or completion against uncached traversal"
    );
}
