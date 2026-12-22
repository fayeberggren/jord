//! The window: its size, the input it receives, and the images it shows.

use crate::{
    gpu::Result,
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

/// Size where the compositor leaves the choice to us.
const PREFERRED_SIZE: [i32; 2] = [1280, 720];
/// Format of every [`SharedImage`]: `DRM_FORMAT_XBGR8888`, the kernel's name for the
/// renderer's format without its transparency, so that the display can show it directly.
const FORMAT: u32 = u32::from_le_bytes(*b"XB24");
/// Scales come in this part of one.
const SCALE_UNIT: u32 = 120;
/// Position of the Escape key, by the kernel's numbers.
const ESCAPE: u32 = 1;

/// What an object of the connection is, and so what its events mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Object {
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
    Buffer,
    /// Tells when the frame of this number is on the display.
    Shown(u64),
    /// Tells when the compositor wants another frame.
    Turn,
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
const SEAT_GET_POINTER: u16 = 0;
const SEAT_GET_KEYBOARD: u16 = 1;
const SEAT_ON_CAPABILITIES: u16 = 0;
const SEAT_POINTER: u32 = 1;
const SEAT_KEYBOARD: u32 = 2;
const KEYBOARD_RELEASE: u16 = 0;
const KEYBOARD_ON_KEYMAP: u16 = 0;
const KEYBOARD_ON_ENTER: u16 = 1;
const KEYBOARD_ON_LEAVE: u16 = 2;
const KEYBOARD_ON_KEY: u16 = 3;
const POINTER_SET_CURSOR: u16 = 0;
const POINTER_RELEASE: u16 = 1;
const POINTER_ON_ENTER: u16 = 0;
const POINTER_ON_MOTION: u16 = 2;
const RELATIVE_POINTER_GET_RELATIVE_POINTER: u16 = 1;
const RELATIVE_POINTER_DESTROY: u16 = 0;
const RELATIVE_POINTER_ON_MOTION: u16 = 0;
const LOCK_LOCK_POINTER: u16 = 1;
const LOCK_DESTROY: u16 = 0;
const LOCK_PERSISTENT: u32 = 2;
const LOCK_ON_LOCKED: u16 = 0;
const LOCK_ON_UNLOCKED: u16 = 1;
const CURSOR_SHAPE_GET_POINTER: u16 = 1;
const CURSOR_SHAPE_DESTROY: u16 = 0;
const CURSOR_SHAPE_SET_SHAPE: u16 = 1;
const CURSOR_SHAPE_DEFAULT: u32 = 1;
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
const BUFFER_DESTROY: u16 = 0;
const BUFFER_ON_RELEASE: u16 = 0;
const PRESENTATION_FEEDBACK: u16 = 1;
const PRESENTATION_ON_PRESENTED: u16 = 1;
const PRESENTATION_ON_DISCARDED: u16 = 2;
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
}

/// The name of a [`SharedImage`] that the compositor knows.
pub type BufferId = u32;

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

struct Pointer {
    id: u32,
    motion: Option<u32>,
    shape: Option<u32>,
    /// Keeps the cursor in its place.
    lock: Option<u32>,
    is_locked: bool,
    /// The event with which the cursor entered the window, which allows changing it.
    entered: Option<u32>,
    position: Option<[f64; 2]>,
}

pub struct Window {
    connection: Connection<Object>,
    waker: Waker,
    /// The worker threads have called [`Waker::wake`], or the compositor has made new offers.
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
    /// Buffers that the compositor uses, and whether to destroy them after that.
    held: Vec<(BufferId, bool)>,
    presentation: Option<u32>,
    /// Frames that have not reached the display.
    unshown: Vec<u64>,
    fifo: Option<u32>,
    /// Without a fifo: the last frame still waits for its turn.
    is_waiting: bool,

    seat: Option<u32>,
    keyboard: Option<u32>,
    pointer: Option<Pointer>,
    relative_pointers: Option<u32>,
    constraints: Option<u32>,
    cursor_shapes: Option<u32>,
    /// The mouse turns the view instead of moving a cursor.
    is_captured: bool,
    keys: Vec<u32>,
    look: [f32; 2],
}

impl Window {
    /// Opens a window without borders and waits until the compositor has given it a size.
    /// Nothing shows until the first image. Call it before starting threads.
    pub fn open(title: &str, app_id: &str) -> Result<Self> {
        let mut window = Self::on(Connection::open()?, title, app_id)?;
        while window.serial.is_none() || window.offers.is_empty() {
            window.receive(None)?;
        }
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
        let seat = globals.bind(&mut connection, "wl_seat", [3, 5]);
        let mut bind = |interface| globals.bind(&mut connection, interface, [1, 1]);
        let relative_pointers = bind("zwp_relative_pointer_manager_v1");
        let constraints = bind("zwp_pointer_constraints_v1");
        let cursor_shapes = bind("wp_cursor_shape_manager_v1");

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
            presentation,
            unshown: Vec::new(),
            fifo,
            is_waiting: false,
            seat,
            keyboard: None,
            pointer: None,
            relative_pointers,
            constraints,
            cursor_shapes,
            is_captured: true,
            keys: Vec::new(),
            look: [0.0; 2],
        })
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
    /// Whether the key at a position is down, by the kernel's numbers. O(keys down).
    pub fn is_down(&self, key: u32) -> bool {
        self.keys.contains(&key)
    }
    /// Whether the mouse has moved since [`Self::take_look`].
    pub fn has_look(&self) -> bool {
        self.look != [0.0; 2]
    }
    /// How far the mouse has moved to the right and up since the last call.
    pub fn take_look(&mut self) -> [f32; 2] {
        std::mem::take(&mut self.look)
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

    /// Waits until frame number `frame` is on the display, or will never be, so that
    /// finished frames do not queue up and delay the reaction to input. A compositor
    /// without a queue tells when it is time for the next frame instead.
    pub fn wait_until_shown(&mut self, frame: u64, limit: Duration) -> Result<()> {
        self.wait_while(Some(limit), |window| {
            window.is_waiting || window.unshown.iter().any(|unshown| *unshown <= frame)
        })
    }

    /// Makes an image known to the compositor. O(planes).
    pub fn add_buffer(&mut self, image: &SharedImage) -> Result<BufferId> {
        let object = Object::Silent("zwp_linux_buffer_params_v1");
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
        let buffer = self.connection.create(Object::Buffer);
        let [width, height] = image.size.map(Uint);
        let arguments = [Uint(buffer), width, height, Uint(FORMAT), Uint(0)];
        (self.connection).request(planes, BUFFER_PLANES_CREATE_IMMED, &arguments);
        (self.connection).destroy(planes, BUFFER_PLANES_DESTROY);
        Ok(buffer)
    }

    /// Forgets a buffer, but not before the compositor has stopped using it: until then
    /// it may be what the window shows. O(buffers).
    pub fn remove_buffer(&mut self, buffer: BufferId) {
        match self.held.iter_mut().find(|(held, _)| *held == buffer) {
            Some((_, is_removed)) => *is_removed = true,
            None => self.connection.destroy(buffer, BUFFER_DESTROY),
        }
    }

    /// Whether the compositor may still read a buffer. Even after that, the image has
    /// fences that have to be waited for. O(buffers).
    pub fn holds(&self, buffer: BufferId) -> bool {
        self.held.iter().any(|(held, _)| *held == buffer)
    }

    /// Shows a buffer from the next free refresh of the display on. It holds frame number
    /// `frame`, drawn for `size`.
    pub fn show(&mut self, buffer: BufferId, size: Size, frame: u64) -> Result<()> {
        self.answer(size);
        let (connection, surface) = (&mut self.connection, self.surface);
        connection.request(surface, SURFACE_ATTACH, &[Uint(buffer), Int(0), Int(0)]);
        let everything = [Int(0), Int(0), Int(i32::MAX), Int(i32::MAX)];
        connection.request(surface, SURFACE_DAMAGE_BUFFER, &everything);
        if let Some(fifo) = self.fifo {
            connection.request(fifo, FIFO_SET_BARRIER, &[]);
            connection.request(fifo, FIFO_WAIT_BARRIER, &[]);
        } else {
            connection.make(surface, SURFACE_FRAME, Object::Turn, &[]);
            self.is_waiting = true;
        }
        if let Some(presentation) = self.presentation {
            let shown = [Uint(surface), Uint(connection.create(Object::Shown(frame)))];
            connection.request(presentation, PRESENTATION_FEEDBACK, &shown);
            self.unshown.push(frame);
        }
        connection.request(surface, SURFACE_COMMIT, &[]);
        self.held.push((buffer, false));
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
        if event.is_late {
            return Ok(());
        }
        match (event.object, event.opcode) {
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
                    is_hidden: words(&states).any(|state| state == TOPLEVEL_SUSPENDED),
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
            (Object::Shown(frame), PRESENTATION_ON_PRESENTED | PRESENTATION_ON_DISCARDED) => {
                self.unshown.retain(|unshown| *unshown != frame)
            }
            (Object::Turn, _) => self.is_waiting = false,
            (Object::Formats, _) => self.handle_formats(event, descriptor)?,
            (Object::Seat, SEAT_ON_CAPABILITIES) => {
                let capabilities = event.uint()?;
                self.use_devices(
                    capabilities & SEAT_KEYBOARD != 0,
                    capabilities & SEAT_POINTER != 0,
                );
            }
            (Object::Keyboard, _) => self.handle_keyboard(event)?,
            (Object::Pointer | Object::RelativePointer | Object::Lock, _) => {
                self.handle_pointer(event)?;
            }
            _ => {}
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
                let device = event.array()?;
                let number = <[u8; 8]>::try_from(device.as_slice())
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
                self.is_woken = true;
            }
            _ => {}
        }
        Ok(())
    }

    fn use_devices(&mut self, has_keyboard: bool, has_pointer: bool) {
        let Some(seat) = self.seat else { return };
        let connection = &mut self.connection;
        if has_keyboard && self.keyboard.is_none() {
            let keyboard = connection.create(Object::Keyboard);
            connection.request(seat, SEAT_GET_KEYBOARD, &[Uint(keyboard)]);
            self.keyboard = Some(keyboard);
        } else if !has_keyboard && let Some(keyboard) = self.keyboard.take() {
            connection.destroy(keyboard, KEYBOARD_RELEASE);
            self.keys.clear();
        }
        if has_pointer && self.pointer.is_none() {
            let id = connection.create(Object::Pointer);
            connection.request(seat, SEAT_GET_POINTER, &[Uint(id)]);
            let mut create = |factory: Option<u32>, opcode, object| {
                factory.map(|factory| {
                    let created = connection.create(object);
                    connection.request(factory, opcode, &[Uint(created), Uint(id)]);
                    created
                })
            };
            let motion = create(
                self.relative_pointers,
                RELATIVE_POINTER_GET_RELATIVE_POINTER,
                Object::RelativePointer,
            );
            let shape = create(
                self.cursor_shapes,
                CURSOR_SHAPE_GET_POINTER,
                Object::Silent("wp_cursor_shape_device_v1"),
            );
            self.pointer = Some(Pointer {
                id,
                motion,
                shape,
                lock: None,
                is_locked: false,
                entered: None,
                position: None,
            });
            self.apply_capture();
        } else if !has_pointer && let Some(pointer) = self.pointer.take() {
            let parts = [
                (pointer.lock, LOCK_DESTROY),
                (pointer.motion, RELATIVE_POINTER_DESTROY),
                (pointer.shape, CURSOR_SHAPE_DESTROY),
                (Some(pointer.id), POINTER_RELEASE),
            ];
            for (part, opcode) in parts {
                if let Some(part) = part {
                    connection.destroy(part, opcode);
                }
            }
        }
    }

    /// O(keys down).
    fn handle_keyboard(&mut self, mut event: Event<Object>) -> Result<()> {
        match event.opcode {
            KEYBOARD_ON_ENTER => {
                let (_serial, _surface) = (event.uint()?, event.uint()?);
                self.keys = words(&event.array()?).collect();
            }
            KEYBOARD_ON_LEAVE => {
                self.keys.clear();
                self.look = [0.0; 2];
            }
            KEYBOARD_ON_KEY => {
                let (_serial, _time) = (event.uint()?, event.uint()?);
                let (key, is_pressed) = (event.uint()?, event.uint()? == 1);
                self.keys.retain(|down| *down != key);
                if is_pressed {
                    self.keys.push(key);
                }
                if is_pressed && key == ESCAPE {
                    self.is_captured = !self.is_captured;
                    self.apply_capture();
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_pointer(&mut self, mut event: Event<Object>) -> Result<()> {
        let Some(pointer) = &mut self.pointer else {
            return Ok(());
        };
        match (event.object, event.opcode) {
            (Object::Pointer, POINTER_ON_ENTER) => {
                pointer.entered = Some(event.uint()?);
                pointer.position = None;
                self.apply_capture();
            }
            (Object::Pointer, POINTER_ON_MOTION) => {
                let _time = event.uint()?;
                let position = [event.fixed()?, event.fixed()?];
                // Without relative motion the cursor's own has to do.
                if let Some(previous) = pointer.position.replace(position)
                    && pointer.motion.is_none()
                    && self.is_captured
                {
                    self.look[0] += (position[0] - previous[0]) as f32;
                    self.look[1] -= (position[1] - previous[1]) as f32;
                }
            }
            (Object::RelativePointer, RELATIVE_POINTER_ON_MOTION) => {
                let _time = [event.uint()?, event.uint()?];
                let _accelerated = [event.fixed()?, event.fixed()?];
                let [right, down] = [event.fixed()?, event.fixed()?];
                if self.is_captured && (pointer.is_locked || self.constraints.is_none()) {
                    self.look[0] += right as f32;
                    self.look[1] -= down as f32;
                }
            }
            (Object::Lock, LOCK_ON_LOCKED) => pointer.is_locked = true,
            (Object::Lock, LOCK_ON_UNLOCKED) => pointer.is_locked = false,
            _ => {}
        }
        Ok(())
    }

    /// Locks and hides the cursor while the mouse is captured, and gives it back after.
    fn apply_capture(&mut self) {
        let Some(pointer) = &mut self.pointer else {
            return;
        };
        let connection = &mut self.connection;
        if self.is_captured {
            // Locked, the mouse only reports relative motion.
            if let Some(constraints) = self.constraints
                && pointer.motion.is_some()
                && pointer.lock.is_none()
            {
                let lock = connection.create(Object::Lock);
                let region = 0;
                let arguments = [lock, self.surface, pointer.id, region, LOCK_PERSISTENT];
                connection.request(constraints, LOCK_LOCK_POINTER, &arguments.map(Uint));
                pointer.lock = Some(lock);
            }
            if let Some(entered) = pointer.entered {
                let no_image = [Uint(entered), Uint(0), Int(0), Int(0)];
                connection.request(pointer.id, POINTER_SET_CURSOR, &no_image);
            }
        } else {
            if let Some(lock) = pointer.lock.take() {
                connection.destroy(lock, LOCK_DESTROY);
                pointer.is_locked = false;
            }
            if let (Some(shape), Some(entered)) = (pointer.shape, pointer.entered) {
                let arguments = [Uint(entered), Uint(CURSOR_SHAPE_DEFAULT)];
                connection.request(shape, CURSOR_SHAPE_SET_SHAPE, &arguments);
            }
        }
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
struct Globals {
    registry: u32,
    /// Each with its number and version.
    offered: Vec<(u32, String, u32)>,
}
impl Globals {
    /// Asks for all interfaces.
    fn of(connection: &mut Connection<Object>, waker: &Waker) -> Result<Self> {
        let registry = connection.make(DISPLAY, DISPLAY_GET_REGISTRY, Object::Registry, &[]);
        connection.make(DISPLAY, DISPLAY_SYNC, Object::Sync, &[]);
        let mut offered = Vec::new();
        loop {
            connection.wait(waker.as_fd(), None)?;
            connection.read()?;
            while let Some(mut event) = connection.next_event()? {
                match (event.object, event.opcode) {
                    (Object::Registry, REGISTRY_ON_GLOBAL) => {
                        offered.push((event.uint()?, event.text()?, event.uint()?));
                    }
                    (Object::Sync, _) => return Ok(Self { registry, offered }),
                    _ => {}
                }
            }
        }
    }

    /// Makes an object for an interface, if the compositor has it in one of the versions
    /// from `least` on. It uses none after `most`.
    fn bind(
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

/// The 32-bit numbers in an array.
fn words(bytes: &[u8]) -> impl Iterator<Item = u32> {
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
