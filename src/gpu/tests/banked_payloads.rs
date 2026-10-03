use super::{read_payload_words, request_without_presenting, wait_for_realm_capture};
use crate::{
    gpu::{Acquire, Buffer, BufferMemory, DeviceContext, Diagnostics, Gpu},
    gpu_data::{GpuPageEntry, RenderParameters, layout},
};
use ash::vk;
use std::{collections::BTreeMap, sync::Arc, sync::atomic::AtomicBool, time::Instant};

const BANK_COUNT: usize = 16;
const BANK_SHIFT: u32 = 16;
const BANK_MASK: u32 = 15 << BANK_SHIFT;

#[derive(Clone, Copy, Debug)]
enum Storage {
    Static,
    Array,
}

impl Storage {
    fn scene(self) -> &'static [u8] {
        match self {
            Self::Static => {
                include_bytes!(concat!(env!("OUT_DIR"), "/scene.banked-static.frag.spv"))
            }
            Self::Array => include_bytes!(concat!(env!("OUT_DIR"), "/scene.banked-array.frag.spv")),
        }
    }

    fn requests(self) -> &'static [u8] {
        match self {
            Self::Static => include_bytes!(concat!(
                env!("OUT_DIR"),
                "/page_requests.banked-static.comp.spv"
            )),
            Self::Array => include_bytes!(concat!(
                env!("OUT_DIR"),
                "/page_requests.banked-array.comp.spv"
            )),
        }
    }
}

struct Bank {
    start_word: u32,
    buffer: Buffer,
}

struct Candidate {
    storage: Storage,
    context: Arc<DeviceContext>,
    descriptor_layout: vk::DescriptorSetLayout,
    descriptor_pool: vk::DescriptorPool,
    descriptor_set: vk::DescriptorSet,
    scene_layout: vk::PipelineLayout,
    graphics: [vk::Pipeline; 2],
    requests: vk::Pipeline,
}

impl Drop for Candidate {
    fn drop(&mut self) {
        // SAFETY: Comparison waits for all submissions before dropping candidates.
        // This owner retains the device and owns every handle destroyed here.
        unsafe {
            let d = &self.context.device;
            for pipeline in self.graphics {
                d.destroy_pipeline(pipeline, None);
            }
            d.destroy_pipeline(self.requests, None);
            d.destroy_pipeline_layout(self.scene_layout, None);
            d.destroy_descriptor_pool(self.descriptor_pool, None);
            d.destroy_descriptor_set_layout(self.descriptor_layout, None);
        }
    }
}

#[derive(Clone, Copy)]
struct Original {
    descriptor_set: vk::DescriptorSet,
    scene_layout: vk::PipelineLayout,
    graphics: vk::Pipeline,
    requests: vk::Pipeline,
    mode: u32,
    diagnostics: Diagnostics,
}

struct Comparison<'a> {
    gpu: &'a mut Gpu,
    original: Original,
    table: &'a [GpuPageEntry],
    banked_table: Vec<GpuPageEntry>,
    banks: Vec<Bank>,
    starts: Option<Buffer>,
    candidates: Vec<Candidate>,
    reference_graphics: [vk::Pipeline; 2],
}

impl Drop for Comparison<'_> {
    fn drop(&mut self) {
        // Device idle includes presentation as well as the submission fence.
        let _ = self.gpu.wait_idle();
        self.gpu.descriptor_set = self.original.descriptor_set;
        self.gpu.scene_layout = self.original.scene_layout;
        self.gpu.graphics = self.original.graphics;
        self.gpu.requests = self.original.requests;
        self.gpu.mode = self.original.mode;
        self.gpu.diagnostics = self.original.diagnostics;
        self.gpu.upload(self.table, &[], &[]);
        // SAFETY: The device is idle and only this guard owns these pipelines.
        unsafe {
            for pipeline in self.reference_graphics {
                self.gpu.context.device.destroy_pipeline(pipeline, None);
            }
        }
        // Drop descriptors before the bank buffers they reference.
        self.candidates.clear();
    }
}

pub(super) fn compare(
    gpu: &mut Gpu,
    table: &[GpuPageEntry],
    parameters: RenderParameters,
    stop: &AtomicBool,
) {
    let started = Instant::now();
    assert!(!gpu.in_flight && !gpu.is_growing() && gpu.mode == 0);
    assert_eq!(table.len(), 101_800);
    assert!(gpu.extent.width >= 1280 && gpu.extent.height >= 720);
    assert!(table.iter().any(|page| page.data[2] & (1 << 3) != 0));
    let original = Original {
        descriptor_set: gpu.descriptor_set,
        scene_layout: gpu.scene_layout,
        graphics: gpu.graphics,
        requests: gpu.requests,
        mode: gpu.mode,
        diagnostics: gpu.diagnostics,
    };
    let mut comparison = Comparison {
        gpu,
        original,
        table,
        banked_table: table.to_vec(),
        banks: Vec::with_capacity(BANK_COUNT),
        starts: None,
        candidates: Vec::with_capacity(2),
        reference_graphics: [vk::Pipeline::null(); 2],
    };
    let limits = comparison.gpu.context.properties.limits;
    eprintln!(
        "GPU bank limits: per-stage buffers {}, set buffers {}, per-stage resources {}, descriptor indexing {}",
        limits.max_per_stage_descriptor_storage_buffers,
        limits.max_descriptor_set_storage_buffers,
        limits.max_per_stage_resources,
        comparison.gpu.context.descriptor_indexing,
    );
    assert!(limits.max_per_stage_descriptor_storage_buffers >= 22);
    assert!(limits.max_descriptor_set_storage_buffers >= 22);
    assert!(limits.max_per_stage_resources >= 22);

    comparison.copy_banks(stop);
    comparison.encode_table();
    let sample_count = comparison.check_samples(stop);
    comparison.create_reference_pipelines();
    comparison.create_candidate(Storage::Static);
    if comparison.gpu.context.descriptor_indexing {
        comparison.create_candidate(Storage::Array);
    } else {
        eprintln!(
            "GPU bank Array skipped: storage-buffer nonuniform descriptor indexing unsupported"
        );
    }

    let views = [
        (
            0.0,
            parameters.camera_yaw_radians,
            parameters.camera_pitch_radians,
        ),
        (4.0, std::f32::consts::FRAC_PI_2, -1.0),
        (-1.0, std::f32::consts::PI, -0.35),
        (1.0, parameters.camera_yaw_radians, -1.5),
    ];
    for (view, (height, yaw, pitch)) in views.into_iter().enumerate() {
        check_deadline(started);
        let mut changed = parameters;
        changed.camera_position[1] += height;
        changed.camera_yaw_radians = yaw;
        changed.camera_pitch_radians = pitch;
        comparison.install(None, 1);
        comparison.gpu.upload(table, &[], &[]);
        let expected_masks = request_without_presenting(comparison.gpu, changed);
        comparison.draw(changed, stop);
        assert_eq!(
            comparison.gpu.diagnostics().unwrap().0[11],
            0,
            "Unbanked Hit oracle failed in view {view}"
        );
        for candidate in 0..comparison.candidates.len() {
            check_deadline(started);
            comparison.install(Some(candidate), 1);
            comparison.gpu.upload(&comparison.banked_table, &[], &[]);
            let masks = request_without_presenting(comparison.gpu, changed);
            assert_eq!(
                masks, expected_masks,
                "Banked request masks differ for {:?} view {view}",
                comparison.candidates[candidate].storage
            );
            comparison.draw(changed, stop);
            assert_eq!(
                comparison.gpu.diagnostics().unwrap().0[11],
                0,
                "Banked fine/coarse/blended Hit words, lineage or completion differ for {:?} view {view}",
                comparison.candidates[candidate].storage
            );
        }
    }

    // Captures hold the same native production view with diagnostics disabled.
    comparison.install(None, 0);
    comparison.gpu.upload(table, &[], &[]);
    comparison.draw(parameters, stop);
    wait_for_realm_capture(0);
    for candidate in 0..comparison.candidates.len() {
        comparison.install(Some(candidate), 0);
        comparison.gpu.upload(&comparison.banked_table, &[], &[]);
        comparison.draw(parameters, stop);
        wait_for_realm_capture(candidate + 1);
    }
    if comparison.candidates.len() == 1 {
        comparison.install(None, 0);
        comparison.gpu.upload(table, &[], &[]);
        comparison.draw(parameters, stop);
        wait_for_realm_capture(2);
        eprintln!("GPU bank capture 2 is the restored unbanked baseline; Array was unsupported");
    }

    for (view, (height, yaw, pitch)) in views.into_iter().enumerate() {
        let mut changed = parameters;
        changed.camera_position[1] += height;
        changed.camera_yaw_radians = yaw;
        changed.camera_pitch_radians = pitch;
        for candidate in 0..comparison.candidates.len() {
            let mut reference = Vec::with_capacity(8);
            let mut banked = Vec::with_capacity(8);
            let mut differences = Vec::with_capacity(4);
            let mut quartet = [0.0; 4];
            // One warmup and four measured ABBA quartets, with generation absent.
            for frame in 0..20 {
                check_deadline(started);
                let position = frame % 4;
                let is_banked = [false, true, true, false][position];
                comparison.install(is_banked.then_some(candidate), 0);
                comparison.gpu.upload(
                    if is_banked {
                        &comparison.banked_table
                    } else {
                        table
                    },
                    &[],
                    &[],
                );
                comparison.draw(changed, stop);
                if frame < 4 {
                    continue;
                }
                let elapsed = comparison.gpu.timings().unwrap()[0];
                assert!(elapsed.is_finite() && elapsed > 0.0);
                quartet[position] = elapsed;
                if is_banked {
                    banked.push(elapsed);
                } else {
                    reference.push(elapsed);
                }
                if position == 3 {
                    differences.push((quartet[1] + quartet[2]) / (quartet[0] + quartet[3]) - 1.0);
                }
            }
            eprintln!(
                "GPU banks {:?} view {view}: unbanked {:.3} ms, banked {:.3} ms, paired ABBA {:+.2}%, 8 measured frames per path, native {}x{}",
                comparison.candidates[candidate].storage,
                median(&mut reference),
                median(&mut banked),
                median(&mut differences) * 100.0,
                comparison.gpu.extent.width,
                comparison.gpu.extent.height,
            );
        }
    }
    check_deadline(started);
    eprintln!(
        "GPU bank fixture: {} retained bytes in 16 distinct whole-slab buffers, {sample_count} independent valid-payload readbacks, exact masks and full-pixel Hit/reference parity in four views, {:.3} s",
        comparison.gpu.buffers[0].size,
        started.elapsed().as_secs_f64(),
    );
}

impl Comparison<'_> {
    fn copy_banks(&mut self, stop: &AtomicBool) {
        let slab_words = layout::PAGE_WORD_COUNT;
        assert_eq!(
            self.gpu.buffers[0].size,
            self.gpu.payload_slab_capacity * slab_words * 4
        );
        let slabs_per_bank = self.gpu.payload_slab_capacity.div_ceil(BANK_COUNT);
        assert!((BANK_COUNT - 1) * slabs_per_bank < self.gpu.payload_slab_capacity);
        let starts: Vec<_> = (0..BANK_COUNT)
            .map(|bank| u32::try_from(bank * slabs_per_bank * slab_words).unwrap())
            .collect();
        for (bank, start_word) in starts.iter().copied().enumerate() {
            let start_slab = bank * slabs_per_bank;
            let slabs = slabs_per_bank.min(self.gpu.payload_slab_capacity - start_slab);
            self.banks.push(Bank {
                start_word,
                buffer: Buffer::new(
                    self.gpu.context.clone(),
                    slabs * slab_words * 4,
                    BufferMemory::Device,
                )
                .unwrap(),
            });
        }
        self.starts = Some(
            Buffer::new(
                self.gpu.context.clone(),
                BANK_COUNT * 4,
                BufferMemory::Upload,
            )
            .unwrap(),
        );
        self.starts.as_mut().unwrap().write(0, &starts);
        let old_pool = self.gpu.buffers[0].handle;
        let copies: Vec<_> = self
            .banks
            .iter()
            .map(|bank| {
                (
                    old_pool,
                    bank.buffer.handle,
                    vk::BufferCopy {
                        src_offset: u64::from(bank.start_word) * 4,
                        dst_offset: 0,
                        size: bank.buffer.size as u64,
                    },
                )
            })
            .collect();
        for (_, _, region) in &copies {
            assert!(region.src_offset + region.size <= self.gpu.buffers[0].size as u64);
        }
        transfer(self.gpu, &copies, false, stop);
    }

    fn bank_for(&self, word: u32, count: usize) -> usize {
        let bank = self.banks.partition_point(|bank| bank.start_word <= word) - 1;
        let local = (word - self.banks[bank].start_word) as usize;
        assert!(local <= self.banks[bank].buffer.size / 4);
        assert!(
            count <= self.banks[bank].buffer.size / 4 - local,
            "Payload at global word {word} crosses bank {bank}"
        );
        bank
    }

    fn encode_table(&mut self) {
        for index in 0..self.banked_table.len() {
            let page = self.banked_table[index];
            assert_eq!(page.data[2] & BANK_MASK, 0);
            let count = payload_count(page);
            let bank = self.bank_for(page.data[0], count);
            self.banked_table[index].data[2] |= (bank as u32) << BANK_SHIFT;
        }
    }

    fn check_samples(&mut self, stop: &AtomicBool) -> usize {
        let mut samples = BTreeMap::new();
        let mut kinds = [0usize; 3];
        for page in self.table {
            let count = payload_count(*page);
            if count == 0 {
                continue;
            }
            let kind = if page.data[2] & layout::PAGE_FLAG_HEIGHT_SAMPLES as u32 != 0 {
                0
            } else if page.data[2] & layout::PAGE_FLAG_PACKED_COLUMNS as u32 != 0 {
                1
            } else {
                2
            };
            let bank = self.bank_for(page.data[0], count);
            let position = if kind == 1 {
                page.data[0] as usize % layout::PAGE_WORD_COUNT / layout::PACKED_PAGE_WORD_COUNT
            } else {
                0
            };
            assert!(position < 5);
            samples
                .entry((bank, kind, position))
                .or_insert((page.data[0], count));
            kinds[kind] += 1;
        }
        assert!(
            kinds.into_iter().all(|count| count > 0),
            "Fixture must include height, packed and edited full-column payloads"
        );
        for ((bank, _, _), (word, count)) in &samples {
            let expected = read_payload_words(self.gpu, *word, *count, stop);
            let buffer = &self.banks[*bank].buffer;
            let local = *word - self.banks[*bank].start_word;
            let copies = [(
                buffer.handle,
                self.gpu.buffers[4].handle,
                vk::BufferCopy {
                    src_offset: u64::from(local) * 4,
                    dst_offset: 0,
                    size: *count as u64 * 4,
                },
            )];
            assert!(*count * 4 <= self.gpu.buffers[4].size);
            transfer(self.gpu, &copies, true, stop);
            assert_eq!(
                self.gpu.buffers[4].words(*count),
                expected,
                "Bank {bank} changed valid payload at global word {word}"
            );
        }
        eprintln!(
            "GPU bank valid payloads: {} height, {} packed, {} full-column pages; {} sampled bank/format/packed-slot combinations",
            kinds[0],
            kinds[1],
            kinds[2],
            samples.len()
        );
        samples.len()
    }

    fn create_reference_pipelines(&mut self) {
        self.gpu.scene_layout = self.original.scene_layout;
        for (index, mode) in [0, 6].into_iter().enumerate() {
            self.gpu.mode = mode;
            self.gpu.diagnostics = if index == 0 {
                Diagnostics::Timing
            } else {
                Diagnostics::Traversal
            };
            self.gpu.graphics = vk::Pipeline::null();
            self.gpu.create_graphics_pipeline().unwrap();
            self.reference_graphics[index] = self.gpu.graphics;
        }
    }

    fn create_candidate(&mut self, storage: Storage) {
        let index = self.candidates.len();
        self.candidates.push(Candidate {
            storage,
            context: self.gpu.context.clone(),
            descriptor_layout: vk::DescriptorSetLayout::null(),
            descriptor_pool: vk::DescriptorPool::null(),
            descriptor_set: vk::DescriptorSet::null(),
            scene_layout: vk::PipelineLayout::null(),
            graphics: [vk::Pipeline::null(); 2],
            requests: vk::Pipeline::null(),
        });
        let candidate = &mut self.candidates[index];
        let both = vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE;
        let binding = |number, count, stages| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(number)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(count)
                .stage_flags(stages)
        };
        let mut bindings = vec![binding(
            0,
            if matches!(storage, Storage::Array) {
                16
            } else {
                1
            },
            both,
        )];
        for (number, stages) in [
            (1, both),
            (2, vk::ShaderStageFlags::COMPUTE),
            (3, vk::ShaderStageFlags::COMPUTE),
            (4, both),
            (5, both),
            (9, both),
        ] {
            bindings.push(binding(number, 1, stages));
        }
        if matches!(storage, Storage::Static) {
            for bank in 1..BANK_COUNT {
                bindings.push(binding(bank as u32 + 9, 1, both));
            }
        }
        // SAFETY: The candidate immediately records every created handle for cleanup.
        // All descriptors refer to retained buffers and no frame is in flight.
        unsafe {
            let d = &self.gpu.context.device;
            candidate.descriptor_layout = d
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                    None,
                )
                .unwrap();
            candidate.descriptor_pool = d
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(1)
                        .pool_sizes(&[vk::DescriptorPoolSize {
                            ty: vk::DescriptorType::STORAGE_BUFFER,
                            descriptor_count: 22,
                        }]),
                    None,
                )
                .unwrap();
            candidate.descriptor_set = d
                .allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(candidate.descriptor_pool)
                        .set_layouts(&[candidate.descriptor_layout]),
                )
                .unwrap()[0];
            candidate.scene_layout = d
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(&[candidate.descriptor_layout])
                        .push_constant_ranges(&[vk::PushConstantRange {
                            stage_flags: both,
                            offset: 0,
                            size: 68,
                        }]),
                    None,
                )
                .unwrap();
            let info = |buffer: &Buffer| {
                vk::DescriptorBufferInfo::default()
                    .buffer(buffer.handle)
                    .range(buffer.size as u64)
            };
            let bank_infos: Vec<_> = self.banks.iter().map(|bank| info(&bank.buffer)).collect();
            let existing_infos: Vec<_> = self.gpu.buffers[1..5].iter().map(info).collect();
            let starts_info = [info(self.starts.as_ref().unwrap())];
            let oracle_info = [info(&self.gpu.buffers[0])];
            let write = |number| {
                vk::WriteDescriptorSet::default()
                    .dst_set(candidate.descriptor_set)
                    .dst_binding(number)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            };
            let mut writes = Vec::with_capacity(22);
            match storage {
                Storage::Array => writes.push(write(0).buffer_info(&bank_infos)),
                Storage::Static => {
                    for (bank, info) in bank_infos.iter().enumerate() {
                        writes.push(
                            write(if bank == 0 { 0 } else { bank as u32 + 9 })
                                .buffer_info(std::slice::from_ref(info)),
                        );
                    }
                }
            }
            for (index, info) in existing_infos.iter().enumerate() {
                writes.push(write(index as u32 + 1).buffer_info(std::slice::from_ref(info)));
            }
            writes.push(write(9).buffer_info(&starts_info));
            writes.push(write(5).buffer_info(&oracle_info));
            d.update_descriptor_sets(&writes, &[]);
        }
        self.gpu.scene_layout = candidate.scene_layout;
        self.gpu.mode = 0;
        candidate.requests = self
            .gpu
            .create_request_pipeline_from(storage.requests())
            .unwrap();
        for (pipeline, mode) in [0, 6].into_iter().enumerate() {
            self.gpu.mode = mode;
            self.gpu.diagnostics = if pipeline == 0 {
                Diagnostics::Timing
            } else {
                Diagnostics::Traversal
            };
            self.gpu.graphics = vk::Pipeline::null();
            self.gpu
                .create_graphics_pipeline_from(storage.scene())
                .unwrap();
            candidate.graphics[pipeline] = self.gpu.graphics;
        }
    }

    fn install(&mut self, candidate: Option<usize>, pipeline: usize) {
        assert!(!self.gpu.in_flight);
        self.gpu.mode = [0, 6][pipeline];
        self.gpu.diagnostics = if pipeline == 0 {
            Diagnostics::Timing
        } else {
            Diagnostics::Traversal
        };
        if let Some(index) = candidate {
            let candidate = &self.candidates[index];
            self.gpu.descriptor_set = candidate.descriptor_set;
            self.gpu.scene_layout = candidate.scene_layout;
            self.gpu.graphics = candidate.graphics[pipeline];
            self.gpu.requests = candidate.requests;
        } else {
            self.gpu.descriptor_set = self.original.descriptor_set;
            self.gpu.scene_layout = self.original.scene_layout;
            self.gpu.graphics = self.reference_graphics[pipeline];
            self.gpu.requests = self.original.requests;
        }
        self.gpu.request_cache.invalidate();
    }

    fn draw(&mut self, parameters: RenderParameters, stop: &AtomicBool) {
        let Acquire::Image { index, .. } = self.gpu.acquire().unwrap() else {
            panic!("Framebuffer changed during the banked payload fixture");
        };
        self.gpu.submit(index, 0, &[], parameters, 0).unwrap();
        assert!(
            self.gpu.wait(stop).unwrap(),
            "Banked payload fixture was interrupted"
        );
    }
}

fn payload_count(page: GpuPageEntry) -> usize {
    if page.data[2] & ((1 << 1) | (1 << 2)) != 0 {
        0
    } else if page.data[2] & layout::PAGE_FLAG_PACKED_COLUMNS as u32 != 0 {
        layout::PACKED_PAGE_WORD_COUNT
    } else {
        layout::PAGE_WORD_COUNT
    }
}

fn transfer(
    gpu: &mut Gpu,
    copies: &[(vk::Buffer, vk::Buffer, vk::BufferCopy)],
    readback: bool,
    stop: &AtomicBool,
) {
    assert!(!gpu.in_flight);
    // SAFETY: Caller checked each source/destination range and retains all buffers.
    // This single owned command buffer is fenced before any mapping is read.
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
        for (source, destination, region) in copies {
            d.cmd_copy_buffer(command, *source, *destination, std::slice::from_ref(region));
        }
        d.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::TRANSFER,
            if readback {
                vk::PipelineStageFlags::HOST
            } else {
                vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::FRAGMENT_SHADER
            },
            vk::DependencyFlags::empty(),
            &[vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(if readback {
                    vk::AccessFlags::HOST_READ
                } else {
                    vk::AccessFlags::SHADER_READ
                })],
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
    assert!(
        gpu.wait(stop).unwrap(),
        "Bank payload transfer was interrupted"
    );
}

fn check_deadline(started: Instant) {
    assert!(
        started.elapsed().as_secs_f64() < 20.0,
        "Banked payload experiment exceeded twenty seconds"
    );
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    (values[middle - 1] + values[middle]) * 0.5
}
