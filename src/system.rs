//! Linux system calls that Rust's standard library does not offer, with the structures of
//! 64-bit Linux.

use std::{
    collections::VecDeque,
    ffi::{c_int, c_long, c_short, c_uint, c_ulong, c_void},
    fs::File,
    io::{self, Read, Write},
    os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
    ptr,
    sync::Arc,
    time::Duration,
};

#[repr(C)]
struct PollEntry {
    descriptor: RawFd,
    events: c_short,
    results: c_short,
}
#[repr(C)]
struct TimeSpan {
    seconds: i64,
    nanoseconds: c_long,
}
#[repr(C)]
struct Span {
    start: *mut c_void,
    length: usize,
}
#[repr(C)]
struct Message {
    name: *mut c_void,
    name_length: u32,
    spans: *mut Span,
    span_count: usize,
    control: *mut Control,
    control_length: usize,
    flags: c_int,
}
/// File descriptors that travel beside the bytes of a message.
#[repr(C, align(8))]
#[derive(Default)]
struct Control {
    length: usize,
    level: c_int,
    kind: c_int,
    descriptors: [RawFd; MAXIMUM_DESCRIPTORS],
}

unsafe extern "C" {
    fn clock_gettime(clock: c_int, time: *mut TimeSpan) -> c_int;
    fn eventfd(initial: c_uint, flags: c_int) -> c_int;
    fn ioctl(descriptor: c_int, request: c_ulong, ...) -> c_int;
    fn ppoll(
        entries: *mut PollEntry,
        count: c_ulong,
        limit: *const TimeSpan,
        signals: *const c_void,
    ) -> c_int;
    fn recvmsg(socket: c_int, message: *mut Message, flags: c_int) -> isize;
    fn sendmsg(socket: c_int, message: *const Message, flags: c_int) -> isize;
    fn setpriority(kind: c_int, who: c_uint, niceness: c_int) -> c_int;
}

/// File descriptors in one message, as many as other Wayland programs accept.
pub const MAXIMUM_DESCRIPTORS: usize = 28;
const CONTROL_HEADER: usize = 16;
const SOL_SOCKET: c_int = 1;
const SCM_RIGHTS: c_int = 1;
const MSG_CTRUNC: c_int = 0x8;
const MSG_DONTWAIT: c_int = 0x40;
const MSG_NOSIGNAL: c_int = 0x4000;
const MSG_CMSG_CLOEXEC: c_int = 0x4000_0000;

fn check(result: isize) -> io::Result<usize> {
    usize::try_from(result).map_err(|_| io::Error::last_os_error())
}

fn message(span: &mut Span, control: &mut Control, control_length: usize) -> Message {
    Message {
        name: ptr::null_mut(),
        name_length: 0,
        spans: span,
        span_count: 1,
        control,
        control_length,
        flags: 0,
    }
}

/// Sends the first bytes together with at most [`MAXIMUM_DESCRIPTORS`] file descriptors
/// and returns how many bytes the socket took, without waiting. O(bytes + descriptors).
pub fn send(socket: BorrowedFd, bytes: &[u8], descriptors: &[OwnedFd]) -> io::Result<usize> {
    assert!(descriptors.len() <= MAXIMUM_DESCRIPTORS);
    let used = CONTROL_HEADER + size_of_val(descriptors);
    let mut control = Control {
        length: used,
        level: SOL_SOCKET,
        kind: SCM_RIGHTS,
        ..Default::default()
    };
    for (slot, descriptor) in control.descriptors.iter_mut().zip(descriptors) {
        *slot = descriptor.as_raw_fd();
    }
    let mut span = Span {
        start: bytes.as_ptr().cast_mut().cast(),
        length: bytes.len(),
    };
    let control_length = if descriptors.is_empty() {
        0
    } else {
        used.next_multiple_of(align_of::<Control>())
    };
    let message = message(&mut span, &mut control, control_length);
    // SAFETY: all pointers are valid for the lengths beside them during the call, which
    // only reads them.
    check(unsafe { sendmsg(socket.as_raw_fd(), &message, MSG_DONTWAIT | MSG_NOSIGNAL) })
}

/// Fills `buffer` with what has arrived, without waiting, and returns the number of bytes:
/// zero once the other side has closed the socket. O(bytes + descriptors).
pub fn receive(
    socket: BorrowedFd,
    buffer: &mut [u8],
    descriptors: &mut VecDeque<OwnedFd>,
) -> io::Result<usize> {
    let mut control = Control::default();
    let mut span = Span {
        start: buffer.as_mut_ptr().cast(),
        length: buffer.len(),
    };
    let mut message = message(&mut span, &mut control, size_of::<Control>());
    // SAFETY: all pointers are valid and writable for the lengths beside them.
    let received = check(unsafe {
        recvmsg(
            socket.as_raw_fd(),
            &mut message,
            MSG_DONTWAIT | MSG_CMSG_CLOEXEC,
        )
    })?;
    let (control_length, flags) = (message.control_length, message.flags);
    if control_length >= CONTROL_HEADER && (control.level, control.kind) == (SOL_SOCKET, SCM_RIGHTS)
    {
        let count = (control.length - CONTROL_HEADER) / size_of::<RawFd>();
        for &descriptor in &control.descriptors[..count] {
            // SAFETY: the kernel has just made this descriptor for us.
            descriptors.push_back(unsafe { OwnedFd::from_raw_fd(descriptor) });
        }
    }
    if flags & MSG_CTRUNC != 0 {
        return Err(io::Error::other("lost file descriptors on the way"));
    }
    Ok(received)
}

/// Runs a request of a file on a structure.
///
/// # Safety
/// The request takes a `T`, whose pointers are valid for it.
pub unsafe fn control<T>(file: BorrowedFd, request: c_ulong, argument: &mut T) -> io::Result<()> {
    loop {
        // SAFETY: guaranteed by the caller.
        let result = unsafe { ioctl(file.as_raw_fd(), request, ptr::from_mut(argument)) };
        match check(result as isize) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => return result.map(|_| ()),
        }
    }
}

/// Lets other threads of the computer go before the calling one, the more so the higher
/// `niceness` is: from 0, which is normal, to 19.
pub fn lower_priority(niceness: c_int) -> io::Result<()> {
    const PRIO_PROCESS: c_int = 0;
    const CALLING_THREAD: c_uint = 0;
    // SAFETY: a plain system call. On Linux it applies to a single thread.
    check(unsafe { setpriority(PRIO_PROCESS, CALLING_THREAD, niceness) } as isize)?;
    Ok(())
}

pub const READABLE: c_short = 1;
pub const WRITABLE: c_short = 4;

/// Waits at most `limit` until one of the files is ready for what is asked of it, and tells
/// which are. A signal may end the wait early. O(files).
pub fn wait<const N: usize>(
    files: [(BorrowedFd, c_short); N],
    limit: Option<Duration>,
) -> io::Result<[bool; N]> {
    let mut entries = files.map(|(file, events)| PollEntry {
        descriptor: file.as_raw_fd(),
        events,
        results: 0,
    });
    let limit = limit.map(|limit| TimeSpan {
        seconds: limit.as_secs().try_into().unwrap_or(i64::MAX),
        nanoseconds: limit.subsec_nanos().into(),
    });
    let limit = limit.as_ref().map_or(ptr::null(), ptr::from_ref);
    // SAFETY: the entries and the limit are valid during the call, and no signal mask is
    // given.
    let result = unsafe { ppoll(entries.as_mut_ptr(), N as c_ulong, limit, ptr::null()) };
    match check(result as isize) {
        // Failures of a file count as ready, so that using it reports them.
        Ok(_) => Ok(entries.map(|entry| entry.results != 0)),
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok([false; N]),
        Err(error) => Err(error),
    }
}

/// Time for which processors have worked on this thread so far.
pub fn processor_time() -> Duration {
    const CLOCK_THREAD_CPUTIME_ID: c_int = 3;
    let mut time = TimeSpan {
        seconds: 0,
        nanoseconds: 0,
    };
    // SAFETY: the structure is writable. The call fails only for clocks that do not exist.
    unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut time) };
    Duration::new(time.seconds as u64, time.nanoseconds as u32)
}

/// Ends another thread's [`wait`].
#[derive(Clone)]
pub struct Waker(Arc<File>);
impl Waker {
    pub fn new() -> io::Result<Self> {
        const EFD_NONBLOCK: c_int = 0o4000;
        const EFD_CLOEXEC: c_int = 0o2_000_000;
        // SAFETY: a plain system call, whose result nobody else owns.
        let file = unsafe {
            let descriptor = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC);
            check(descriptor as isize)?;
            File::from_raw_fd(descriptor)
        };
        Ok(Self(Arc::new(file)))
    }
    pub fn wake(&self) {
        // Fails only when it has been woken 2^64 - 2 times already.
        let _ = (&*self.0).write(&1u64.to_ne_bytes());
    }
    /// Forgets all calls of [`Waker::wake`] so far.
    pub fn clear(&self) {
        // Fails only when there are none.
        let _ = (&*self.0).read(&mut [0; 8]);
    }
}
impl AsFd for Waker {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
