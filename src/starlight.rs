//! Lists of dots in memory that the graphics card reads.
//!
//! The layout matches `shaders/world.glsl`.

use crate::{
    dots::{Dot, Dots},
    glow,
    gpu::{Gpu, GpuBlocks},
    population::{self, PARSEC},
    storage::{Allocation, Retired, SectorStorage},
    streaming::FrameProgress,
    universe::{Location, Sky},
    web,
};
use std::{array, sync::Arc};

/// Those of all classes of stars, and then those of all classes of galaxies.
pub const LISTS: usize = population::CLASSES + web::CLASSES;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DotListUniform {
    /// Address of the list.
    dots: u64,
    camera: [i32; 3],
    pub count: u32,
    camera_fraction: [f32; 3],
    own: u32,
    motion: [f32; 3],
    share: f32,
    /// In parsecs.
    unit: f32,
    least_light: f32,
}

/// The lists that frames read.
pub struct Starlight {
    storage: SectorStorage,
    lists: [Option<Stored>; LISTS],
    retired: Retired,
}
struct Stored {
    dots: Arc<Dots>,
    /// Unless there are none.
    allocation: Option<Allocation>,
    /// The star of the bodies around the camera, and where it is in the list, if it is there.
    star: Location,
    own: Option<usize>,
}
impl Starlight {
    pub fn new(gpu: Arc<Gpu>) -> Self {
        Self {
            storage: SectorStorage::new(Box::new(GpuBlocks::new(gpu))),
            lists: [const { None }; LISTS],
            retired: Retired::default(),
        }
    }
    /// Stores lists that have changed, and describes all of them for the next frame.
    /// O(dots of those).
    pub fn update(&mut self, sky: &Sky, frames: FrameProgress) -> [DotListUniform; LISTS] {
        self.retired
            .advance(frames.submitted, frames.completed, &self.storage);
        let (stars, galaxies) = (&sky.stars, &sky.galaxies);
        let least_light = [stars.least_light(), glow::least_light(stars.night.glow)];
        array::from_fn(|index| {
            let (dots, share, least_light) = match index.checked_sub(population::CLASSES) {
                None => (
                    &stars.lists[index].dots,
                    stars.shares[index],
                    least_light[0],
                ),
                Some(class) => {
                    let (list, share) = (&galaxies.lists[class], galaxies.shares[class]);
                    (&list.dots, share, least_light[1])
                }
            };
            self.replace(index, dots);
            let stored = (self.lists[index].as_mut())
                .filter(|stored| share > 0.0 && stored.dots.is_usable(sky.place));
            let Some(stored) = stored else {
                return DotListUniform::default();
            };
            if stored.star != sky.star {
                stored.own = stored.dots.find(sky.star);
                stored.star = sky.star;
            }
            let (camera, camera_fraction) = stored.dots.place(sky.place);
            let unit = stored.dots.unit();
            DotListUniform {
                dots: stored.allocation.as_ref().map_or(0, Allocation::address),
                camera,
                count: stored.dots.list.len() as u32,
                camera_fraction,
                own: stored.own.map_or(u32::MAX, |own| own as u32),
                motion: sky.motion.map(|axis| (axis / unit) as f32),
                share,
                unit: (unit / PARSEC) as f32,
                least_light: least_light as f32,
            }
        })
    }
    /// Stores a list unless it is there. If there is no memory for it, the old one remains.
    fn replace(&mut self, index: usize, dots: &Arc<Dots>) {
        let place = &mut self.lists[index];
        if (place.as_ref()).is_some_and(|stored| Arc::ptr_eq(&stored.dots, dots)) {
            return;
        }
        let words = words(&dots.list);
        let allocation = (!words.is_empty()).then(|| self.storage.store(words));
        if let Some(None) = allocation {
            return;
        }
        let star = Location::default();
        let new = Stored {
            dots: dots.clone(),
            allocation: allocation.flatten(),
            star,
            own: dots.find(star),
        };
        let old = place.replace(new).and_then(|old| old.allocation);
        self.retired.extend(old.into_iter());
    }
}
fn words(dots: &[Dot]) -> &[u64] {
    const _: () = assert!(size_of::<Dot>() == 16 && align_of::<Dot>() == 8);
    // SAFETY: a dot is as large as two words and as strictly aligned, and holds no padding.
    unsafe { std::slice::from_raw_parts(dots.as_ptr().cast(), 2 * dots.len()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::{self, fields};

    #[test]
    fn the_uniform_matches_the_shaders() {
        let list = fields!(DotListUniform: dots, camera, count, camera_fraction, own, motion,
            share, unit, least_light);
        assert_eq!(glsl::layout("DotList"), (list, size_of::<DotListUniform>()));
        let dot = fields!(Dot: place, light);
        assert_eq!(glsl::layout("Dot"), (dot, size_of::<Dot>()));
        glsl::assert_constants(&[
            ("star_classes", population::CLASSES as f64),
            ("dot_lists", LISTS as f64),
        ]);
    }
}
