//! Draws the loaded world: compute passes trace a ray for every pixel, colour what it
//! hit, and trace more rays where one is not enough. The result is copied to the output.

use crate::{
    camera::Camera,
    frame::{FRAME_BYTES, FrameUniform, GROUPS_OFFSET, JOBS_OFFSET},
    gpu::{Access, Buffer, COLOUR, Gpu, Image, Result, STORAGE_IMAGES, Use, image_barrier},
    openness::{self, CUBE_EDGE, Job, Openness},
    pass::{Bindings, Kind, Pipeline, Sampler, shader},
    streaming::{FrameProgress, LEVELS, SectorTable, Streamer, TableEntry, Update},
};
use ash::vk;
use std::sync::Arc;

/// Frames the CPU may prepare before the GPU has finished the first of them.
pub const FRAMES_IN_FLIGHT: u64 = 2;
const TIMESTAMPS: u32 = 6;

/// What a frame shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Mode {
    #[default]
    Normal,
    /// 64 rays per pixel: slow, and what the normal mode aims at.
    Reference,
    /// Red shows the work done for each ray, green the level it ended in.
    Steps,
}

/// The image a frame ends up in, of [`COLOUR_FORMAT`] and the frame's size, the layout to
/// leave it in, and the queue family that uses it next.
#[derive(Clone, Copy)]
pub struct Output {
    pub image: vk::Image,
    pub layout: vk::ImageLayout,
    pub next_owner: u32,
}

/// GPU time of one frame in milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuTime {
    /// Measuring how much around the camera is solid.
    pub openness: f64,
    /// Finding what every pixel's ray hits.
    pub trace: f64,
    pub shading: f64,
    /// Finding edges and tracing more rays there.
    pub edges: f64,
    /// Copying the image to the output.
    pub copy: f64,
}
impl GpuTime {
    pub fn total(&self) -> f64 {
        self.openness + self.trace + self.shading + self.edges + self.copy
    }
}

/// What every compute shader is told directly. Matches `shaders/world.glsl`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Push {
    frame: u64,
    results: u64,
    scale: u32,
    first_job: u32,
}

/// The compute passes, which share one set of images.
struct Compute {
    bindings: Bindings,
    fill_openness: Pipeline,
    trace_beams: Pipeline,
    trace: Pipeline,
    shade: Pipeline,
    find_edges: Pipeline,
    smooth_edges: Pipeline,
    trace_edges: Pipeline,
    /// Replaces tracing and all that follows in the other modes.
    inspect: Pipeline,
}
/// The images' bindings.
const COLOUR_BINDING: u32 = 0;
const HITS_BINDING: u32 = 1;
const SAMPLED_CUBES_BINDING: u32 = 2;
const WRITTEN_CUBES_BINDING: u32 = 3;
const BEAMS_BINDING: u32 = 4;
const SMOOTHED_BINDING: u32 = 5;
const _: () = assert!(openness::SCALES as u32 + 4 == STORAGE_IMAGES);

/// Images and buffers that depend on the output's size.
struct Targets {
    extent: vk::Extent2D,
    /// What the ray through each pixel's middle saw, and the finished image. Both hold
    /// sRGB-encoded values.
    colour: Image,
    smoothed: Image,
    hits: Image,
    beams: Image,
    /// What passes leave for later ones, ending in lists of pixels on edges.
    results: Buffer,
}

pub struct Renderer {
    mode: Mode,
    compute: Compute,
    _sampler: Sampler,
    /// Shares of solid space around the camera, one image per scale.
    _cubes: Vec<Image>,
    openness: Openness,
    targets: Option<Targets>,
    frames: Vec<Buffer>,
    table: Arc<Buffer>,
    pool: vk::CommandPool,
    commands: Vec<vk::CommandBuffer>,
    queries: vk::QueryPool,
    /// Counts finished frames.
    timeline: vk::Semaphore,
    submitted: u64,
    /// Versions of the levels' groups in each of `frames`.
    written: [[u64; LEVELS]; FRAMES_IN_FLIGHT as usize],
    gpu: Arc<Gpu>,
}

const COMPUTE_READ: Use = (
    vk::PipelineStageFlags2::COMPUTE_SHADER,
    vk::AccessFlags2::SHADER_READ,
);
const COMPUTE_WRITE: Use = (
    vk::PipelineStageFlags2::COMPUTE_SHADER,
    vk::AccessFlags2::SHADER_STORAGE_WRITE,
);
const COPY_WRITE: Use = (
    vk::PipelineStageFlags2::TRANSFER,
    vk::AccessFlags2::TRANSFER_WRITE,
);
const DISPATCH_READ: Use = (
    vk::PipelineStageFlags2::DRAW_INDIRECT,
    vk::AccessFlags2::INDIRECT_COMMAND_READ,
);
const COPY_READ: Use = (
    vk::PipelineStageFlags2::TRANSFER,
    vk::AccessFlags2::TRANSFER_READ,
);

/// Matches `shaders/image.glsl`.
pub const COLOUR_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
/// Pixels per side of a group of the passes that cover the image. Matches the shaders.
const TILE: u32 = 8;
/// Bytes that describe each of the two lists of pixels, and bytes of the results before the
/// lists themselves.
const LIST_HEADER: u64 = 16;
const RESULTS_HEADER: u64 = 2 * LIST_HEADER + 4;

impl Renderer {
    pub fn new(gpu: Arc<Gpu>, mode: Mode) -> Result<Self> {
        let sampler = Sampler::new(&gpu)?;
        let bindings = Bindings::new(
            &gpu,
            &[
                (Kind::Storage, 1),
                (Kind::Storage, 1),
                (Kind::Sampled(sampler.handle), openness::SCALES as u32),
                (Kind::Storage, openness::SCALES as u32),
                (Kind::Storage, 1),
                (Kind::Storage, 1),
            ],
            size_of::<Push>(),
        )?;
        let compute = |code: &[u32]| Pipeline::compute(&bindings, code, mode as u32);
        let compute = Compute {
            fill_openness: compute(shader!("openness.comp"))?,
            trace_beams: compute(shader!("trace_beams.comp"))?,
            trace: compute(shader!("trace.comp"))?,
            shade: compute(shader!("shade.comp"))?,
            find_edges: compute(shader!("find_edges.comp"))?,
            smooth_edges: compute(shader!("smooth_edges.comp"))?,
            trace_edges: compute(shader!("trace_edges.comp"))?,
            inspect: compute(shader!("inspect.comp"))?,
            bindings,
        };
        // SAFETY: all handles are live, and create infos outlive their calls. On an
        // error the process ends, which releases what was created before it.
        unsafe {
            let device = &gpu.device;
            let pool = device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(gpu.queue_family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            let commands = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(FRAMES_IN_FLIGHT as u32),
            )?;
            let queries = device.create_query_pool(
                &vk::QueryPoolCreateInfo::default()
                    .query_type(vk::QueryType::TIMESTAMP)
                    .query_count(TIMESTAMPS * FRAMES_IN_FLIGHT as u32),
                None,
            )?;
            let mut timeline =
                vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
            let timeline = device.create_semaphore(
                &vk::SemaphoreCreateInfo::default().push_next(&mut timeline),
                None,
            )?;
            let cubes = openness_cubes(&gpu, commands[0])?;
            let views: Vec<_> = cubes.iter().map(|cube| cube.view).collect();
            for binding in [SAMPLED_CUBES_BINDING, WRITTEN_CUBES_BINDING] {
                (compute.bindings).write(binding, &views);
            }
            let frames = (0..FRAMES_IN_FLIGHT)
                .map(|_| Buffer::new(&gpu, FRAME_BYTES as u64, Access::Upload))
                .collect::<Result<_>>()?;
            let table = Arc::new(Buffer::new(
                &gpu,
                (SectorTable::ENTRIES * size_of::<TableEntry>()) as u64,
                Access::Upload,
            )?);
            Ok(Self {
                mode,
                compute,
                _sampler: sampler,
                _cubes: cubes,
                openness: Openness::default(),
                targets: None,
                frames,
                table,
                pool,
                commands,
                queries,
                timeline,
                submitted: 0,
                written: Default::default(),
                gpu,
            })
        }
    }

    /// The table the shaders read, for the one streamer that fills it.
    pub fn sector_table(&self) -> SectorTable {
        // SAFETY: the buffer is zeroed, large enough, and kept alive by the owner.
        unsafe { SectorTable::new(self.table.mapped.cast(), self.table.clone()) }
    }

    pub fn progress(&self) -> Result<FrameProgress> {
        // SAFETY: the semaphore is live.
        let completed = unsafe { self.gpu.device.get_semaphore_counter_value(self.timeline)? };
        Ok(FrameProgress {
            submitted: self.submitted,
            completed,
        })
    }

    /// Whether another frame would look different even if nothing changes.
    pub fn is_unfinished(&self) -> bool {
        self.openness.is_unfinished()
    }

    /// Waits until at most `count` submitted frames are unfinished.
    pub fn wait_until_unfinished(&self, count: u64) -> Result<()> {
        let (semaphores, values) = ([self.timeline], [self.submitted.saturating_sub(count)]);
        let wait = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        // SAFETY: the semaphore is live and every awaited value was submitted.
        unsafe { self.gpu.device.wait_semaphores(&wait, u64::MAX)? };
        Ok(())
    }

    /// Makes images for a new output size. Waits for all frames.
    pub fn resize(&mut self, extent: vk::Extent2D) -> Result<()> {
        if (self.targets.as_ref()).is_some_and(|targets| targets.extent == extent) {
            return Ok(());
        }
        self.wait_until_unfinished(0)?;
        self.targets = None;
        let storage = vk::ImageUsageFlags::STORAGE;
        let image = |format, usage| Image::new(&self.gpu, extent.into(), format, usage);
        // The corners of all tiles and one more on every side.
        let beams = vk::Extent2D {
            width: extent.width.div_ceil(TILE) + 3,
            height: extent.height.div_ceil(TILE) + 3,
        };
        let pixels = u64::from(extent.width * extent.height);
        // In the formats that the shaders declare.
        let targets = Targets {
            extent,
            colour: image(COLOUR_FORMAT, storage)?,
            smoothed: image(COLOUR_FORMAT, storage | vk::ImageUsageFlags::TRANSFER_SRC)?,
            hits: image(vk::Format::R32G32B32A32_UINT, storage)?,
            beams: Image::new(&self.gpu, beams.into(), vk::Format::R32G32_SFLOAT, storage)?,
            results: Buffer::new(
                &self.gpu,
                RESULTS_HEADER + 2 * pixels * size_of::<u32>() as u64,
                Access::Local,
            )?,
        };
        let bindings = [
            (COLOUR_BINDING, &targets.colour),
            (HITS_BINDING, &targets.hits),
            (BEAMS_BINDING, &targets.beams),
            (SMOOTHED_BINDING, &targets.smoothed),
        ];
        for (binding, image) in bindings {
            // SAFETY: the wait above means that no frame uses the set, and the images
            // live until the next resize.
            unsafe { (self.compute.bindings).write(binding, &[image.view]) };
        }
        self.targets = Some(targets);
        Ok(())
    }

    /// Submits one frame of the current output size. `update` must hold everything the
    /// streamer returned since the last submitted frame. The output is written after
    /// `acquired` and is ready when `finished` is signalled.
    pub fn render(
        &mut self,
        camera: &Camera,
        streamer: &Streamer,
        update: &Update,
        output: Output,
        acquired: Option<vk::Semaphore>,
        finished: Option<vk::Semaphore>,
    ) -> Result<()> {
        self.wait_until_unfinished(FRAMES_IN_FLIGHT - 1)?;
        let extent = (self.targets.as_ref())
            .ok_or("The renderer has no size yet")?
            .extent;
        let position = camera.position;
        let visible = |level| streamer.visible(level);
        let jobs = self.openness.advance(position, visible, &update.replaced);
        let uniform = FrameUniform::new(
            camera,
            [extent.width, extent.height],
            streamer,
            self.table.address,
            self.openness.uniform(position),
        );
        let slot = (self.submitted % FRAMES_IN_FLIGHT) as usize;
        let buffer = &self.frames[slot];
        // SAFETY: the wait above means that no frame reads this slot's buffer.
        unsafe {
            buffer.write(0, std::slice::from_ref(&uniform));
            for (level, written) in self.written[slot].iter_mut().enumerate() {
                let contents = streamer.contents(level);
                if *written != contents.version {
                    let groups = &*contents.groups;
                    buffer.write(GROUPS_OFFSET + level * size_of_val(groups), groups);
                    *written = contents.version;
                }
            }
            let list: Vec<_> = jobs.iter().map(|(_, job)| *job).collect();
            buffer.write(JOBS_OFFSET, &list);
        }
        let commands = self.commands[slot];
        // SAFETY: the slot's command buffer and queries are idle, all handles are
        // live, and only this thread uses the queue.
        unsafe {
            let device = &self.gpu.device;
            device.begin_command_buffer(
                commands,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            self.record(commands, slot as u32, buffer.address, update, &jobs, output);
            device.end_command_buffer(commands)?;

            let all = vk::PipelineStageFlags2::ALL_COMMANDS;
            let wait: Vec<_> = acquired
                .into_iter()
                .map(|semaphore| {
                    vk::SemaphoreSubmitInfo::default()
                        .semaphore(semaphore)
                        .stage_mask(COPY_WRITE.0)
                })
                .collect();
            let mut signal = vec![
                vk::SemaphoreSubmitInfo::default()
                    .semaphore(self.timeline)
                    .value(self.submitted + 1)
                    .stage_mask(all),
            ];
            signal.extend(finished.map(|semaphore| {
                vk::SemaphoreSubmitInfo::default()
                    .semaphore(semaphore)
                    .stage_mask(all)
            }));
            let command_infos = [vk::CommandBufferSubmitInfo::default().command_buffer(commands)];
            let submit = vk::SubmitInfo2::default()
                .wait_semaphore_infos(&wait)
                .command_buffer_infos(&command_infos)
                .signal_semaphore_infos(&signal);
            device.queue_submit2(self.gpu.queue, &[submit], vk::Fence::null())?;
        }
        self.submitted += 1;
        Ok(())
    }

    /// # Safety
    /// `commands` is recording, `slot` belongs to the frame being recorded, and the
    /// renderer has a size.
    unsafe fn record(
        &self,
        commands: vk::CommandBuffer,
        slot: u32,
        frame: u64,
        update: &Update,
        jobs: &[(usize, Job)],
        output: Output,
    ) {
        let targets = self.targets.as_ref().expect("the renderer has a size");
        let extent = targets.extent;
        let device = &self.gpu.device;
        let undefined = vk::ImageLayout::UNDEFINED;
        let general = vk::ImageLayout::GENERAL;
        let written = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
        let first_query = slot * TIMESTAMPS;
        let results = &targets.results;
        // SAFETY: guaranteed by the caller; all handles are live.
        unsafe {
            let images = |images: &[vk::ImageMemoryBarrier2]| {
                let info = vk::DependencyInfo::default().image_memory_barriers(images);
                device.cmd_pipeline_barrier2(commands, &info);
            };
            let memory = |before: &[Use], after: &[Use]| {
                let all = |uses: &[Use]| {
                    (uses.iter()).fold(Use::default(), |all, one| (all.0 | one.0, all.1 | one.1))
                };
                let (before, after) = (all(before), all(after));
                let barrier = [vk::MemoryBarrier2::default()
                    .src_stage_mask(before.0)
                    .src_access_mask(before.1)
                    .dst_stage_mask(after.0)
                    .dst_access_mask(after.1)];
                let info = vk::DependencyInfo::default().memory_barriers(&barrier);
                device.cmd_pipeline_barrier2(commands, &info);
            };
            let timestamp = |stage, index| {
                device.cmd_write_timestamp2(commands, stage, self.queries, first_query + index);
            };
            device.cmd_reset_query_pool(commands, self.queries, first_query, TIMESTAMPS);
            timestamp(vk::PipelineStageFlags2::TOP_OF_PIPE, 0);

            memory(&[COMPUTE_WRITE, DISPATCH_READ], &[COPY_WRITE]);
            for (index, entry) in &update.patches {
                device.cmd_update_buffer(
                    commands,
                    self.table.handle,
                    u64::from(*index) * size_of::<TableEntry>() as u64,
                    [entry.tree, entry.slab]
                        .map(u64::to_ne_bytes)
                        .as_flattened(),
                );
            }
            let empty = [0u32, 1, 1, 0, 0, 1, 1, 0, 0].map(u32::to_ne_bytes);
            device.cmd_update_buffer(commands, results.handle, 0, empty.as_flattened());
            memory(&[COPY_WRITE], &[COMPUTE_READ, COMPUTE_WRITE]);

            let compute = vk::PipelineBindPoint::COMPUTE;
            let Bindings { layout, set, .. } = self.compute.bindings;
            device.cmd_bind_descriptor_sets(commands, compute, layout, 0, &[set], &[]);
            let bind = |pipeline: &Pipeline, scale: usize, first_job: usize| {
                let push = Push {
                    frame,
                    results: results.address,
                    scale: scale as u32,
                    first_job: first_job as u32,
                };
                // SAFETY: `Push` is plain data without padding.
                let bytes = std::slice::from_raw_parts((&raw const push).cast(), size_of::<Push>());
                device.cmd_bind_pipeline(commands, compute, pipeline.handle);
                let stage = vk::ShaderStageFlags::COMPUTE;
                device.cmd_push_constants(commands, layout, stage, 0, bytes);
            };
            let mut first_job = 0;
            for jobs in jobs.chunk_by(|a, b| a.0 == b.0) {
                bind(&self.compute.fill_openness, jobs[0].0, first_job);
                device.cmd_dispatch(commands, jobs.len() as u32, 1, 1);
                first_job += jobs.len();
            }
            memory(&[COMPUTE_WRITE], &[COMPUTE_READ]);
            timestamp(vk::PipelineStageFlags2::COMPUTE_SHADER, 1);

            let smoothed = targets.smoothed.handle;
            let discarded =
                |image, before| image_barrier(image, [undefined, general], before, COMPUTE_WRITE);
            images(&[
                discarded(smoothed, COPY_READ),
                discarded(targets.colour.handle, COMPUTE_READ),
                discarded(targets.hits.handle, COMPUTE_READ),
                discarded(targets.beams.handle, COMPUTE_READ),
            ]);
            let tiles = [extent.width, extent.height].map(|size| size.div_ceil(TILE));
            bind(&self.compute.trace_beams, 0, 0);
            let [across, down] = tiles.map(|tiles| (tiles + 3).div_ceil(TILE));
            device.cmd_dispatch(commands, across, down, 1);
            memory(&[COMPUTE_WRITE], &[COMPUTE_READ]);
            let traced = vk::PipelineStageFlags2::COMPUTE_SHADER;
            if self.mode == Mode::Normal {
                bind(&self.compute.trace, 0, 0);
                device.cmd_dispatch(commands, tiles[0], tiles[1], 1);
                timestamp(traced, 2);
                memory(&[COMPUTE_WRITE], &[COMPUTE_READ]);
                bind(&self.compute.shade, 0, 0);
                device.cmd_dispatch(commands, tiles[0], tiles[1], 1);
                timestamp(traced, 3);
                memory(&[COMPUTE_WRITE], &[COMPUTE_READ]);
                bind(&self.compute.find_edges, 0, 0);
                device.cmd_dispatch(commands, tiles[0], tiles[1], 1);
                let lists = [&self.compute.smooth_edges, &self.compute.trace_edges];
                for (list, pass) in lists.into_iter().enumerate() {
                    memory(
                        &[COMPUTE_WRITE],
                        &[COMPUTE_READ, COMPUTE_WRITE, DISPATCH_READ],
                    );
                    bind(pass, 0, 0);
                    let dispatch = list as u64 * LIST_HEADER;
                    device.cmd_dispatch_indirect(commands, results.handle, dispatch);
                }
            } else {
                bind(&self.compute.inspect, 0, 0);
                device.cmd_dispatch(commands, tiles[0], tiles[1], 1);
                timestamp(traced, 2);
                timestamp(traced, 3);
            }
            timestamp(traced, 4);

            memory(&[COMPUTE_WRITE], &[COPY_READ]);
            // Chains to the semaphore wait, which covers the same stage.
            let before = (COPY_WRITE.0, vk::AccessFlags2::NONE);
            images(&[image_barrier(
                output.image,
                [undefined, written],
                before,
                COPY_WRITE,
            )]);
            let layers = vk::ImageSubresourceLayers {
                aspect_mask: COLOUR.aspect_mask,
                layer_count: 1,
                ..Default::default()
            };
            let region = vk::ImageCopy::default()
                .src_subresource(layers)
                .dst_subresource(layers)
                .extent(extent.into());
            device.cmd_copy_image(
                commands,
                smoothed,
                general,
                output.image,
                written,
                &[region],
            );
            let after = (
                vk::PipelineStageFlags2::ALL_COMMANDS,
                vk::AccessFlags2::MEMORY_READ,
            );
            let handover = image_barrier(output.image, [written, output.layout], COPY_WRITE, after)
                .src_queue_family_index(self.gpu.queue_family)
                .dst_queue_family_index(output.next_owner);
            images(&[handover]);
            timestamp(vk::PipelineStageFlags2::ALL_COMMANDS, 5);
        }
    }

    /// GPU time of the frame submitted `age` frames before the last one, for ages
    /// below [`FRAMES_IN_FLIGHT`]. Waits for that frame.
    pub fn gpu_time(&self, age: u64) -> Result<GpuTime> {
        self.wait_until_unfinished(age)?;
        let Some(frame) = self.submitted.checked_sub(1 + age) else {
            return Ok(GpuTime::default());
        };
        let slot = (frame % FRAMES_IN_FLIGHT) as u32;
        let mut ticks = [0u64; TIMESTAMPS as usize];
        // SAFETY: the frame has finished, so its queries are available.
        unsafe {
            self.gpu.device.get_query_pool_results(
                self.queries,
                slot * TIMESTAMPS,
                &mut ticks,
                vk::QueryResultFlags::TYPE_64,
            )?;
        }
        let milliseconds = |from: usize| {
            ticks[from + 1].saturating_sub(ticks[from]) as f64
                * f64::from(self.gpu.timestamp_period)
                * 1e-6
        };
        Ok(GpuTime {
            openness: milliseconds(0),
            trace: milliseconds(1),
            shading: milliseconds(2),
            edges: milliseconds(3),
            copy: milliseconds(4),
        })
    }
}
impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: the device is idle afterwards, so nothing uses these handles, nor what
        // the fields release after this.
        unsafe {
            let device = &self.gpu.device;
            let _ = device.device_wait_idle();
            device.destroy_command_pool(self.pool, None);
            device.destroy_query_pool(self.queries, None);
            device.destroy_semaphore(self.timeline, None);
        }
    }
}

/// Records commands, submits them, and waits until the GPU has run them.
///
/// # Safety
/// `commands` belongs to `gpu` and is idle, and what `record` records is valid.
unsafe fn run_now(
    gpu: &Gpu,
    commands: vk::CommandBuffer,
    record: impl FnOnce(&ash::Device),
) -> Result<()> {
    // SAFETY: guaranteed by the caller.
    unsafe {
        let device = &gpu.device;
        device.begin_command_buffer(
            commands,
            &vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
        )?;
        record(device);
        device.end_command_buffer(commands)?;
        let infos = [vk::CommandBufferSubmitInfo::default().command_buffer(commands)];
        let submit = vk::SubmitInfo2::default().command_buffer_infos(&infos);
        device.queue_submit2(gpu.queue, &[submit], vk::Fence::null())?;
        device.queue_wait_idle(gpu.queue)?;
    }
    Ok(())
}

/// The images of [`Openness`], in the layout they always stay in.
///
/// # Safety
/// `commands` belongs to `gpu` and is idle.
unsafe fn openness_cubes(gpu: &Arc<Gpu>, commands: vk::CommandBuffer) -> Result<Vec<Image>> {
    let extent = vk::Extent3D {
        width: CUBE_EDGE,
        height: CUBE_EDGE,
        depth: CUBE_EDGE,
    };
    let usage = vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED;
    let cubes = (0..openness::SCALES)
        .map(|_| Image::new(gpu, extent, vk::Format::R8_UNORM, usage))
        .collect::<Result<Vec<_>>>()?;
    let layouts = [vk::ImageLayout::UNDEFINED, vk::ImageLayout::GENERAL];
    let barriers: Vec<_> = (cubes.iter())
        .map(|cube| image_barrier(cube.handle, layouts, Use::default(), COMPUTE_WRITE))
        .collect();
    // SAFETY: guaranteed by the caller.
    unsafe {
        run_now(gpu, commands, |device| {
            let info = vk::DependencyInfo::default().image_memory_barriers(&barriers);
            device.cmd_pipeline_barrier2(commands, &info);
        })?;
    }
    Ok(cubes)
}
