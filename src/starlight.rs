//! Star lists in memory that the graphics card reads.
//!
//! The layout matches `shaders/world.glsl`.

use crate::{
    gpu::{Gpu, GpuBlocks},
    population::CLASSES,
    stars::{ListedStar, StarList, StarsInView},
    storage::{Allocation, Retired, SectorStorage},
    streaming::FrameProgress,
    universe::Location,
};
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StarListUniform {
    /// Address of the list.
    stars: u64,
    camera: [i32; 3],
    pub count: u32,
    camera_fraction: [f32; 3],
    own: u32,
    motion: [f32; 3],
    share: f32,
}

/// The lists that frames read.
pub struct Starlight {
    storage: SectorStorage,
    lists: [Option<Stored>; CLASSES],
    retired: Retired,
}
struct Stored {
    list: Arc<StarList>,
    /// Unless it is empty.
    allocation: Option<Allocation>,
    /// The star of the bodies around the camera, and where it is in the list, if it is there.
    star: Location,
    own: Option<usize>,
}
impl Starlight {
    pub fn new(gpu: Arc<Gpu>) -> Self {
        Self {
            storage: SectorStorage::new(Box::new(GpuBlocks::new(gpu))),
            lists: Default::default(),
            retired: Retired::default(),
        }
    }
    /// Stores lists that have changed, and describes all of them for the next frame.
    /// O(stars of those).
    pub fn update(
        &mut self,
        view: &StarsInView,
        frames: FrameProgress,
    ) -> [StarListUniform; CLASSES] {
        self.retired
            .advance(frames.submitted, frames.completed, &self.storage);
        std::array::from_fn(|class| {
            self.replace(class, &view.lists[class]);
            let stored = self.lists[class].as_mut();
            let is_shown = |stored: &&mut Stored| {
                view.shares[class] > 0.0 && stored.list.is_usable(view.place)
            };
            let Some(stored) = stored.filter(is_shown) else {
                return StarListUniform::default();
            };
            if stored.star != view.star {
                stored.own = stored.list.find(view.star);
                stored.star = view.star;
            }
            let (camera, camera_fraction) = stored.list.place(view.place);
            let unit = stored.list.unit();
            StarListUniform {
                stars: stored.allocation.as_ref().map_or(0, Allocation::address),
                camera,
                count: stored.list.stars.len() as u32,
                camera_fraction,
                own: stored.own.map_or(u32::MAX, |own| own as u32),
                motion: view.motion.map(|axis| (axis / unit) as f32),
                share: view.shares[class],
            }
        })
    }
    /// Stores a list of a class unless it is there. If there is no memory for it, the old one
    /// remains.
    fn replace(&mut self, class: usize, list: &Arc<StarList>) {
        let place = &mut self.lists[class];
        if (place.as_ref()).is_some_and(|stored| Arc::ptr_eq(&stored.list, list)) {
            return;
        }
        let words = words(&list.stars);
        let allocation = (!words.is_empty()).then(|| self.storage.store(words));
        if let Some(None) = allocation {
            return;
        }
        let star = Location::default();
        let new = Stored {
            list: list.clone(),
            allocation: allocation.flatten(),
            star,
            own: list.find(star),
        };
        let old = place.replace(new).and_then(|old| old.allocation);
        self.retired.extend(old.into_iter());
    }
}
fn words(stars: &[ListedStar]) -> &[u64] {
    const _: () = assert!(size_of::<ListedStar>() == 16 && align_of::<ListedStar>() == 8);
    // SAFETY: a star is as large as two words and as strictly aligned, and holds no padding.
    unsafe { std::slice::from_raw_parts(stars.as_ptr().cast(), 2 * stars.len()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::{self, fields};

    #[test]
    fn the_uniform_matches_the_shaders() {
        let list = fields!(StarListUniform: stars, camera, count, camera_fraction, own, motion,
            share);
        assert_eq!(
            glsl::layout("StarList"),
            (list, size_of::<StarListUniform>())
        );
        let star = fields!(ListedStar: place, light);
        assert_eq!(glsl::layout("ListedStar"), (star, size_of::<ListedStar>()));
        glsl::assert_constants(&[("star_classes", CLASSES as f64)]);
    }
}
