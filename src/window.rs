//! The window: its size and the images it shows.

use crate::{
    fences,
    gpu::Result,
    input::{Input, KEYBOARD_ON_KEYMAP},
    system::Waker,
    wayland::{
        Argument::{Int, Text, Uint},
        Connection, DISPLAY, Event,
    },
};
use std::{
    fs::File,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::fs::FileExt,
    },
    time::{Duration, Instant},
};

/// Longest wait for the compositor, so that a window that it does not show still closes
/// promptly.
pub const PATIENCE: Duration = Duration::from_millis(100);
/// Longest wait for the compositor to answer a new window.
const READY_LIMIT: Duration = Duration::from_secs(10);
/// Size where the compositor leaves the choice to us.
const PREFERRED_SIZE: [i32; 2] = [1280, 720];
/// Format of every [`SharedImage`]: `DRM_FORMAT_XBGR8888`, the kernel's name for the
/// renderer's format without its transparency, so that the display can show it directly.
const FORMAT: u32 = u32::from_le_bytes(*b"XB24");
/// Scales come in this part of one.
const SCALE_UNIT: u32 = 120;

/// What an object of the connection is, and so what its events mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Object {
    /// One whose events say nothing of use, by its interface.
    Silent(&'static str),
    Registry,
    /// Answers when everything sent before it has been handled.
    Sync,
    Shell,
    ShellSurface,
    Toplevel,
    Scale,
    Seat,
    Keyboard,
    Pointer,
    RelativePointer,
    Lock,
    Formats,
    /// Turns into a buffer.
    BufferPlanes,
    Buffer,
    /// Tells when the frame of this number is on the display.
    Shown(u64),
    /// Tells when the compositor wants a frame after that of this number.
    Turn(u64),
}

// Numbers of requests and, with `ON_`, of events, by interface.
const DISPLAY_SYNC: u16 = 0;
const DISPLAY_GET_REGISTRY: u16 = 1;
const REGISTRY_BIND: u16 = 0;
const REGISTRY_ON_GLOBAL: u16 = 0;
const COMPOSITOR_CREATE_SURFACE: u16 = 0;
const SURFACE_ATTACH: u16 = 1;
const SURFACE_FRAME: u16 = 3;
const SURFACE_COMMIT: u16 = 6;
const SURFACE_DAMAGE_BUFFER: u16 = 9;
const SHELL_GET_XDG_SURFACE: u16 = 2;
const SHELL_PONG: u16 = 3;
const SHELL_ON_PING: u16 = 0;
const SHELL_SURFACE_GET_TOPLEVEL: u16 = 1;
const SHELL_SURFACE_ACK_CONFIGURE: u16 = 4;
const SHELL_SURFACE_ON_CONFIGURE: u16 = 0;
const TOPLEVEL_SET_TITLE: u16 = 2;
const TOPLEVEL_SET_APP_ID: u16 = 3;
const TOPLEVEL_ON_CONFIGURE: u16 = 0;
const TOPLEVEL_ON_CLOSE: u16 = 1;
const TOPLEVEL_SUSPENDED: u32 = 9;
const DECORATION_GET_TOPLEVEL_DECORATION: u16 = 1;
const DECORATION_SET_MODE: u16 = 1;
const DECORATION_CLIENT_SIDE: u32 = 1;
const SCALE_GET_FRACTIONAL_SCALE: u16 = 1;
const SCALE_ON_PREFERRED_SCALE: u16 = 0;
const VIEWPORT_GET_VIEWPORT: u16 = 1;
const VIEWPORT_SET_DESTINATION: u16 = 2;
const DMA_BUF_CREATE_PARAMS: u16 = 1;
const DMA_BUF_GET_SURFACE_FEEDBACK: u16 = 3;
const FORMATS_ON_DONE: u16 = 0;
const FORMATS_ON_FORMAT_TABLE: u16 = 1;
const FORMATS_ON_MAIN_DEVICE: u16 = 2;
const FORMATS_ON_TRANCHE_DONE: u16 = 3;
const FORMATS_ON_TRANCHE_FORMATS: u16 = 5;
const BUFFER_PLANES_DESTROY: u16 = 0;
const BUFFER_PLANES_ADD: u16 = 1;
const BUFFER_PLANES_CREATE_IMMED: u16 = 3;
const BUFFER_PLANES_ON_FAILED: u16 = 1;
const BUFFER_DESTROY: u16 = 0;
const BUFFER_ON_RELEASE: u16 = 0;
const TIMELINES_GET_SURFACE: u16 = 1;
const TIMELINES_IMPORT_TIMELINE: u16 = 2;
const TIMELINE_DESTROY: u16 = 0;
const POINTS_SET_ACQUIRE_POINT: u16 = 1;
const POINTS_SET_RELEASE_POINT: u16 = 2;
const PRESENTATION_FEEDBACK: u16 = 1;
const PRESENTATION_ON_PRESENTED: u16 = 1;
const FIFO_GET_FIFO: u16 = 1;
const FIFO_SET_BARRIER: u16 = 0;
const FIFO_WAIT_BARRIER: u16 = 1;

/// A size that the compositor asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub pixels: [u32; 2],
    /// In the compositor's units, which the scale turns into pixels.
    logical: [i32; 2],
    /// Tells apart what the compositor asked for.
    serial: u32,
}

/// An image in graphics memory that other programs can use.
pub struct SharedImage<'a> {
    pub dma_buf: BorrowedFd<'a>,
    pub size: [u32; 2],
    /// How the pixels are laid out, by the kernel's numbers.
    pub modifier: u64,
    /// Offset and bytes per row of each memory plane.
    pub planes: &'a [[u32; 2]],
    /// Where the [`fences::points`] of its frames are, for a compositor that
    /// [`Window::has_timelines`].
    pub timeline: Option<BorrowedFd<'a>>,
}

/// A [`SharedImage`] that the compositor knows, by the names it has there.
#[derive(Clone, Copy)]
pub struct Buffer {
    id: u32,
    timeline: Option<u32>,
}

/// Layouts of images that the compositor takes, by their modifiers: groups that it likes
/// ever less.
pub type Offers = Vec<Vec<u64>>;

/// Collects the parts in which [`Offers`] arrive.
#[derive(Default)]
struct Formats {
    /// Formats and their modifiers, which the groups refer to.
    table: Vec<(u32, u64)>,
    group: Vec<u64>,
    groups: Offers,
}

/// What the compositor asked for last.
#[derive(Clone, Copy)]
struct Configuration {
    logical: [i32; 2],
    is_hidden: bool,
}

pub struct Window {
    connection: Connection<Object>,
    waker: Waker,
    /// Someone has called [`Waker::wake`], a timeline has given an image back, or the
    /// compositor has made new offers.
    pub is_woken: bool,
    pub is_closing: bool,
    /// Nobody can see the window.
    pub is_hidden: bool,

    surface: u32,
    shell_surface: u32,
    viewport: Option<u32>,
    arriving: Configuration,
    logical: [i32; 2],
    scale: u32,
    /// The compositor's sizes that no frame has answered yet, oldest first.
    unanswered: Vec<u32>,
    serial: Option<u32>,

    dma_bufs: u32,
    formats: Formats,
    offers: Offers,
    device: u64,
    /// Buffers without a timeline that the compositor uses, and whether to destroy them
    /// after that.
    held: Vec<(u32, bool)>,
    timelines: Option<u32>,
    /// Takes the points of each frame. Once it exists, no frame may lack them.
    points: Option<u32>,
    presentation: Option<u32>,
    fifo: Option<u32>,
    /// The last frame that the compositor was given.
    given: Option<u64>,
    /// The last frame after which the compositor has asked for another.
    turned: Option<u64>,
    /// The last frame that has reached the display.
    shown: Option<u64>,

    pub input: Input,
}

impl Window {
    /// Opens a window without borders and waits until the compositor has given it a size, or
    /// closes it. Nothing shows until the first image. Call it before starting threads.
    pub fn open(title: &str, app_id: &str) -> Result<Self> {
        let mut window = Self::on(Connection::open()?, title, app_id)?;
        window.wait_until_ready(READY_LIMIT)?;
        Ok(window)
    }

    /// Asks the compositor on a connection for a window.
    fn on(mut connection: Connection<Object>, title: &str, app_id: &str) -> Result<Self> {
        let waker = Waker::new()?;
        let globals = Globals::of(&mut connection, &waker)?;
        let mut need = |interface, version| {
            (globals.bind(&mut connection, interface, [version; 2]))
                .ok_or_else(|| format!("The compositor does not support {interface} {version}"))
        };
        let compositor = need("wl_compositor", 4)?;
        let dma_bufs = need("zwp_linux_dmabuf_v1", 4)?;
        let shell = globals
            .bind(&mut connection, "xdg_wm_base", [1, 6])
            .ok_or("The compositor does not support xdg_wm_base")?;
        let presentation = globals.bind(&mut connection, "wp_presentation", [1, 1]);
        let timelines = globals.bind(&mut connection, "wp_linux_drm_syncobj_manager_v1", [1, 1]);

        let object = Object::Silent("wl_surface");
        let surface = connection.make(compositor, COMPOSITOR_CREATE_SURFACE, object, &[]);
        let object = Object::ShellSurface;
        let shell_surface = connection.make(shell, SHELL_GET_XDG_SURFACE, object, &[surface]);
        let object = Object::Formats;
        connection.make(dma_bufs, DMA_BUF_GET_SURFACE_FEEDBACK, object, &[surface]);
        let mut extend = |interface, opcode, object| {
            let factory = globals.bind(&mut connection, interface, [1, 1])?;
            Some(connection.make(factory, opcode, object, &[surface]))
        };
        let object = Object::Silent("wp_viewport");
        let viewport = extend("wp_viewporter", VIEWPORT_GET_VIEWPORT, object);
        // Only a viewport can show an image at another size than its own.
        if viewport.is_some() {
            let interface = "wp_fractional_scale_manager_v1";
            extend(interface, SCALE_GET_FRACTIONAL_SCALE, Object::Scale);
        }
        let object = Object::Silent("wp_fifo_v1");
        let fifo = extend("wp_fifo_manager_v1", FIFO_GET_FIFO, object);
        let input = Input::new(&mut connection, &globals, surface);
        describe(&mut connection, &globals, shell_surface, title, app_id);
        connection.request(surface, SURFACE_COMMIT, &[]);

        Ok(Self {
            connection,
            waker,
            is_woken: false,
            is_closing: false,
            is_hidden: false,
            surface,
            shell_surface,
            viewport,
            arriving: Configuration {
                logical: PREFERRED_SIZE,
                is_hidden: false,
            },
            logical: PREFERRED_SIZE,
            scale: SCALE_UNIT,
            unanswered: Vec::new(),
            serial: None,
            dma_bufs,
            formats: Formats::default(),
            offers: Offers::new(),
            device: 0,
            held: Vec::new(),
            timelines,
            points: None,
            presentation,
            fifo,
            given: None,
            turned: None,
            shown: None,
            input,
        })
    }

    /// Waits for a size and for the images that the compositor takes, or for the end.
    fn wait_until_ready(&mut self, limit: Duration) -> Result<()> {
        let is_ready = |window: &Self| window.serial.is_some() && !window.offers.is_empty();
        self.wait_while(Some(limit), |window| {
            !(is_ready(window) || window.is_closing)
        })?;
        if is_ready(self) || self.is_closing {
            return Ok(());
        }
        let missing = if self.serial.is_none() {
            "a size"
        } else {
            "a choice of image formats"
        };
        Err(format!("The compositor has not given the window {missing}").into())
    }

    /// Wakes the window's thread from others.
    pub fn waker(&self) -> Waker {
        self.waker.clone()
    }
    /// The device number of the graphics card that the compositor draws with, or zero if
    /// it does not tell.
    pub fn device(&self) -> u64 {
        self.device
    }
    pub fn offers(&self) -> &Offers {
        &self.offers
    }
    /// Whether the compositor takes fences by points on timelines.
    pub fn has_timelines(&self) -> bool {
        self.timelines.is_some()
    }
    pub fn size(&self) -> Size {
        let to_pixels = |axis: i32| {
            let unit = i64::from(SCALE_UNIT);
            let pixels = (i64::from(axis) * i64::from(self.scale) + unit / 2) / unit;
            pixels.clamp(1, i32::MAX.into()) as u32
        };
        Size {
            pixels: self.logical.map(to_pixels),
            logical: self.logical,
            serial: self.serial.unwrap_or(0),
        }
    }

    /// Waits at most `limit` for something to happen, and takes in all that has.
    pub fn receive(&mut self, limit: Option<Duration>) -> Result<()> {
        if self.connection.wait(self.waker.as_fd(), limit)? {
            self.waker.clear();
            self.is_woken = true;
        }
        self.connection.read()?;
        while let Some(event) = self.connection.next_event()? {
            self.handle(event)?;
        }
        self.connection.flush()
    }

    /// Receives while a condition holds, for at most `limit`.
    pub fn wait_while(
        &mut self,
        limit: Option<Duration>,
        condition: impl Fn(&Self) -> bool,
    ) -> Result<()> {
        let start = Instant::now();
        while condition(self) {
            let left = limit.map(|limit| limit.saturating_sub(start.elapsed()));
            if left == Some(Duration::ZERO) {
                break;
            }
            self.receive(left)?;
        }
        Ok(())
    }

    /// Waits until frame number `frame` or a later one has reached the display, so that
    /// finished frames do not queue up and delay the reaction to input.
    pub fn wait_until_shown(&mut self, frame: u64) -> Result<()> {
        self.wait_while(Some(PATIENCE), |window| window.is_pending(frame))
    }

    /// Whether the compositor has not asked for another frame after this one, or has shown
    /// neither it nor a later one. It may drop the frames of a window that nobody sees as fast
    /// as they come, so a dropped frame does not count as shown.
    fn is_pending(&self, frame: u64) -> bool {
        self.turned < Some(frame) || (self.presentation.is_some() && self.shown < Some(frame))
    }

    /// Makes an image known to the compositor. O(planes).
    pub fn add_buffer(&mut self, image: &SharedImage) -> Result<Buffer> {
        let object = Object::BufferPlanes;
        let planes = (self.connection).make(self.dma_bufs, DMA_BUF_CREATE_PARAMS, object, &[]);
        for (index, [offset, pitch]) in image.planes.iter().enumerate() {
            self.connection.attach(image.dma_buf.try_clone_to_owned()?);
            let arguments = [
                Uint(index as u32),
                Uint(*offset),
                Uint(*pitch),
                Uint((image.modifier >> 32) as u32),
                Uint(image.modifier as u32),
            ];
            (self.connection).request(planes, BUFFER_PLANES_ADD, &arguments);
        }
        let id = self.connection.create(Object::Buffer);
        let [width, height] = image.size.map(Uint);
        let arguments = [Uint(id), width, height, Uint(FORMAT), Uint(0)];
        (self.connection).request(planes, BUFFER_PLANES_CREATE_IMMED, &arguments);
        (self.connection).destroy(planes, BUFFER_PLANES_DESTROY);
        let timeline = match (self.timelines, image.timeline) {
            (Some(timelines), Some(file)) => {
                self.connection.attach(file.try_clone_to_owned()?);
                Some(self.add_timeline(timelines))
            }
            _ => None,
        };
        Ok(Buffer { id, timeline })
    }

    /// Names the timeline whose file is attached.
    fn add_timeline(&mut self, timelines: u32) -> u32 {
        let connection = &mut self.connection;
        if self.points.is_none() {
            let object = Object::Silent("wp_linux_drm_syncobj_surface_v1");
            let surface = [self.surface];
            self.points = Some(connection.make(timelines, TIMELINES_GET_SURFACE, object, &surface));
        }
        let object = Object::Silent("wp_linux_drm_syncobj_timeline_v1");
        connection.make(timelines, TIMELINES_IMPORT_TIMELINE, object, &[])
    }

    /// Forgets a buffer, one without a timeline not before the compositor has stopped using
    /// it. The window may go on showing it, so its image must not change any more. O(buffers).
    pub fn remove_buffer(&mut self, buffer: Buffer) {
        if let Some(timeline) = buffer.timeline {
            self.connection.destroy(timeline, TIMELINE_DESTROY);
        }
        match self.held.iter_mut().find(|(held, _)| *held == buffer.id) {
            Some((_, is_removed)) => *is_removed = true,
            None => self.connection.destroy(buffer.id, BUFFER_DESTROY),
        }
    }

    /// Whether the compositor may still read a buffer without a timeline. Even after that,
    /// the image has fences that have to be waited for. O(buffers).
    pub fn holds(&self, buffer: Buffer) -> bool {
        self.held.iter().any(|(held, _)| *held == buffer.id)
    }

    /// Shows a buffer from the next free refresh of the display on. It holds frame number
    /// `frame`, drawn for `size`. Without a queue in the compositor, this waits until it asks
    /// for the frame.
    pub fn show(&mut self, buffer: Buffer, size: Size, frame: u64) -> Result<()> {
        if self.fifo.is_none() {
            // The frame would replace the last one.
            self.wait_while(Some(PATIENCE), |window| window.turned < window.given)?;
        }
        self.answer(size);
        let (connection, surface) = (&mut self.connection, self.surface);
        connection.request(surface, SURFACE_ATTACH, &[Uint(buffer.id), Int(0), Int(0)]);
        let everything = [Int(0), Int(0), Int(i32::MAX), Int(i32::MAX)];
        connection.request(surface, SURFACE_DAMAGE_BUFFER, &everything);
        if let Some(fifo) = self.fifo {
            connection.request(fifo, FIFO_SET_BARRIER, &[]);
            connection.request(fifo, FIFO_WAIT_BARRIER, &[]);
        }
        connection.make(surface, SURFACE_FRAME, Object::Turn(frame), &[]);
        self.given = Some(frame);
        if let Some(presentation) = self.presentation {
            let shown = [Uint(surface), Uint(connection.create(Object::Shown(frame)))];
            connection.request(presentation, PRESENTATION_FEEDBACK, &shown);
        }
        if let (Some(points), Some(timeline)) = (self.points, buffer.timeline) {
            let opcodes = [POINTS_SET_ACQUIRE_POINT, POINTS_SET_RELEASE_POINT];
            for (opcode, point) in opcodes.into_iter().zip(fences::points(frame)) {
                let arguments = [timeline, (point >> 32) as u32, point as u32].map(Uint);
                connection.request(points, opcode, &arguments);
            }
        } else {
            self.held.push((buffer.id, false));
        }
        connection.request(surface, SURFACE_COMMIT, &[]);
        connection.flush()
    }

    /// Tells the compositor, together with the next commit, that the window now has a
    /// size it asked for. O(unanswered sizes).
    fn answer(&mut self, size: Size) {
        let position = (self.unanswered.iter()).position(|serial| *serial == size.serial);
        if let Some(position) = position {
            self.unanswered.drain(..=position);
            let opcode = SHELL_SURFACE_ACK_CONFIGURE;
            (self.connection).request(self.shell_surface, opcode, &[Uint(size.serial)]);
        }
        if let Some(viewport) = self.viewport {
            let destination = size.logical.map(Int);
            (self.connection).request(viewport, VIEWPORT_SET_DESTINATION, &destination);
        }
    }

    fn handle(&mut self, mut event: Event<Object>) -> Result<()> {
        // Only these two bring file descriptors, which have to be taken in any case.
        let descriptor = match (event.object, event.opcode) {
            (Object::Keyboard, KEYBOARD_ON_KEYMAP) | (Object::Formats, FORMATS_ON_FORMAT_TABLE) => {
                Some(self.connection.take_descriptor()?)
            }
            _ => None,
        };
        // This one is always late, as the planes are destroyed right after their only use.
        if (event.object, event.opcode) == (Object::BufferPlanes, BUFFER_PLANES_ON_FAILED) {
            return Err("The compositor could not use an image from the graphics card".into());
        }
        if event.is_late {
            return Ok(());
        }
        match (event.object, event.opcode) {
            (Object::Registry, REGISTRY_ON_GLOBAL) => {
                let mut late = Globals {
                    registry: event.id,
                    offered: Vec::new(),
                };
                late.add(event)?;
                self.input.find_seat(&mut self.connection, &late);
            }
            (Object::Shell, SHELL_ON_PING) => {
                let serial = [Uint(event.uint()?)];
                (self.connection).request(event.id, SHELL_PONG, &serial);
            }
            (Object::Toplevel, TOPLEVEL_ON_CONFIGURE) => {
                let size = [event.int()?, event.int()?];
                let states = event.array()?;
                self.arriving = Configuration {
                    logical: std::array::from_fn(|axis| {
                        // Zero leaves the choice to us.
                        if size[axis] > 0 {
                            size[axis]
                        } else {
                            PREFERRED_SIZE[axis]
                        }
                    }),
                    is_hidden: words(states).any(|state| state == TOPLEVEL_SUSPENDED),
                };
            }
            (Object::Toplevel, TOPLEVEL_ON_CLOSE) => self.is_closing = true,
            (Object::ShellSurface, SHELL_SURFACE_ON_CONFIGURE) => {
                let serial = event.uint()?;
                (self.logical, self.is_hidden) = (self.arriving.logical, self.arriving.is_hidden);
                self.serial = Some(serial);
                self.unanswered.push(serial);
                if self.is_hidden {
                    // No frame will answer.
                    self.answer(self.size());
                    (self.connection).request(self.surface, SURFACE_COMMIT, &[]);
                }
            }
            (Object::Scale, SCALE_ON_PREFERRED_SCALE) => self.scale = event.uint()?.max(1),
            (Object::Buffer, BUFFER_ON_RELEASE) => {
                let position = (self.held.iter()).position(|(buffer, _)| *buffer == event.id);
                if let Some((buffer, true)) = position.map(|at| self.held.swap_remove(at)) {
                    self.connection.destroy(buffer, BUFFER_DESTROY);
                }
            }
            (Object::Shown(frame), PRESENTATION_ON_PRESENTED) => self.shown = Some(frame),
            (Object::Turn(frame), _) => self.turned = Some(frame),
            (Object::Formats, _) => self.handle_formats(event, descriptor)?,
            _ => self.input.handle(&mut self.connection, event)?,
        }
        Ok(())
    }

    /// O(entries of the table, or of the group).
    fn handle_formats(
        &mut self,
        mut event: Event<Object>,
        descriptor: Option<OwnedFd>,
    ) -> Result<()> {
        match event.opcode {
            FORMATS_ON_FORMAT_TABLE => {
                if let Some(descriptor) = descriptor {
                    self.formats.table = format_table(descriptor.into(), event.uint()?)?;
                }
            }
            FORMATS_ON_MAIN_DEVICE => {
                let number = <[u8; 8]>::try_from(event.array()?)
                    .map_err(|_| "The compositor's graphics card has no device number")?;
                self.device = u64::from_ne_bytes(number);
            }
            FORMATS_ON_TRANCHE_FORMATS => {
                for index in event.array()?.as_chunks::<2>().0 {
                    let index = usize::from(u16::from_ne_bytes(*index));
                    let (format, modifier) = *(self.formats.table.get(index))
                        .ok_or("The compositor offers an image format that it does not name")?;
                    if format == FORMAT {
                        self.formats.group.push(modifier);
                    }
                }
            }
            FORMATS_ON_TRANCHE_DONE => {
                let group = std::mem::take(&mut self.formats.group);
                self.formats.groups.push(group);
            }
            FORMATS_ON_DONE => {
                self.offers = std::mem::take(&mut self.formats.groups);
                if self.offers.is_empty() {
                    return Err("The compositor takes no images from the graphics card".into());
                }
                self.is_woken = true;
            }
            _ => {}
        }
        Ok(())
    }
}

/// Makes a surface a window with a title and without borders.
fn describe(
    connection: &mut Connection<Object>,
    globals: &Globals,
    shell_surface: u32,
    title: &str,
    app_id: &str,
) {
    let object = Object::Toplevel;
    let toplevel = connection.make(shell_surface, SHELL_SURFACE_GET_TOPLEVEL, object, &[]);
    connection.request(toplevel, TOPLEVEL_SET_TITLE, &[Text(title)]);
    connection.request(toplevel, TOPLEVEL_SET_APP_ID, &[Text(app_id)]);
    if let Some(decorations) = globals.bind(connection, "zxdg_decoration_manager_v1", [1, 1]) {
        let object = Object::Silent("zxdg_toplevel_decoration_v1");
        let opcode = DECORATION_GET_TOPLEVEL_DECORATION;
        let decoration = connection.make(decorations, opcode, object, &[toplevel]);
        let mode = [Uint(DECORATION_CLIENT_SIDE)];
        connection.request(decoration, DECORATION_SET_MODE, &mode);
    }
}

/// The compositor's interfaces.
pub(crate) struct Globals {
    registry: u32,
    /// Each with its number and version.
    offered: Vec<(u32, String, u32)>,
}
impl Globals {
    /// Asks for all interfaces. O(bytes of their names).
    fn of(connection: &mut Connection<Object>, waker: &Waker) -> Result<Self> {
        let registry = connection.make(DISPLAY, DISPLAY_GET_REGISTRY, Object::Registry, &[]);
        connection.make(DISPLAY, DISPLAY_SYNC, Object::Sync, &[]);
        let mut globals = Self {
            registry,
            offered: Vec::new(),
        };
        loop {
            connection.wait(waker.as_fd(), None)?;
            connection.read()?;
            while let Some(event) = connection.next_event()? {
                match (event.object, event.opcode) {
                    (Object::Registry, REGISTRY_ON_GLOBAL) => globals.add(event)?,
                    (Object::Sync, _) => return Ok(globals),
                    _ => {}
                }
            }
        }
    }

    fn add(&mut self, mut event: Event<Object>) -> Result<()> {
        let global = (event.uint()?, event.text()?, event.uint()?);
        self.offered.push(global);
        Ok(())
    }

    /// Makes an object for an interface, if the compositor has it in one of the versions
    /// from `least` on. It uses none after `most`. O(interfaces).
    pub(crate) fn bind(
        &self,
        connection: &mut Connection<Object>,
        interface: &'static str,
        [least, most]: [u32; 2],
    ) -> Option<u32> {
        let (name, _, version) = (self.offered.iter())
            .find(|(_, offered, version)| offered == interface && *version >= least)?;
        let id = connection.create(match interface {
            "xdg_wm_base" => Object::Shell,
            "wl_seat" => Object::Seat,
            _ => Object::Silent(interface),
        });
        let version = Uint((*version).min(most));
        let arguments = [Uint(*name), Text(interface), version, Uint(id)];
        connection.request(self.registry, REGISTRY_BIND, &arguments);
        Some(id)
    }
}

/// The 32-bit numbers in an array. O(numbers).
pub(crate) fn words(bytes: &[u8]) -> impl Iterator<Item = u32> {
    (bytes.as_chunks::<4>().0.iter()).map(|word| u32::from_ne_bytes(*word))
}

/// Reads pairs of a format and a modifier. O(size).
fn format_table(file: File, size: u32) -> Result<Vec<(u32, u64)>> {
    const ENTRY: usize = 16;
    // The groups' 16-bit indices reach no further.
    let mut bytes = vec![0; (size as usize).min(ENTRY << 16)];
    file.read_exact_at(&mut bytes, 0)
        .map_err(|error| format!("Cannot read the compositor's image formats: {error}"))?;
    let entries = bytes.as_chunks::<ENTRY>().0.iter();
    Ok(entries
        .map(|entry| {
            let number = u128::from_le_bytes(*entry);
            (number as u32, (number >> 64) as u64)
        })
        .collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::wayland::{
        Argument,
        tests::{connected, id_of, requests, temporary_file},
    };

    /// A window and the compositor that it runs under.
    pub struct Scene {
        pub window: Window,
        compositor: Connection<Object>,
    }
    impl Scene {
        /// Opens a window under a compositor that has these interfaces besides the needed
        /// ones.
        pub fn new(interfaces: &[&str]) -> Self {
            let (ours, mut compositor) = connected();
            let needed = ["wl_compositor", "xdg_wm_base", "zwp_linux_dmabuf_v1"];
            let [registry, sync] = [2, 3];
            for (name, interface) in (0..).zip(needed.iter().chain(interfaces)) {
                let global = [Uint(name), Text(interface), Uint(9)];
                compositor.request(registry, REGISTRY_ON_GLOBAL, &global);
            }
            compositor.request(sync, 0, &[Uint(0)]);
            compositor.flush().unwrap();
            let window = Window::on(ours, "", "").unwrap();
            let mut scene = Self { window, compositor };
            scene.requests();
            scene
        }
        /// Adds an interface.
        pub fn offer(&mut self, interface: &str) {
            let global = [Uint(99), Text(interface), Uint(9)];
            let registry = self.id(Object::Registry);
            self.send(registry, REGISTRY_ON_GLOBAL, &global).unwrap();
        }
        pub fn id(&self, object: Object) -> u32 {
            id_of(&self.window.connection, object)
        }
        /// Sends an event of an object, by its id.
        pub fn send(&mut self, id: u32, opcode: u16, arguments: &[Argument]) -> Result<()> {
            self.compositor.request(id, opcode, arguments);
            self.compositor.flush()?;
            self.window.receive(Some(Duration::ZERO))
        }
        /// What the window has asked for since the last call.
        pub fn requests(&mut self) -> Vec<(u32, u16, Vec<u32>)> {
            self.window.connection.flush().unwrap();
            requests(&mut self.compositor)
        }

        fn configure(&mut self, serial: u32, [width, height]: [i32; 2], states: &[u32]) {
            let toplevel = self.id(Object::Toplevel);
            let length = size_of_val(states) as u32;
            let mut arguments = vec![Int(width), Int(height), Uint(length)];
            arguments.extend(states.iter().copied().map(Uint));
            let configure = TOPLEVEL_ON_CONFIGURE;
            self.send(toplevel, configure, &arguments).unwrap();
            let shell_surface = self.window.shell_surface;
            let configure = SHELL_SURFACE_ON_CONFIGURE;
            (self.send(shell_surface, configure, &[Uint(serial)])).unwrap();
        }
        /// The sizes that the window has answered since the last call, by their events,
        /// and how often it has shown a buffer and committed.
        fn answers(&mut self) -> (Vec<u32>, [usize; 2]) {
            let requests = self.requests();
            let (surface, shell_surface) = (self.window.surface, self.window.shell_surface);
            let count = |opcode| {
                let is_it = |(id, number, _): &&(u32, u16, _)| (*id, *number) == (surface, opcode);
                requests.iter().filter(is_it).count()
            };
            let answered = (requests.iter())
                .filter(|(id, opcode, _)| {
                    (*id, *opcode) == (shell_surface, SHELL_SURFACE_ACK_CONFIGURE)
                })
                .map(|(_, _, arguments)| arguments[0])
                .collect();
            (answered, [count(SURFACE_ATTACH), count(SURFACE_COMMIT)])
        }
        fn add_buffer(&mut self) -> Buffer {
            let file = temporary_file(&[]);
            let image = SharedImage {
                dma_buf: file.as_fd(),
                size: [1, 1],
                modifier: 0,
                planes: &[[0, 4]],
                timeline: self.window.has_timelines().then(|| file.as_fd()),
            };
            self.window.add_buffer(&image).unwrap()
        }

        /// Sends the format table with pairs of a format and a modifier.
        fn send_table(&mut self, entries: &[(u32, u64)]) {
            let content: Vec<u8> = (entries.iter())
                .flat_map(|(format, modifier)| {
                    (u128::from(*format) | u128::from(*modifier) << 64).to_le_bytes()
                })
                .collect();
            self.compositor.attach(temporary_file(&content));
            let formats = self.id(Object::Formats);
            let size = Uint(content.len() as u32);
            self.send(formats, FORMATS_ON_FORMAT_TABLE, &[size])
                .unwrap();
        }
        /// Sends a group with one entry of the table.
        fn send_group(&mut self, index: u32) -> Result<()> {
            let formats = self.id(Object::Formats);
            self.send(formats, FORMATS_ON_TRANCHE_FORMATS, &[Uint(2), Uint(index)])?;
            self.send(formats, FORMATS_ON_TRANCHE_DONE, &[])
        }
    }

    #[test]
    fn each_frame_answers_the_size_it_was_drawn_for() {
        let mut scene = Scene::new(&[]);
        let buffer = scene.add_buffer();
        scene.configure(1, [800, 600], &[]);
        scene.configure(2, [900, 600], &[]);
        let second = scene.window.size();
        scene.configure(3, [1000, 600], &[]);
        let third = scene.window.size();
        assert_eq!(scene.answers(), (vec![], [0, 0]));
        // The answer to an event covers those before it.
        scene.window.show(buffer, second, 0).unwrap();
        assert_eq!(scene.answers(), (vec![2], [1, 1]));
        scene.window.show(buffer, second, 1).unwrap();
        assert_eq!(scene.answers(), (vec![], [1, 1]));

        // Hidden, no frame answers.
        scene.configure(4, [1000, 600], &[TOPLEVEL_SUSPENDED]);
        assert!(scene.window.is_hidden);
        assert_eq!(scene.answers(), (vec![4], [0, 1]));
        // This frame was begun before.
        scene.window.show(buffer, third, 2).unwrap();
        assert_eq!(scene.answers(), (vec![], [1, 1]));
        scene.configure(5, [0, 0], &[]);
        assert!(!scene.window.is_hidden);
        assert_eq!(scene.window.size().pixels, [1280, 720]);
    }

    #[test]
    fn removed_buffers_live_until_the_compositor_releases_them() {
        let mut scene = Scene::new(&[]);
        let size = scene.window.size();
        let [shown, unused] = [scene.add_buffer(), scene.add_buffer()];
        scene.window.show(shown, size, 0).unwrap();
        scene.requests();
        scene.window.remove_buffer(unused);
        assert_eq!(scene.requests(), [(unused.id, BUFFER_DESTROY, vec![])]);
        scene.window.remove_buffer(shown);
        assert!(scene.window.holds(shown));
        assert_eq!(scene.requests(), []);
        scene.send(shown.id, BUFFER_ON_RELEASE, &[]).unwrap();
        assert_eq!(scene.requests(), [(shown.id, BUFFER_DESTROY, vec![])]);
        assert!(!scene.window.holds(shown));
    }

    #[test]
    fn frames_name_their_points_on_the_timeline_of_their_image() {
        let mut scene = Scene::new(&["wp_linux_drm_syncobj_manager_v1"]);
        let size = scene.window.size();
        let buffer = scene.add_buffer();
        let (points, timeline) = (scene.window.points.unwrap(), buffer.timeline.unwrap());
        scene.window.show(buffer, size, 1 << 32).unwrap();
        let named: Vec<_> = (scene.requests().into_iter())
            .filter(|(id, _, _)| *id == points)
            .collect();
        let expected = [
            (points, POINTS_SET_ACQUIRE_POINT, vec![timeline, 2, 1]),
            (points, POINTS_SET_RELEASE_POINT, vec![timeline, 2, 2]),
        ];
        assert_eq!(named, expected);
        // No release of the buffer has to come.
        scene.window.remove_buffer(buffer);
        let expected = [
            (timeline, TIMELINE_DESTROY, vec![]),
            (buffer.id, BUFFER_DESTROY, vec![]),
        ];
        assert_eq!(scene.requests(), expected);
    }

    #[test]
    fn frames_wait_for_the_display_and_for_their_turn() {
        let mut scene = Scene::new(&["wp_fifo_manager_v1", "wp_presentation"]);
        let size = scene.window.size();
        for frame in 0..3 {
            let buffer = scene.add_buffer();
            scene.window.show(buffer, size, frame).unwrap();
        }
        let [first, second] = [0, 1].map(|frame| scene.id(Object::Shown(frame)));
        let turn = scene.id(Object::Turn(1));
        assert!(scene.window.is_pending(0));
        // The compositor has dropped it.
        scene.send(first, 2, &[]).unwrap();
        assert!(scene.window.is_pending(0));
        scene.send(second, PRESENTATION_ON_PRESENTED, &[]).unwrap();
        assert!(scene.window.is_pending(1));
        scene.send(turn, 0, &[]).unwrap();
        assert!(!scene.window.is_pending(0) && !scene.window.is_pending(1));
        assert!(scene.window.is_pending(2));
    }

    #[test]
    fn without_a_queue_a_frame_waits_for_the_turn_of_the_last() {
        let mut scene = Scene::new(&[]);
        let size = scene.window.size();
        let buffers = [scene.add_buffer(), scene.add_buffer()];
        scene.window.show(buffers[0], size, 0).unwrap();
        // It arrives while the next frame waits.
        let turn = scene.id(Object::Turn(0));
        scene.compositor.request(turn, 0, &[]);
        scene.compositor.flush().unwrap();
        scene.window.show(buffers[1], size, 1).unwrap();
        assert_eq!(scene.window.turned, Some(0));
        // This one never does.
        let start = Instant::now();
        scene.window.show(buffers[0], size, 2).unwrap();
        assert!(start.elapsed() >= PATIENCE);
        assert_eq!(scene.answers(), (vec![], [3, 3]));
    }

    #[test]
    fn a_window_that_cannot_open_says_why() {
        let mut scene = Scene::new(&[]);
        let wait = |scene: &mut Scene| scene.window.wait_until_ready(Duration::from_millis(1));
        let error = wait(&mut scene).unwrap_err().to_string();
        assert!(error.contains("a size"), "{error}");
        scene.configure(1, [0, 0], &[]);
        let error = wait(&mut scene).unwrap_err().to_string();
        assert!(error.contains("image formats"), "{error}");
        let formats = scene.id(Object::Formats);
        let error = scene.send(formats, FORMATS_ON_DONE, &[]).unwrap_err();
        assert!(error.to_string().contains("takes no images"), "{error}");
        // Closing is no error.
        let toplevel = scene.id(Object::Toplevel);
        scene.send(toplevel, TOPLEVEL_ON_CLOSE, &[]).unwrap();
        wait(&mut scene).unwrap();
    }

    #[test]
    fn an_image_that_the_compositor_cannot_use_is_an_error() {
        let mut scene = Scene::new(&[]);
        scene.add_buffer();
        let planes = scene.id(Object::BufferPlanes);
        let error = scene.send(planes, BUFFER_PLANES_ON_FAILED, &[]);
        assert!(error.unwrap_err().to_string().contains("could not use"));
    }

    #[test]
    fn pixels_are_the_scaled_size_rounded() {
        let interfaces = ["wp_viewporter", "wp_fractional_scale_manager_v1"];
        let mut scene = Scene::new(&interfaces);
        scene.configure(1, [1282, 721], &[]);
        let mut pixels = |scale| {
            let object = scene.id(Object::Scale);
            let scale = [Uint(scale)];
            scene
                .send(object, SCALE_ON_PREFERRED_SCALE, &scale)
                .unwrap();
            scene.window.size().pixels
        };
        assert_eq!(pixels(120), [1282, 721]);
        assert_eq!(pixels(150), [1603, 901]);
        assert_eq!(pixels(144), [1538, 865]);
    }

    #[test]
    fn offers_refer_to_the_last_table() {
        let mut scene = Scene::new(&[]);
        let formats = scene.id(Object::Formats);
        scene.send_table(&[(FORMAT, 7), (1, 8), (FORMAT, 9)]);
        for index in [2, 1, 0] {
            scene.send_group(index).unwrap();
        }
        assert!(scene.window.offers().is_empty());
        scene.send(formats, FORMATS_ON_DONE, &[]).unwrap();
        assert_eq!(*scene.window.offers(), [vec![9], vec![], vec![7]]);
        // Later offers may come without a table.
        scene.send_group(0).unwrap();
        scene.send(formats, FORMATS_ON_DONE, &[]).unwrap();
        assert_eq!(*scene.window.offers(), [[7]]);

        let error = scene.send_group(3).unwrap_err().to_string();
        assert!(error.contains("does not name"), "{error}");
        let short = File::from(temporary_file(&[0; 24]));
        let error = format_table(short, 32).unwrap_err().to_string();
        assert!(error.contains("Cannot read"), "{error}");
    }
}
