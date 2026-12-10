use crate::{
    camera::{Camera, Movement},
    gpu::{Acquire, Diagnostics, Gpu, Result, SurfaceContext},
    gpu_data::RenderParameters,
    lod_policy::MAXIMUM_ERROR_PIXELS,
    streaming::{
        FrameCost, GenerationBudget, PageStreamer, PayloadWork, PreparedScene, StreamingView,
        StreamingWorker, audit_voxels,
    },
    world::{Voxel, VoxelCoordinate, World},
};
use glfw::{Action, Key, WindowEvent};
use std::{
    num::NonZeroUsize,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

struct Options {
    mode: u32,
    height: Option<f64>,
    pitch: f32,
    diagnostics: Diagnostics,
    frames: Option<u64>,
    stress: bool,
}
impl Options {
    fn read() -> Result<Self> {
        let mode = match std::env::var("JORD_RENDER_DEBUG").as_deref() {
            Err(std::env::VarError::NotPresent) => 0,
            Ok("exact") => 1,
            Ok("normal") => 2,
            Ok("depth") => 3,
            Ok("compare") => 4,
            _ => return Err("JORD_RENDER_DEBUG must be exact, normal, depth, or compare".into()),
        };
        let height = match std::env::var("JORD_RENDER_DEBUG_CAMERA_HEIGHT") {
            Ok(v) => Some(v.parse::<f64>()?),
            Err(std::env::VarError::NotPresent) => None,
            Err(e) => return Err(e.into()),
        };
        if height.is_some_and(|h| !h.is_finite()) {
            return Err("JORD_RENDER_DEBUG_CAMERA_HEIGHT must be finite".into());
        }
        let pitch = match std::env::var("JORD_RENDER_DEBUG_CAMERA_PITCH") {
            Ok(v) => v.parse::<f64>()?,
            Err(std::env::VarError::NotPresent) => -15.0,
            Err(e) => return Err(e.into()),
        };
        if !pitch.is_finite() || !(-89.0..=89.0).contains(&pitch) {
            return Err("JORD_RENDER_DEBUG_CAMERA_PITCH must be between -89 and 89".into());
        }
        let diagnostics = match std::env::var("JORD_TRAVERSAL_DIAGNOSTICS").as_deref() {
            Err(std::env::VarError::NotPresent) | Ok("0") => Diagnostics::Disabled,
            Ok("1") => Diagnostics::Traversal,
            Ok("timing") => Diagnostics::Timing,
            _ => return Err("JORD_TRAVERSAL_DIAGNOSTICS must be 0, 1, or timing".into()),
        };
        let frames = match std::env::var("JORD_DIAGNOSTIC_CAMERA_FRAMES") {
            Ok(v) => {
                let n = v.parse::<u64>()?;
                if n < 2 {
                    return Err("JORD_DIAGNOSTIC_CAMERA_FRAMES must be at least 2".into());
                }
                Some(n)
            }
            Err(std::env::VarError::NotPresent) => None,
            Err(e) => return Err(e.into()),
        };
        let stress = match std::env::var("JORD_RENDER_DEBUG_SCENE").as_deref() {
            Err(std::env::VarError::NotPresent) => false,
            Ok("stress") => true,
            _ => return Err("JORD_RENDER_DEBUG_SCENE must be stress".into()),
        };
        Ok(Self {
            mode,
            height,
            pitch: pitch.to_radians() as f32,
            diagnostics: if frames.is_some() && diagnostics == Diagnostics::Disabled {
                Diagnostics::Traversal
            } else {
                diagnostics
            },
            frames,
            stress,
        })
    }
}
fn diagnostic_vertical_origin_voxels(world: &World) -> i64 {
    use crate::{
        terrain::{split_coordinate, terrain_height_voxels},
        world::TerrainGeneration,
        world_coordinates::VOXEL_EDGE_LENGTH,
    };
    if world.terrain_generation() == TerrainGeneration::Empty {
        return 0;
    }
    let height =
        |x, z| terrain_height_voxels(split_coordinate(x), split_coordinate(z), world.world_seed());
    let mut maximum = f32::NEG_INFINITY;
    // Cover every fixture column, including gaps between its separate shapes.
    for z in 32..112 {
        for x in -32..36 {
            maximum = maximum.max(height(x, z));
        }
    }
    // One-voxel horizontal samples over the unchanged route. Its minimum
    // camera clearance remains 28 metres above this stable terrain origin.
    let mut camera = Camera::new(0.0, 0.0);
    for frame in 0..513 {
        camera.follow_diagnostic_path(frame, 1539, 0.0);
        let x = (camera.position[0] / VOXEL_EDGE_LENGTH).floor() as i64;
        let z = (camera.position[2] / VOXEL_EDGE_LENGTH).floor() as i64;
        maximum = maximum.max(height(x, z));
    }
    maximum.ceil() as i64
}

fn populate_stress(world: &mut World, vertical_origin: i64) {
    let mut set = |x, y, z| {
        world.set_voxel(
            VoxelCoordinate {
                x,
                y: y + vertical_origin,
                z,
            },
            Voxel::Solid,
        );
    };
    for z in 32..48 {
        for x in -8..8 {
            if (x + z) & 1 == 0 {
                set(x, 112, z);
            }
        }
    }
    for y in 113..177 {
        set(0, y, 96);
    }
    for x in -32..=32 {
        set(x, 144, 64);
    }
    for step in 0..32 {
        for y in 0..=step / 4 {
            set(step - 16, 112 + y, step + 80);
        }
    }
    for z in 80..96 {
        for x in 20..36 {
            set(x, 128, z);
        }
    }
}
#[derive(Default)]
struct Input {
    keys: [bool; 8],
    look: Vec<[f32; 2]>,
    width: u32,
    height: u32,
    generation: u64,
}
impl Input {
    fn key(&mut self, key: Key, pressed: bool) {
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
        self.keys[index] = pressed;
    }
    fn movement(&self) -> Movement {
        Movement {
            rightward: i32::from(self.keys[1]) as f32 - i32::from(self.keys[0]) as f32,
            upward: i32::from(self.keys[2]) as f32 - i32::from(self.keys[3] || self.keys[4]) as f32,
            forward: i32::from(self.keys[5]) as f32 - i32::from(self.keys[6]) as f32,
            sprinting: self.keys[7],
        }
    }
}
pub fn run() -> Result<()> {
    let options = Options::read()?;
    // SAFETY: GLFW initialization and all window/input functions run exclusively
    // on the main thread. The hint is set before initialization.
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
    let (mut window, events) = glfw
        .create_window(1280, 720, "Jord", glfw::WindowMode::Windowed)
        .ok_or("Cannot create Jord window")?;
    window.set_key_polling(true);
    window.set_cursor_pos_polling(true);
    window.set_framebuffer_size_polling(true);
    window.set_focus_polling(true);
    let (width, height) = window.get_framebuffer_size();
    let input = Arc::new((
        Mutex::new(Input {
            width: width.max(0) as u32,
            height: height.max(0) as u32,
            generation: 1,
            ..Default::default()
        }),
        Condvar::new(),
    ));
    let stop = Arc::new(AtomicBool::new(false));
    let surface = SurfaceContext::new(&glfw, &window)?;
    let mut captured = true;
    let mut previous: Option<(f64, f64)> = None;
    window.set_cursor_mode(glfw::CursorMode::Disabled);
    if glfw.supports_raw_motion() {
        window.set_raw_mouse_motion(true);
    }
    // Ensure the render thread (and its VkSurfaceKHR) always joins before
    // `window` and `glfw` drop, even if the main loop unwinds.
    struct RenderThreadGuard {
        handle: Option<JoinHandle<Result<()>>>,
        stop: Arc<AtomicBool>,
        input: Arc<(Mutex<Input>, Condvar)>,
    }
    impl Drop for RenderThreadGuard {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            self.input.1.notify_all();
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }
    let thread_input = input.clone();
    let thread_stop = stop.clone();
    let mut rendering = RenderThreadGuard {
        handle: Some(thread::spawn(move || {
            render(surface, options, &thread_input, &thread_stop)
        })),
        stop: stop.clone(),
        input: input.clone(),
    };
    while !rendering
        .handle
        .as_ref()
        .is_none_or(JoinHandle::is_finished)
    {
        if window.should_close() {
            stop.store(true, Ordering::Relaxed);
            input.1.notify_all();
        }
        glfw.wait_events_timeout(0.05);
        for (_, event) in glfw::flush_messages(&events) {
            match event {
                WindowEvent::FramebufferSize(w, h) => {
                    let mut state = input.0.lock().unwrap();
                    state.width = w.max(0) as u32;
                    state.height = h.max(0) as u32;
                    state.generation += 1;
                    input.1.notify_one();
                }
                WindowEvent::Key(key, _, action, _) => {
                    if key == Key::Escape && action == Action::Press {
                        captured = !captured;
                        input.0.lock().unwrap().look.clear();
                        previous = None;
                        window.set_cursor_mode(if captured {
                            glfw::CursorMode::Disabled
                        } else {
                            glfw::CursorMode::Normal
                        });
                        if glfw.supports_raw_motion() {
                            window.set_raw_mouse_motion(captured);
                        }
                    }
                    if action != Action::Repeat {
                        input.0.lock().unwrap().key(key, action == Action::Press);
                        input.1.notify_one();
                    }
                }
                WindowEvent::CursorPos(x, y) if captured => {
                    if let Some((prev_x, prev_y)) = previous {
                        input
                            .0
                            .lock()
                            .unwrap()
                            .look
                            .push([(x - prev_x) as f32, (prev_y - y) as f32]);
                        input.1.notify_one();
                    }
                    previous = Some((x, y));
                }
                WindowEvent::Focus(false) => {
                    let mut state = input.0.lock().unwrap();
                    state.keys = [false; 8];
                    state.look.clear();
                    previous = None;
                }
                _ => {}
            }
        }
    }
    rendering
        .handle
        .take()
        .unwrap()
        .join()
        .map_err(|_| "Rendering thread panicked")?
}
fn report(
    gpu: &Gpu,
    scene: &PreparedScene,
    frame: u64,
    generated: usize,
    cpu: [f64; 2],
    mode: Diagnostics,
) -> Result<()> {
    let (c, times) = gpu.diagnostics()?;
    if mode == Diagnostics::Timing {
        eprintln!(
            "Jord timing: frame {}, generated pages {}, resident pages {}, GPU frame {} ms, GPU generation {} ms, GPU request completion latency {} ms, CPU streaming {} ms, CPU table {} ms, native {}x{}",
            frame,
            generated,
            scene.table.len(),
            times[0],
            times[2],
            (times[1] - times[2]).max(0.0),
            cpu[0],
            cpu[1],
            gpu.extent.width,
            gpu.extent.height
        );
        return Ok(());
    }
    let audit = scene
        .audit
        .as_ref()
        .expect("Traversal diagnostics requested");
    eprintln!("Jord page search: {} reference mismatches", c[11]);
    let a = audit.surface_8;
    let b = audit.surface_16;
    eprintln!(
        "Jord traversal: frame {}, sampled rays {}, page intersections {}, DDA steps {}, descents {}, refinement requests {}, feedback overflow 0, generated pages {}, resident pages {}, finest reached LOD {}, exact incomplete pixels {}, projected error violations {}, sampled maximum projected error {} px, surface residual violations {}, maximum surface residual {} m, GPU frame {} ms, GPU generation {} ms, CPU streaming {} ms, CPU table {} ms, surface radius 8 {}/{}, surface radius 16 {}/{}, pixel sample stride 8",
        frame,
        c[4],
        c[0],
        c[1],
        c[2],
        c[3],
        generated,
        scene.table.len(),
        c[5],
        c[6],
        c[7],
        f32::from_bits(c[8]),
        c[9],
        f32::from_bits(c[10]),
        times[0],
        times[2],
        cpu[0],
        cpu[1],
        a.0,
        a.1,
        b.0,
        b.1
    );
    if let Some(mismatches) = audit_voxels(&audit.world, audit.page, &c) {
        eprintln!(
            "Jord page audit: {mismatches} voxel mismatches across 5832 interior and border cells"
        );
    }
    Ok(())
}
pub(crate) fn initial_camera(world: &World, height: Option<f64>, pitch: f32) -> Camera {
    use crate::{
        terrain::{split_coordinate, terrain_height_voxels},
        world_coordinates::VOXEL_EDGE_LENGTH,
    };
    let mut camera = Camera::new(height.unwrap_or(40.0), pitch);
    if height.is_none() {
        let x = (camera.position[0] / VOXEL_EDGE_LENGTH).floor() as i64;
        let z = (camera.position[2] / VOXEL_EDGE_LENGTH).floor() as i64;
        let ground =
            terrain_height_voxels(split_coordinate(x), split_coordinate(z), world.world_seed())
                as f64
                * VOXEL_EDGE_LENGTH;
        camera.position[1] = camera.position[1].max(ground + 2.0);
    }
    camera
}

fn settled_after_render(
    settled: Option<StreamingView>,
    rendered: StreamingView,
) -> Option<StreamingView> {
    settled.map(|previous| {
        if previous.same_generation(rendered) {
            rendered
        } else {
            previous
        }
    })
}

fn render(
    surface: SurfaceContext,
    options: Options,
    input: &(Mutex<Input>, Condvar),
    stop: &AtomicBool,
) -> Result<()> {
    let mut gpu = Gpu::new(surface, options.mode, options.diagnostics)?;
    let mut world = World::default();
    let diagnostic_origin = if options.frames.is_some() || options.stress {
        diagnostic_vertical_origin_voxels(&world)
    } else {
        0
    };
    if options.stress {
        populate_stress(&mut world, diagnostic_origin);
    }
    let mut camera = initial_camera(&world, options.height, options.pitch);
    let mut worker = StreamingWorker::new(
        PageStreamer::new(world, gpu.residency_config(), gpu.job_budget),
        options.diagnostics == Diagnostics::Traversal,
    )?;
    let mut scene: Option<PreparedScene> = None;
    let mut frame = 0u64;
    let mut budget = GenerationBudget::new(gpu.job_budget);
    let mut frame_cpu_ms = 0.0;
    let mut publication_cpu_ms = 0.0;
    let mut refresh_period = None;
    let mut measured_frame = 0;
    let mut submitted = None;
    let mut configured = 0;
    let mut settled = None;
    let mut capacity_limited_view = None;
    let mut growth_denied_at: Option<Instant> = None;
    let mut consecutive_resizes = 0u32;
    let mut previous_time = Instant::now();
    let mut generated = 0;
    let mut payload_work = PayloadWork::None;
    let mut terrain_publication = false;
    let mut worker_publication = false;
    let mut cpu = [0.0; 2];
    let mut reported = 0;
    const GROWTH_RETRY_COOLDOWN: Duration = Duration::from_secs(10);
    while !stop.load(Ordering::Relaxed) {
        if growth_denied_at.is_some_and(|at| at.elapsed() >= GROWTH_RETRY_COOLDOWN) {
            growth_denied_at = None;
            capacity_limited_view = None;
        }
        let (width, height, generation) = {
            let mut state = input.0.lock().unwrap();
            let elapsed = previous_time.elapsed().as_secs_f32().min(0.1);
            previous_time = Instant::now();
            if let Some(frames) = options.frames {
                camera.follow_diagnostic_path(
                    frame,
                    frames,
                    diagnostic_origin as f64 * crate::world_coordinates::VOXEL_EDGE_LENGTH,
                );
                state.look.clear();
            } else {
                for look in state.look.drain(..) {
                    camera.look(look[0], look[1]);
                }
                camera.update(state.movement(), elapsed);
            }
            (state.width, state.height, state.generation)
        };
        if width == 0 || height == 0 {
            let state = input.0.lock().unwrap();
            let _ = input.1.wait_timeout_while(
                state,
                Duration::from_millis(50),
                |s| !stop.load(Ordering::Relaxed) && (s.width == 0 || s.height == 0),
            );
            continue;
        }
        if !gpu.wait(stop)? {
            break;
        }
        if frame != measured_frame {
            let times = gpu.timings()?;
            let cost = measured_frame_cost(
                times,
                frame_cpu_ms,
                publication_cpu_ms,
                payload_work,
                terrain_publication,
            );
            budget.observe(cost);
            if options.diagnostics == Diagnostics::Timing {
                report_frame_work(
                    scene.as_ref(),
                    frame,
                    times,
                    cost,
                    worker_publication,
                    budget.job_limit(),
                );
            }
            measured_frame = frame;
        }
        if options.diagnostics != Diagnostics::Disabled
            && let Some(scene) = scene.as_ref()
            && frame.is_multiple_of(60)
            && reported != frame
        {
            report(&gpu, scene, frame, generated, cpu, options.diagnostics)?;
            report_budget(&budget);
            reported = frame;
        }
        let view = StreamingView {
            camera,
            framebuffer_generation: generation,
        };
        if (settled == Some(view) || capacity_limited_view == Some(view))
            && !worker.is_pending()
            && !gpu.is_growing()
            && options.frames.is_none()
            && generation == configured
        {
            let wait_limit = growth_denied_at.map_or(Duration::from_millis(100), |at| {
                GROWTH_RETRY_COOLDOWN
                    .saturating_sub(at.elapsed())
                    .min(Duration::from_millis(100))
            });
            let state = input.0.lock().unwrap();
            let _ = input.1.wait_timeout_while(state, wait_limit, |s| {
                !stop.load(Ordering::Relaxed)
                    && s.look.is_empty()
                    && !s.keys.iter().any(|&pressed| pressed)
                    && s.generation == generation
            });
            continue;
        }
        if configured != generation {
            if !gpu.resize(width, height)? {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            configured = generation;
            budget.set_refresh_period(None);
            refresh_period = None;
        }
        let (index, suboptimal) = match gpu.acquire()? {
            Acquire::Timeout => continue,
            Acquire::Resize => {
                configured = 0;
                consecutive_resizes = consecutive_resizes.saturating_add(1);
                if consecutive_resizes > 2 {
                    thread::sleep(Duration::from_millis(10));
                }
                continue;
            }
            Acquire::Image { index, suboptimal } => {
                consecutive_resizes = 0;
                (index, suboptimal)
            }
        };
        let current_refresh = gpu.refresh_period()?;
        if current_refresh != refresh_period {
            refresh_period = current_refresh;
            budget.set_refresh_period(current_refresh);
            if let Some(period) = current_refresh {
                eprintln!(
                    "Jord: display refresh {:.3} Hz, generation budget 20% below refresh and measured headroom above",
                    1.0 / period.as_secs_f64()
                );
            }
        }
        let frame_start = Instant::now();
        let activated = match gpu.poll_growth() {
            Ok(activated) => activated,
            Err(error) => {
                eprintln!(
                    "Jord: {error}; retaining loaded terrain, generation remains capacity-limited"
                );
                growth_denied_at = Some(Instant::now());
                false
            }
        };
        let growth_activation_cpu_ms = if activated {
            frame_start.elapsed().as_secs_f64() * 1000.0
        } else {
            0.0
        };
        if activated {
            eprintln!(
                "Jord: terrain storage grew to {} logical pages and {} payload slabs",
                gpu.capacity, gpu.payload_slab_capacity
            );
            settled = None;
            capacity_limited_view = None;
            growth_denied_at = None;
        }
        let maximum_jobs = budget.job_limit();
        let mut published = false;
        let mut table_changed = activated;
        let mut anchor_matches_gpu = false;
        if worker.is_pending() {
            if let Some(next) = worker.poll()? {
                cpu = next.cpu_ms;
                settled = next.settled.then_some(next.view);
                anchor_matches_gpu = scene
                    .as_ref()
                    .is_some_and(|previous| next.incremental_upload_ranges(previous).is_some());
                table_changed |= scene
                    .as_ref()
                    .is_none_or(|previous| !next.table_matches_previous(previous));
                scene = Some(next);
                published = true;
            }
        } else if !activated
            && !gpu.is_growing()
            && growth_denied_at.is_none()
            && budget.can_publish()
            && scene.as_ref().is_some_and(|scene| {
                scene.residency_config == gpu.residency_config() && needs_capacity_growth(scene)
            })
        {
            match gpu.begin_growth() {
                Ok(()) => {
                    settled = None;
                    capacity_limited_view = None;
                }
                Err(error) => {
                    eprintln!(
                        "Jord: {error}; retaining loaded terrain, generation remains capacity-limited"
                    );
                    growth_denied_at = Some(Instant::now());
                }
            }
        } else if !activated
            && !gpu.is_growing()
            && maximum_jobs > 0
            && !settled.is_some_and(|s| s.same_generation(view))
            && !capacity_limited_view.is_some_and(|s: StreamingView| s.same_generation(view))
        {
            // Feedback indexes the last completed publication. Do not send it
            // after replacing that table until the replacement has rendered.
            let feedback = gpu.feedback(scene.as_ref().map_or(0, |s| s.table.len()));
            worker.request(
                view,
                feedback,
                maximum_jobs,
                submitted.is_some_and(|s: StreamingView| s.same_generation(view)),
                gpu.residency_config(),
            )?;
            settled = None;
            capacity_limited_view = None;
        }
        if growth_denied_at.is_some()
            && !worker.is_pending()
            && scene.as_ref().is_some_and(|scene| scene.capacity_limited)
        {
            capacity_limited_view = scene.as_ref().map(|scene| scene.view);
        }
        let mut reanchored = false;
        if let Some(scene) = scene.as_mut() {
            reanchored = scene.reanchor_if_needed(&camera);
            table_changed |= reanchored;
        }
        generated = scene
            .as_ref()
            .filter(|_| published)
            .map_or(0, |s| s.builds.jobs.len());
        let table = scene.as_ref().map_or(&[][..], |s| s.table.as_slice());
        let jobs = scene
            .as_ref()
            .filter(|_| published)
            .map_or(&[][..], |s| &s.builds.jobs);
        let edits = scene
            .as_ref()
            .filter(|_| published)
            .map_or(&[][..], |s| &s.builds.edits);
        let payload_moves = scene
            .as_ref()
            .filter(|_| published)
            .map_or(&[][..], |s| &s.builds.payload_moves);
        let dirty_ranges =
            if table_changed && published && !activated && !reanchored && anchor_matches_gpu {
                scene.as_ref().and_then(|s| s.dirty_ranges.as_deref())
            } else {
                None
            };
        let upload_start = Instant::now();
        gpu.upload_ranges(
            if table_changed { table } else { &[] },
            if table_changed { dirty_ranges } else { None },
            jobs,
            edits,
        )?;
        publication_cpu_ms = if published || activated {
            upload_start.elapsed().as_secs_f64() * 1000.0 + growth_activation_cpu_ms
        } else {
            0.0
        };
        frame_cpu_ms = (frame_start.elapsed().as_secs_f64() * 1000.0 - publication_cpu_ms).max(0.0);
        let range = scene.as_ref().map_or([0.0; 2], |s| s.surface_range);
        frame += 1;
        let camera_position = scene.as_ref().map_or(
            [0.0, camera.position[1] as f32, 0.0, 0.0],
            |s| s.camera_render_position(&camera),
        );
        let parameters = RenderParameters {
            camera_position,
            camera_yaw_radians: camera.yaw,
            camera_pitch_radians: camera.pitch,
            aspect_ratio: gpu.extent.width as f32 / gpu.extent.height as f32,
            vertical_fov_degrees: camera.fov,
            framebuffer_height: gpu.extent.height as f32,
            maximum_projected_error_pixels: MAXIMUM_ERROR_PIXELS as f32,
            page_count: table.len() as u32,
            root_count: scene.as_ref().map_or(0, |s| s.root_count) as u32,
            frame_index: frame as u32,
            page_capacity: gpu.capacity as u32,
            planet_radius: crate::world_coordinates::EARTH_MEAN_RADIUS as f32,
            minimum_surface_elevation: range[0],
            maximum_surface_elevation: range[1],
        };
        let submission = gpu.submit(index, generated, payload_moves, parameters)?;
        submitted = Some(view);
        settled = settled_after_render(settled, view);
        capacity_limited_view = settled_after_render(capacity_limited_view, view);
        terrain_publication = published || activated;
        worker_publication = published;
        payload_work = NonZeroUsize::new(generated)
            .map_or(PayloadWork::None, |jobs| PayloadWork::Generation { jobs });
        if submission.suboptimal || suboptimal {
            configured = 0;
        }
        let [render_commands, publication_commands] = command_cpu_cost(
            submission.command_cpu_ms,
            submission.terrain_command_cpu_ms,
            terrain_publication,
        );
        frame_cpu_ms += render_commands;
        publication_cpu_ms += publication_commands;
        if options.frames.is_some_and(|n| frame >= n) {
            break;
        }
    }
    gpu.wait_idle()?;
    if options.diagnostics != Diagnostics::Disabled
        && let Some(scene) = scene.as_ref()
        && reported != frame
    {
        report(&gpu, scene, frame, generated, cpu, options.diagnostics)?;
        report_budget(&budget);
    }
    Ok(())
}

fn needs_capacity_growth(scene: &PreparedScene) -> bool {
    let config = scene.residency_config;
    // Start before rejection leaves holes, but only while demand is unresolved.
    scene.unresolved_requests > 0
        && (scene.capacity_limited
            || scene.table.len()
                >= config.resident_page_capacity - config.resident_page_capacity / 5
            || scene.used_payload_units
                >= config.payload_slab_capacity * crate::gpu_data::layout::PACKED_PAGES_PER_SLAB
                    - config.payload_slab_capacity)
}

fn report_budget(budget: &GenerationBudget) {
    let [p95, p99] = budget.work_percentiles_ms();
    eprintln!(
        "Jord budget: next batch limit {} pages, CPU+GPU work p95 {:.3} ms, p99 {:.3} ms (excludes presentation waits and background worker)",
        budget.job_limit(),
        p95,
        p99
    );
}

fn command_cpu_cost(
    command_cpu_ms: f64,
    terrain_command_cpu_ms: f64,
    terrain_publication: bool,
) -> [f64; 2] {
    assert!(terrain_command_cpu_ms >= 0.0 && terrain_command_cpu_ms <= command_cpu_ms);
    if terrain_publication {
        [
            command_cpu_ms - terrain_command_cpu_ms,
            terrain_command_cpu_ms,
        ]
    } else {
        [command_cpu_ms, 0.0]
    }
}

fn measured_frame_cost(
    times: [f64; 3],
    frame_cpu_ms: f64,
    publication_cpu_ms: f64,
    work: PayloadWork,
    terrain_publication: bool,
) -> FrameCost {
    // Requests and drawing overlap. Charging all request completion latency to
    // publication leaves a conservative rendering baseline, while preserving
    // the measured CPU + total GPU cost. The tail is not the whole draw duration.
    FrameCost {
        render_ms: frame_cpu_ms + (times[0] - times[1]).max(0.0),
        publication_ms: publication_cpu_ms + (times[1] - times[2]).max(0.0),
        generation_ms: times[2],
        work,
        terrain_publication,
    }
}

fn report_frame_work(
    scene: Option<&PreparedScene>,
    frame: u64,
    times: [f64; 3],
    cost: FrameCost,
    worker_publication: bool,
    next_limit: usize,
) {
    use crate::gpu_data::layout;
    let mut payloads = [0; 3];
    let mut lods: Option<[u32; 2]> = None;
    let mut moved_words = 0u64;
    if worker_publication && let Some(scene) = scene {
        for job in &scene.builds.jobs {
            let kind = if job.page[0] & layout::PAGE_FLAG_HEIGHT_SAMPLES as u32 != 0 {
                0
            } else if job.page[0] & layout::PAGE_FLAG_PACKED_COLUMNS as u32 != 0 {
                1
            } else {
                2
            };
            payloads[kind] += 1;
            let range = lods.get_or_insert([job.page[2]; 2]);
            range[0] = range[0].min(job.page[2]);
            range[1] = range[1].max(job.page[2]);
        }
        moved_words = scene
            .builds
            .payload_moves
            .iter()
            .flatten()
            .map(|movement| u64::from(movement.word_count))
            .sum();
    }
    let terrain_publication = cost.terrain_publication;
    let frame_cpu_ms = cost.render_ms - (times[0] - times[1]).max(0.0);
    let publication_cpu_ms = cost.publication_ms - (times[1] - times[2]).max(0.0);
    eprintln!(
        "Jord frame work: frame {frame}, publication {terrain_publication}, payloads height/packed/full {payloads:?}, LOD range {lods:?}, relocated words {moved_words}, CPU render {frame_cpu_ms:.6} ms, CPU publication {publication_cpu_ms:.6} ms, GPU total {:.6} ms, GPU generation+relocation {:.6} ms, GPU request completion latency {:.6} ms, next limit {next_limit}",
        times[0],
        times[2],
        (times[1] - times[2]).max(0.0),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_commands_remain_render_work_during_terrain_publication() {
        for (publication, expected) in [(true, [8.0, 2.0]), (false, [10.0, 0.0])] {
            let costs = command_cpu_cost(10.0, 2.0, publication);
            assert_eq!(costs, expected);
            assert_eq!(costs.into_iter().sum::<f64>(), 10.0);
        }
    }

    #[test]
    fn common_command_cost_cannot_block_an_affordable_terrain_batch() {
        let [render_commands, publication_commands] = command_cpu_cost(0.48, 0.01, true);
        let cost = measured_frame_cost(
            [1.68764, 0.319, 0.3118],
            0.007074 + render_commands,
            publication_commands,
            PayloadWork::Generation {
                jobs: NonZeroUsize::new(6).unwrap(),
            },
            true,
        );
        let mut budget = GenerationBudget::new(2048);
        budget.observe(cost);
        let jobs = budget.job_limit();
        assert!(jobs > 0);
        let PayloadWork::Generation {
            jobs: measured_jobs,
        } = cost.work
        else {
            panic!("Expected generation sample")
        };
        let publication =
            cost.publication_ms + jobs as f64 * cost.generation_ms / measured_jobs.get() as f64;
        assert!(publication / (cost.render_ms + publication) <= 0.2);
        assert!(
            (cost.render_ms + cost.publication_ms + cost.generation_ms - 2.174714).abs() < 1e-12
        );
    }

    #[test]
    #[should_panic]
    fn terrain_command_time_cannot_exceed_total_command_time() {
        command_cpu_cost(10.0, 11.0, true);
    }

    #[test]
    fn frame_cost_conserves_total_work_and_charges_overlap_conservatively() {
        for request_end in [1.0, 3.0, 10.0, 12.0] {
            for publication in [false, true] {
                let cost = measured_frame_cost(
                    [12.0, request_end, 1.0],
                    2.0,
                    0.5,
                    PayloadWork::Generation {
                        jobs: NonZeroUsize::new(7).unwrap(),
                    },
                    publication,
                );
                assert_eq!(
                    cost.render_ms + cost.publication_ms + cost.generation_ms,
                    14.5
                );
                assert_eq!(cost.render_ms, 14.0 - request_end);
                assert_eq!(cost.publication_ms, request_end - 0.5);
                assert_eq!(cost.generation_ms, 1.0);
                assert!(matches!(cost.work, PayloadWork::Generation { jobs } if jobs.get() == 7));
                assert_eq!(cost.terrain_publication, publication);
            }
        }
    }

    #[test]
    fn settled_generation_tracks_rotation_only_after_rendering() {
        let previous = StreamingView {
            camera: Camera::new(40.0, 0.0),
            framebuffer_generation: 1,
        };
        let mut rotated = previous;
        rotated.camera.look(100.0, 50.0);
        assert!(Some(previous) != Some(rotated));
        assert!(previous.same_generation(rotated));
        assert!(settled_after_render(Some(previous), rotated) == Some(rotated));
        assert!(settled_after_render(Some(rotated), rotated) == Some(rotated));
        assert!(settled_after_render(None, rotated).is_none());
    }

    #[test]
    fn outdated_settled_publication_cannot_settle_current_rendered_generation() {
        let published = StreamingView {
            camera: Camera::new(40.0, 0.0),
            framebuffer_generation: 1,
        };
        let mut changed_views = Vec::new();
        for axis in 0..3 {
            let mut moved = published;
            moved.camera.position[axis] += 1.0;
            changed_views.push(moved);
        }
        let mut changed_fov = published;
        changed_fov.camera.fov += 1.0;
        changed_views.push(changed_fov);
        let mut resized = published;
        resized.framebuffer_generation += 1;
        changed_views.push(resized);
        for rendered in changed_views {
            let settled = settled_after_render(Some(published), rendered);
            assert!(settled == Some(published));
            assert!(settled != Some(rendered));
            assert!(!settled.unwrap().same_generation(rendered));
        }
    }

    #[test]
    fn diagnostic_camera_path_clears_generated_terrain_and_holds_its_final_view() {
        let world = World::default();
        let origin = diagnostic_vertical_origin_voxels(&world) as f64
            * crate::world_coordinates::VOXEL_EDGE_LENGTH;
        let mut camera = Camera::new(40.0, 0.0);
        for frame in 0..180 {
            camera.follow_diagnostic_path(frame, 180, origin);
            let p = camera.position.map(|v| (v * 16.0).floor() as i64);
            assert_eq!(
                world.generated_voxel_at(VoxelCoordinate {
                    x: p[0],
                    y: p[1],
                    z: p[2],
                }),
                Voxel::Air,
                "Diagnostic camera is buried at frame {frame}"
            );
        }
        let held = camera;
        camera.follow_diagnostic_path(59, 180, origin);
        assert_eq!(camera, held);
        assert_eq!([camera.position[0], camera.position[2]], [0.0, 5.0]);
    }

    #[test]
    fn diagnostic_stress_fixture_is_above_generated_terrain() {
        let mut world = World::default();
        let origin = diagnostic_vertical_origin_voxels(&world);
        populate_stress(&mut world, origin);
        assert_eq!(world.edits().len(), 653);
        for coordinate in world.edits().keys() {
            assert_eq!(world.generated_voxel_at(*coordinate), Voxel::Air);
        }
    }

    #[test]
    fn default_spawn_clears_scaled_terrain_but_explicit_height_is_preserved() {
        let world = World::default();
        let camera = initial_camera(&world, None, 0.0);
        let p = camera.position.map(|v| (v * 16.0).floor() as i64);
        assert_eq!(
            world.voxel_at(VoxelCoordinate {
                x: p[0],
                y: p[1],
                z: p[2]
            }),
            Voxel::Air
        );
        assert_eq!(initial_camera(&world, Some(40.0), 0.0).position[1], 40.0);
    }
}
