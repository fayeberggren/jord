//! Keyboard and mouse: which keys are down and how far the mouse has turned the view.

use crate::{
    gpu::Result,
    wayland::{
        Argument::{Int, Uint},
        Connection, Event,
    },
    window::{Globals, Object, words},
};

/// Position of the Escape key, by the kernel's numbers.
const ESCAPE: u32 = 1;

// Numbers of requests and, with `ON_`, of events, by interface.
const SEAT_GET_POINTER: u16 = 0;
const SEAT_GET_KEYBOARD: u16 = 1;
const SEAT_ON_CAPABILITIES: u16 = 0;
const SEAT_POINTER: u32 = 1;
const SEAT_KEYBOARD: u32 = 2;
const KEYBOARD_RELEASE: u16 = 0;
pub(crate) const KEYBOARD_ON_KEYMAP: u16 = 0;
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

/// What the user does while the window has their attention.
pub struct Input {
    surface: u32,
    seat: Option<u32>,
    relative_pointers: Option<u32>,
    constraints: Option<u32>,
    cursor_shapes: Option<u32>,
    keyboard: Option<u32>,
    pointer: Option<Pointer>,
    /// The mouse turns the view instead of moving a cursor.
    is_captured: bool,
    keys: Vec<u32>,
    look: [f32; 2],
}
impl Input {
    /// Input for a surface.
    pub(crate) fn new(
        connection: &mut Connection<Object>,
        globals: &Globals,
        surface: u32,
    ) -> Self {
        let mut bind = |interface, versions| globals.bind(connection, interface, versions);
        Self {
            surface,
            seat: bind("wl_seat", [3, 5]),
            relative_pointers: bind("zwp_relative_pointer_manager_v1", [1, 1]),
            constraints: bind("zwp_pointer_constraints_v1", [1, 1]),
            cursor_shapes: bind("wp_cursor_shape_manager_v1", [1, 1]),
            keyboard: None,
            pointer: None,
            is_captured: true,
            keys: Vec::new(),
            look: [0.0; 2],
        }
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

    /// Takes in an event of the seat or one of its devices.
    pub(crate) fn handle(
        &mut self,
        connection: &mut Connection<Object>,
        mut event: Event<Object>,
    ) -> Result<()> {
        match (event.object, event.opcode) {
            (Object::Seat, SEAT_ON_CAPABILITIES) => {
                let capabilities = event.uint()?;
                self.use_keyboard(connection, capabilities & SEAT_KEYBOARD != 0);
                self.use_pointer(connection, capabilities & SEAT_POINTER != 0);
                Ok(())
            }
            (Object::Keyboard, _) => self.handle_keyboard(connection, event),
            (Object::Pointer | Object::RelativePointer | Object::Lock, _) => {
                self.handle_pointer(connection, event)
            }
            _ => Ok(()),
        }
    }

    fn use_keyboard(&mut self, connection: &mut Connection<Object>, is_there: bool) {
        let Some(seat) = self.seat else { return };
        if is_there && self.keyboard.is_none() {
            self.keyboard = Some(connection.make(seat, SEAT_GET_KEYBOARD, Object::Keyboard, &[]));
        } else if !is_there && let Some(keyboard) = self.keyboard.take() {
            connection.destroy(keyboard, KEYBOARD_RELEASE);
            self.keys.clear();
        }
    }

    fn use_pointer(&mut self, connection: &mut Connection<Object>, is_there: bool) {
        let Some(seat) = self.seat else { return };
        if is_there && self.pointer.is_none() {
            let id = connection.make(seat, SEAT_GET_POINTER, Object::Pointer, &[]);
            let motion = self.relative_pointers.map(|factory| {
                let opcode = RELATIVE_POINTER_GET_RELATIVE_POINTER;
                connection.make(factory, opcode, Object::RelativePointer, &[id])
            });
            let shape = self.cursor_shapes.map(|factory| {
                let object = Object::Silent("wp_cursor_shape_device_v1");
                connection.make(factory, CURSOR_SHAPE_GET_POINTER, object, &[id])
            });
            self.pointer = Some(Pointer {
                id,
                motion,
                shape,
                lock: None,
                is_locked: false,
                entered: None,
                position: None,
            });
            self.apply_capture(connection);
        } else if !is_there && let Some(pointer) = self.pointer.take() {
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
    fn handle_keyboard(
        &mut self,
        connection: &mut Connection<Object>,
        mut event: Event<Object>,
    ) -> Result<()> {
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
                    self.apply_capture(connection);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_pointer(
        &mut self,
        connection: &mut Connection<Object>,
        mut event: Event<Object>,
    ) -> Result<()> {
        let Some(pointer) = &mut self.pointer else {
            return Ok(());
        };
        match (event.object, event.opcode) {
            (Object::Pointer, POINTER_ON_ENTER) => {
                pointer.entered = Some(event.uint()?);
                pointer.position = None;
                self.apply_capture(connection);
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
    fn apply_capture(&mut self, connection: &mut Connection<Object>) {
        let Some(pointer) = &mut self.pointer else {
            return;
        };
        if self.is_captured {
            // Locked, the mouse only reports relative motion.
            if let Some(constraints) = self.constraints
                && pointer.motion.is_some()
                && pointer.lock.is_none()
            {
                let region = 0;
                let arguments = [self.surface, pointer.id, region, LOCK_PERSISTENT];
                let lock =
                    connection.make(constraints, LOCK_LOCK_POINTER, Object::Lock, &arguments);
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
