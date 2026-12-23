//! Keyboard and mouse: which keys are down and how far the mouse has turned the view.

use crate::{
    gpu::Result,
    protocol::{Globals, Object, words},
    wayland::{
        Argument::{Int, Uint},
        Connection, Event,
    },
};

/// Position of the Escape key, by the kernel's numbers.
const ESCAPE: u32 = 1;

// Numbers of requests and, with `ON_`, of events, by interface.
const SEAT_GET_POINTER: u16 = 0;
const SEAT_GET_KEYBOARD: u16 = 1;
const SEAT_RELEASE: u16 = 3;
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
const POINTER_ON_AXIS: u16 = 4;
const POINTER_VERTICAL: u32 = 0;
/// How far one notch of a wheel scrolls, by the libraries that most compositors use.
const NOTCH: f64 = 15.0;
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

impl Pointer {
    /// Whether the mouse turns the view while it is captured: as long as the compositor
    /// keeps the cursor in its place, if it can.
    fn is_turning(&self, is_captured: bool) -> bool {
        is_captured && (self.is_locked || self.lock.is_none())
    }

    /// Hides the cursor exactly while the mouse turns the view.
    fn set_cursor(&self, connection: &mut Connection<Object>, is_captured: bool) {
        let Some(entered) = self.entered else { return };
        if self.is_turning(is_captured) {
            let no_image = [Uint(entered), Uint(0), Int(0), Int(0)];
            connection.request(self.id, POINTER_SET_CURSOR, &no_image);
        } else if let Some(shape) = self.shape {
            let arguments = [Uint(entered), Uint(CURSOR_SHAPE_DEFAULT)];
            connection.request(shape, CURSOR_SHAPE_SET_SHAPE, &arguments);
        }
    }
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
    scroll: f32,
}
impl Input {
    /// Input for a surface.
    pub(crate) fn new(
        connection: &mut Connection<Object>,
        globals: &mut Globals,
        surface: u32,
    ) -> Self {
        let mut bind = |interface| globals.bind(connection, interface, [1, 1]);
        let mut input = Self {
            surface,
            seat: None,
            relative_pointers: bind("zwp_relative_pointer_manager_v1"),
            constraints: bind("zwp_pointer_constraints_v1"),
            cursor_shapes: bind("wp_cursor_shape_manager_v1"),
            keyboard: None,
            pointer: None,
            is_captured: true,
            keys: Vec::new(),
            look: [0.0; 2],
            scroll: 0.0,
        };
        input.choose_seat(connection, globals);
        input
    }

    /// Listens to the first seat that there is, until the compositor removes it.
    /// O(interfaces + keys down).
    pub(crate) fn choose_seat(
        &mut self,
        connection: &mut Connection<Object>,
        globals: &mut Globals,
    ) {
        if let Some(seat) = self.seat
            && !globals.has(seat)
        {
            self.use_keyboard(connection, false);
            self.use_pointer(connection, false);
            connection.destroy(seat, SEAT_RELEASE);
            self.seat = None;
        }
        if self.seat.is_none() {
            self.seat = globals.bind(connection, "wl_seat", [5, 5]);
        }
    }

    /// Whether the key at a position is down, by the kernel's numbers. O(keys down).
    pub fn is_down(&self, key: u32) -> bool {
        self.keys.contains(&key)
    }
    /// Whether the mouse has moved since [`Self::take_look`], or its wheel has turned since
    /// [`Self::take_scroll`].
    pub fn has_moved(&self) -> bool {
        self.look != [0.0; 2] || self.scroll != 0.0
    }
    /// How far the mouse has moved to the right and up since the last call.
    pub fn take_look(&mut self) -> [f32; 2] {
        std::mem::take(&mut self.look)
    }
    /// By how many notches the wheel has turned up since the last call.
    pub fn take_scroll(&mut self) -> f32 {
        std::mem::take(&mut self.scroll)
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
                self.keys = words(event.array()?).collect();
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
                pointer.set_cursor(connection, self.is_captured);
            }
            (Object::Pointer, POINTER_ON_MOTION) => {
                let _time = event.uint()?;
                let position = [event.fixed()?, event.fixed()?];
                // Without relative motion the cursor's own has to do.
                if let Some(previous) = pointer.position.replace(position)
                    && pointer.motion.is_none()
                    && pointer.is_turning(self.is_captured)
                {
                    self.look[0] += (position[0] - previous[0]) as f32;
                    self.look[1] -= (position[1] - previous[1]) as f32;
                }
            }
            (Object::Pointer, POINTER_ON_AXIS) => {
                let (_time, axis, down) = (event.uint()?, event.uint()?, event.fixed()?);
                if axis == POINTER_VERTICAL && pointer.is_turning(self.is_captured) {
                    self.scroll -= (down / NOTCH) as f32;
                }
            }
            (Object::RelativePointer, RELATIVE_POINTER_ON_MOTION) => {
                let _time = [event.uint()?, event.uint()?];
                let _accelerated = [event.fixed()?, event.fixed()?];
                let [right, down] = [event.fixed()?, event.fixed()?];
                if pointer.is_turning(self.is_captured) {
                    self.look[0] += right as f32;
                    self.look[1] -= down as f32;
                }
            }
            (Object::Lock, LOCK_ON_LOCKED | LOCK_ON_UNLOCKED) => {
                pointer.is_locked = event.opcode == LOCK_ON_LOCKED;
                pointer.set_cursor(connection, self.is_captured);
            }
            _ => {}
        }
        Ok(())
    }

    /// Locks the cursor while the mouse is captured, and gives it back after.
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
        } else if let Some(lock) = pointer.lock.take() {
            connection.destroy(lock, LOCK_DESTROY);
            pointer.is_locked = false;
        }
        pointer.set_cursor(connection, self.is_captured);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::tests::Scene;

    const ENTRY: u32 = 5;

    /// A window with a mouse that has entered it.
    fn scene(interfaces: &[&str]) -> Scene {
        let interfaces = [&["wl_seat", "wp_cursor_shape_manager_v1"], interfaces].concat();
        let mut scene = Scene::new(&interfaces);
        let seat = scene.id(Object::Seat);
        let capabilities = [Uint(SEAT_KEYBOARD | SEAT_POINTER)];
        (scene.send(seat, SEAT_ON_CAPABILITIES, &capabilities)).unwrap();
        let pointer = scene.id(Object::Pointer);
        let entry = [Uint(ENTRY), Uint(0), Int(0), Int(0)];
        scene.send(pointer, POINTER_ON_ENTER, &entry).unwrap();
        scene
    }
    /// Whether the last request about the cursor since the last call hid it.
    fn hides_cursor(scene: &mut Scene) -> Option<bool> {
        let pointer = scene.id(Object::Pointer);
        let shape = scene.id(Object::Silent("wp_cursor_shape_device_v1"));
        (scene.requests().iter())
            .rev()
            .find_map(|(id, opcode, arguments)| {
                if (*id, *opcode) == (pointer, POINTER_SET_CURSOR) {
                    assert_eq!(arguments[..], [ENTRY, 0, 0, 0]);
                    return Some(true);
                }
                let is_shape = (*id, *opcode) == (shape, CURSOR_SHAPE_SET_SHAPE);
                is_shape.then(|| assert_eq!(arguments[..], [ENTRY, CURSOR_SHAPE_DEFAULT]))?;
                Some(false)
            })
    }
    fn press_escape(scene: &mut Scene) -> Result<()> {
        let keyboard = scene.id(Object::Keyboard);
        let key = |state| [Uint(0), Uint(0), Uint(ESCAPE), Uint(state)];
        scene.send(keyboard, KEYBOARD_ON_KEY, &key(1))?;
        scene.send(keyboard, KEYBOARD_ON_KEY, &key(0))
    }

    #[test]
    fn the_cursor_hides_only_while_the_mouse_turns_the_view() {
        let mut scene = scene(&[
            "zwp_relative_pointer_manager_v1",
            "zwp_pointer_constraints_v1",
        ]);
        let turn = |scene: &mut Scene| {
            let mouse = scene.id(Object::RelativePointer);
            let step = [0, 0, 0, 0, 3 << 8, 2 << 8].map(Int);
            (scene.send(mouse, RELATIVE_POINTER_ON_MOTION, &step)).unwrap();
            scene.window.input.take_look()
        };
        assert_eq!(hides_cursor(&mut scene), Some(false));
        assert_eq!(turn(&mut scene), [0.0; 2]);
        let lock = scene.id(Object::Lock);
        for _ in 0..2 {
            scene.send(lock, LOCK_ON_LOCKED, &[]).unwrap();
            assert_eq!(hides_cursor(&mut scene), Some(true));
            assert_eq!(turn(&mut scene), [3.0, -2.0]);
            // The compositor takes the mouse away, and may give it back.
            scene.send(lock, LOCK_ON_UNLOCKED, &[]).unwrap();
            assert_eq!(hides_cursor(&mut scene), Some(false));
            assert_eq!(turn(&mut scene), [0.0; 2]);
        }
        scene.send(lock, LOCK_ON_LOCKED, &[]).unwrap();
        press_escape(&mut scene).unwrap();
        assert_eq!(hides_cursor(&mut scene), Some(false));
        assert_eq!(turn(&mut scene), [0.0; 2]);
        press_escape(&mut scene).unwrap();
        assert_ne!(scene.id(Object::Lock), lock);
        assert_eq!(hides_cursor(&mut scene), Some(false));
    }

    #[test]
    fn the_wheel_counts_only_while_the_mouse_turns_the_view() {
        let mut scene = scene(&[]);
        let pointer = scene.id(Object::Pointer);
        let scroll = |scene: &mut Scene, axis: u32, down: i32| {
            let notch = [Uint(0), Uint(axis), Int((15 * down) << 8)];
            scene.send(pointer, POINTER_ON_AXIS, &notch).unwrap();
        };
        for down in [-1, -1, -1, 1] {
            scroll(&mut scene, POINTER_VERTICAL, down);
        }
        scroll(&mut scene, POINTER_VERTICAL + 1, 1);
        assert_eq!(scene.window.input.take_scroll(), 2.0);
        assert_eq!(scene.window.input.take_scroll(), 0.0);
        press_escape(&mut scene).unwrap();
        scroll(&mut scene, POINTER_VERTICAL, -1);
        assert_eq!(scene.window.input.take_scroll(), 0.0);
    }

    #[test]
    fn seats_may_come_and_go() {
        let mut scene = Scene::new(&[]);
        scene.offer(20, "wl_seat");
        let first = scene.id(Object::Seat);
        scene.offer(21, "wl_seat");
        assert_eq!(scene.id(Object::Seat), first);
        let capabilities = [Uint(SEAT_KEYBOARD | SEAT_POINTER)];
        (scene.send(first, SEAT_ON_CAPABILITIES, &capabilities)).unwrap();
        let [keyboard, pointer] =
            [Object::Keyboard, Object::Pointer].map(|object| scene.id(object));
        let press = [Uint(0), Uint(0), Uint(ESCAPE + 1), Uint(1)];
        scene.send(keyboard, KEYBOARD_ON_KEY, &press).unwrap();
        assert!(scene.window.input.is_down(ESCAPE + 1));

        scene.requests();
        scene.withdraw(20);
        assert!(!scene.window.input.is_down(ESCAPE + 1));
        let released = [
            (keyboard, KEYBOARD_RELEASE, vec![]),
            (pointer, POINTER_RELEASE, vec![]),
            (first, SEAT_RELEASE, vec![]),
        ];
        assert_eq!(scene.requests()[..3], released);
        let second = scene.id(Object::Seat);
        assert_ne!(second, first);
        // One that nobody listens to makes no difference.
        scene.offer(22, "wl_seat");
        scene.withdraw(22);
        assert_eq!(scene.requests(), []);

        scene.withdraw(21);
        scene.offer(23, "wl_seat");
        let third = scene.id(Object::Seat);
        assert_ne!(third, second);
        (scene.send(third, SEAT_ON_CAPABILITIES, &capabilities)).unwrap();
        press_escape(&mut scene).unwrap();
        assert!(!scene.window.input.is_captured);
    }

    #[test]
    fn without_a_lock_the_cursor_hides_at_once() {
        let mut scene = scene(&[]);
        assert_eq!(hides_cursor(&mut scene), Some(true));
        let pointer = scene.id(Object::Pointer);
        for x in [10, 14] {
            let motion = [Uint(0), Int(x << 8), Int(0)];
            scene.send(pointer, POINTER_ON_MOTION, &motion).unwrap();
        }
        assert_eq!(scene.window.input.take_look(), [4.0, 0.0]);
        press_escape(&mut scene).unwrap();
        assert_eq!(hides_cursor(&mut scene), Some(false));
    }
}
