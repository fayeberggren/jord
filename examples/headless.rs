//! Renders without a window: single images, the work that they take, or frame times along camera
//! paths.
//!
//! ```text
//! headless image <file.ppm> [name=value]...
//! headless count [name=value]...
//! headless benchmark [name=value]...
//! ```
//!
//! Names: `width`, `height`, `mode` (normal, reference, steps), `seed` (of the place where a game
//! starts), `latitude`, `longitude` (degrees on that planet), `north`, `east` (metres from there),
//! `above` (metres above the ground), `yaw` (degrees to the right of north), `pitch`, `fov`,
//! `frames`.

#[path = "headless/count.rs"]
mod count;

use ash::vk;
use count::Counter;
use jord::{
    camera::Camera,
    galaxies::Galaxies,
    gpu::{Buffer, Gpu, GpuBlocks, Image, Instance, Reader, Result},
    level::Update,
    renderer::{COLOUR_FORMAT, FRAMES_IN_FLIGHT, GpuTime, Mode, Output, Renderer},
    stars::Stars,
    start::Start,
    storage::SectorStorage,
    streaming::Streamer,
    universe::System,
    vector::{Vector, cross, length},
    view::View,
    world::{VOXEL_EDGE, Voxel, World},
};
use std::{
    collections::HashMap,
    io::Write,
    sync::Arc,
    time::{Duration, Instant},
};

const NAMES: [&str; 13] = [
    "width",
    "height",
    "mode",
    "seed",
    "latitude",
    "longitude",
    "north",
    "east",
    "above",
    "yaw",
    "pitch",
    "fov",
    "frames",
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
    system: System,
    /// The one that cameras are relative to.
    body: usize,
    stars: Stars,
    galaxies: Galaxies,
    streamer: Streamer,
    renderer: Renderer,
    gpu: Arc<Gpu>,
    target: Image,
    extent: vk::Extent2D,
    /// What the streamer returned since the last frame.
    update: Update,
}
impl Headless {
    fn new(settings: &Settings, gpu: Arc<Gpu>) -> Result<Self> {
        let extent = vk::Extent2D {
            width: settings.number("width", 2560.0) as u32,
            height: settings.number("height", 1440.0) as u32,
        };
        let usage = vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC;
        let target = Image::new(&gpu, extent.into(), COLOUR_FORMAT, usage)?;
        let renderer = Renderer::new(gpu.clone(), settings.mode())?;
        let storage = SectorStorage::new(Box::new(GpuBlocks::new(gpu.clone())));
        let start = Start::new(settings.number("seed", 0.0) as u64);
        let (system, body) = (start.system, start.body);
        let world = World::new(system.bodies[body].terrain);
        let streamer = Streamer::new(world, storage, WORKERS, || {})?;
        Ok(Self {
            stars: Stars::new(|| {})?,
            galaxies: Galaxies::new(start.universe, start.host, || {})?,
            system,
            body,
            streamer,
            renderer,
            gpu,
            target,
            extent,
            update: Update::default(),
        })
    }
    /// The planet without edits.
    fn world(&self) -> World {
        World::new(self.streamer.terrain())
    }
    fn stream(&mut self, camera: &Camera) -> Result<()> {
        let (globe, range) = (self.streamer.terrain().globe(), self.streamer.range());
        let view = View::new(camera, globe, range, self.extent.height);
        let update = self.streamer.update(view, self.renderer.progress()?);
        self.update.merge(update);
        Ok(())
    }
    fn settle(&mut self, camera: &Camera) -> Result<()> {
        let start = Instant::now();
        let place = self.system.place(self.body, camera.position);
        self.galaxies.complete(place);
        self.stars.complete(self.galaxies.host(), place);
        // The ground only needs frames to pass, but gas also what they look like.
        for extent in [THUMBNAIL, self.extent] {
            loop {
                self.stream(camera)?;
                self.render(camera, extent)?;
                if !self.streamer.is_loading() && !self.renderer.is_unfinished()? {
                    break;
                }
                std::thread::sleep(LOADING_PACE);
            }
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
            acquired: None,
            finished: None,
        };
        let (stars, galaxies) = (self.stars.in_view(), self.galaxies.in_view());
        let sky = (self.system).sky(self.body, camera.position, stars, galaxies);
        let (streamer, update) = (&self.streamer, &mut self.update);
        // SAFETY: the target is dropped after the renderer, which waits for its frames.
        unsafe { (self.renderer).render(camera, &sky, streamer, update, output) }
    }

    /// The last frame, with four bytes for each pixel. O(pixels).
    fn pixels(&self) -> Result<Vec<u8>> {
        self.renderer.wait_until_unfinished(0)?;
        let pixels = self.extent.width as usize * self.extent.height as usize;
        let buffer = Buffer::new(&self.gpu, pixels as u64 * 4, Reader::Cpu)?;
        let region = vk::BufferImageCopy::default()
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                layer_count: 1,
                ..Default::default()
            })
            .image_extent(self.extent.into());
        // SAFETY: the target is idle in the transfer layout, and the buffer has room for it.
        // Nothing writes to the buffer afterwards.
        unsafe {
            self.gpu.run_now(|device, commands| {
                device.cmd_copy_image_to_buffer(
                    commands,
                    self.target.handle,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    buffer.handle,
                    &[region],
                );
            })?;
            Ok(std::slice::from_raw_parts(buffer.mapped.as_ptr(), pixels * 4).to_vec())
        }
    }
    /// Writes the last frame as a binary PPM file. O(pixels).
    fn save(&self, path: &str) -> Result<()> {
        let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
        write!(
            file,
            "P6\n{} {}\n255\n",
            self.extent.width, self.extent.height
        )?;
        for pixel in self.pixels()?.as_chunks::<4>().0 {
            file.write_all(&pixel[..3])?;
        }
        Ok(())
    }
}

/// Moves a camera to a height above the ground, in metres.
fn set_height(camera: &mut Camera, world: &World, above: f64) {
    let distance = world.terrain().ground(camera.up()) + above;
    camera.walk([0.0, distance - length(camera.position), 0.0]);
}

/// Digs a cave as wide as it is high at a height above the ground, some metres along the way to
/// the right of a camera. O(length * radius^3 edits).
fn dig(streamer: &mut Streamer, mut camera: Camera, above: f64, length: f64) {
    let world = World::new(streamer.terrain());
    for step in 0..=length.ceil() as i32 {
        set_height(&mut camera, &world, above);
        // Wide and narrow places in turn.
        let radius = 3.0 + 1.5 * f64::from(step).sin();
        let axes = [
            cross(camera.up(), camera.heading()),
            camera.up(),
            camera.heading(),
        ];
        // Half a voxel apart, as those are not all equally wide.
        let half = VOXEL_EDGE / 2.0;
        let steps = (radius / half) as i32;
        for [x, y, z] in (-steps..=steps).flat_map(|x| {
            (-steps..=steps).flat_map(move |y| (-steps..=steps).map(move |z| [x, y, z]))
        }) {
            let way = [x, y, z].map(|axis| f64::from(axis) * half);
            if way.iter().map(|axis| axis * axis).sum::<f64>() < radius * radius {
                let place: Vector = std::array::from_fn(|i| {
                    camera.position[i] + (0..3).map(|j| way[j] * axes[j][i]).sum::<f64>()
                });
                streamer.set_voxel(world.voxel_around(place), Voxel::Air);
            }
        }
        camera.walk([1.0, 0.0, 0.0]);
    }
}

/// The camera that the settings describe in a world, with a view that leads up by `pitch` degrees.
fn camera(settings: &Settings, world: &World, pitch: f64) -> Camera {
    let [latitude, longitude] = [("latitude", 20.0), ("longitude", 90.0)]
        .map(|(name, default)| settings.number(name, default).to_radians());
    let up = [
        latitude.cos() * longitude.cos(),
        latitude.sin(),
        latitude.cos() * longitude.sin(),
    ];
    let mut camera = Camera::new(up, world.globe().radius, pitch.to_radians());
    let [east, north] = ["east", "north"].map(|name| settings.number(name, 0.0));
    camera.walk([east, 0.0, north]);
    set_height(&mut camera, world, settings.number("above", 2.0));
    camera.turn_right(settings.number("yaw", 0.0).to_radians());
    camera.fov = settings.number("fov", 85.0) as f32;
    camera
}

/// The view that the settings describe, with everything loaded.
fn view(settings: &Settings, gpu: Arc<Gpu>) -> Result<(Headless, Camera)> {
    let mut headless = Headless::new(settings, gpu)?;
    let pitch = settings.number("pitch", -15.0);
    let camera = camera(settings, &headless.world(), pitch);
    headless.settle(&camera)?;
    Ok((headless, camera))
}

fn image(settings: &Settings, file: &str) -> Result<()> {
    let (mut headless, camera) = view(settings, Gpu::new(Instance::new()?, None)?)?;
    let mut best = GpuTime::default();
    for frame in 0..settings.number("frames", 1.0) as u32 {
        headless.render(&camera, headless.extent)?;
        let time = headless.renderer.gpu_time(0)?;
        if frame == 0 || time.total() < best.total() {
            best = time;
        }
    }
    println!("{best:.2?}");
    headless.save(file)
}

/// Prints how much each step of a frame does, for each pixel of the image.
fn count(settings: &Settings) -> Result<()> {
    /// What gas shows depends a little on the frames before. With each one, it goes a quarter of the way
    /// to where it comes to rest, so that nothing of that is left after so many.
    const FRAMES_TO_REST: u32 = 32;
    let mut gpu = Gpu::new(Instance::new()?, None)?;
    let counter = Counter::new(&mut gpu)?;
    let (mut headless, camera) = view(settings, gpu)?;
    let mut draw = |is_counted| {
        counter.count(is_counted);
        headless.render(&camera, headless.extent)?;
        headless.pixels()
    };
    for _ in 0..FRAMES_TO_REST {
        draw(false)?;
    }
    let [before, image, after] = [draw(false)?, draw(true)?, draw(false)?];
    let changed = std::iter::zip(before.as_chunks::<4>().0, after.as_chunks::<4>().0)
        .filter(|(before, after)| before != after)
        .count();
    if changed != 0 {
        eprintln!("{changed} pixels change by themselves, so nobody can tell if counting does it");
    } else if image != before {
        return Err("The shaders that count have drawn another image than the usual ones".into());
    }
    // SAFETY: all frames have finished, as the last one was read.
    let steps = unsafe { counter.done() };
    count::print(&steps, image.len() as f64 / 4.0);
    Ok(())
}

fn percentile(sorted: &[f64], share: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * share).round() as usize]
}

fn benchmark(settings: &Settings) -> Result<()> {
    let mut headless = Headless::new(settings, Gpu::new(Instance::new()?, None)?)?;
    let world = headless.world();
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
        let mut view = camera(settings, &world, pitch);
        set_height(&mut view, &world, above);
        if is_cave {
            let length = f64::from(frames) * speed;
            dig(&mut headless.streamer, view, above, length);
        }
        headless.settle(&view)?;
        let (mut trace, mut total) = (Vec::new(), Vec::new());
        let mut turned = 0.0;
        // The first time read belongs to a thumbnail.
        for frame in 0..=frames {
            headless.stream(&view)?;
            headless.render(&view, headless.extent)?;
            // On to the east, whichever way the view turns.
            view.turn_right(-turned);
            view.walk([speed, 0.0, 0.0]);
            set_height(&mut view, &world, above);
            turned += f64::to_radians(turn);
            view.turn_right(turned);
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
        ("image", Some(file)) => image(&settings, &file),
        ("count", _) => count(&settings),
        ("benchmark", _) => benchmark(&settings),
        _ => Err("usage: headless image <file.ppm> | count | benchmark [name=value]...".into()),
    }
}
