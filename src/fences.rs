//! Fences of the kernel that keep Jord and the compositor from using an image at the same
//! time. A fence tells when work of a graphics card has ended, and travels as a file.

use crate::{
    system::{self, Waker},
    window::{Window, WindowBuffer},
};
use std::{
    ffi::c_ulong,
    fs::{self, File, OpenOptions},
    io,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
        unix::fs::MetadataExt,
    },
    sync::Arc,
};

/// The points on an image's timeline that belong to a frame: its fences tell when the frame
/// is drawn, and when the compositor no longer uses it.
pub fn points(frame: u64) -> [u64; 2] {
    [2 * frame + 1, 2 * frame + 2]
}

/// How an image is handed over and comes back.
pub enum Fences {
    /// Both sides know a timeline and name its [`points`] with each frame.
    Timeline(Timeline),
    /// The kernel keeps the fences with the memory. That binds only a compositor that looks
    /// for them there.
    Memory(OwnedFd),
}
impl Fences {
    /// Fences for an image in the memory `dma_buf`, on a timeline if a card is given.
    pub fn new(card: Option<&Arc<Card>>, dma_buf: BorrowedFd) -> io::Result<Self> {
        match card {
            Some(card) => Ok(Self::Timeline(Timeline::new(card)?)),
            None => Ok(Self::Memory(dma_buf.try_clone_to_owned()?)),
        }
    }

    /// The timeline that the compositor has to know, if any.
    pub fn share(&self) -> io::Result<Option<OwnedFd>> {
        match self {
            Self::Timeline(timeline) => timeline.share().map(Some),
            Self::Memory(_) => Ok(None),
        }
    }

    /// Whether the compositor has given back the image, last shown as frame number `frame`.
    /// The card may still read it, until [`Self::end_of_use`]. O(buffers in use).
    pub fn is_free(&self, window: &Window, buffer: WindowBuffer, frame: Option<u64>) -> bool {
        match self {
            Self::Timeline(timeline) => frame.is_none_or(|frame| timeline.is_given_back(frame)),
            Self::Memory(_) => !window.holds(buffer),
        }
    }

    /// The fence to wait for before writing to a free image, last shown as frame number
    /// `frame`.
    pub fn end_of_use(&self, frame: Option<u64>) -> io::Result<Option<OwnedFd>> {
        match self {
            Self::Timeline(timeline) => (frame.map(|frame| timeline.end_of_use(frame))).transpose(),
            Self::Memory(dma_buf) => fence_of_use(dma_buf.as_fd()).map(Some),
        }
    }

    /// Makes the compositor wait for a fence, or for nothing, before it reads the image as
    /// frame number `frame`. Call it before showing the frame.
    pub fn hand_over(&self, window: &Window, frame: u64, drawn: Option<OwnedFd>) -> io::Result<()> {
        match (self, drawn) {
            (Self::Timeline(timeline), drawn) => timeline.hand_over(frame, drawn, &window.waker()),
            (Self::Memory(dma_buf), Some(drawn)) => add_write_fence(dma_buf.as_fd(), drawn.as_fd()),
            (Self::Memory(_), None) => Ok(()),
        }
    }
}

// The structures of `drm.h` and the numbers of the requests that take them.
#[repr(C)]
struct Capability {
    number: u64,
    value: u64,
}
#[repr(C)]
struct Creation {
    object: u32,
    flags: u32,
}
#[repr(C)]
struct Exchange {
    object: u32,
    flags: u32,
    file: RawFd,
    padding: u32,
}
#[repr(C)]
struct Transfer {
    from: u32,
    to: u32,
    from_point: u64,
    to_point: u64,
    flags: u32,
    padding: u32,
}
#[repr(C)]
struct PointList {
    objects: *const u32,
    points: *mut u64,
    count: u32,
    flags: u32,
}
#[repr(C)]
struct Notice {
    object: u32,
    flags: u32,
    point: u64,
    file: RawFd,
    padding: u32,
}
const GET_CAPABILITY: u8 = 0x0c;
const CAPABILITY_TIMELINES: u64 = 0x14;
const CREATE: u8 = 0xbf;
const DESTROY: u8 = 0xc0;
const TO_FILE: u8 = 0xc1;
const FROM_FILE: u8 = 0xc2;
/// The file is that of a fence, not of the whole object.
const AS_FENCE: u32 = 1;
const QUERY: u8 = 0xcb;
/// Counts points that have a fence, whether or not it is signalled.
const HAS_FENCE: u32 = 1;
const TRANSFER: u8 = 0xcc;
const SIGNAL: u8 = 0xcd;
const NOTIFY: u8 = 0xcf;
const WHEN_IT_HAS_A_FENCE: u32 = 4;

/// The file through which the kernel offers a graphics card for drawing.
pub struct Card(File);
impl Card {
    /// Opens the card with a device number, if it has timelines. O(cards).
    pub fn open(number: u64) -> Option<Arc<Self>> {
        let entry = (fs::read_dir("/dev/dri").ok()?.flatten())
            .find(|entry| entry.metadata().is_ok_and(|file| file.rdev() == number))?;
        let file = (OpenOptions::new().read(true).write(true))
            .open(entry.path())
            .ok()?;
        let card = Self(file);
        let mut timelines = Capability {
            number: CAPABILITY_TIMELINES,
            value: 0,
        };
        // SAFETY: the request takes this structure.
        unsafe { card.request(GET_CAPABILITY, &mut timelines).ok()? };
        (timelines.value != 0).then(|| Arc::new(card))
    }

    /// # Safety
    /// The request with this number takes a `T`, whose pointers are valid for it.
    unsafe fn request<T>(&self, number: u8, argument: &mut T) -> io::Result<()> {
        let size = size_of::<T>() as c_ulong;
        let request = 0xc000_6400 | size << 16 | c_ulong::from(number);
        // SAFETY: guaranteed by the caller.
        unsafe { system::control(self.0.as_fd(), request, argument) }
    }
}

/// An object of the kernel that holds a fence for each of its points. As a carrier of a
/// single one it uses point zero.
pub struct Timeline {
    object: u32,
    card: Arc<Card>,
}
impl Timeline {
    fn new(card: &Arc<Card>) -> io::Result<Self> {
        let mut creation = Creation {
            object: 0,
            flags: 0,
        };
        // SAFETY: the request takes this structure.
        unsafe { card.request(CREATE, &mut creation)? };
        Ok(Self {
            object: creation.object,
            card: card.clone(),
        })
    }

    fn share(&self) -> io::Result<OwnedFd> {
        self.to_file(0)
    }

    fn to_file(&self, flags: u32) -> io::Result<OwnedFd> {
        let mut exchange = Exchange {
            object: self.object,
            flags,
            file: -1,
            padding: 0,
        };
        // SAFETY: the request takes this structure and puts a file into it that nobody else
        // owns.
        unsafe {
            self.card.request(TO_FILE, &mut exchange)?;
            Ok(OwnedFd::from_raw_fd(exchange.file))
        }
    }

    /// Gives a point the fence of another object's point, which must have one.
    fn copy(&self, point: u64, from: &Self, from_point: u64) -> io::Result<()> {
        let mut transfer = Transfer {
            from: from.object,
            to: self.object,
            from_point,
            to_point: point,
            flags: 0,
            padding: 0,
        };
        // SAFETY: the request takes this structure.
        unsafe { self.card.request(TRANSFER, &mut transfer) }
    }

    /// Runs a request about a single point, and returns the point that it leaves behind.
    fn request_point(&self, number: u8, mut point: u64, flags: u32) -> io::Result<u64> {
        let mut list = PointList {
            objects: &raw const self.object,
            points: &raw mut point,
            count: 1,
            flags,
        };
        // SAFETY: both requests with this structure use one object and one point.
        unsafe { self.card.request(number, &mut list)? };
        Ok(point)
    }

    /// See [`Fences::is_free`].
    fn is_given_back(&self, frame: u64) -> bool {
        let [_, given_back] = points(frame);
        // After a failure, asking for the fence says what is wrong.
        (self.request_point(QUERY, 0, HAS_FENCE)).map_or(true, |last| last >= given_back)
    }

    /// See [`Fences::end_of_use`].
    fn end_of_use(&self, frame: u64) -> io::Result<OwnedFd> {
        let [_, given_back] = points(frame);
        let carrier = Self::new(&self.card)?;
        carrier.copy(0, self, given_back)?;
        carrier.to_file(AS_FENCE)
    }

    /// See [`Fences::hand_over`]. Wakes the window once the image is given back.
    fn hand_over(&self, frame: u64, fence: Option<OwnedFd>, waker: &Waker) -> io::Result<()> {
        let [drawn, given_back] = points(frame);
        if let Some(fence) = fence {
            let carrier = Self::new(&self.card)?;
            let mut exchange = Exchange {
                object: carrier.object,
                flags: AS_FENCE,
                file: fence.as_raw_fd(),
                padding: 0,
            };
            // SAFETY: the request takes this structure.
            unsafe { self.card.request(FROM_FILE, &mut exchange)? };
            self.copy(drawn, &carrier, 0)?;
        } else {
            self.request_point(SIGNAL, drawn, 0)?;
        }
        let mut notice = Notice {
            object: self.object,
            flags: WHEN_IT_HAS_A_FENCE,
            point: given_back,
            file: waker.as_fd().as_raw_fd(),
            padding: 0,
        };
        // SAFETY: the request takes this structure.
        unsafe { self.card.request(NOTIFY, &mut notice) }
    }
}
impl Drop for Timeline {
    fn drop(&mut self) {
        let mut destruction = Creation {
            object: self.object,
            flags: 0,
        };
        // Fails only for an object that does not exist.
        // SAFETY: the request takes a structure of the same shape.
        let _ = unsafe { self.card.request(DESTROY, &mut destruction) };
    }
}

#[repr(C)]
struct MemoryFence {
    flags: u32,
    file: RawFd,
}
const DMA_BUF_IOCTL_EXPORT_SYNC_FILE: c_ulong = 0xc008_6202;
const DMA_BUF_IOCTL_IMPORT_SYNC_FILE: c_ulong = 0x4008_6203;
const DMA_BUF_SYNC_WRITE: u32 = 2;

/// A fence that is signalled when all use of a dma-buf so far has ended, so that it may be
/// written. O(fences of the dma-buf).
fn fence_of_use(dma_buf: BorrowedFd) -> io::Result<OwnedFd> {
    let mut fence = MemoryFence {
        flags: DMA_BUF_SYNC_WRITE,
        file: -1,
    };
    // SAFETY: the request takes this structure and puts a file into it that nobody else owns.
    unsafe {
        system::control(dma_buf, DMA_BUF_IOCTL_EXPORT_SYNC_FILE, &mut fence)?;
        Ok(OwnedFd::from_raw_fd(fence.file))
    }
}

/// Makes everyone who reads a dma-buf from now on wait for a fence. O(fences of the
/// dma-buf).
fn add_write_fence(dma_buf: BorrowedFd, fence: BorrowedFd) -> io::Result<()> {
    let mut fence = MemoryFence {
        flags: DMA_BUF_SYNC_WRITE,
        file: fence.as_raw_fd(),
    };
    // SAFETY: the request takes this structure.
    unsafe { system::control(dma_buf, DMA_BUF_IOCTL_IMPORT_SYNC_FILE, &mut fence) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::{READABLE, wait};
    use std::time::Duration;

    /// Any card with timelines.
    fn card() -> Option<Arc<Card>> {
        (fs::read_dir("/dev/dri").ok()?.flatten())
            .find_map(|entry| Card::open(entry.metadata().ok()?.rdev()))
    }
    fn is_readable(file: &impl AsFd) -> bool {
        wait([(file.as_fd(), READABLE)], Some(Duration::ZERO)).unwrap() == [true]
    }

    #[test]
    fn an_image_goes_to_the_compositor_and_comes_back() {
        let Some(card) = card() else {
            eprintln!("skipped: no graphics card with timelines");
            return;
        };
        let waker = Waker::new().unwrap();
        let ours = Timeline::new(&card).unwrap();
        // The compositor's name for the same timeline.
        let mut exchange = Exchange {
            object: 0,
            flags: 0,
            file: -1,
            padding: 0,
        };
        let file = ours.share().unwrap();
        exchange.file = file.as_raw_fd();
        // SAFETY: the request takes this structure.
        unsafe { card.request(FROM_FILE, &mut exchange).unwrap() };
        let theirs = Timeline {
            object: exchange.object,
            card: card.clone(),
        };

        let mut fence = None;
        for frame in [0, 1, 5] {
            ours.hand_over(frame, fence.take(), &waker).unwrap();
            let [drawn, given_back] = points(frame);
            assert_eq!(theirs.request_point(QUERY, 0, HAS_FENCE).unwrap(), drawn);
            assert!(!ours.is_given_back(frame) && !is_readable(&waker));
            assert!(ours.end_of_use(frame).is_err());

            theirs.request_point(SIGNAL, given_back, 0).unwrap();
            assert!(ours.is_given_back(frame) && is_readable(&waker));
            waker.clear();
            let end = ours.end_of_use(frame).unwrap();
            assert!(is_readable(&end));
            // The next frame carries a real fence.
            fence = Some(end);
        }
    }
}
