//! The Wayland wire: requests to the compositor and events from it, over a local socket.

use crate::{
    gpu::Result,
    system::{self, MAXIMUM_DESCRIPTORS, READABLE, WRITABLE},
};
use std::{
    collections::VecDeque,
    env,
    fmt::Debug,
    fs,
    io::ErrorKind,
    os::{
        fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
    path::PathBuf,
    time::Duration,
};

/// The object that exists from the start.
pub const DISPLAY: u32 = 1;
const FIRST_FREE_ID: u32 = 2;
const DISPLAY_ERROR: u16 = 0;
const DISPLAY_DELETE_ID: u16 = 1;
/// Bytes of a message before its arguments.
const HEADER: usize = 8;

#[derive(Clone, Copy, Debug)]
pub enum Argument<'a> {
    /// Also stands for an object, where zero is none.
    Uint(u32),
    Int(i32),
    Text(&'a str),
}

/// What has become of an object's id.
#[derive(Clone, Copy)]
enum State<O> {
    Free,
    Live(O),
    /// Destroyed by us, while events for it may still be on their way.
    Destroyed(O),
}

/// A message from the compositor. Its arguments are taken in their order.
pub struct Event<O> {
    pub object: O,
    pub id: u32,
    pub opcode: u16,
    /// We destroyed the object before the event came.
    pub is_late: bool,
    message: Vec<u8>,
    /// Bytes of the message that have been taken.
    taken: usize,
}
impl<O> Event<O> {
    fn take(&mut self, count: usize) -> Result<&[u8]> {
        let bytes = (self.message[self.taken..].get(..count))
            .ok_or("The compositor sent an event that is too short")?;
        self.taken += count;
        Ok(bytes)
    }
    pub fn uint(&mut self) -> Result<u32> {
        Ok(u32::from_ne_bytes(self.take(4)?.try_into()?))
    }
    pub fn int(&mut self) -> Result<i32> {
        Ok(self.uint()?.cast_signed())
    }
    /// A number with eight binary places.
    pub fn fixed(&mut self) -> Result<f64> {
        Ok(f64::from(self.int()?) / 256.0)
    }
    pub fn array(&mut self) -> Result<&[u8]> {
        let length = self.uint()? as usize;
        Ok(&self.take(length.next_multiple_of(4))?[..length])
    }
    /// O(bytes).
    pub fn text(&mut self) -> Result<String> {
        // A zero ends the text.
        let bytes = self.array()?.split_last().map_or(&[][..], |(_, text)| text);
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// A connection whose objects are told apart by an `O`.
pub struct Connection<O> {
    socket: UnixStream,
    outgoing: Vec<u8>,
    outgoing_descriptors: Vec<OwnedFd>,
    incoming: VecDeque<u8>,
    incoming_descriptors: VecDeque<OwnedFd>,
    /// Nothing more will arrive.
    is_closed: bool,
    /// Every object by its id, from [`FIRST_FREE_ID`] on.
    objects: Vec<State<O>>,
    free: Vec<u32>,
}
impl<O: Copy + Debug> Connection<O> {
    /// Connects to the compositor that the environment names. It takes over a connection that
    /// the program was started with, but only while no other thread runs.
    pub fn open() -> Result<Self> {
        Ok(Self::new(open_socket()?))
    }

    fn new(socket: UnixStream) -> Self {
        Self {
            socket,
            outgoing: Vec::new(),
            outgoing_descriptors: Vec::new(),
            incoming: VecDeque::new(),
            incoming_descriptors: VecDeque::new(),
            is_closed: false,
            objects: Vec::new(),
            free: Vec::new(),
        }
    }

    /// Reserves an id for an object that the next request creates. O(1).
    pub fn create(&mut self, object: O) -> u32 {
        if let Some(id) = self.free.pop() {
            self.objects[(id - FIRST_FREE_ID) as usize] = State::Live(object);
            return id;
        }
        self.objects.push(State::Live(object));
        FIRST_FREE_ID + self.objects.len() as u32 - 1
    }

    /// Sends a request that destroys its object. O(1).
    pub fn destroy(&mut self, id: u32, opcode: u16) {
        self.request(id, opcode, &[]);
        if let Some(state) = self.state(id)
            && let State::Live(object) = *state
        {
            *state = State::Destroyed(object);
        }
    }

    fn state(&mut self, id: u32) -> Option<&mut State<O>> {
        let index = id.checked_sub(FIRST_FREE_ID)?;
        self.objects.get_mut(index as usize)
    }

    /// Queues a request until the next [`Self::flush`]. O(bytes).
    pub fn request(&mut self, id: u32, opcode: u16, arguments: &[Argument]) {
        let start = self.outgoing.len();
        self.outgoing.extend(id.to_ne_bytes());
        self.outgoing.extend([0; 4]);
        for argument in arguments {
            match argument {
                Argument::Uint(value) => self.outgoing.extend(value.to_ne_bytes()),
                Argument::Int(value) => self.outgoing.extend(value.to_ne_bytes()),
                Argument::Text(text) => {
                    let length = text.len() + 1;
                    self.outgoing.extend((length as u32).to_ne_bytes());
                    self.outgoing.extend(text.as_bytes());
                    let padding = length.next_multiple_of(4) - text.len();
                    self.outgoing.extend(std::iter::repeat_n(0, padding));
                }
            }
        }
        let size = (self.outgoing.len() - start) as u32;
        let header = size << 16 | u32::from(opcode);
        self.outgoing[start + 4..start + HEADER].copy_from_slice(&header.to_ne_bytes());
    }

    /// Queues a request that makes an object, whose id comes before the other arguments.
    /// O(arguments).
    pub fn make(&mut self, factory: u32, opcode: u16, object: O, arguments: &[u32]) -> u32 {
        let id = self.create(object);
        let arguments: Vec<_> = ([id].iter().chain(arguments))
            .map(|argument| Argument::Uint(*argument))
            .collect();
        self.request(factory, opcode, &arguments);
        id
    }

    /// Queues the file descriptor of the request that follows. O(1).
    pub fn attach(&mut self, descriptor: OwnedFd) {
        self.outgoing_descriptors.push(descriptor);
    }

    /// Sends what the socket takes now; the next call sends the rest.
    /// O(bytes + descriptors).
    pub fn flush(&mut self) -> Result<()> {
        let (mut sent, mut passed) = (0, 0);
        let result = loop {
            let mut bytes = &self.outgoing[sent..];
            let mut descriptors = &self.outgoing_descriptors[passed..];
            if bytes.is_empty() {
                break Ok(());
            }
            // Descriptors must not arrive after the request that they belong to. Every
            // request is longer than a byte, so this keeps them ahead.
            if descriptors.len() > MAXIMUM_DESCRIPTORS {
                (bytes, descriptors) = (&bytes[..1], &descriptors[..MAXIMUM_DESCRIPTORS]);
            }
            match system::send(self.socket.as_fd(), bytes, descriptors) {
                Ok(count) => {
                    sent += count;
                    passed += descriptors.len();
                }
                Err(error) => match error.kind() {
                    ErrorKind::Interrupted => {}
                    ErrorKind::WouldBlock => break Ok(()),
                    // The compositor's reason may still be waiting to be read.
                    ErrorKind::BrokenPipe | ErrorKind::ConnectionReset => {
                        sent = self.outgoing.len();
                        passed = self.outgoing_descriptors.len();
                    }
                    _ => break Err(error.into()),
                },
            }
        };
        self.outgoing.drain(..sent);
        self.outgoing_descriptors.drain(..passed);
        result
    }

    /// Waits until the compositor has sent something or `other` is readable, and tells
    /// whether `other` is. Sends what is left to send meanwhile.
    pub fn wait(&mut self, other: BorrowedFd, limit: Option<Duration>) -> Result<bool> {
        self.flush()?;
        let wanted = if self.outgoing.is_empty() {
            READABLE
        } else {
            READABLE | WRITABLE
        };
        let files = [(self.socket.as_fd(), wanted), (other, READABLE)];
        let [_, is_other_ready] = system::wait(files, limit)?;
        Ok(is_other_ready)
    }

    /// Takes in everything that has arrived. O(bytes).
    pub fn read(&mut self) -> Result<()> {
        let mut buffer = [0; 4096];
        while !self.is_closed {
            let descriptors = &mut self.incoming_descriptors;
            match system::receive(self.socket.as_fd(), &mut buffer, descriptors) {
                Ok(count) => {
                    self.incoming.extend(&buffer[..count]);
                    self.is_closed = count == 0;
                }
                Err(error) => match error.kind() {
                    ErrorKind::Interrupted => {}
                    ErrorKind::WouldBlock => break,
                    ErrorKind::ConnectionReset => self.is_closed = true,
                    _ => return Err(error.into()),
                },
            }
        }
        Ok(())
    }

    /// The next event that has been read completely. O(bytes of the event).
    pub fn next_event(&mut self) -> Result<Option<Event<O>>> {
        loop {
            // The upper half of the second word, which is in the machine's byte order.
            let size = if self.incoming.len() < HEADER {
                HEADER
            } else {
                let word = std::array::from_fn(|index| self.incoming[4 + index]);
                (u32::from_ne_bytes(word) >> 16) as usize
            };
            if size < HEADER || size % 4 != 0 {
                return Err("The compositor sent a malformed event".into());
            }
            if self.incoming.len() < size {
                return if self.is_closed {
                    Err("The compositor closed the connection".into())
                } else {
                    Ok(None)
                };
            }
            let mut event = Event {
                object: (),
                id: 0,
                opcode: 0,
                is_late: false,
                message: self.incoming.drain(..size).collect(),
                taken: 0,
            };
            event.id = event.uint()?;
            event.opcode = event.uint()? as u16;
            if event.id == DISPLAY {
                self.handle_display(event)?;
                continue;
            }
            let (object, is_late) = match self.state(event.id) {
                Some(State::Live(object)) => (*object, false),
                Some(State::Destroyed(object)) => (*object, true),
                _ => return Err("The compositor sent an event for an unknown object".into()),
            };
            return Ok(Some(Event {
                object,
                id: event.id,
                opcode: event.opcode,
                is_late,
                message: event.message,
                taken: event.taken,
            }));
        }
    }

    fn handle_display(&mut self, mut event: Event<()>) -> Result<()> {
        match event.opcode {
            DISPLAY_ERROR => {
                let (id, code, text) = (event.uint()?, event.uint()?, event.text()?);
                let object = match self.state(id) {
                    Some(State::Live(object) | State::Destroyed(object)) => format!("{object:?}"),
                    _ => format!("object {id}"),
                };
                Err(format!("The compositor reports error {code} of {object}: {text}").into())
            }
            DISPLAY_DELETE_ID => {
                let id = event.uint()?;
                match self.state(id) {
                    Some(state @ (State::Live(_) | State::Destroyed(_))) => {
                        *state = State::Free;
                        self.free.push(id);
                        Ok(())
                    }
                    _ => Err("The compositor deleted an unknown object".into()),
                }
            }
            _ => Ok(()),
        }
    }

    /// The file descriptor that came with the last event of a kind that has one. O(1).
    pub fn take_descriptor(&mut self) -> Result<OwnedFd> {
        (self.incoming_descriptors.pop_front())
            .ok_or_else(|| "The compositor sent an event without its file descriptor".into())
    }
}

fn open_socket() -> Result<UnixStream> {
    if let Some(inherited) = env::var_os("WAYLAND_SOCKET") {
        if fs::read_dir("/proc/self/task")?.count() != 1 {
            return Err("Cannot take over WAYLAND_SOCKET while several threads run".into());
        }
        // Whatever else looks for a compositor in this process must not use the same
        // connection.
        // SAFETY: this is the only thread, so none reads the environment meanwhile.
        unsafe { env::remove_var("WAYLAND_SOCKET") };
        let descriptor = (inherited.to_str())
            .and_then(|text| text.parse::<RawFd>().ok())
            .filter(|descriptor| *descriptor > 2)
            .ok_or("WAYLAND_SOCKET names no file descriptor")?;
        // SAFETY: whoever started this program opened the descriptor for this use.
        let inherited = unsafe { OwnedFd::from_raw_fd(descriptor) };
        // Unlike the original, a copy is not passed on to other programs.
        return Ok(inherited.try_clone()?.into());
    }
    let mut path =
        PathBuf::from(env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into()));
    if path.is_relative() {
        let directory = env::var_os("XDG_RUNTIME_DIR")
            .ok_or("Cannot find a Wayland compositor: XDG_RUNTIME_DIR is not set")?;
        path = PathBuf::from(directory).join(path);
    }
    UnixStream::connect(&path).map_err(|error| {
        format!(
            "Cannot reach a Wayland compositor at {}: {error}",
            path.display()
        )
        .into()
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{
        fs::File,
        io::{Read, Write},
        os::unix::fs::FileExt,
        sync::atomic::{AtomicU32, Ordering::Relaxed},
    };

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Object {
        Surface,
        Keyboard,
    }

    /// Two connections that each send what the other one receives.
    pub fn connected<O: Copy + Debug>() -> (Connection<O>, Connection<O>) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        (Connection::new(ours), Connection::new(theirs))
    }
    /// The id that an object has or had last. O(ids).
    pub fn id_of<O: Copy + PartialEq>(connection: &Connection<O>, object: O) -> u32 {
        let index = (connection.objects.iter()).rposition(
            |state| matches!(state, State::Live(known) | State::Destroyed(known) if *known == object),
        );
        FIRST_FREE_ID + index.unwrap() as u32
    }
    /// What has arrived at a compositor: the object, the number and the arguments of each
    /// request, in words. O(bytes).
    pub fn requests<O: Copy + Debug>(connection: &mut Connection<O>) -> Vec<(u32, u16, Vec<u32>)> {
        connection.read().unwrap();
        let bytes = connection.incoming.make_contiguous();
        let mut words = (bytes.as_chunks::<4>().0.iter()).map(|word| u32::from_ne_bytes(*word));
        let mut requests = Vec::new();
        while let (Some(id), Some(header)) = (words.next(), words.next()) {
            let count = (header >> 16) as usize / 4 - 2;
            requests.push((id, header as u16, words.by_ref().take(count).collect()));
        }
        connection.incoming.clear();
        requests
    }

    fn pair() -> (Connection<Object>, UnixStream) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        (Connection::new(ours), theirs)
    }
    /// A message as the compositor would send it.
    fn message(id: u32, opcode: u16, arguments: &[Argument]) -> Vec<u8> {
        let (mut connection, _) = pair();
        connection.request(id, opcode, arguments);
        connection.outgoing
    }
    pub fn temporary_file(content: &[u8]) -> OwnedFd {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "jord-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Relaxed)
        );
        let path = env::temp_dir().join(name);
        let mut file = File::create_new(&path).unwrap();
        file.write_all(content).unwrap();
        let file = File::open(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        file.into()
    }

    #[test]
    fn events_are_read_however_the_stream_is_cut() {
        let (mut connection, mut compositor) = pair();
        let surface = connection.create(Object::Surface);
        let words = [Argument::Uint(7), Argument::Int(-384)];
        let mut stream = message(surface, 3, &words);
        stream.extend(message(surface, 4, &[Argument::Text("æ"), words[0]]));
        let mut events = Vec::new();
        for byte in stream {
            compositor.write_all(&[byte]).unwrap();
            connection.read().unwrap();
            events.extend(connection.next_event().unwrap());
        }
        let [first, second] = &mut events[..] else {
            panic!("{} events", events.len());
        };
        assert_eq!((first.object, first.opcode), (Object::Surface, 3));
        assert_eq!(first.uint().unwrap(), 7);
        assert_eq!(first.fixed().unwrap(), -1.5);
        assert!(first.uint().is_err());
        assert_eq!(second.text().unwrap(), "æ");
        assert_eq!(second.uint().unwrap(), 7);
    }

    #[test]
    fn many_descriptors_arrive_in_order_and_before_their_requests() {
        let (mut client, compositor) = pair();
        let mut server = Connection::<Object>::new(compositor);
        let keyboard = client.create(Object::Keyboard);
        assert_eq!(server.create(Object::Keyboard), keyboard);
        for index in 0..70 {
            client.attach(temporary_file(&[index]));
            client.request(keyboard, 0, &[Argument::Uint(index.into())]);
        }
        client.flush().unwrap();
        server.read().unwrap();
        for index in 0..70 {
            let mut event = server.next_event().unwrap().unwrap();
            assert_eq!(event.uint().unwrap(), u32::from(index));
            let file = File::from(server.take_descriptor().unwrap());
            let mut content = [0];
            file.read_exact_at(&mut content, 0).unwrap();
            assert_eq!(content, [index]);
        }
        assert!(server.next_event().unwrap().is_none());
        assert!(server.take_descriptor().is_err());
    }

    #[test]
    fn a_full_socket_keeps_the_rest_for_later() {
        let (mut connection, mut compositor) = pair();
        let surface = connection.create(Object::Surface);
        for index in 0..100_000 {
            connection.request(surface, 0, &[Argument::Uint(index)]);
        }
        let expected = connection.outgoing.clone();
        connection.flush().unwrap();
        assert!(!connection.outgoing.is_empty());
        let mut received = vec![0; expected.len()];
        let mut start = 0;
        while start < received.len() {
            start += compositor.read(&mut received[start..]).unwrap();
            connection.flush().unwrap();
        }
        assert!(received == expected);
    }

    #[test]
    fn ids_are_reused_once_the_compositor_has_deleted_them() {
        let (mut connection, mut compositor) = pair();
        let first = connection.create(Object::Surface);
        let second = connection.create(Object::Keyboard);
        assert_eq!([first, second], [2, 3]);
        connection.destroy(first, 0);
        assert_eq!(connection.create(Object::Keyboard), 4);
        // An event that crossed the request.
        compositor.write_all(&message(first, 1, &[])).unwrap();
        let deleted = [Argument::Uint(first)];
        compositor
            .write_all(&message(DISPLAY, DISPLAY_DELETE_ID, &deleted))
            .unwrap();
        connection.read().unwrap();
        let event = connection.next_event().unwrap().unwrap();
        assert_eq!((event.object, event.is_late), (Object::Surface, true));
        assert!(connection.next_event().unwrap().is_none());
        assert_eq!(connection.create(Object::Surface), first);
        assert_eq!(connection.create(Object::Surface), 5);
    }

    #[test]
    fn faults_become_errors() {
        let fault = |bytes: &[u8]| {
            let (mut connection, mut compositor) = pair();
            connection.create(Object::Surface);
            compositor.write_all(bytes).unwrap();
            drop(compositor);
            connection.read().unwrap();
            connection.next_event().err().unwrap().to_string()
        };
        let error = [Argument::Uint(2), Argument::Uint(3), Argument::Text("no")];
        assert_eq!(
            fault(&message(DISPLAY, DISPLAY_ERROR, &error)),
            "The compositor reports error 3 of Surface: no"
        );
        assert!(fault(&message(9, 0, &[])).contains("unknown object"));
        assert!(fault(&message(DISPLAY, DISPLAY_ERROR, &error[..2])).contains("too short"));
        assert!(fault(&[2, 0, 0, 0, 0, 0, 4, 0]).contains("malformed"));
        assert!(fault(&[2, 0, 0]).contains("closed"));
    }
}
