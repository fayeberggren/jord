//! The loop that turns input into frames.

use crate::{
    camera::Movement,
    clock::FrameClock,
    gpu::{Gpu, GpuBlocks, Instance, Result},
    level::Update,
    order,
    presentation::Presenter,
    renderer::{FRAMES_IN_FLIGHT, Mode, Renderer},
    start::Start,
    storage::SectorStorage,
    streaming::Streamer,
    system::processor_time,
    traveller::Traveller,
    view::View,
    window::Window,
    world::{VOXEL_EDGE, World},
};
use std::{
    thread,
    time::{Duration, Instant},
};

/// Positions of keys, by the kernel's numbers and named after the US layout.
mod key {
    pub const Q: u32 = 16;
    pub const W: u32 = 17;
    pub const E: u32 = 18;
    pub const R: u32 = 19;
    pub const A: u32 = 30;
    pub const S: u32 = 31;
    pub const D: u32 = 32;
    pub const LEFT_SHIFT: u32 = 42;
    pub const RIGHT_SHIFT: u32 = 54;
    pub const SPACE: u32 = 57;
}

fn movement(window: &Window) -> Movement {
    let is_down = |key| window.input.is_down(key);
    let axis = |positive, negative| f32::from(i8::from(positive) - i8::from(negative));
    Movement {
        rightward: axis(is_down(key::D), is_down(key::A)),
        upward: axis(
            is_down(key::SPACE),
            is_down(key::LEFT_SHIFT) || is_down(key::RIGHT_SHIFT),
        ),
        forward: axis(is_down(key::W), is_down(key::S)),
        roll: axis(is_down(key::E), is_down(key::Q)),
        sprinting: is_down(key::R),
    }
}

/// Prints frame times once a second when `JORD_TIMING` is set.
struct Timing {
    since: Instant,
    last_frame: Instant,
    /// Processor time of this thread at the end of the last frame.
    last_cpu: Duration,
    /// Milliseconds between frames, of this thread's work, and of GPU work.
    samples: [Vec<f64>; 3],
}
impl Timing {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            last_frame: Instant::now(),
            last_cpu: processor_time(),
            samples: Default::default(),
        }
    }

    /// O(n log n) in the frames of the last second, once a second.
    fn record(&mut self, gpu: f64, is_settled: bool) {
        let milliseconds = |time: Duration| time.as_secs_f64() * 1e3;
        let interval = milliseconds(self.last_frame.elapsed());
        self.last_frame = Instant::now();
        let before = std::mem::replace(&mut self.last_cpu, processor_time());
        let values = [interval, milliseconds(self.last_cpu - before), gpu];
        for (samples, value) in self.samples.iter_mut().zip(values) {
            samples.push(value);
        }
        if self.since.elapsed() < Duration::from_secs(1) {
            return;
        }
        let frames = self.samples[0].len();
        let [interval, cpu, gpu] = self.samples.each_mut().map(|samples| {
            order::sort_by_key(samples, |time| order::rank(*time));
            let at = |share: f64| samples[((frames - 1) as f64 * share).round() as usize];
            let [median, most, worst] = [0.5, 0.995, 1.0].map(at).map(hundredths);
            samples.clear();
            format!("{median} / {most} / {worst}")
        });
        let state = if is_settled { "loaded" } else { "loading" };
        eprintln!(
            "{frames} frames, {state}; median / P99.5 / worst ms: interval {interval}, CPU \
             {cpu}, GPU {gpu}"
        );
        self.since = Instant::now();
    }
}

/// A number with two decimals. What the standard library has for this gets any number of them
/// right, but takes several kilobytes of code. O(1).
fn hundredths(value: f64) -> String {
    let count = (value * 100.0).round() as u64;
    format!("{}.{:02}", count / 100, count % 100)
}

/// Leaves most of the processor to other programs.
fn worker_count() -> usize {
    thread::available_parallelism().map_or(1, |count| (count.get() / 4).clamp(1, 8))
}

/// Opens the window and plays until it is closed.
pub fn run() -> Result<()> {
    let mut window = Window::open("Jord", "jord")?;
    if window.is_closing {
        return Ok(());
    }
    let gpu = Gpu::new(Instance::new()?, Some(window.device()))?;
    let mut presenter = Presenter::new(gpu.clone(), &mut window)?;
    let mut renderer = Renderer::new(gpu.clone(), Mode::Normal)?;
    let waker = window.waker();
    let stream = |terrain| {
        let waker = waker.clone();
        Streamer::new(
            World::new(terrain),
            SectorStorage::new(Box::new(GpuBlocks::new(gpu.clone()))),
            worker_count(),
            move || waker.wake(),
        )
    };
    let mut traveller = {
        let waker = waker.clone();
        Traveller::new(Start::anywhere(), move || waker.wake())?
    };
    let mut streamer = stream(traveller.terrain())?;

    let mut timing = std::env::var_os("JORD_TIMING").map(|_| Timing::new());
    let mut clock = FrameClock::new();
    // What the streamer returned since the last frame.
    let mut update = Update::default();
    // The camera and window size of the last frame.
    let mut drawn = None;
    // The movement and window size for which that frame remains right.
    let mut settled = None;
    loop {
        // Let earlier frames go first, so that this one answers to the latest input.
        renderer.wait_until_unfinished(FRAMES_IN_FLIGHT - 1)?;
        if settled.is_none()
            && let Some(earlier) = renderer.progress()?.submitted.checked_sub(FRAMES_IN_FLIGHT)
        {
            window.wait_until_shown(earlier)?;
        }

        window.receive(Some(Duration::ZERO))?;
        window.wait_while(streamer.next_update(), |window| {
            settled == Some((movement(window), window.size()))
                && !(window.input.has_moved() || window.is_woken || window.is_closing)
        })?;
        let was_hidden = window.is_hidden;
        window.wait_while(None, |window| window.is_hidden && !window.is_closing)?;
        if window.is_closing {
            return Ok(());
        }
        window.is_woken = false;
        traveller.hurry(window.input.take_scroll(), Instant::now());
        let (movement, size) = (movement(&window), window.size());
        if settled.take().is_some() || was_hidden {
            clock.resume();
        }
        let [right, up] = window.input.take_look();
        traveller.look(right, up);
        if traveller.go(movement, clock.step() as f32) {
            // No voxels are in sight between two bodies.
            renderer.forget_streamer()?;
            let left = std::mem::replace(&mut streamer, stream(traveller.terrain())?);
            // Giving back its memory takes longer than a frame.
            thread::spawn(move || drop(left));
            update = Update::default();
        }

        let (extent, is_new) = presenter.resize(&mut window, size)?;
        if is_new {
            drawn = None;
        }
        let view = View {
            speed: traveller.speed() / VOXEL_EDGE,
            ..View::new(
                &traveller.eye(),
                traveller.terrain().globe(),
                streamer.range(),
                extent.height,
            )
        };
        update.merge(streamer.update(view, renderer.progress()?));
        let is_changed = traveller.update_stars()
            || traveller.is_passing()
            || update.changed
            || drawn != Some((traveller.camera, size));
        if !is_changed && !renderer.is_unfinished()? {
            settled = Some((movement, size));
            continue;
        }
        renderer.resize(extent)?;
        let Some(image) = presenter.acquire(&mut window, &renderer)? else {
            drawn = None;
            continue;
        };
        // The mouse may have moved meanwhile.
        window.receive(Some(Duration::ZERO))?;
        let [right, up] = window.input.take_look();
        traveller.look(right, up);
        let sky = traveller.sky();
        // SAFETY: the presenter made the image and its semaphores, and waits for the graphics
        // card before it releases them.
        unsafe {
            renderer.render(&traveller.eye(), &sky, &streamer, &mut update, image.output)?;
        }
        // SAFETY: the renderer has just submitted this frame.
        unsafe { presenter.present(&mut window, image, size)? };
        drawn = Some((traveller.camera, size));
        if let Some(timing) = &mut timing {
            let gpu = renderer.gpu_time(FRAMES_IN_FLIGHT - 1)?;
            timing.record(gpu.total(), !streamer.is_loading());
        }
    }
}
