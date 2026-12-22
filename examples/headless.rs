//! Renders without a window: single images, or frame times along camera paths.
//!
//! ```text
//! headless image <file.ppm> [name=value]...
//! headless benchmark [name=value]...
//! ```
//!
//! Names: `width`, `height`, `mode` (normal, reference, steps), `x`, `z`, `above`
//! (metres above the ground), `yaw`, `pitch` (degrees), `fov`, `frames`.

use ash::vk;
use jord::{
    camera::Camera,
    gpu::{Access, Buffer, Gpu, GpuBlocks, Image, Instance, Result},
    renderer::{COLOUR_FORMAT, FRAMES_IN_FLIGHT, GpuTime, Mode, Output, Renderer},
    storage::SectorStorage,
    streaming::{Streamer, Update, View},
    world::{VOXEL_EDGE, Voxel, VoxelCoordinate, World},
};
use std::{
    collections::HashMap,
    io::Write,
    sync::Arc,
    time::{Duration, Instant},
};

const NAMES: [&str; 10] = [
    "width", "height", "mode", "x", "z", "above", "yaw", "pitch", "fov", "frames",
];

struct Settings(HashMap<String, String>);
impl Settings {
    fn new(arguments: impl Iterator<Item = String>) -> Result<Self> {
        let mut settings = HashMap::new();
        for argument in arguments {
            let (name, value) = (argument.split_once('='))
                .filter(|(name, _)| NAMES.contains(name))
                .ok_or_else(|| format!("{argument} is no setting"))?;
            settings.insert(name.to_owned(), value.to_owned());
        }
        Ok(Self(settings))
    }
    fn number(&self, name: &str, default: f64) -> f64 {
        self.0.get(name).map_or(default, |value| {
            value
                .parse()
                .unwrap_or_else(|_| panic!("{name} is no number"))
        })
    }
    fn mode(&self) -> Mode {
        match self.0.get("mode").map(String::as_str) {
            None | Some("normal") => Mode::Normal,
            Some("reference") => Mode::Reference,
            Some("steps") => Mode::Steps,
            Some(other) => panic!("unknown mode {other}"),
        }
    }
}

const WORKERS: usize = 4;
/// Between frames while terrain loads, so that the desktop keeps the graphics card.
const LOADING_PACE: Duration = Duration::from_millis(5);
const THUMBNAIL: vk::Extent2D = vk::Extent2D {
    width: 16,
    height: 16,
};

struct Headless {
    streamer: Streamer,
    renderer: Renderer,
    gpu: Arc<Gpu>,
    target: Image,
    extent: vk::Extent2D,
    /// What the streamer returned since the last frame.
    update: Update,
}
impl Headless {
    fn new(settings: &Settings) -> Result<Self> {
        let extent = vk::Extent2D {
            width: settings.number("width", 2560.0) as u32,
            height: settings.number("height", 1440.0) as u32,
        };
        let gpu = Gpu::new(Instance::new()?, None)?;
        let usage = vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC;
        let target = Image::new(&gpu, extent.into(), COLOUR_FORMAT, usage)?;
        let renderer = Renderer::new(gpu.clone(), settings.mode())?;
        let storage = SectorStorage::new(Box::new(GpuBlocks::new(gpu.clone())));
        let streamer = Streamer::new(
            World::default(),
            storage,
            renderer.sector_table(),
            WORKERS,
            || {},
        )?;
        Ok(Self {
            streamer,
            renderer,
            gpu,
            target,
            extent,
            update: Update::default(),
        })
    }
    fn stream(&mut self, camera: &Camera) -> Result<()> {
        let view = View::new(camera, self.extent.height);
        let update = self.streamer.update(view, self.renderer.progress()?);
        self.update.merge(update);
        Ok(())
    }
    fn settle(&mut self, camera: &Camera) -> Result<()> {
        let start = Instant::now();
        loop {
            self.stream(camera)?;
            // Loading only needs frames to pass, not to be seen.
            self.render(camera, THUMBNAIL)?;
            if !self.streamer.is_loading() && !self.renderer.is_unfinished() {
                break;
            }
            std::thread::sleep(LOADING_PACE);
        }
        println!("loaded in {:.2} s", start.elapsed().as_secs_f64());
        Ok(())
    }
    fn render(&mut self, camera: &Camera, extent: vk::Extent2D) -> Result<()> {
        self.renderer.resize(extent)?;
        let output = Output {
            image: self.target.handle,
            layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            next_owner: self.gpu.queue_family,
        };
        self.renderer
            .render(camera, &self.streamer, &self.update, output, None, None)?;
        self.update = Update::default();
        Ok(())
    }

    /// Writes the last frame as a binary PPM file.
    fn save(&self, path: &str) -> Result<()> {
        self.renderer.wait_until_unfinished(0)?;
        let pixels = self.extent.width as usize * self.extent.height as usize;
        let buffer = Buffer::new(&self.gpu, pixels as u64 * 4, Access::Readback)?;
        // SAFETY: the target is idle in the transfer layout, and the queue is
        // drained before anything is released or read.
        let bytes = unsafe {
            let device = &self.gpu.device;
            let pool = device.create_command_pool(
                &vk::CommandPoolCreateInfo::default().queue_family_index(self.gpu.queue_family),
                None,
            )?;
            let commands = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .command_buffer_count(1),
            )?;
            device.begin_command_buffer(commands[0], &vk::CommandBufferBeginInfo::default())?;
            let region = vk::BufferImageCopy::default()
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    layer_count: 1,
                    ..Default::default()
                })
                .image_extent(self.extent.into());
            device.cmd_copy_image_to_buffer(
                commands[0],
                self.target.handle,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                buffer.handle,
                &[region],
            );
            device.end_command_buffer(commands[0])?;
            let submit = vk::SubmitInfo::default().command_buffers(&commands);
            device.queue_submit(self.gpu.queue, &[submit], vk::Fence::null())?;
            device.queue_wait_idle(self.gpu.queue)?;
            device.destroy_command_pool(pool, None);
            std::slice::from_raw_parts(buffer.mapped.as_ptr(), pixels * 4)
        };
        let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
        write!(
            file,
            "P6\n{} {}\n255\n",
            self.extent.width, self.extent.height
        )?;
        for pixel in bytes.as_chunks::<4>().0 {
            file.write_all(&pixel[..3])?;
        }
        Ok(())
    }
}

fn ground(x: f64, z: f64) -> f64 {
    let terrain = World::default().terrain();
    let voxel = |axis: f64| (axis / VOXEL_EDGE).floor() as i64;
    f64::from(terrain.height(voxel(x), voxel(z))) * VOXEL_EDGE
}

/// Digs a cave as wide as it is high along the way to `x + length`, in metres.
fn dig(streamer: &mut Streamer, [x, z]: [f64; 2], above: f64, length: f64) {
    let voxel = |axis: f64| (axis / VOXEL_EDGE).floor() as i64;
    for step in 0..=length.ceil() as i32 {
        let x = x + f64::from(step);
        let middle = [x, ground(x, z) + above, z];
        // Wide and narrow places in turn.
        let radius = 3.0 + 1.5 * f64::from(step).sin();
        let [columns, rows, layers] =
            middle.map(|axis| voxel(axis - radius)..=voxel(axis + radius));
        for x in columns {
            for z in layers.clone() {
                for y in rows.clone() {
                    let place = [x, y, z].map(|axis| (axis as f64 + 0.5) * VOXEL_EDGE);
                    let distance: f64 = (place.iter().zip(middle))
                        .map(|(place, middle)| (place - middle).powi(2))
                        .sum();
                    if distance < radius * radius {
                        streamer.set_voxel(VoxelCoordinate { x, y, z }, Voxel::Air);
                    }
                }
            }
        }
    }
}

fn camera(settings: &Settings) -> Camera {
    let (x, z) = (settings.number("x", 96.0), settings.number("z", -160.0));
    let height = ground(x, z) + settings.number("above", 2.0);
    let mut camera = Camera::new(height, settings.number("pitch", -15.0).to_radians() as f32);
    camera.position = [x, height, z];
    camera.yaw = settings.number("yaw", 0.0).to_radians() as f32;
    camera.fov = settings.number("fov", 85.0) as f32;
    camera
}

fn percentile(sorted: &[f64], share: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * share).round() as usize]
}

fn benchmark(settings: &Settings) -> Result<()> {
    let mut headless = Headless::new(settings)?;
    let frames = settings.number("frames", 600.0) as u32;
    // Name, height above the ground, pitch, degrees turned per frame, metres
    // moved per frame, and whether the way is a cave.
    let paths = [
        ("standing, level", 1.7, 0.0, 0.6, 0.0, false),
        ("standing, down", 1.7, -30.0, 0.6, 0.0, false),
        ("sprinting", 1.7, -5.0, 0.1, 0.02, false),
        ("flying 30 m", 30.0, -10.0, 0.3, 0.05, false),
        ("flying 300 m", 300.0, -20.0, 0.3, 0.5, false),
        ("above, down", 100.0, -89.0, 0.3, 0.05, false),
        ("underground", -10.0, 0.0, 0.6, 0.02, false),
        ("in a cave", -10.0, 0.0, 0.6, 0.02, true),
    ];
    for (name, above, pitch, turn, speed, is_cave) in paths {
        let mut view = camera(settings);
        view.pitch = f32::to_radians(pitch);
        let start = view.position;
        view.position[1] = ground(start[0], start[2]) + above;
        if is_cave {
            let length = f64::from(frames) * speed;
            dig(&mut headless.streamer, [start[0], start[2]], above, length);
        }
        headless.settle(&view)?;
        let (mut trace, mut total) = (Vec::new(), Vec::new());
        // The first time read belongs to a thumbnail.
        for frame in 0..=frames {
            view.yaw = f32::to_radians(frame as f32 * turn);
            view.position[0] = start[0] + f64::from(frame) * speed;
            view.position[1] = ground(view.position[0], view.position[2]) + above;
            headless.stream(&view)?;
            headless.render(&view, headless.extent)?;
            let time = headless.renderer.gpu_time(FRAMES_IN_FLIGHT - 1)?;
            if frame > 0 {
                trace.push(time.trace);
                total.push(time.total());
            }
        }
        trace.sort_by(f64::total_cmp);
        total.sort_by(f64::total_cmp);
        println!(
            "{name:16} trace {:5.2} ms best {:5.2} median {:5.2} p99.5 | frame {:5.2} median {:5.2} p99.5 {:5.2} worst",
            trace[0],
            percentile(&trace, 0.5),
            percentile(&trace, 0.995),
            percentile(&total, 0.5),
            percentile(&total, 0.995),
            percentile(&total, 1.0),
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut arguments = std::env::args().skip(1);
    let command = arguments.next().unwrap_or_default();
    let file = (command == "image").then(|| arguments.next().expect("a file name"));
    let settings = Settings::new(arguments)?;
    match (command.as_str(), file) {
        ("image", Some(file)) => {
            let mut headless = Headless::new(&settings)?;
            let camera = camera(&settings);
            headless.settle(&camera)?;
            let mut best = GpuTime::default();
            for frame in 0..settings.number("frames", 1.0) as u32 {
                headless.render(&camera, headless.extent)?;
                let time = headless.renderer.gpu_time(0)?;
                if frame == 0 || time.total() < best.total() {
                    best = time;
                }
            }
            println!("{best:.2?}");
            headless.save(&file)
        }
        ("benchmark", _) => benchmark(&settings),
        _ => Err("usage: headless image <file.ppm> | benchmark [name=value]...".into()),
    }
}
