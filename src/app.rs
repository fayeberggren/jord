//! The loop that turns input into frames.

use crate::{
    camera::{Camera, Movement},
    gpu::{Gpu, GpuBlocks, Instance, Result},
    presentation::Presenter,
    renderer::{FRAMES_IN_FLIGHT, Mode, Renderer},
    storage::SectorStorage,
    streaming::{Streamer, Update, View},
    window::Window,
    world::{VOXEL_EDGE, World},
};
use std::{
    thread,
    time::{Duration, Instant},
};

/// Longest step the camera takes in one frame, in seconds.
const LONGEST_STEP: f64 = 0.1;

/// Positions of keys, by the kernel's numbers and named after the US layout.
mod key {
    pub const W: u32 = 17;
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
        sprinting: is_down(key::R),
    }
}

/// Turns the uneven moments at which frames start into the even steps at which the
/// display shows them, so that steady movement looks steady.
///
/// It fits a line to those moments: all of them since the pace last changed, and once
/// there are [`FrameClock::MEMORY`] with less weight for older ones.
struct FrameClock {
    start: Instant,
    /// When the last frame started, in seconds, and that moment smoothed.
    last: f64,
    time: f64,
    /// Time between the last two frames, and that smoothed.
    interval: f64,
    period: f64,
    /// Moments the line is fitted to.
    count: f64,
    /// The last frame came at quite another moment than expected.
    is_lost: bool,
}
impl FrameClock {
    const MEMORY: f64 = 40.0;

    fn new() -> Self {
        Self {
            start: Instant::now(),
            last: 0.0,
            time: 0.0,
            interval: 1.0 / 60.0,
            period: 1.0 / 60.0,
            count: 1.0,
            is_lost: false,
        }
    }

    /// Seconds to advance the camera by in the frame that starts now, never zero.
    fn step(&mut self) -> f64 {
        self.step_to(self.start.elapsed().as_secs_f64())
    }
    fn step_to(&mut self, now: f64) -> f64 {
        let before = self.interval;
        self.interval = (now - self.last).max(1e-6);
        self.last = now;
        let error = now - self.time - self.period;
        let tolerance = if self.is_lost { 0.25 } else { 0.75 };
        let step = if error.abs() > tolerance * self.period {
            // One such frame is a hitch, a second one means a different pace.
            if self.is_lost {
                self.period = (before + self.interval) / 2.0;
                self.count = 2.0;
            }
            self.is_lost = !self.is_lost;
            self.time = now;
            self.interval
        } else {
            self.is_lost = false;
            self.count = (self.count + 1.0).min(Self::MEMORY);
            let weight = 1.0 / (self.count * (self.count + 1.0));
            let step = self.period + error * weight * (4.0 * self.count - 2.0);
            self.time += step;
            self.period += error * weight * 6.0;
            step
        };
        step.min(LONGEST_STEP)
    }

    /// Leaves out the time spent waiting without drawing.
    fn resume(&mut self) {
        self.last = self.start.elapsed().as_secs_f64() - self.period;
        self.time = self.last;
    }
}

/// Prints frame times once a second when `JORD_TIMING` is set.
struct Timing {
    since: Instant,
    last_frame: Instant,
    /// Milliseconds between frames, of CPU work, and of GPU work.
    samples: [Vec<f64>; 3],
}
impl Timing {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            last_frame: Instant::now(),
            samples: Default::default(),
        }
    }

    /// O(n log n) in the frames of the last second, once a second.
    fn record(&mut self, cpu: Duration, gpu: f64, is_settled: bool) {
        let interval = self.last_frame.elapsed().as_secs_f64() * 1e3;
        self.last_frame = Instant::now();
        let values = [interval, cpu.as_secs_f64() * 1e3, gpu];
        for (samples, value) in self.samples.iter_mut().zip(values) {
            samples.push(value);
        }
        if self.since.elapsed() < Duration::from_secs(1) {
            return;
        }
        let frames = self.samples[0].len();
        let [interval, cpu, gpu] = self.samples.each_mut().map(|samples| {
            samples.sort_by(f64::total_cmp);
            let at = |share: f64| samples[((frames - 1) as f64 * share).round() as usize];
            let text = format!("{:.2} / {:.2} / {:.2}", at(0.5), at(0.995), at(1.0));
            samples.clear();
            text
        });
        let state = if is_settled { "loaded" } else { "loading" };
        eprintln!(
            "{frames} frames, {state}; median / P99.5 / worst ms: interval {interval}, CPU \
             {cpu}, GPU {gpu}"
        );
        self.since = Instant::now();
    }
}

/// Where the game starts: above the ground, looking slightly down.
fn first_camera(world: &World) -> Camera {
    let mut camera = Camera::new(40.0, f32::to_radians(-15.0));
    let [x, _, z] = camera
        .position
        .map(|axis| (axis / VOXEL_EDGE).floor() as i64);
    let ground = f64::from(world.terrain().height(x, z)) * VOXEL_EDGE;
    camera.position[1] = camera.position[1].max(ground + 2.0);
    camera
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
    let (mut renderer, table) = Renderer::new(gpu.clone(), Mode::Normal)?;
    let world = World::default();
    let mut camera = first_camera(&world);
    let mut streamer = Streamer::new(
        world,
        SectorStorage::new(Box::new(GpuBlocks::new(gpu))),
        table,
        worker_count(),
        {
            let waker = window.waker();
            move || waker.wake()
        },
    )?;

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
                && !(window.input.has_look() || window.is_woken || window.is_closing)
        })?;
        let was_hidden = window.is_hidden;
        window.wait_while(None, |window| window.is_hidden && !window.is_closing)?;
        if window.is_closing {
            return Ok(());
        }
        window.is_woken = false;
        let (movement, size) = (movement(&window), window.size());
        let work = Instant::now();
        if settled.take().is_some() || was_hidden {
            clock.resume();
        }
        let [right, up] = window.input.take_look();
        camera.look(right, up);
        camera.update(movement, clock.step() as f32);

        let (extent, is_new) = presenter.resize(&mut window, size)?;
        if is_new {
            drawn = None;
        }
        update.merge(streamer.update(View::new(&camera, extent.height), renderer.progress()?));
        let is_changed = update.changed || !update.patches.is_empty() || renderer.is_unfinished();
        if !is_changed && drawn == Some((camera, size)) {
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
        camera.look(right, up);
        // SAFETY: the presenter made the image and its semaphores, and waits for the graphics
        // card before it releases them.
        unsafe {
            renderer.render(
                &camera,
                &streamer,
                &mut update,
                image.output,
                Some(image.acquired),
                Some(image.finished),
            )?;
        }
        let work = work.elapsed();
        // SAFETY: the renderer has just submitted this frame.
        unsafe { presenter.present(&mut window, image, size)? };
        drawn = Some((camera, size));
        if let Some(timing) = &mut timing {
            let gpu = renderer.gpu_time(FRAMES_IN_FLIGHT - 1)?;
            timing.record(work, gpu.total(), !streamer.is_loading());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uneven_frame_starts_become_even_steps() {
        let mut clock = FrameClock::new();
        let period = 1.0 / 300.0;
        let mut previous = 0.0;
        let mut travelled = 0.0;
        for frame in 1..3_000 {
            // Frames start up to a third of a period early or late.
            let jitter = f64::from(frame * 7 % 5 - 2) / 6.0 * period;
            let now = f64::from(frame) * period + jitter;
            let step = clock.step_to(now);
            travelled += step;
            if frame > 200 {
                assert!(
                    (step - previous).abs() < 0.1 * period,
                    "{step} after {previous}"
                );
                assert!((step - period).abs() < 0.1 * period, "{step}");
            }
            previous = step;
        }
        assert!((travelled - 3_000.0 * period).abs() < 0.02);
    }

    #[test]
    fn every_pace_is_picked_up_at_once() {
        let mut clock = FrameClock::new();
        let mut now = 0.0;
        for rate in [300.0, 60.0, 144.0, 240.0, 30.0, 500.0] {
            for frame in 0..100 {
                now += 1.0 / rate;
                let step = clock.step_to(now) * rate;
                assert!(step > 0.0);
                assert!(frame < 4 || (step - 1.0).abs() < 0.1, "{step} at {rate} Hz");
            }
        }
    }

    #[test]
    fn a_long_pause_is_one_bounded_step() {
        let mut clock = FrameClock::new();
        for frame in 1..1_000 {
            clock.step_to(f64::from(frame) / 300.0);
        }
        assert_eq!(clock.step_to(60.0), LONGEST_STEP);
        for frame in 1..10 {
            let step = clock.step_to(60.0 + f64::from(frame) / 300.0);
            assert!((step * 300.0 - 1.0).abs() < 0.1, "{step}");
        }
    }
}
