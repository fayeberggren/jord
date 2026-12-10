use super::{read_payload_words, request_without_presenting, wait_for_realm_capture};
use crate::{
    gpu::{Acquire, Buffer, BufferMemory, Diagnostics, Gpu},
    gpu_data::{GpuGenerationJob, GpuPageEntry, PAGE_BYTES, RenderParameters, layout},
    residency::{ResidencyConfig, payload::PayloadMove},
    terrain::{constants::DEFAULT_WORLD_SEED, split_coordinate, terrain_height_voxels},
};
use ash::vk::{self, Handle};
use std::{
    sync::{Arc, atomic::AtomicBool},
    time::Instant,
};

const MAXIMUM_FRAMES: usize = 128;

pub(super) fn compare(
    gpu: &mut Gpu,
    table: &[GpuPageEntry],
    mut parameters: RenderParameters,
    stop: &AtomicBool,
) {
    let started = Instant::now();
    assert!(!gpu.in_flight && !gpu.is_growing() && gpu.mode == 0);
    assert_eq!(table.len(), 101_800);
    assert!(gpu.extent.width >= 1280 && gpu.extent.height >= 720);
    assert_eq!(gpu.payload.bank_count(), 1);
    let old = gpu.residency_config();
    let old_pool_bytes = gpu.payload.byte_len();
    let old_bank = gpu.payload.bank(0).handle;
    let old_table = gpu.buffers.table.handle;
    let old_feedback = gpu.buffers.feedback.handle;
    let target = super::super::growth::next_config(
        old,
        gpu.context.properties.limits.max_storage_buffer_range,
        gpu.payload.bank_count(),
    )
    .expect("Native growth fixture requires headroom for another payload bank");
    assert_eq!(
        target.payload_slab_capacity,
        old.payload_slab_capacity + old.payload_slab_capacity.div_ceil(2),
        "Native growth fixture requires the full fifty-percent payload increase"
    );
    gpu.upload(table, &[], &[]).unwrap();
    let masks = request_without_presenting(gpu, parameters);
    assert!(masks.iter().any(|mask| *mask != 0));
    let samples = payload_samples(gpu, table, stop);
    check_hit_parity(gpu, table, parameters, stop);
    draw(gpu, parameters);
    assert!(gpu.wait(stop).unwrap());
    assert!(
        !gpu.request_cache
            .needs_dispatch(parameters, gpu.requests.as_raw())
    );
    wait_for_realm_capture(0);

    gpu.begin_growth().unwrap();
    assert!(gpu.is_growing());
    assert_config(gpu.residency_config(), old);
    assert_eq!(gpu.payload.bank(0).handle, old_bank);
    assert_eq!(gpu.buffers.table.handle, old_table);
    assert_eq!(gpu.buffers.feedback.handle, old_feedback);
    let mut frame_count = 0;
    let poll_started = Instant::now();
    let mut activated = gpu.poll_growth().unwrap();
    let mut activation_cpu_ms = if activated {
        poll_started.elapsed().as_secs_f64() * 1000.0
    } else {
        0.0
    };
    for _ in 0..MAXIMUM_FRAMES {
        if activated {
            break;
        }
        check_deadline(started);
        assert!(gpu.is_growing());
        assert_config(gpu.residency_config(), old);
        assert_eq!(gpu.payload.bank_count(), 1);
        assert_eq!(gpu.payload.byte_len(), old_pool_bytes);
        assert_eq!(gpu.payload.bank(0).handle, old_bank);
        assert_eq!(gpu.buffers.table.handle, old_table);
        assert_eq!(gpu.buffers.feedback.handle, old_feedback);
        draw(gpu, parameters);
        assert!(gpu.in_flight && gpu.is_growing());
        assert_config(gpu.residency_config(), old);
        assert!(
            gpu.wait(stop).unwrap(),
            "Native growth fixture was interrupted"
        );
        // A completed render fence alone cannot publish the appended bank.
        assert_config(gpu.residency_config(), old);
        assert_eq!(gpu.payload.bank(0).handle, old_bank);
        assert_eq!(gpu.buffers.table.handle, old_table);
        assert_eq!(gpu.buffers.feedback.handle, old_feedback);
        frame_count += 1;
        let poll_started = Instant::now();
        activated = gpu.poll_growth().unwrap();
        if activated {
            activation_cpu_ms = poll_started.elapsed().as_secs_f64() * 1000.0;
        }
    }
    assert!(
        activated,
        "Native growth did not finish within {MAXIMUM_FRAMES} frames"
    );
    assert!(!gpu.is_growing());
    assert_config(gpu.residency_config(), target);
    assert!(
        !gpu.poll_growth().unwrap(),
        "Growth activation must be reported once"
    );
    assert_eq!(gpu.payload.bank_count(), 2);
    assert_eq!(gpu.payload.bank(0).handle, old_bank);
    assert_eq!(gpu.payload.bank(0).size, old_pool_bytes);
    assert!(gpu.payload.byte_len() > old_pool_bytes);
    assert_eq!(gpu.payload.slab_capacity(), target.payload_slab_capacity);
    assert_eq!(
        gpu.payload
            .resolve((old_pool_bytes / 4) as u32, layout::PAGE_WORD_COUNT)
            .unwrap(),
        (gpu.payload.bank(1).handle, 0),
        "The appended bank must begin at the old pool's exact end"
    );
    assert_ne!(gpu.buffers.table.handle, old_table);
    assert_ne!(gpu.buffers.feedback.handle, old_feedback);
    assert!(
        gpu.request_cache
            .needs_dispatch(parameters, gpu.requests.as_raw())
    );

    check_deadline(started);
    parameters.page_capacity = gpu.capacity as u32;
    let upload_started = Instant::now();
    gpu.upload(table, &[], &[]).unwrap();
    let upload_cpu_ms = upload_started.elapsed().as_secs_f64() * 1000.0;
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
    draw(gpu, parameters);
    assert!(gpu.wait(stop).unwrap());
    wait_for_realm_capture(1);
    check_deadline(started);
    check_generation_and_relocation(
        gpu,
        table,
        parameters,
        stop,
        started,
        old.payload_slab_capacity,
    );
    check_payload_only_append(gpu, table, parameters, &masks, stop, started);
    eprintln!(
        "GPU exact growth: {} -> {} payload slabs, {} -> {} page capacity, retained bank handle and {old_pool_bytes} bytes, zero growth payload copies, activation after {frame_count} render fences in {activation_cpu_ms:.6} ms CPU, table upload {upload_cpu_ms:.6} ms CPU, {} exact valid-payload samples, {} identical request masks, full-pixel Hit/reference parity before and after, native {}x{}, {:.3} s",
        old.payload_slab_capacity,
        gpu.payload_slab_capacity,
        old.resident_page_capacity,
        gpu.capacity,
        samples.len(),
        masks.len(),
        gpu.extent.width,
        gpu.extent.height,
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

fn check_payload_only_append(
    gpu: &mut Gpu,
    table: &[GpuPageEntry],
    parameters: RenderParameters,
    masks: &[u32],
    stop: &AtomicBool,
    started: Instant,
) {
    assert!(!gpu.in_flight && !gpu.is_growing());
    assert_eq!(gpu.payload.bank_count(), 2);
    let old = gpu.residency_config();
    let target = ResidencyConfig {
        payload_slab_capacity: old.payload_slab_capacity + 2,
        ..old
    };
    let old_bytes = gpu.payload.byte_len();
    let old_banks = [gpu.payload.bank(0).handle, gpu.payload.bank(1).handle];
    let metadata = [gpu.buffers.table.handle, gpu.buffers.feedback.handle];
    draw(gpu, parameters);
    assert!(gpu.wait(stop).unwrap());
    assert!(
        !gpu.request_cache
            .needs_dispatch(parameters, gpu.requests.as_raw())
    );
    gpu.growth = Some(
        super::super::growth::Growth::start(
            Arc::clone(&gpu.context),
            old,
            target,
            gpu.context.memory_budget,
        )
        .unwrap(),
    );
    assert_config(gpu.residency_config(), old);
    let mut activated = gpu.poll_growth().unwrap();
    for _ in 0..MAXIMUM_FRAMES {
        if activated {
            break;
        }
        check_deadline(started);
        assert_config(gpu.residency_config(), old);
        assert_eq!(gpu.payload.bank_count(), 2);
        assert_eq!(gpu.payload.byte_len(), old_bytes);
        assert_eq!(
            [gpu.payload.bank(0).handle, gpu.payload.bank(1).handle],
            old_banks
        );
        assert_eq!(
            [gpu.buffers.table.handle, gpu.buffers.feedback.handle],
            metadata
        );
        draw(gpu, parameters);
        assert!(gpu.wait(stop).unwrap());
        assert_config(gpu.residency_config(), old);
        assert_eq!(gpu.payload.bank_count(), 2);
        assert_eq!(
            [gpu.payload.bank(0).handle, gpu.payload.bank(1).handle],
            old_banks
        );
        assert_eq!(
            [gpu.buffers.table.handle, gpu.buffers.feedback.handle],
            metadata
        );
        activated = gpu.poll_growth().unwrap();
    }
    assert!(
        activated,
        "Payload-only append did not finish within {MAXIMUM_FRAMES} frames"
    );
    assert!(!gpu.is_growing() && !gpu.poll_growth().unwrap());
    assert_config(gpu.residency_config(), target);
    assert_eq!(gpu.payload.bank_count(), 3);
    assert_eq!(
        [gpu.payload.bank(0).handle, gpu.payload.bank(1).handle],
        old_banks
    );
    assert_eq!(
        [gpu.buffers.table.handle, gpu.buffers.feedback.handle],
        metadata
    );
    assert_eq!(gpu.payload.byte_len(), old_bytes + 2 * PAGE_BYTES);
    assert_eq!(gpu.payload.bank(2).size, 2 * PAGE_BYTES);
    assert_eq!(
        gpu.payload
            .resolve((old_bytes / 4) as u32, layout::PAGE_WORD_COUNT)
            .unwrap(),
        (gpu.payload.bank(2).handle, 0)
    );
    assert!(
        gpu.request_cache
            .needs_dispatch(parameters, gpu.requests.as_raw())
    );
    gpu.upload(table, &[], &[]).unwrap();
    assert_eq!(
        request_without_presenting(gpu, parameters),
        masks,
        "Payload-only append changed loaded request masks"
    );

    let bank_handles = [
        gpu.payload.bank(0).handle,
        gpu.payload.bank(1).handle,
        gpu.payload.bank(2).handle,
    ];
    let bytes = gpu.payload.byte_len();
    assert!(!gpu.in_flight);
    let invalid = Buffer::new(Arc::clone(&gpu.context), 4, BufferMemory::Device).unwrap();
    assert!(
        gpu.payload.append(invalid).is_err(),
        "An incomplete slab must fail append preflight"
    );
    assert_eq!(gpu.payload.bank_count(), 3);
    assert_eq!(gpu.payload.byte_len(), bytes);
    assert_eq!(
        [
            gpu.payload.bank(0).handle,
            gpu.payload.bank(1).handle,
            gpu.payload.bank(2).handle
        ],
        bank_handles
    );
    assert_eq!(
        [gpu.buffers.table.handle, gpu.buffers.feedback.handle],
        metadata
    );
    assert_config(gpu.residency_config(), target);
    check_deadline(started);
    eprintln!(
        "GPU payload-only append: {} new bank bytes, existing table and feedback handles reused, exact loaded request masks preserved; invalid four-byte append left all banks and capacities unchanged",
        2 * PAGE_BYTES
    );
}

fn payload_samples(
    gpu: &mut Gpu,
    table: &[GpuPageEntry],
    stop: &AtomicBool,
) -> Vec<(u32, Vec<u32>)> {
    let mut samples = Vec::new();
    let mut kinds = [Vec::new(), Vec::new(), Vec::new()];
    for page in table {
        if page.data[2] & (1 << 1) != 0 {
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
            samples.push((offset, read_payload_words(gpu, offset, count, stop)));
        }
    }
    samples
}

fn draw(gpu: &mut Gpu, parameters: RenderParameters) {
    submit(gpu, &[], &[], parameters);
}

fn submit(
    gpu: &mut Gpu,
    jobs: &[GpuGenerationJob],
    moves: &[Vec<PayloadMove>],
    parameters: RenderParameters,
) {
    let Acquire::Image { index, .. } = gpu.acquire().unwrap() else {
        panic!("Framebuffer changed during the native growth fixture");
    };
    gpu.upload(&[], jobs, &[]).unwrap();
    gpu.submit(index, jobs.len(), moves, parameters).unwrap();
}

struct GenerationPipeline<'a> {
    gpu: &'a mut Gpu,
    original: vk::Pipeline,
    reference: vk::Pipeline,
}

impl Drop for GenerationPipeline<'_> {
    fn drop(&mut self) {
        if self.gpu.in_flight {
            let _ = self.gpu.wait_idle();
        }
        self.gpu.compute = self.original;
        // SAFETY: This guard owns the temporary pipeline, and its GPU work ended.
        unsafe {
            self.gpu
                .context
                .device
                .destroy_pipeline(self.reference, None)
        };
    }
}

fn check_generation_and_relocation(
    gpu: &mut Gpu,
    table: &[GpuPageEntry],
    mut parameters: RenderParameters,
    stop: &AtomicBool,
    started: Instant,
    old_slabs: usize,
) {
    assert!(old_slabs >= 4 && gpu.payload_slab_capacity - old_slabs >= 4);
    let slab_words = layout::PAGE_WORD_COUNT as u32;
    let old_scratch = ((old_slabs - 4) * layout::PAGE_WORD_COUNT) as u32;
    let new_scratch = (old_slabs * layout::PAGE_WORD_COUNT) as u32;
    for page in table {
        if page.data[2] & (1 << 1) != 0 {
            continue;
        }
        let words = if page.data[2] & layout::PAGE_FLAG_PACKED_COLUMNS as u32 != 0 {
            layout::PACKED_PAGE_WORD_COUNT as u32
        } else {
            slab_words
        };
        assert!(
            page.data[0] + words <= old_scratch,
            "Generation scratch overlaps loaded terrain"
        );
    }
    parameters.page_count = 0;
    parameters.root_count = 0;
    let packed_flag = layout::PAGE_FLAG_PACKED_COLUMNS as u32;
    for flags in [
        1 << 1,
        1 << 2,
        (1 << 1) | packed_flag,
        (1 << 2) | packed_flag,
    ] {
        let invalid = GpuGenerationJob {
            page: [flags, (gpu.payload.byte_len() / 4 - 1) as u32, 0, 0],
            ..Default::default()
        };
        assert!(
            gpu.upload(&[], &[invalid], &[]).is_err(),
            "Empty/uniform generation still writes its payload and must reject a truncated bank range"
        );
    }
    let original = gpu.compute;
    let reference = gpu
        .create_generation_pipeline_from(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/page_build.unbanked.comp.spv"
        )))
        .unwrap();
    let pipelines = GenerationPipeline {
        gpu,
        original,
        reference,
    };
    let old_jobs = generation_jobs(old_scratch, 0);
    pipelines.gpu.compute = pipelines.reference;
    submit(pipelines.gpu, &old_jobs, &[], parameters);
    assert!(pipelines.gpu.wait(stop).unwrap());
    let expected = read_jobs(pipelines.gpu, &old_jobs, stop);
    let new_jobs = generation_jobs(new_scratch, 0);
    pipelines.gpu.compute = pipelines.original;
    submit(pipelines.gpu, &new_jobs, &[], parameters);
    assert!(pipelines.gpu.wait(stop).unwrap());
    let encoded = pipelines.gpu.buffers.jobs.words(new_jobs.len() * 16);
    for (index, job) in new_jobs.iter().enumerate() {
        assert_eq!(
            encoded[index * 16],
            job.page[0] | (1 << super::super::payload_pool::BANK_SHIFT)
        );
        assert_eq!(encoded[index * 16 + 1], job.page[1]);
    }
    assert_eq!(
        read_jobs(pipelines.gpu, &new_jobs, stop),
        expected,
        "Appended-bank generation differs from the unbanked generator"
    );
    check_deadline(started);

    // Every first destination is a later source, across both bank directions.
    // Generation then reuses both early source slabs and intermediate slabs.
    let first: Vec<_> = old_jobs
        .iter()
        .map(|job| PayloadMove {
            source_word: job.page[1],
            destination_word: new_scratch + 2 * slab_words + job.page[1] - old_scratch,
            word_count: payload_words(job) as u32,
        })
        .collect();
    let second: Vec<_> = first
        .iter()
        .map(|movement| PayloadMove {
            source_word: movement.destination_word,
            destination_word: old_scratch + 2 * slab_words + movement.source_word - old_scratch,
            word_count: movement.word_count,
        })
        .collect();
    for batch in [&first, &second] {
        for source in batch {
            for destination in batch {
                assert!(
                    source.source_word + source.word_count <= destination.destination_word
                        || destination.destination_word + destination.word_count
                            <= source.source_word,
                    "A relocation transaction contains overlapping source and destination ranges"
                );
            }
        }
    }
    let mut overwrites = generation_jobs(old_scratch, 8192);
    overwrites.extend(generation_jobs(new_scratch + 2 * slab_words, 16384));
    submit(pipelines.gpu, &overwrites, &[first, second], parameters);
    assert!(pipelines.gpu.wait(stop).unwrap());
    let destination_jobs = generation_jobs(old_scratch + 2 * slab_words, 0);
    assert_eq!(
        read_jobs(pipelines.gpu, &destination_jobs, stop),
        expected,
        "Dependent cross-bank copies changed full heights or packed columns during source reuse"
    );
    assert_eq!(
        read_jobs(pipelines.gpu, &new_jobs, stop),
        expected,
        "Cross-bank relocation changed unrelated appended-bank payloads"
    );
    assert_ne!(
        read_jobs(pipelines.gpu, &old_jobs, stop),
        expected,
        "The relocation regression must actually overwrite its early sources"
    );
    check_deadline(started);
    eprintln!(
        "GPU appended bank: all {} full-height words and {} packed words at each of five positions match the unbanked generator; dependent bank-0 -> bank-1 -> bank-0 copies survived generation overwriting their sources",
        layout::PAGE_WORD_COUNT,
        layout::PACKED_PAGE_WORD_COUNT
    );
}

fn generation_jobs(base: u32, displacement: i64) -> Vec<GpuGenerationJob> {
    let mut jobs = Vec::with_capacity(1 + layout::PACKED_PAGES_PER_SLAB);
    for index in 0..=layout::PACKED_PAGES_PER_SLAB {
        let height = index == 0;
        let lod = if height { 4 } else { 0 };
        let x = -8960 + index as i64 * 1280 + displacement;
        let z = 6144 - index as i64 * 1536 + displacement;
        let y = if height {
            0
        } else {
            let elevation =
                terrain_height_voxels(split_coordinate(x), split_coordinate(z), DEFAULT_WORLD_SEED);
            ((elevation - 0.5).floor() as i64).div_euclid(16) * 16
        };
        let flags = if height {
            layout::PAGE_FLAG_HEIGHT_SAMPLES
        } else {
            layout::PAGE_FLAG_PACKED_COLUMNS
        } as u32;
        let offset = if height {
            base
        } else {
            base + layout::PAGE_WORD_COUNT as u32
                + ((index - 1) * layout::PACKED_PAGE_WORD_COUNT) as u32
        };
        jobs.push(GpuGenerationJob {
            page: [flags, offset, lod, 1],
            origin_xz: [x as u32, (x >> 32) as u32, z as u32, (z >> 32) as u32],
            origin_y_revision: [y as u32, (y >> 32) as u32, 0, 1],
            edits: [0, 0, DEFAULT_WORLD_SEED, 0],
        });
    }
    jobs
}

fn payload_words(job: &GpuGenerationJob) -> usize {
    if job.page[0] & layout::PAGE_FLAG_PACKED_COLUMNS as u32 != 0 {
        layout::PACKED_PAGE_WORD_COUNT
    } else {
        layout::PAGE_WORD_COUNT
    }
}

fn read_jobs(gpu: &mut Gpu, jobs: &[GpuGenerationJob], stop: &AtomicBool) -> Vec<Vec<u32>> {
    jobs.iter()
        .map(|job| read_payload_words(gpu, job.page[1], payload_words(job), stop))
        .collect()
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
            // SAFETY: This guard owns the temporary pipeline, and its GPU work ended.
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
    parity.gpu.upload(table, &[], &[]).unwrap();
    draw(parity.gpu, parameters);
    assert!(parity.gpu.wait(stop).unwrap());
    assert_eq!(
        parity.gpu.diagnostics().unwrap().0[11],
        0,
        "Native growth changed exact fine/coarse/blended Hit bits, lineage, or completion against uncached traversal"
    );
}
