use super::*;

const CAPACITY: usize = 1_048_576;
const RECORD_WORDS: usize = 28;
const HIT_WORDS: usize = 12;
const CONTROL_WORDS: usize = 21;
const WORKGROUP: u32 = 64;

/// Replays actual stride-eight fragment page calls, including classification cost.
/// This module and every allocation it owns exist only in the ignored GPU test.
pub(super) fn compare_page_replay(gpu: &mut Gpu, parameters: RenderParameters) -> Result<()> {
    if gpu.in_flight || gpu.context.timestamp_bits == 0 {
        return Err("Page replay needs an idle GPU with timestamp support".into());
    }
    let started = std::time::Instant::now();
    let mut replay = Replay::new(gpu)?;
    let baseline = compare_case(gpu, &mut replay, parameters, "default", true)?;
    let mut height_calls = baseline[1];
    // These views retain the exact loaded page table and payloads. They stress
    // the same snapshot at greater distance, without claiming a fully loaded
    // production scene at the new camera positions.
    for (altitude, yaw, fov) in [
        (1024.0, 0.0, 60.0),
        (4096.0, std::f32::consts::FRAC_PI_2, 75.0),
    ] {
        let mut farther = parameters;
        farther.camera_position[1] = altitude;
        farther.camera_yaw_radians = yaw;
        farther.camera_pitch_radians = -1.5;
        farther.vertical_fov_degrees = fov;
        let label = format!("fixed snapshot downward y={altitude:.0}, yaw={yaw:.3}, FOV={fov:.0}");
        height_calls += compare_case(gpu, &mut replay, farther, &label, false)?[1];
    }
    if height_calls == 0 {
        eprintln!(
            "GPU actual-page replay: no height-sample calls in the default or farther fixed-snapshot views; height replay timing remains untested"
        );
    }
    eprintln!(
        "GPU actual-page replay total harness {:.3} s",
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

fn compare_case(
    gpu: &mut Gpu,
    replay: &mut Replay,
    parameters: RenderParameters,
    label: &str,
    capture_marker: bool,
) -> Result<[u32; 3]> {
    let started = std::time::Instant::now();
    replay.reset_control(0);
    {
        let original = (
            gpu.graphics,
            gpu.requests,
            gpu.scene_layout,
            gpu.descriptor_set,
        );
        let capture = Capture { gpu, original };
        capture.gpu.graphics = replay.capture;
        capture.gpu.requests = replay.requests;
        capture.gpu.scene_layout = replay.layout;
        capture.gpu.descriptor_set = replay.set;
        let Acquire::Image { index, .. } = capture.gpu.acquire()? else {
            return Err("Framebuffer unavailable during page replay capture".into());
        };
        capture.gpu.submit(index, 0, &[], parameters)?;
        capture.gpu.wait(&AtomicBool::new(false))?;
        if capture_marker {
            super::tests::wait_for_realm_capture(14);
        }
    }
    let control = replay.control.words(CONTROL_WORDS);
    let count = control[0] as usize;
    if count > CAPACITY || control[1] != 0 || control[2] != 0 {
        return Err(format!("Invalid page replay capture for {label}: count={count}, capacity={CAPACITY}, overflow={}, invalid={}", control[1], control[2]).into());
    }
    if count == 0 {
        if capture_marker {
            return Err("Default page replay capture contains no page calls".into());
        }
        eprintln!(
            "GPU actual-page replay {label}: zero calls in the frozen loaded snapshot; no timing or Hit parity observations"
        );
        return Ok([0; 3]);
    }
    replay.read_capture(count)?;
    let records = replay.records_readback.words(count * RECORD_WORDS);
    let pages = gpu.buffers.table.words(parameters.page_count as usize * 36);
    let mut histogram = [0u32; 3];
    for record in records.as_chunks::<RECORD_WORDS>().0 {
        let page = record[12] as usize;
        if page >= parameters.page_count as usize || record[13] > 1 {
            return Err(format!(
                "Invalid captured page metadata: page={page}, reference={}",
                record[13]
            )
            .into());
        }
        histogram[page_kind(pages[page * 36 + 26])] += 1;
    }
    let mut mixed = Vec::with_capacity(8);
    let mut grouped = Vec::with_capacity(8);
    let mut paired = Vec::with_capacity(4);
    let mut quartet = [0.0; 4];
    // One warmup quartet gives each path two executions. Four measured ABBA
    // quartets keep their observations adjacent in the same frozen page pool.
    for frame in 0..20 {
        let position = frame % 4;
        let is_grouped = [false, true, true, false][position];
        let elapsed = replay.run(parameters, count, histogram, is_grouped)?;
        replay.validate(&records, histogram, is_grouped)?;
        if frame < 4 {
            continue;
        }
        quartet[position] = elapsed;
        if is_grouped {
            grouped.push(elapsed);
        } else {
            mixed.push(elapsed);
        }
        if position == 3 {
            paired.push((quartet[1] + quartet[2]) / (quartet[0] + quartet[3]) - 1.0);
        }
    }
    eprintln!(
        "GPU actual-page replay {label}: {count} stride-8 calls, kinds uniform/height/DDA={histogram:?}, full 12-word Hit parity; mixed {:.3} ms, GPU classification + grouped {:.3} ms, paired ABBA difference {:+.2}%, 8 observations per path, native {}x{}, case {:.3} s",
        median(&mut mixed),
        median(&mut grouped),
        median(&mut paired) * 100.0,
        gpu.extent.width,
        gpu.extent.height,
        started.elapsed().as_secs_f64()
    );
    Ok(histogram)
}

fn page_kind(flags: u32) -> usize {
    if flags & (1 << 2) != 0 {
        0
    } else if flags & layout::PAGE_FLAG_HEIGHT_SAMPLES as u32 != 0 {
        1
    } else {
        2
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    (values[values.len() / 2 - 1] + values[values.len() / 2]) * 0.5
}

struct Capture<'a> {
    gpu: &'a mut Gpu,
    original: (
        vk::Pipeline,
        vk::Pipeline,
        vk::PipelineLayout,
        vk::DescriptorSet,
    ),
}

impl Drop for Capture<'_> {
    fn drop(&mut self) {
        if self.gpu.in_flight {
            let _ = self.gpu.wait_idle();
        }
        (
            self.gpu.graphics,
            self.gpu.requests,
            self.gpu.scene_layout,
            self.gpu.descriptor_set,
        ) = self.original;
        self.gpu.request_cache.invalidate();
    }
}

struct Replay {
    context: Arc<DeviceContext>,
    records: Buffer,
    records_readback: Buffer,
    control: Buffer,
    ids: Buffer,
    ids_readback: Buffer,
    output: Buffer,
    output_readback: Buffer,
    descriptor_layout: vk::DescriptorSetLayout,
    descriptor_pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    layout: vk::PipelineLayout,
    capture: vk::Pipeline,
    requests: vk::Pipeline,
    classify: vk::Pipeline,
    solve: [vk::Pipeline; 4],
    command_pool: vk::CommandPool,
    command: vk::CommandBuffer,
    fence: vk::Fence,
    queries: vk::QueryPool,
}

impl Replay {
    fn new(gpu: &Gpu) -> Result<Self> {
        let context = gpu.context.clone();
        if CAPACITY * RECORD_WORDS * 4 > context.properties.limits.max_storage_buffer_range as usize
        {
            return Err(
                "Device storage-buffer range cannot hold the bounded page replay capture".into(),
            );
        }
        let limits = context.properties.limits;
        if limits.max_per_stage_descriptor_storage_buffers < 25
            || limits.max_descriptor_set_storage_buffers < 25
            || limits.max_per_stage_resources < 25
        {
            return Err(
                "Device storage descriptor limits cannot hold the page replay bindings".into(),
            );
        }
        let mut replay = Self {
            records: Buffer::new(
                context.clone(),
                CAPACITY * RECORD_WORDS * 4,
                BufferMemory::Device,
            )?,
            records_readback: Buffer::new(
                context.clone(),
                CAPACITY * RECORD_WORDS * 4,
                BufferMemory::Readback,
            )?,
            control: indirect_control(context.clone())?,
            ids: Buffer::new(context.clone(), CAPACITY * 3 * 4, BufferMemory::Device)?,
            ids_readback: Buffer::new(context.clone(), CAPACITY * 3 * 4, BufferMemory::Readback)?,
            output: Buffer::new(
                context.clone(),
                CAPACITY * HIT_WORDS * 4,
                BufferMemory::Device,
            )?,
            output_readback: Buffer::new(
                context.clone(),
                CAPACITY * HIT_WORDS * 4,
                BufferMemory::Readback,
            )?,
            context,
            descriptor_layout: vk::DescriptorSetLayout::null(),
            descriptor_pool: vk::DescriptorPool::null(),
            set: vk::DescriptorSet::null(),
            layout: vk::PipelineLayout::null(),
            capture: vk::Pipeline::null(),
            requests: vk::Pipeline::null(),
            classify: vk::Pipeline::null(),
            solve: [vk::Pipeline::null(); 4],
            command_pool: vk::CommandPool::null(),
            command: vk::CommandBuffer::null(),
            fence: vk::Fence::null(),
            queries: vk::QueryPool::null(),
        };
        // SAFETY: This owner retains and destroys each successfully created
        // object, including when any later initialization step fails.
        unsafe {
            let d = &replay.context.device;
            let bindings: Vec<_> = (0..10)
                .map(|binding| {
                    let stages = if matches!(binding, 0 | 1 | 4 | 5 | 6 | 9) {
                        vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE
                    } else {
                        vk::ShaderStageFlags::COMPUTE
                    };
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(binding)
                        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                        .descriptor_count(if binding == 0 {
                            payload_pool::BANK_COUNT as u32
                        } else {
                            1
                        })
                        .stage_flags(stages)
                })
                .collect();
            replay.descriptor_layout = d.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?;
            replay.descriptor_pool = d.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(1)
                    .pool_sizes(&[vk::DescriptorPoolSize {
                        ty: vk::DescriptorType::STORAGE_BUFFER,
                        descriptor_count: 25,
                    }]),
                None,
            )?;
            replay.set = d.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(replay.descriptor_pool)
                    .set_layouts(&[replay.descriptor_layout]),
            )?[0];
            let banks = gpu.payload.descriptors();
            let table = [gpu.buffers.table.descriptor()];
            let feedback = [gpu.buffers.feedback.descriptor()];
            let jobs = [gpu.buffers.jobs.descriptor()];
            let diagnostics = [gpu.buffers.diagnostics.descriptor()];
            let records = [replay.records.descriptor()];
            let control = [replay.control.descriptor()];
            let ids = [replay.ids.descriptor()];
            let output = [replay.output.descriptor()];
            let starts = [gpu.payload.starts_descriptor()];
            let writes = [
                (0, &banks[..]),
                (1, &table[..]),
                (2, &feedback[..]),
                (3, &jobs[..]),
                (4, &diagnostics[..]),
                (5, &records[..]),
                (6, &control[..]),
                (7, &ids[..]),
                (8, &output[..]),
                (9, &starts[..]),
            ]
            .map(|(binding, info)| {
                vk::WriteDescriptorSet::default()
                    .dst_set(replay.set)
                    .dst_binding(binding)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .buffer_info(info)
            });
            d.update_descriptor_sets(&writes, &[]);
            replay.layout = d.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&[replay.descriptor_layout])
                    .push_constant_ranges(&[vk::PushConstantRange {
                        stage_flags: vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE,
                        offset: 0,
                        size: 68,
                    }]),
                None,
            )?;
            replay.command_pool = d.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(replay.context.graphics_family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            replay.command = d.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(replay.command_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?[0];
            replay.fence = d.create_fence(&vk::FenceCreateInfo::default(), None)?;
            replay.queries = d.create_query_pool(
                &vk::QueryPoolCreateInfo::default()
                    .query_type(vk::QueryType::TIMESTAMP)
                    .query_count(2),
                None,
            )?;
        }
        replay.capture = capture_pipeline(&replay, gpu.render_pass)?;
        replay.requests = compute_pipeline(
            &replay,
            include_bytes!(concat!(env!("OUT_DIR"), "/page_requests.comp.spv")),
            None,
        )?;
        replay.classify = compute_pipeline(
            &replay,
            include_bytes!(concat!(env!("OUT_DIR"), "/trace_classify.comp.spv")),
            None,
        )?;
        for kind in 0..4 {
            replay.solve[kind] = compute_pipeline(
                &replay,
                include_bytes!(concat!(env!("OUT_DIR"), "/trace_replay.comp.spv")),
                Some(kind as u32),
            )?;
        }
        Ok(replay)
    }

    fn reset_control(&mut self, count: usize) {
        let mut words = [0u32; CONTROL_WORDS];
        words[0] = count as u32;
        words[3] = CAPACITY as u32;
        for offset in [12, 15, 18] {
            words[offset + 1] = 1;
            words[offset + 2] = 1;
        }
        self.control.write(0, &words);
    }

    fn read_capture(&mut self, count: usize) -> Result<()> {
        // SAFETY: Capture completed on the same queue. The fragment-to-transfer
        // dependency makes its device-local records visible to the copy.
        unsafe {
            let d = &self.context.device;
            let command = self.command;
            d.reset_command_buffer(command, vk::CommandBufferResetFlags::empty())?;
            d.begin_command_buffer(command, &vk::CommandBufferBeginInfo::default())?;
            let before = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::SHADER_READ)];
            d.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::PipelineStageFlags::TRANSFER | vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &before,
                &[],
                &[],
            );
            d.cmd_copy_buffer(
                command,
                self.records.handle,
                self.records_readback.handle,
                &[vk::BufferCopy {
                    src_offset: 0,
                    dst_offset: 0,
                    size: (count * RECORD_WORDS * 4) as u64,
                }],
            );
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)];
            d.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &host,
                &[],
                &[],
            );
            d.end_command_buffer(command)?;
            d.reset_fences(&[self.fence])?;
            d.queue_submit(
                self.context.graphics_queue,
                &[vk::SubmitInfo::default().command_buffers(&[command])],
                self.fence,
            )?;
            d.wait_for_fences(&[self.fence], true, 2_000_000_000)?;
        }
        Ok(())
    }

    fn run(
        &mut self,
        parameters: RenderParameters,
        count: usize,
        histogram: [u32; 3],
        grouped: bool,
    ) -> Result<f64> {
        self.reset_control(count);
        unsafe {
            let d = &self.context.device;
            let command = self.command;
            d.reset_command_buffer(command, vk::CommandBufferResetFlags::empty())?;
            d.begin_command_buffer(command, &vk::CommandBufferBeginInfo::default())?;
            d.cmd_reset_query_pool(command, self.queries, 0, 2);
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::HOST_WRITE)
                .dst_access_mask(
                    vk::AccessFlags::SHADER_READ
                        | vk::AccessFlags::SHADER_WRITE
                        | vk::AccessFlags::INDIRECT_COMMAND_READ,
                )];
            d.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::HOST,
                vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::DRAW_INDIRECT,
                vk::DependencyFlags::empty(),
                &host,
                &[],
                &[],
            );
            // Poison active output outside the measured interval so omitted
            // or duplicate grouped jobs cannot reuse a previous valid hit.
            d.cmd_fill_buffer(
                command,
                self.output.handle,
                0,
                (count * HIT_WORDS * 4) as u64,
                0xa5a5a5a5,
            );
            let filled = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_WRITE)];
            d.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &filled,
                &[],
                &[],
            );
            d.cmd_bind_descriptor_sets(
                command,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &[self.set],
                &[],
            );
            d.cmd_push_constants(
                command,
                self.layout,
                vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE,
                0,
                bytes(&[parameters]),
            );
            d.cmd_write_timestamp(
                command,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                self.queries,
                0,
            );
            // Keep later compute/indirect work after the start timestamp rather
            // than allowing it to overlap earlier transfer commands.
            d.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::DRAW_INDIRECT,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[],
            );
            if grouped {
                d.cmd_bind_pipeline(command, vk::PipelineBindPoint::COMPUTE, self.classify);
                d.cmd_dispatch(command, (count as u32).div_ceil(WORKGROUP), 1, 1);
                let classified = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(
                        vk::AccessFlags::SHADER_READ | vk::AccessFlags::INDIRECT_COMMAND_READ,
                    )];
                d.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::DRAW_INDIRECT,
                    vk::DependencyFlags::empty(),
                    &classified,
                    &[],
                    &[],
                );
                for kind in 0..3 {
                    d.cmd_bind_pipeline(
                        command,
                        vk::PipelineBindPoint::COMPUTE,
                        self.solve[kind + 1],
                    );
                    d.cmd_dispatch_indirect(command, self.control.handle, (48 + kind * 12) as u64);
                }
            } else {
                d.cmd_bind_pipeline(command, vk::PipelineBindPoint::COMPUTE, self.solve[0]);
                d.cmd_dispatch(command, (count as u32).div_ceil(WORKGROUP), 1, 1);
            }
            d.cmd_write_timestamp(
                command,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                self.queries,
                1,
            );
            // Validation copies are outside both timestamp intervals. Replay
            // storage and queues use device-local memory, like production data.
            let copied = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
            d.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &copied,
                &[],
                &[],
            );
            d.cmd_copy_buffer(
                command,
                self.output.handle,
                self.output_readback.handle,
                &[vk::BufferCopy {
                    src_offset: 0,
                    dst_offset: 0,
                    size: (count * HIT_WORDS * 4) as u64,
                }],
            );
            if grouped {
                let regions: Vec<_> = histogram
                    .iter()
                    .enumerate()
                    .filter(|(_, count)| **count != 0)
                    .map(|(kind, &count)| vk::BufferCopy {
                        src_offset: (kind * CAPACITY * 4) as u64,
                        dst_offset: (kind * CAPACITY * 4) as u64,
                        size: u64::from(count) * 4,
                    })
                    .collect();
                d.cmd_copy_buffer(command, self.ids.handle, self.ids_readback.handle, &regions);
            }
            let readback = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE | vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)];
            d.cmd_pipeline_barrier(
                command,
                vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &readback,
                &[],
                &[],
            );
            d.end_command_buffer(command)?;
            d.reset_fences(&[self.fence])?;
            d.queue_submit(
                self.context.graphics_queue,
                &[vk::SubmitInfo::default().command_buffers(&[command])],
                self.fence,
            )?;
            d.wait_for_fences(&[self.fence], true, 2_000_000_000)?;
            let mut times = [0u64; 2];
            d.get_query_pool_results(
                self.queries,
                0,
                &mut times,
                vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
            )?;
            let mask = u64::MAX >> (64 - self.context.timestamp_bits);
            let elapsed = (times[1].wrapping_sub(times[0]) & mask) as f64
                * self.context.properties.limits.timestamp_period as f64
                / 1_000_000.0;
            if !elapsed.is_finite() || elapsed <= 0.0 {
                return Err(format!("Invalid page replay timestamp interval: {elapsed}").into());
            }
            Ok(elapsed)
        }
    }

    fn validate(&self, records: &[u32], histogram: [u32; 3], grouped: bool) -> Result<()> {
        let count = records.len() / RECORD_WORDS;
        let control = self.control.words(CONTROL_WORDS);
        if control[0] as usize != count
            || control[1] != 0
            || control[2] != 0
            || control[3] as usize != CAPACITY
            || control[7] != 0
            || control[8..12].iter().any(|&value| value != 0)
        {
            return Err(format!("Page replay input/overflow control failed: {control:?}").into());
        }
        if grouped {
            if control[4..7] != histogram || control[4..7].iter().sum::<u32>() as usize != count {
                return Err(format!("Page replay queue histogram mismatch: GPU={:?}, expected={histogram:?}, input={count}", &control[4..7]).into());
            }
            let mut seen = vec![false; count];
            for kind in 0..3 {
                let ids = unsafe {
                    // SAFETY: The shader stores at most capacity IDs per kind,
                    // counts were checked above, and its submission completed.
                    std::slice::from_raw_parts(
                        self.ids_readback.mapped.cast::<u32>().add(kind * CAPACITY),
                        histogram[kind] as usize,
                    )
                };
                for &id in ids {
                    let id = id as usize;
                    if id >= count || seen[id] {
                        return Err(format!("Page replay queue contains duplicate/out-of-range ID: kind={kind}, id={id}").into());
                    }
                    seen[id] = true;
                }
                let dispatch = &control[12 + kind * 3..15 + kind * 3];
                if dispatch != [histogram[kind].div_ceil(WORKGROUP), 1, 1] {
                    return Err(format!(
                        "Page replay indirect dispatch mismatch: kind={kind}, {dispatch:?}"
                    )
                    .into());
                }
            }
        } else if control[4..8].iter().any(|&value| value != 0) {
            return Err(format!(
                "Mixed replay unexpectedly changed grouped queue counts: {control:?}"
            )
            .into());
        }
        let output = self.output_readback.words(count * HIT_WORDS);
        for (index, (record, hit)) in records
            .as_chunks::<RECORD_WORDS>()
            .0
            .iter()
            .zip(output.as_chunks::<HIT_WORDS>().0)
            .enumerate()
        {
            if let Some(word) = record[16..28]
                .iter()
                .zip(hit)
                .position(|(expected, actual)| expected != actual)
            {
                return Err(format!(
                    "Page replay full Hit mismatch: grouped={grouped}, record={index}, page={}, pixel=({},{}), word={word}, expected={:08x}, actual={:08x}, expected_hit={:?}, actual_hit={hit:?}",
                    record[12], record[14], record[15], record[16 + word], hit[word], &record[16..28]
                ).into());
            }
        }
        Ok(())
    }
}

impl Drop for Replay {
    fn drop(&mut self) {
        // SAFETY: Waiting also covers errors after submission. Buffers drop
        // after this body, once every descriptor and command owner is gone.
        unsafe {
            let d = &self.context.device;
            let _ = d.device_wait_idle();
            d.destroy_command_pool(self.command_pool, None);
            d.destroy_fence(self.fence, None);
            d.destroy_query_pool(self.queries, None);
            for pipeline in [self.capture, self.requests, self.classify]
                .into_iter()
                .chain(self.solve)
            {
                d.destroy_pipeline(pipeline, None);
            }
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_descriptor_pool(self.descriptor_pool, None);
            d.destroy_descriptor_set_layout(self.descriptor_layout, None);
        }
    }
}

fn indirect_control(context: Arc<DeviceContext>) -> Result<Buffer> {
    // Existing production buffers never need INDIRECT_BUFFER. Keep this usage
    // and its mapped control allocation entirely within the test harness.
    unsafe {
        let handle = context.device.create_buffer(
            &vk::BufferCreateInfo::default()
                .size((CONTROL_WORDS * 4) as u64)
                .usage(
                    vk::BufferUsageFlags::STORAGE_BUFFER
                        | vk::BufferUsageFlags::INDIRECT_BUFFER
                        | vk::BufferUsageFlags::TRANSFER_SRC
                        | vk::BufferUsageFlags::TRANSFER_DST,
                )
                .sharing_mode(vk::SharingMode::EXCLUSIVE),
            None,
        )?;
        let mut buffer = Buffer {
            handle,
            memory: vk::DeviceMemory::null(),
            mapped: ptr::null_mut(),
            size: CONTROL_WORDS * 4,
            context,
        };
        let d = &buffer.context.device;
        let requirements = d.get_buffer_memory_requirements(handle);
        let memory_type = buffer_memory_type(
            &buffer.context.memory.memory_types[..buffer.context.memory.memory_type_count as usize],
            requirements.memory_type_bits,
            BufferMemory::Upload,
        )
        .ok_or("No mapped memory for page replay indirect control")?;
        if !buffer.context.memory.memory_types[memory_type as usize]
            .property_flags
            .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
        {
            return Err("Page replay requires mapped device-local indirect control memory".into());
        }
        buffer.memory = d.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(memory_type),
            None,
        )?;
        d.bind_buffer_memory(handle, buffer.memory, 0)?;
        buffer.mapped = d
            .map_memory(
                buffer.memory,
                0,
                buffer.size as u64,
                vk::MemoryMapFlags::empty(),
            )?
            .cast();
        ptr::write_bytes(buffer.mapped, 0, buffer.size);
        Ok(buffer)
    }
}

fn compute_pipeline(replay: &Replay, code: &[u8], kind: Option<u32>) -> Result<vk::Pipeline> {
    let shader = Shader::new(replay.context.clone(), code)?;
    let values = [kind.unwrap_or(0)];
    let entries = [vk::SpecializationMapEntry {
        constant_id: 2,
        offset: 0,
        size: 4,
    }];
    let specialization = vk::SpecializationInfo::default()
        .map_entries(&entries)
        .data(bytes(&values));
    let mut stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(shader.handle)
        .name(c"main");
    if kind.is_some() {
        stage = stage.specialization_info(&specialization);
    }
    unsafe {
        match replay.context.device.create_compute_pipelines(
            vk::PipelineCache::null(),
            &[vk::ComputePipelineCreateInfo::default()
                .stage(stage)
                .layout(replay.layout)],
            None,
        ) {
            Ok(pipelines) => Ok(pipelines[0]),
            Err((pipelines, error)) => {
                for pipeline in pipelines {
                    replay.context.device.destroy_pipeline(pipeline, None);
                }
                Err(error.into())
            }
        }
    }
}

fn capture_pipeline(replay: &Replay, render_pass: vk::RenderPass) -> Result<vk::Pipeline> {
    let vertex = Shader::new(
        replay.context.clone(),
        include_bytes!(concat!(env!("OUT_DIR"), "/scene.vert.spv")),
    )?;
    let fragment = Shader::new(
        replay.context.clone(),
        include_bytes!(concat!(env!("OUT_DIR"), "/trace_record.frag.spv")),
    )?;
    let stages = [
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vertex.handle)
            .name(c"main"),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(fragment.handle)
            .name(c"main"),
    ];
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let raster = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let attachments = [vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA)];
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
    let dynamics = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamics);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&multisample)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(replay.layout)
        .render_pass(render_pass);
    unsafe {
        match replay.context.device.create_graphics_pipelines(
            vk::PipelineCache::null(),
            &[info],
            None,
        ) {
            Ok(pipelines) => Ok(pipelines[0]),
            Err((pipelines, error)) => {
                for pipeline in pipelines {
                    replay.context.device.destroy_pipeline(pipeline, None);
                }
                Err(error.into())
            }
        }
    }
}
