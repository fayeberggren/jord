//! Draws the loaded world: compute passes trace a ray for every pixel, colour what it hit, and
//! smooth the edges. The result is copied to the output.

use crate::{
    camera::Camera,
    frame::{Beyond, FRAME_BYTES, FrameUniform, JOBS_OFFSET, Shown},
    gas::{BRICKS, Gas},
    glow::Glow,
    gpu::{Buffer, COLOUR, Gpu, Image, Reader, Result, STORAGE_IMAGES},
    ground::{self, COLUMN_POSES, ColumnUniform, KnownUniform},
    openness::{self, CUBE_EDGE, FillJob, Openness},
    pass::{Bindings, Kind, Pipeline, Sampler, shader},
    starlight::{DotListUniform, LISTS, Starlight},
    streaming::{FrameProgress, Streamer, Update},
    textures::{Copies, Textures},
    universe::Sky,
    wisps::WISPS,
};
use ash::vk;
use std::sync::{Arc, LazyLock};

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
    /// The image is written after the first semaphore is signalled, and ready when the second is.
    pub acquired: Option<vk::Semaphore>,
    pub finished: Option<vk::Semaphore>,
}

/// GPU time of one frame in milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuTime {
    /// Finding out where voxels of gas are, and measuring how much around the camera is solid.
    pub openness: f64,
    /// Finding what every pixel's ray hits.
    pub trace: f64,
    pub shading: f64,
    /// Finding and smoothing edges, with more rays where the faces do not explain them.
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
    scale_index: u32,
    first_job: u32,
}

/// The compute passes, which share one set of images.
struct Compute {
    bindings: Bindings,
    fill_openness: Pipeline,
    place_gas: Pipeline,
    link_gas: Pipeline,
    place_ground: Pipeline,
    list_ground: Pipeline,
    draw: Draw,
}
/// What draws the image once the ground is listed.
enum Draw {
    /// For [`Mode::Normal`].
    InSteps {
        trace: Pipeline,
        list_gas: Pipeline,
        gather_gas: Pipeline,
        draw_gas: Pipeline,
        draw_dots: Pipeline,
        update_gas: Pipeline,
        plan_gas: Pipeline,
        make_gas: Pipeline,
        shade: Pipeline,
        find_edges: Pipeline,
        smooth_edges: Pipeline,
        trace_edges: Pipeline,
    },
    /// For the other modes.
    AtOnce(Pipeline),
}
/// The images' bindings.
const COLOUR_BINDING: u32 = 0;
const HITS_BINDING: u32 = 1;
const SAMPLED_CUBES_BINDING: u32 = 2;
const WRITTEN_CUBES_BINDING: u32 = 3;
const SMOOTHED_BINDING: u32 = 5;
const STARLIGHT_BINDING: u32 = 6;
const WRITTEN_BRICKS_BINDING: u32 = 7;
const BRICKS_BINDING: u32 = 8;
const SMALL_MAPS_BINDING: u32 = 9;
const LARGE_MAPS_BINDING: u32 = 10;
const SWIRLS_BINDING: u32 = 11;
const OPEN_TILES_BINDING: u32 = 12;
const WRITTEN_WAYS_BINDING: u32 = 13;
const WAYS_BINDING: u32 = 14;
const WISPS_BINDING: u32 = 15;
const WRITTEN_DUST_BINDING: u32 = 16;
const SMALL_WAYS_BINDING: u32 = 17;
const _: () = assert!(openness::SCALES as u32 + 11 == STORAGE_IMAGES);

/// Pixels along each edge of the squares that share what large voxels of gas send, and how many slices of
/// their ways [`Targets::ways`] has.
const SQUARE: u32 = 4;
const SLICES: u32 = 16;
/// Pixels along each edge of the areas that share a list of large voxels of gas, and one of pieces of
/// ground.
const AREA: u32 = 32;
/// Blocks of pieces of ground that there are besides the first one of each area. Rays do without
/// if there are not enough.
const MORE_GROUND_BLOCKS: u32 = 1 << 15;
/// What comes first in [`Targets::ground_blocks`], a block there, and what each tile has in
/// [`Targets::tiles_ground`].
const GROUND_BLOCKS_BYTES: u64 = 8;
const GROUND_BLOCK_BYTES: u64 = 268;
const TILE_GROUND_BYTES: u64 = 64;
/// A piece of ground as the camera sees it, and how many entries for columns there is room for at
/// first.
const PLACED_BYTES: u64 = 128;
const FIRST_COLUMNS: usize = 1 << 12;
/// Pieces of gas in a block of [`Targets::pieces`], and how many blocks there are: so many for each tile, which
/// may take more or fewer, and others for images with few tiles.
const BLOCK_PIECES: u32 = 64;
const BLOCKS_PER_TILE: u32 = 2;
const MORE_BLOCKS: u32 = 1 << 15;
/// What comes first in [`Targets::tiles_gas`], and what each list has there.
const TILES_GAS_BYTES: u64 = 8;
const TILE_GAS_BYTES: u64 = 12;
/// And a block, with the number of the next one.
const BLOCK_BYTES: u64 = 4 * (BLOCK_PIECES as u64 + 1);

/// Images and buffers that depend on the output's size.
struct Targets {
    extent: vk::Extent2D,
    /// What the ray through each pixel's middle saw, and the finished image. Both hold
    /// sRGB-encoded values.
    colour: Image,
    smoothed: Image,
    hits: Image,
    /// One where any pixel of a tile shows no voxel.
    open_tiles: Image,
    /// The light of everything beyond the bodies around the camera: red, green, and blue.
    starlight: [Image; 3],
    /// What large voxels of gas send and take away up to different distances, for squares of pixels, and what
    /// small ones take away.
    ways: [Image; 2],
    /// How much of the way of the ray through the middle of each square is in small voxels.
    small_ways: Image,
    /// Which voxels of gas are in front of each tile, in blocks of `pieces`.
    tiles_gas: Buffer,
    pieces: Buffer,
    /// Which pieces of ground rays through each area may meet, in blocks, and the first of them for
    /// each tile.
    ground_blocks: Buffer,
    tiles_ground: Buffer,
    /// What passes leave for later ones, ending in lists of pixels on edges.
    results: Buffer,
}

/// What each of the frames in flight has of its own.
struct Slot {
    /// A [`FrameUniform`] and jobs.
    frame: Buffer,
    /// The columns of ground that may be in view.
    columns: Buffer,
    /// All that are loaded, and in which version of the streamer's cut.
    known: Buffer,
    known_places: usize,
    known_version: Option<u64>,
    /// What the frame copies to the maps of galaxies.
    pieces: Buffer,
    commands: vk::CommandBuffer,
}

pub struct Renderer {
    compute: Compute,
    _samplers: [Sampler; 3],
    /// Shares of solid space around the camera, one image per scale.
    _cubes: Vec<Image>,
    openness: Openness,
    targets: Option<Targets>,
    slots: Vec<Slot>,
    /// The pieces of the columns of ground as the camera sees them.
    placed: Buffer,
    starlight: Starlight,
    /// Those of galaxies.
    textures: Textures,
    gas: Gas,
    pool: vk::CommandPool,
    queries: vk::QueryPool,
    /// Counts finished frames.
    timeline: vk::Semaphore,
    submitted: u64,
    gpu: Arc<Gpu>,
}

/// How a pipeline stage uses an image or buffer.
type Use = (vk::PipelineStageFlags2, vk::AccessFlags2);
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
const HOST_READ: Use = (vk::PipelineStageFlags2::HOST, vk::AccessFlags2::HOST_READ);
const COPY_READ: Use = (
    vk::PipelineStageFlags2::TRANSFER,
    vk::AccessFlags2::TRANSFER_READ,
);

/// Matches `shaders/image.glsl`.
pub const COLOUR_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
/// Pixels per side of a group of the passes that cover the image. Matches the shaders.
const TILE: u32 = 8;
/// The results of a frame that has found nothing yet: for each of the lists of pixels the
/// dispatch of the pass that goes through it and its length, and then no camera in the
/// ground. The lists follow.
const NO_RESULTS: [u32; 9] = [0, 1, 1, 0, 0, 1, 1, 0, 0];
const LIST_BYTES: u64 = 16;

/// Groups of a pass that covers an image.
fn tiles(image: vk::Extent2D) -> [u32; 2] {
    [image.width, image.height].map(|size| size.div_ceil(TILE))
}
/// Groups of a pass over areas of an image.
fn areas(image: vk::Extent2D) -> [u32; 2] {
    [image.width, image.height].map(|size| size.div_ceil(AREA))
}
/// Blocks of pieces of gas that there are for an image.
fn blocks(image: vk::Extent2D) -> u32 {
    tiles(image).iter().product::<u32>() * BLOCKS_PER_TILE + MORE_BLOCKS
}
/// Blocks of pieces of ground that there are for an image, and how many belong to its areas.
fn ground_blocks(image: vk::Extent2D) -> [u32; 2] {
    let areas = areas(image).iter().product::<u32>();
    [areas + MORE_GROUND_BLOCKS, areas]
}
/// Makes a buffer larger if it has less than so many bytes. No frame in flight may use it.
fn make_room(gpu: &Arc<Gpu>, buffer: &mut Buffer, bytes: u64) -> Result<()> {
    if buffer.size < bytes {
        *buffer = Buffer::new(gpu, bytes.next_power_of_two(), Reader::Gpu)?;
    }
    Ok(())
}

impl Renderer {
    pub fn new(gpu: Arc<Gpu>, mode: Mode) -> Result<Self> {
        // The textures need them, once the pipelines are there.
        std::thread::spawn(|| LazyLock::force(&WISPS));
        let samplers = [
            Sampler::new(&gpu, vk::SamplerAddressMode::REPEAT, false)?,
            Sampler::new(&gpu, vk::SamplerAddressMode::CLAMP_TO_EDGE, false)?,
            Sampler::new(&gpu, vk::SamplerAddressMode::CLAMP_TO_EDGE, true)?,
        ];
        let [repeated, ending, exact] =
            [0, 1, 2].map(|index| Kind::Sampled(samplers[index].handle));
        let bindings = Bindings::new(
            &gpu,
            &[
                (Kind::Storage, 1),
                (Kind::Storage, 1),
                (repeated, openness::SCALES as u32),
                (Kind::Storage, openness::SCALES as u32),
                // Nothing uses this one.
                (Kind::Storage, 0),
                (Kind::Storage, 1),
                (Kind::Storage, 3),
                (Kind::Storage, 1),
                (ending, 1),
                (exact, 1),
                (exact, 1),
                (repeated, 1),
                (Kind::Storage, 1),
                (Kind::Storage, 1),
                (ending, 2),
                (repeated, 1),
                (Kind::Storage, 1),
                (Kind::Storage, 1),
            ],
            size_of::<Push>(),
        )?;
        let compute = |code: &[u32]| Pipeline::compute(&bindings, code, mode as u32);
        let compute = Compute {
            fill_openness: compute(shader!("openness.comp"))?,
            place_gas: compute(shader!("place_gas.comp"))?,
            link_gas: compute(shader!("link_gas.comp"))?,
            place_ground: compute(shader!("place_ground.comp"))?,
            list_ground: compute(shader!("list_ground.comp"))?,
            draw: match mode {
                Mode::Normal => Draw::InSteps {
                    trace: compute(shader!("trace.comp"))?,
                    list_gas: compute(shader!("list_gas.comp"))?,
                    gather_gas: compute(shader!("gather_gas.comp"))?,
                    draw_gas: compute(shader!("draw_gas.comp"))?,
                    draw_dots: compute(shader!("draw_dots.comp"))?,
                    update_gas: compute(shader!("update_gas.comp"))?,
                    plan_gas: compute(shader!("plan_gas.comp"))?,
                    make_gas: compute(shader!("make_gas.comp"))?,
                    shade: compute(shader!("shade.comp"))?,
                    find_edges: compute(shader!("find_edges.comp"))?,
                    smooth_edges: compute(shader!("smooth_edges.comp"))?,
                    trace_edges: compute(shader!("trace_edges.comp"))?,
                },
                Mode::Reference | Mode::Steps => Draw::AtOnce(compute(shader!("inspect.comp"))?),
            },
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
            let cubes = openness_cubes(&gpu)?;
            let views: Vec<_> = cubes.iter().map(|cube| cube.view).collect();
            for binding in [SAMPLED_CUBES_BINDING, WRITTEN_CUBES_BINDING] {
                (compute.bindings).write(binding, &views);
            }
            let textures = Textures::new(&gpu)?;
            let gas = Gas::new(&gpu)?;
            begin_image(&gpu, &gas.image)?;
            for (binding, image) in [
                (SMALL_MAPS_BINDING, &textures.small.image),
                (LARGE_MAPS_BINDING, &textures.large.image),
                (SWIRLS_BINDING, &textures.swirls),
                (WISPS_BINDING, &textures.wisps),
                (WRITTEN_BRICKS_BINDING, &gas.image),
            ] {
                (compute.bindings).write(binding, &[image.view]);
            }
            (compute.bindings).write(BRICKS_BINDING, &[gas.read.handle]);
            let room = |bytes: usize| Buffer::new(&gpu, bytes as u64, Reader::Gpu);
            let slots = (commands.into_iter())
                .map(|commands| {
                    Ok(Slot {
                        frame: Buffer::zeroed(&gpu, FRAME_BYTES as u64)?,
                        columns: room(FIRST_COLUMNS * size_of::<ColumnUniform>())?,
                        known: room(FIRST_COLUMNS * size_of::<KnownUniform>())?,
                        known_places: 0,
                        known_version: None,
                        pieces: Textures::buffer(&gpu)?,
                        commands,
                    })
                })
                .collect::<Result<_>>()?;
            let placed = room(FIRST_COLUMNS * COLUMN_POSES as usize * PLACED_BYTES as usize)?;
            Ok(Self {
                compute,
                _samplers: samplers,
                _cubes: cubes,
                openness: Openness::default(),
                targets: None,
                slots,
                placed,
                starlight: Starlight::new(gpu.clone()),
                textures,
                gas,
                pool,
                queries,
                timeline,
                submitted: 0,
                gpu,
            })
        }
    }

    pub fn progress(&self) -> Result<FrameProgress> {
        // SAFETY: the semaphore is live.
        let completed = unsafe { self.gpu.device.get_semaphore_counter_value(self.timeline)? };
        Ok(FrameProgress {
            submitted: self.submitted,
            completed,
        })
    }

    /// Whether another frame would look different even if nothing changes. Waits for the last one.
    pub fn is_unfinished(&self) -> Result<bool> {
        if self.openness.is_unfinished() || self.textures.is_changing() {
            return Ok(true);
        }
        self.wait_until_unfinished(0)?;
        Ok(self.gas.is_unfinished())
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
        let small = |[width, height]: [u32; 2], format| {
            let extent = vk::Extent2D { width, height };
            Image::new(&self.gpu, extent.into(), format, storage)
        };
        let cleared = storage | vk::ImageUsageFlags::TRANSFER_DST;
        let starlight = || image(vk::Format::R32_UINT, cleared);
        let squares = [extent.width, extent.height].map(|size| size.div_ceil(SQUARE));
        let ways = |format| {
            let [width, height] = squares;
            let extent = vk::Extent3D {
                width,
                height,
                depth: SLICES,
            };
            let usage = storage | vk::ImageUsageFlags::SAMPLED;
            Image::new(&self.gpu, extent, format, usage)
        };
        let tile_count = u64::from(tiles(extent).iter().product::<u32>());
        let area_count = u64::from(areas(extent).iter().product::<u32>());
        // Two lists of pixels.
        let listed = 2 * u64::from(extent.width * extent.height);
        // In the formats that the shaders declare.
        let targets = Targets {
            extent,
            colour: image(COLOUR_FORMAT, storage)?,
            smoothed: image(COLOUR_FORMAT, storage | vk::ImageUsageFlags::TRANSFER_SRC)?,
            hits: image(vk::Format::R32G32B32A32_UINT, storage)?,
            open_tiles: small(tiles(extent), vk::Format::R32_UINT)?,
            starlight: [starlight()?, starlight()?, starlight()?],
            ways: [
                ways(vk::Format::R16G16B16A16_SFLOAT)?,
                ways(vk::Format::R16_SFLOAT)?,
            ],
            small_ways: small(squares, vk::Format::R32_SFLOAT)?,
            tiles_gas: Buffer::new(
                &self.gpu,
                TILES_GAS_BYTES + (tile_count + area_count) * TILE_GAS_BYTES,
                Reader::Gpu,
            )?,
            pieces: Buffer::new(
                &self.gpu,
                u64::from(blocks(extent)) * BLOCK_BYTES,
                Reader::Gpu,
            )?,
            ground_blocks: Buffer::new(
                &self.gpu,
                GROUND_BLOCKS_BYTES + u64::from(ground_blocks(extent)[0]) * GROUND_BLOCK_BYTES,
                Reader::Gpu,
            )?,
            tiles_ground: Buffer::new(&self.gpu, tile_count * TILE_GROUND_BYTES, Reader::Gpu)?,
            results: Buffer::new(
                &self.gpu,
                size_of_val(&NO_RESULTS) as u64 + listed * size_of::<u32>() as u64,
                Reader::Gpu,
            )?,
        };
        let starlight = targets.starlight.each_ref().map(|image| image.view);
        let ways = targets.ways.each_ref().map(|image| image.view);
        let bindings = [
            (COLOUR_BINDING, &[targets.colour.view][..]),
            (HITS_BINDING, &[targets.hits.view]),
            (OPEN_TILES_BINDING, &[targets.open_tiles.view]),
            (SMOOTHED_BINDING, &[targets.smoothed.view]),
            (STARLIGHT_BINDING, &starlight),
            (WRITTEN_WAYS_BINDING, &ways[..1]),
            (WRITTEN_DUST_BINDING, &ways[1..]),
            (WAYS_BINDING, &ways),
            (SMALL_WAYS_BINDING, &[targets.small_ways.view]),
        ];
        for (binding, images) in bindings {
            // SAFETY: the wait above means that no frame uses the set, and the images
            // live until the next resize.
            unsafe { (self.compute.bindings).write(binding, images) };
        }
        self.targets = Some(targets);
        Ok(())
    }

    /// Forgets everything about the streamer of the last frame, so that the next one can come from
    /// another. Waits for all frames.
    pub fn forget_streamer(&mut self) -> Result<()> {
        self.wait_until_unfinished(0)?;
        self.openness = Openness::default();
        for slot in &mut self.slots {
            slot.known_version = None;
        }
        Ok(())
    }

    /// Submits one frame of the current output size. `update` holds everything that the
    /// streamer returned since the last submitted frame, and is empty afterwards.
    ///
    /// On the CPU this takes O(shown columns + visible ones * log of these), and O(loaded columns)
    /// when these have changed, besides [`Openness::advance`] and [`Openness::uniform`].
    ///
    /// # Safety
    /// The output's image and semaphores belong to the renderer's device and live until the frame
    /// has finished. Something signals the first semaphore, and the second one is not signalled.
    pub unsafe fn render(
        &mut self,
        camera: &Camera,
        sky: &Sky,
        streamer: &Streamer,
        update: &mut Update,
        output: Output,
    ) -> Result<()> {
        self.wait_until_unfinished(FRAMES_IN_FLIGHT - 1)?;
        let progress = self.progress()?;
        let dots = self.starlight.update(sky, progress);
        let index = (self.submitted % FRAMES_IN_FLIGHT) as usize;
        // SAFETY: the wait above means that no frame reads this slot's buffer.
        let copies = unsafe {
            let pieces = &self.slots[index].pieces;
            self.textures.copy(&sky.galaxies.maps, progress, pieces)
        };
        let extent = (self.targets.as_ref()).map(|targets| targets.extent);
        let extent = extent.ok_or("The renderer has no size yet")?;
        let image = [extent.width, extent.height];
        let columns = ground::visible(streamer.cut(), camera, image);
        let bytes = |count: usize, each: usize| (count * each) as u64;
        let pieces = columns.len() * COLUMN_POSES as usize;
        if self.placed.size < bytes(pieces, PLACED_BYTES as usize) {
            self.wait_until_unfinished(0)?;
            make_room(
                &self.gpu,
                &mut self.placed,
                bytes(pieces, PLACED_BYTES as usize),
            )?;
        }
        let slot = &mut self.slots[index];
        make_room(
            &self.gpu,
            &mut slot.columns,
            size_of_val(&columns[..]) as u64,
        )?;
        // SAFETY: the wait above means that no frame reads this slot's buffers.
        unsafe { slot.columns.write(0, &columns) };
        if slot.known_version != Some(streamer.cut().version()) {
            let known = ground::known(streamer.cut());
            make_room(&self.gpu, &mut slot.known, size_of_val(&known[..]) as u64)?;
            // SAFETY: as above.
            unsafe { slot.known.write(0, &known) };
            (slot.known_places, slot.known_version) = (known.len(), Some(streamer.cut().version()));
        }
        let targets = (self.targets.as_ref()).ok_or("The renderer has no size yet")?;
        let position = streamer.camera();
        let loaded = |level| streamer.loaded(level);
        let (globe, map) = (streamer.terrain().globe(), streamer.map());
        self.openness.change_map(globe, *map);
        let jobs = self.openness.advance(position, loaded, &update.replaced);
        let shown = |galaxy| self.textures.shown(galaxy);
        let glow = Glow::new(camera, sky, image, shown, &mut self.gas.roots);
        let gas = [&self.gas.buffer, &targets.tiles_gas, &targets.pieces];
        let slot = &self.slots[index];
        let ground = [
            &slot.columns,
            &slot.known,
            &self.placed,
            &targets.ground_blocks,
            &targets.tiles_ground,
        ];
        let uniform = FrameUniform::new(
            camera,
            sky,
            image,
            streamer,
            Shown {
                columns: columns.len() as u32,
                known: slot.known_places as u32,
                addresses: ground.map(|buffer| buffer.address),
            },
            self.openness.uniform(position),
            Beyond {
                dots,
                glow,
                gas: gas.map(|buffer| buffer.address),
            },
        );
        let list: Vec<_> = (jobs.iter())
            .map(|(scale, job)| ground::on_face(globe, map, openness::level(*scale), *job))
            .collect();
        // SAFETY: the wait above means that no frame reads this slot's buffer.
        unsafe {
            slot.frame.write(0, std::slice::from_ref(&uniform));
            slot.frame.write(JOBS_OFFSET, &list);
        }
        let (commands, frame) = (slot.commands, slot.frame.address);
        let pieces = slot.pieces.handle;
        // SAFETY: the slot's command buffer and timestamps are idle, the renderer's handles are
        // live until this frame has finished, and only this thread uses the queue. The caller
        // guarantees the rest.
        unsafe {
            let device = &self.gpu.device;
            device.begin_command_buffer(
                commands,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            let recording = Recording {
                renderer: self,
                targets,
                commands,
                frame,
                pieces,
                columns: columns.len() as u32,
                dots,
                first_timestamp: index as u32 * TIMESTAMPS,
            };
            recording.record(&copies, &jobs, output);
            device.end_command_buffer(commands)?;

            let all = vk::PipelineStageFlags2::ALL_COMMANDS;
            let wait: Vec<_> = (output.acquired)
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
            signal.extend(output.finished.map(|semaphore| {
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
        *update = Update::default();
        Ok(())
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

/// Writes the commands of one frame.
///
/// Whoever makes one guarantees that `commands` is recording, that the frame's timestamps are
/// idle, and that everything the frame uses lives until it has finished.
struct Recording<'a> {
    renderer: &'a Renderer,
    targets: &'a Targets,
    commands: vk::CommandBuffer,
    /// Address of what the shaders know about the frame.
    frame: u64,
    /// The buffer that maps of galaxies are copied from.
    pieces: vk::Buffer,
    /// Entries for columns of ground.
    columns: u32,
    dots: [DotListUniform; LISTS],
    first_timestamp: u32,
}
impl Recording<'_> {
    /// O(copies + jobs).
    fn record(&self, copies: &Copies, jobs: &[(usize, FillJob)], output: Output) {
        let Renderer {
            gpu,
            queries,
            compute,
            ..
        } = self.renderer;
        // SAFETY: guaranteed by the maker.
        unsafe {
            let device = &gpu.device;
            device.cmd_reset_query_pool(self.commands, *queries, self.first_timestamp, TIMESTAMPS);
            let Bindings { layout, set, .. } = compute.bindings;
            let point = vk::PipelineBindPoint::COMPUTE;
            device.cmd_bind_descriptor_sets(self.commands, point, layout, 0, &[set], &[]);
        }
        self.timestamp(0, vk::PipelineStageFlags2::TOP_OF_PIPE);
        self.prepare(copies);
        self.over_bricks(&compute.place_gas);
        self.over_bricks(&compute.link_gas);
        self.fill_openness(jobs);
        self.timestamp(1, COMPUTE_WRITE.0);
        self.list_ground();
        match &compute.draw {
            Draw::InSteps {
                trace,
                list_gas,
                gather_gas,
                draw_gas,
                draw_dots,
                update_gas,
                plan_gas,
                make_gas,
                shade,
                find_edges,
                smooth_edges,
                trace_edges,
            } => {
                self.over_image(trace);
                self.timestamp(2, COMPUTE_WRITE.0);
                self.over(list_gas, areas(self.targets.extent), 0);
                self.over(gather_gas, areas(self.targets.extent), 0);
                self.over_image(draw_gas);
                self.over_dots(draw_dots);
                self.over_bricks(update_gas);
                self.make_gas(plan_gas, make_gas);
                self.over_image(shade);
                self.timestamp(3, COMPUTE_WRITE.0);
                self.over_image(find_edges);
                self.over_list(0, smooth_edges, 0);
                self.over_list(1, trace_edges, 0);
            }
            Draw::AtOnce(inspect) => {
                self.over_image(inspect);
                self.timestamp(2, COMPUTE_WRITE.0);
                self.timestamp(3, COMPUTE_WRITE.0);
            }
        }
        self.timestamp(4, COMPUTE_WRITE.0);
        self.copy_to(output);
        self.timestamp(5, vk::PipelineStageFlags2::ALL_COMMANDS);
    }

    /// Changes maps of galaxies, and empties the results of the last frame.
    fn prepare(&self, copies: &Copies) {
        self.memory(&[COMPUTE_WRITE, DISPATCH_READ], &[COPY_WRITE]);
        let write = |buffer: &Buffer, offset: u64, bytes: &[u8]| {
            let device = &self.renderer.gpu.device;
            // SAFETY: guaranteed by the maker.
            unsafe { device.cmd_update_buffer(self.commands, buffer.handle, offset, bytes) };
        };
        for (image, region) in &copies.regions {
            // SAFETY: guaranteed by the maker.
            unsafe {
                self.renderer.gpu.device.cmd_copy_buffer_to_image(
                    self.commands,
                    self.pieces,
                    *image,
                    vk::ImageLayout::GENERAL,
                    &[*region],
                );
            }
        }
        let nothing = NO_RESULTS.map(u32::to_ne_bytes);
        write(&self.targets.results, 0, nothing.as_flattened());
        // No blocks of pieces are taken yet, of those that there are.
        let blocks = [0, blocks(self.targets.extent)].map(u32::to_ne_bytes);
        write(&self.targets.tiles_gas, 0, blocks.as_flattened());
        let [there, taken] = ground_blocks(self.targets.extent);
        let blocks = [taken, there].map(u32::to_ne_bytes);
        write(&self.targets.ground_blocks, 0, blocks.as_flattened());
        self.memory(&[COPY_WRITE], &[COMPUTE_READ, COMPUTE_WRITE]);
    }

    /// Runs a pass over all places for bricks of gas, after all that came before.
    fn over_bricks(&self, pass: &Pipeline) {
        /// Bricks in a group. Matches the shader.
        const GROUP: u32 = 64;
        self.memory(&[COMPUTE_WRITE], &[COMPUTE_READ, COMPUTE_WRITE]);
        self.bind(pass, 0, 0);
        self.dispatch([BRICKS.div_ceil(GROUP), 1]);
    }
    /// Makes the bricks of gas that this image was found to need, for the next one.
    fn make_gas(&self, plan: &Pipeline, make: &Pipeline) {
        self.memory(&[COMPUTE_WRITE], &[COMPUTE_READ, COMPUTE_WRITE]);
        self.bind(plan, 0, 0);
        self.dispatch([1, 1]);
        // The processor reads whether the gas is unfinished.
        self.memory(
            &[COMPUTE_WRITE],
            &[COMPUTE_READ, COMPUTE_WRITE, DISPATCH_READ, HOST_READ],
        );
        self.bind(make, 0, 0);
        let (device, buffer) = (&self.renderer.gpu.device, &self.renderer.gas.buffer);
        // SAFETY: guaranteed by the maker. The buffer begins with the dispatch.
        unsafe { device.cmd_dispatch_indirect(self.commands, buffer.handle, 0) };
    }

    /// The jobs are sorted by their scale.
    fn fill_openness(&self, jobs: &[(usize, FillJob)]) {
        let mut first_job = 0;
        for jobs in jobs.chunk_by(|a, b| a.0 == b.0) {
            self.bind(&self.renderer.compute.fill_openness, jobs[0].0, first_job);
            self.dispatch([jobs.len() as u32, 1]);
            first_job += jobs.len();
        }
    }

    /// Discards the last frame's images, and finds out which pieces of ground are in each area.
    fn list_ground(&self) {
        /// Entries for columns in a group. Matches the shader.
        const GROUP: u32 = 2;
        self.memory(&[COMPUTE_WRITE], &[COMPUTE_READ]);
        let new = [vk::ImageLayout::UNDEFINED, vk::ImageLayout::GENERAL];
        let targets = self.targets;
        self.images(
            &[
                (&targets.smoothed, COPY_READ),
                (&targets.colour, COMPUTE_READ),
                (&targets.hits, COMPUTE_READ),
                (&targets.open_tiles, COMPUTE_READ),
                (&targets.ways[0], COMPUTE_READ),
                (&targets.ways[1], COMPUTE_READ),
                (&targets.small_ways, COMPUTE_READ),
            ]
            .map(|(image, before)| image_barrier(image.handle, new, before, COMPUTE_WRITE)),
        );
        self.empty_starlight();
        let Compute {
            place_ground,
            list_ground,
            ..
        } = &self.renderer.compute;
        self.bind(place_ground, 0, 0);
        self.dispatch([self.columns.div_ceil(GROUP).max(1), 1]);
        self.over(list_ground, areas(self.targets.extent), 0);
    }

    /// Leaves none of the light that the last frame has seen beyond the bodies.
    fn empty_starlight(&self) {
        let images = (self.targets.starlight.each_ref()).map(|image| image.handle);
        let new = [vk::ImageLayout::UNDEFINED, vk::ImageLayout::GENERAL];
        self.images(&images.map(|image| image_barrier(image, new, COMPUTE_READ, COPY_WRITE)));
        for image in images {
            // SAFETY: guaranteed by the maker.
            unsafe {
                self.renderer.gpu.device.cmd_clear_color_image(
                    self.commands,
                    image,
                    vk::ImageLayout::GENERAL,
                    &vk::ClearColorValue { uint32: [0; 4] },
                    &[COLOUR],
                );
            }
        }
        self.memory(&[COPY_WRITE], &[COMPUTE_READ, COMPUTE_WRITE]);
    }

    /// Runs a pass over the whole image, after all that came before.
    fn over_image(&self, pass: &Pipeline) {
        self.over(pass, tiles(self.targets.extent), 0);
    }
    /// Runs some groups of a pass with some scale, after all that came before.
    fn over(&self, pass: &Pipeline, groups: [u32; 2], scale: usize) {
        self.memory(&[COMPUTE_WRITE], &[COMPUTE_READ]);
        self.bind(pass, scale, 0);
        self.dispatch(groups);
    }

    /// Runs a pass over every list of dots.
    fn over_dots(&self, pass: &Pipeline) {
        /// Dots in a group. Matches the shader.
        const GROUP: u32 = 64;
        self.memory(&[COMPUTE_WRITE], &[COMPUTE_READ]);
        for (index, list) in self.dots.iter().enumerate() {
            if list.count > 0 {
                self.bind(pass, index, 0);
                self.dispatch([list.count.div_ceil(GROUP), 1]);
            }
        }
    }

    /// Runs a pass over one of the lists of pixels, after all that came before.
    fn over_list(&self, list: u64, pass: &Pipeline, scale: usize) {
        self.memory(
            &[COMPUTE_WRITE],
            &[COMPUTE_READ, COMPUTE_WRITE, DISPATCH_READ],
        );
        self.bind(pass, scale, 0);
        let (device, results) = (&self.renderer.gpu.device, &self.targets.results);
        // SAFETY: guaranteed by the maker. Each list begins with its dispatch.
        unsafe {
            device.cmd_dispatch_indirect(self.commands, results.handle, list * LIST_BYTES);
        }
    }

    fn copy_to(&self, output: Output) {
        self.memory(&[COMPUTE_WRITE], &[COPY_READ]);
        let written = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
        // Chains to the semaphore wait, which covers the same stage.
        let before = (COPY_WRITE.0, vk::AccessFlags2::NONE);
        let layouts = [vk::ImageLayout::UNDEFINED, written];
        self.images(&[image_barrier(output.image, layouts, before, COPY_WRITE)]);
        let layers = vk::ImageSubresourceLayers {
            aspect_mask: COLOUR.aspect_mask,
            layer_count: 1,
            ..Default::default()
        };
        let region = vk::ImageCopy::default()
            .src_subresource(layers)
            .dst_subresource(layers)
            .extent(self.targets.extent.into());
        // SAFETY: guaranteed by the maker.
        unsafe {
            self.renderer.gpu.device.cmd_copy_image(
                self.commands,
                self.targets.smoothed.handle,
                vk::ImageLayout::GENERAL,
                output.image,
                written,
                &[region],
            );
        }
        let after = (
            vk::PipelineStageFlags2::ALL_COMMANDS,
            vk::AccessFlags2::MEMORY_READ,
        );
        let handover = image_barrier(output.image, [written, output.layout], COPY_WRITE, after)
            .src_queue_family_index(self.renderer.gpu.queue_family)
            .dst_queue_family_index(output.next_owner);
        self.images(&[handover]);
    }

    /// Chooses the pass that runs next, and what it is told besides the frame.
    fn bind(&self, pass: &Pipeline, scale: usize, first_job: usize) {
        let push = Push {
            frame: self.frame,
            results: self.targets.results.address,
            scale_index: scale as u32,
            first_job: first_job as u32,
        };
        // SAFETY: guaranteed by the maker, and `Push` is plain data without padding.
        unsafe {
            let bytes = std::slice::from_raw_parts((&raw const push).cast(), size_of::<Push>());
            let device = &self.renderer.gpu.device;
            let point = vk::PipelineBindPoint::COMPUTE;
            device.cmd_bind_pipeline(self.commands, point, pass.handle);
            let layout = self.renderer.compute.bindings.layout;
            let stage = vk::ShaderStageFlags::COMPUTE;
            device.cmd_push_constants(self.commands, layout, stage, 0, bytes);
        }
    }

    fn dispatch(&self, [across, down]: [u32; 2]) {
        // SAFETY: guaranteed by the maker.
        unsafe { (self.renderer.gpu.device).cmd_dispatch(self.commands, across, down, 1) };
    }

    /// Lets later uses of memory see what earlier ones wrote.
    fn memory(&self, before: &[Use], after: &[Use]) {
        let all = |uses: &[Use]| {
            (uses.iter()).fold(Use::default(), |all, one| (all.0 | one.0, all.1 | one.1))
        };
        let (before, after) = (all(before), all(after));
        let barrier = [vk::MemoryBarrier2::default()
            .src_stage_mask(before.0)
            .src_access_mask(before.1)
            .dst_stage_mask(after.0)
            .dst_access_mask(after.1)];
        self.barrier(&vk::DependencyInfo::default().memory_barriers(&barrier));
    }

    fn images(&self, barriers: &[vk::ImageMemoryBarrier2]) {
        self.barrier(&vk::DependencyInfo::default().image_memory_barriers(barriers));
    }

    fn barrier(&self, info: &vk::DependencyInfo) {
        // SAFETY: guaranteed by the maker.
        unsafe { (self.renderer.gpu.device).cmd_pipeline_barrier2(self.commands, info) };
    }

    /// Notes the time at which everything before has passed a stage.
    fn timestamp(&self, index: u32, stage: vk::PipelineStageFlags2) {
        let (device, queries) = (&self.renderer.gpu.device, self.renderer.queries);
        let index = self.first_timestamp + index;
        // SAFETY: guaranteed by the maker.
        unsafe { device.cmd_write_timestamp2(self.commands, stage, queries, index) };
    }
}

/// A barrier that moves an image between layouts.
fn image_barrier(
    image: vk::Image,
    [old, new]: [vk::ImageLayout; 2],
    before: Use,
    after: Use,
) -> vk::ImageMemoryBarrier2<'static> {
    vk::ImageMemoryBarrier2::default()
        .image(image)
        .old_layout(old)
        .new_layout(new)
        .src_stage_mask(before.0)
        .src_access_mask(before.1)
        .dst_stage_mask(after.0)
        .dst_access_mask(after.1)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .subresource_range(COLOUR)
}

/// Brings a new image into the layout it always stays in.
///
/// # Safety
/// Only this thread uses the queue.
unsafe fn begin_image(gpu: &Gpu, image: &Image) -> Result<()> {
    let layouts = [vk::ImageLayout::UNDEFINED, vk::ImageLayout::GENERAL];
    let barrier = [image_barrier(
        image.handle,
        layouts,
        Use::default(),
        COMPUTE_WRITE,
    )];
    let info = vk::DependencyInfo::default().image_memory_barriers(&barrier);
    // SAFETY: the image is new, and the caller guarantees the rest.
    unsafe { gpu.run_now(|device, commands| device.cmd_pipeline_barrier2(commands, &info)) }
}

/// The images of [`Openness`], in the layout they always stay in.
fn openness_cubes(gpu: &Arc<Gpu>) -> Result<Vec<Image>> {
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
    let info = vk::DependencyInfo::default().image_memory_barriers(&barriers);
    // SAFETY: the images are new, and the renderer that uses the queue does not exist yet.
    unsafe { gpu.run_now(|device, commands| device.cmd_pipeline_barrier2(commands, &info))? };
    Ok(cubes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::{self, fields};

    #[test]
    fn results_and_constants_match_the_shaders() {
        glsl::assert_constants(&[
            ("tile", TILE.into()),
            ("square", SQUARE.into()),
            ("area", AREA.into()),
            ("ground_area", AREA.into()),
            ("slices", SLICES.into()),
            ("block_pieces", BLOCK_PIECES.into()),
            ("reference_mode", Mode::Reference as u32 as f64),
            ("steps_mode", Mode::Steps as u32 as f64),
        ]);
        let push = fields!(Push: frame, results, scale_index, first_job);
        assert_eq!(glsl::layout("Push"), (push, size_of::<Push>()));
        let (fields, size) = glsl::layout("Results");
        assert_eq!(size, size_of_val(&NO_RESULTS));
        // Whether the camera is inside comes last.
        assert_eq!(fields[1].offset, size - 4);
        assert_eq!(glsl::layout("PixelList").1 as u64, LIST_BYTES);
        assert_eq!(glsl::layout("TilesGas").1 as u64, TILES_GAS_BYTES);
        assert_eq!(glsl::layout("TileGas").1 as u64, TILE_GAS_BYTES);
        assert_eq!(glsl::layout("Block").1 as u64, BLOCK_BYTES);
        assert_eq!(glsl::layout("GroundBlocks").1 as u64, GROUND_BLOCKS_BYTES);
        assert_eq!(glsl::layout("GroundBlock").1 as u64, GROUND_BLOCK_BYTES);
        assert_eq!(glsl::layout("TileGround").1 as u64, TILE_GROUND_BYTES);
        assert_eq!(glsl::layout("Placed").1 as u64, PLACED_BYTES);
    }
}
