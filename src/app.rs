//! The window, its input, and the loop that draws frames.

use crate::{
    camera::{Camera, Movement},
    frame::{VOXEL_EDGE, view},
    gpu::{GpuBlocks, Instance, Result},
    presentation::{Presenter, Surface},
    renderer::{FRAMES_IN_FLIGHT, Mode, Renderer},
    storage::SectorStorage,
    streaming::{Streamer, Update},
    world::World,
};
use ash::vk::{self, Handle};
use glfw::{Action, Key, WindowEvent};
use std::{
    ffi::CString,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Longest step the camera takes in one frame, in seconds.
const LONGEST_STEP: f64 = 0.1;

/// Keys that are down, and the size of the window.
type Held = ([bool; 8], [u32; 2]);

/// What has happened since the render thread last looked.
#[derive(Default)]
struct Events {
    keys: [bool; 8],
    look: [f32; 2],
    size: [u32; 2],
    has_new_terrain: bool,
    /// The window lost what it showed.
    is_blank: bool,
    is_closing: bool,
}
impl Events {
    fn key(&mut self, key: Key, is_pressed: bool) {
        let index = match key {
            Key::A => 0,
            Key::D => 1,
            Key::Space => 2,
            Key::LeftShift => 3,
            Key::RightShift => 4,
            Key::W => 5,
            Key::S => 6,
            Key::R => 7,
            _ => return,
        };
        self.keys[index] = is_pressed;
    }
    fn movement(&self) -> Movement {
        let [a, d, space, left_shift, right_shift, w, s, r] = self.keys;
        let axis = |positive, negative| f32::from(i8::from(positive) - i8::from(negative));
        Movement {
            rightward: axis(d, a),
            upward: axis(space, left_shift || right_shift),
            forward: axis(w, s),
            sprinting: r,
        }
    }
}

/// [`Events`] shared by the window, the terrain workers, and the render thread.
#[derive(Default)]
struct Mailbox {
    events: Mutex<Events>,
    arrived: Condvar,
}
impl Mailbox {
    fn post(&self, change: impl FnOnce(&mut Events)) {
        change(&mut self.events.lock().unwrap());
        self.arrived.notify_one();
    }

    /// Waits until there is something to draw or load. `limit` bounds the wait, and
    /// `settled` holds the keys and window size for which the last frame remains right.
    fn wait(&self, settled: Option<Held>, limit: Option<Duration>) -> MutexGuard<'_, Events> {
        let has_nothing_to_do = |events: &mut Events| {
            let is_hidden = events.size.contains(&0);
            let is_still = settled == Some((events.keys, events.size))
                && events.look == [0.0; 2]
                && !events.has_new_terrain
                && !events.is_blank;
            !events.is_closing && (is_hidden || is_still)
        };
        let events = self.events.lock().unwrap();
        match limit {
            Some(limit) => {
                let waited = (self.arrived).wait_timeout_while(events, limit, has_nothing_to_do);
                waited.unwrap().0
            }
            None => self.arrived.wait_while(events, has_nothing_to_do).unwrap(),
        }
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

/// Joins the render thread, which uses the window's surface, before the window goes.
struct RenderThread {
    handle: Option<JoinHandle<Result<()>>>,
    mailbox: Arc<Mailbox>,
}
impl RenderThread {
    fn is_running(&self) -> bool {
        self.handle
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
    }
    fn join(&mut self) -> Result<()> {
        self.mailbox.post(|events| events.is_closing = true);
        self.handle.take().map_or(Ok(()), |handle| {
            handle.join().map_err(|_| "The render thread panicked")?
        })
    }
}
impl Drop for RenderThread {
    fn drop(&mut self) {
        let _ = self.join();
    }
}

fn create_surface(glfw: &glfw::Glfw, window: &glfw::Window) -> Result<Surface> {
    let names = glfw
        .get_required_instance_extensions()
        .ok_or("Vulkan cannot draw into windows here")?
        .into_iter()
        .map(CString::new)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let instance = Instance::new(&names.iter().map(|name| name.as_ptr()).collect::<Vec<_>>())?;
    // SAFETY: the instance and window are live, and `run` joins the render thread,
    // the surface's owner, before the window is destroyed.
    unsafe {
        let mut surface = std::mem::zeroed();
        let result = window.create_window_surface(
            instance.handle.handle().as_raw() as _,
            std::ptr::null(),
            &mut surface,
        );
        if result != 0 {
            return Err(vk::Result::from_raw(result as i32).into());
        }
        Ok(Surface::new(
            instance,
            vk::SurfaceKHR::from_raw(surface as u64),
        ))
    }
}

/// Opens the window and plays until it is closed.
pub fn run() -> Result<()> {
    // SAFETY: GLFW is not initialised yet, and only this thread uses it.
    unsafe {
        glfw::ffi::glfwInitHint(
            glfw::ffi::GLFW_WAYLAND_LIBDECOR,
            glfw::ffi::GLFW_WAYLAND_DISABLE_LIBDECOR,
        );
    }
    let mut glfw = glfw::init(|_, message| eprintln!("GLFW: {message}"))?;
    glfw.window_hint(glfw::WindowHint::ClientApi(glfw::ClientApiHint::NoApi));
    glfw.window_hint(glfw::WindowHint::Decorated(false));
    glfw.window_hint(glfw::WindowHint::Resizable(true));
    let (mut window, received) = glfw
        .create_window(1280, 720, "Jord", glfw::WindowMode::Windowed)
        .ok_or("Cannot open a window")?;
    window.set_key_polling(true);
    window.set_cursor_pos_polling(true);
    window.set_framebuffer_size_polling(true);
    window.set_focus_polling(true);
    window.set_refresh_polling(true);

    let to_size = |width: i32, height: i32| [width, height].map(|axis| axis.max(0) as u32);
    let (width, height) = window.get_framebuffer_size();
    let mailbox = Arc::new(Mailbox::default());
    mailbox.post(|events| events.size = to_size(width, height));
    let surface = create_surface(&glfw, &window)?;
    let mut render_thread = RenderThread {
        handle: Some(thread::Builder::new().name("jord-render".into()).spawn({
            let mailbox = mailbox.clone();
            move || render(surface, &mailbox)
        })?),
        mailbox: mailbox.clone(),
    };

    let has_raw_motion = glfw.supports_raw_motion();
    let capture = |window: &mut glfw::Window, is_captured| {
        window.set_cursor_mode(if is_captured {
            glfw::CursorMode::Disabled
        } else {
            glfw::CursorMode::Normal
        });
        if has_raw_motion {
            window.set_raw_mouse_motion(is_captured);
        }
    };
    let mut is_captured = true;
    let mut cursor: Option<(f64, f64)> = None;
    capture(&mut window, true);
    while render_thread.is_running() && !window.should_close() {
        glfw.wait_events_timeout(0.05);
        for (_, event) in glfw::flush_messages(&received) {
            match event {
                WindowEvent::FramebufferSize(width, height) => {
                    mailbox.post(|events| events.size = to_size(width, height));
                }
                WindowEvent::Refresh => mailbox.post(|events| events.is_blank = true),
                WindowEvent::Key(Key::Escape, _, Action::Press, _) => {
                    is_captured = !is_captured;
                    cursor = None;
                    capture(&mut window, is_captured);
                }
                WindowEvent::Key(key, _, action, _) if action != Action::Repeat => {
                    mailbox.post(|events| events.key(key, action == Action::Press));
                }
                WindowEvent::CursorPos(x, y) if is_captured => {
                    if let Some((previous_x, previous_y)) = cursor.replace((x, y)) {
                        mailbox.post(|events| {
                            events.look[0] += (x - previous_x) as f32;
                            events.look[1] += (previous_y - y) as f32;
                        });
                    }
                }
                WindowEvent::Focus(false) => {
                    cursor = None;
                    mailbox.post(|events| {
                        events.keys = [false; 8];
                        events.look = [0.0; 2];
                    });
                }
                _ => {}
            }
        }
    }
    render_thread.join()
}

/// Where the game starts: above the ground, looking slightly down.
fn first_camera(world: &World) -> Camera {
    let mut camera = Camera::new(40.0, f32::to_radians(-15.0));
    if let Some(terrain) = world.terrain() {
        let [x, _, z] = camera
            .position
            .map(|axis| (axis / VOXEL_EDGE).floor() as i64);
        let ground = f64::from(terrain.height(x, z)) * VOXEL_EDGE;
        camera.position[1] = camera.position[1].max(ground + 2.0);
    }
    camera
}

/// Leaves most of the processor to other programs.
fn worker_count() -> usize {
    thread::available_parallelism().map_or(1, |count| (count.get() / 4).clamp(1, 8))
}

fn render(surface: Surface, mailbox: &Arc<Mailbox>) -> Result<()> {
    let gpu = surface.gpu()?;
    let mut presenter = Presenter::new(gpu.clone(), surface)?;
    let mut renderer = Renderer::new(gpu.clone(), presenter.format(), Mode::Normal)?;
    let world = World::default();
    let mut camera = first_camera(&world);
    let mut streamer = Streamer::new(
        world,
        SectorStorage::new(Box::new(GpuBlocks::new(gpu))),
        renderer.sector_table(),
        worker_count(),
        {
            let mailbox = mailbox.clone();
            move || mailbox.post(|events| events.has_new_terrain = true)
        },
    )?;

    let mut timing = std::env::var_os("JORD_TIMING").map(|_| Timing::new());
    let mut clock = FrameClock::new();
    // What the streamer returned since the last frame.
    let mut update = Update::default();
    // The camera and image size of the last frame.
    let mut drawn = None;
    // The keys and window size for which that frame remains right.
    let mut settled = None;
    let mut is_hidden = false;
    loop {
        // Let earlier frames go first, so that this one answers to the latest input.
        renderer.wait_until_unfinished(FRAMES_IN_FLIGHT - 1)?;
        let frame = renderer.progress()?.submitted;
        if settled.is_none() && frame >= FRAMES_IN_FLIGHT {
            presenter.wait_until_shown(frame - FRAMES_IN_FLIGHT);
        }

        let limit = streamer.next_update().filter(|_| !is_hidden);
        let (movement, look, held);
        {
            let mut events = mailbox.wait(settled, limit);
            if events.is_closing {
                return Ok(());
            }
            movement = events.movement();
            look = std::mem::take(&mut events.look);
            held = (events.keys, events.size);
            events.has_new_terrain = false;
            if std::mem::take(&mut events.is_blank) {
                drawn = None;
            }
        }
        is_hidden = held.1.contains(&0);
        if is_hidden {
            (drawn, settled) = (None, Some(held));
            continue;
        }
        let work = Instant::now();
        if settled.take().is_some() {
            clock.resume();
        }
        camera.look(look[0], look[1]);
        camera.update(movement, clock.step() as f32);

        let (extent, is_new) = presenter.resize(held.1, frame)?;
        if extent.width == 0 || extent.height == 0 {
            (drawn, settled) = (None, Some(held));
            continue;
        }
        if is_new {
            drawn = None;
        }
        update.merge(streamer.update(view(&camera, extent.height), renderer.progress()?));
        let is_changed = update.changed || !update.patches.is_empty() || renderer.is_unfinished();
        if !is_changed && drawn == Some((camera, extent)) {
            settled = Some(held);
            continue;
        }
        renderer.resize(extent)?;
        let Some(image) = presenter.acquire(frame)? else {
            drawn = None;
            continue;
        };
        // The image may have been long in coming.
        let look = std::mem::take(&mut mailbox.events.lock().unwrap().look);
        camera.look(look[0], look[1]);
        let semaphores = (Some(image.acquired), Some(image.finished));
        renderer.render(
            &camera,
            &streamer,
            &update,
            image.output,
            semaphores.0,
            semaphores.1,
        )?;
        update = Update::default();
        let work = work.elapsed();
        presenter.present(&image, frame)?;
        drawn = Some((camera, extent));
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
