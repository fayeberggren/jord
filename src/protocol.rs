//! The compositor's objects that Jord uses, and the interfaces that it offers.

use crate::{
    gpu::Result,
    system::Waker,
    wayland::{
        Argument::{Text, Uint},
        Connection, DISPLAY, Event,
    },
};
use std::os::fd::AsFd;

/// What an object of the connection is, and so what its events mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Object {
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
pub const REGISTRY_ON_GLOBAL: u16 = 0;
pub const REGISTRY_ON_GLOBAL_REMOVE: u16 = 1;

/// An interface that the compositor offers.
struct Global {
    number: u32,
    interface: String,
    version: u32,
    /// What [`Globals::bind`] has made for it.
    object: Option<u32>,
}

/// All interfaces that the compositor offers now.
pub struct Globals {
    registry: u32,
    offered: Vec<Global>,
}
impl Globals {
    /// Asks for all interfaces. O(bytes of their names).
    pub fn of(connection: &mut Connection<Object>, waker: &Waker) -> Result<Self> {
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
                    (Object::Registry, _) => globals.handle(event)?,
                    (Object::Sync, _) => return Ok(globals),
                    _ => {}
                }
            }
        }
    }

    /// Takes in an event of [`Object::Registry`]. O(interfaces + bytes of the name).
    pub fn handle(&mut self, mut event: Event<Object>) -> Result<()> {
        let number = event.uint()?;
        match event.opcode {
            REGISTRY_ON_GLOBAL => self.offered.push(Global {
                number,
                interface: event.text()?,
                version: event.uint()?,
                object: None,
            }),
            REGISTRY_ON_GLOBAL_REMOVE => self.offered.retain(|global| global.number != number),
            _ => {}
        }
        Ok(())
    }

    /// Whether the compositor still offers the interface that [`Self::bind`] made an object
    /// for. O(interfaces).
    pub fn has(&self, object: u32) -> bool {
        (self.offered.iter()).any(|global| global.object == Some(object))
    }

    /// Makes an object for an interface, if the compositor has it in one of the versions
    /// from `least` on. It uses none after `most`. O(interfaces).
    pub fn bind(
        &mut self,
        connection: &mut Connection<Object>,
        interface: &'static str,
        [least, most]: [u32; 2],
    ) -> Option<u32> {
        let global = (self.offered.iter_mut())
            .find(|global| global.interface == interface && global.version >= least)?;
        let id = connection.create(match interface {
            "xdg_wm_base" => Object::Shell,
            "wl_seat" => Object::Seat,
            _ => Object::Silent(interface),
        });
        global.object = Some(id);
        let version = Uint(global.version.min(most));
        let arguments = [Uint(global.number), Text(interface), version, Uint(id)];
        connection.request(self.registry, REGISTRY_BIND, &arguments);
        Some(id)
    }
}

/// The 32-bit numbers in an array. O(numbers).
pub fn words(bytes: &[u8]) -> impl Iterator<Item = u32> {
    (bytes.as_chunks::<4>().0.iter()).map(|word| u32::from_ne_bytes(*word))
}
