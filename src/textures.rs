//! The maps of galaxies, and the swirls in them, as textures.
//!
//! A map is far larger than what can be copied to the graphics card between two images, so each image
//! takes along a piece of it.

use crate::{
    anatomy::{Anatomy, MAP_EDGE, SMALL_MAP_EDGE, Texel},
    galaxies::{LARGE_MAPS, Maps, SMALL_MAPS},
    glow::Shown,
    gpu::{Buffer, COLOUR, Gpu, Image, Reader, Result},
    streaming::FrameProgress,
    swirls::{EDGE, SWIRLS, Swirl},
    wisps::WISPS,
};
use ash::vk;
use std::{sync::Arc, time::Instant};

/// Bytes of maps that a frame copies at most.
const PIECE: usize = 1 << 19;
/// In seconds, for a map that is new.
const FADE: f64 = 0.6;

pub struct Textures {
    pub small: MapLayers,
    pub large: MapLayers,
    pub swirls: Image,
    pub wisps: Image,
}
/// Maps of one size.
pub struct MapLayers {
    pub image: Image,
    layers: Vec<Layer>,
}
#[derive(Clone, Copy, Debug, Default)]
struct Layer {
    /// The seed of the galaxy that it shows.
    galaxy: Option<u64>,
    /// How many frames had been submitted when one read it last.
    read: u64,
    /// Levels that are there, and rows of the next one.
    done: [usize; 2],
    /// Since when all of it is there.
    whole: Option<Instant>,
}
/// What a frame copies from its own buffer, and where to.
#[derive(Default)]
pub struct Copies {
    pub regions: Vec<(vk::Image, vk::BufferImageCopy)>,
}

impl MapLayers {
    fn new(gpu: &Arc<Gpu>, edge: usize, count: usize) -> Result<Self> {
        let extent = vk::Extent3D {
            width: edge as u32,
            height: edge as u32,
            depth: 1,
        };
        let usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST;
        let levels = edge.trailing_zeros() + 1;
        let format = vk::Format::R16G16B16A16_SFLOAT;
        Ok(Self {
            image: Image::with_levels(gpu, extent, format, usage, [levels, count as u32])?,
            layers: vec![Layer::default(); count],
        })
    }
    /// Copies pieces of maps that are not all there to a buffer for the next frame, which has `room` for
    /// some bytes from an offset on. Each map comes with the seed of its galaxy. O(bytes + maps^2).
    ///
    /// # Safety
    /// No frame that is not finished reads the buffer.
    unsafe fn copy<'a>(
        &mut self,
        maps: impl Iterator<Item = (u64, &'a Anatomy)> + Clone,
        frames: FrameProgress,
        buffer: &Buffer,
        offset: &mut usize,
        copies: &mut Copies,
    ) {
        let is_wanted = |seed: u64| maps.clone().any(|(wanted, _)| wanted == seed);
        for (seed, anatomy) in maps.clone() {
            let known = (self.layers.iter()).position(|layer| layer.galaxy == Some(seed));
            let free = |layer: &Layer| {
                !layer.galaxy.is_some_and(is_wanted) && layer.read <= frames.completed
            };
            let Some(index) = known.or_else(|| self.layers.iter().position(free)) else {
                continue;
            };
            let layer = &mut self.layers[index];
            if known.is_none() {
                *layer = Layer {
                    galaxy: Some(seed),
                    ..Layer::default()
                };
            }
            layer.read = frames.submitted + 1;
            while let Some(texels) = anatomy.map.get(layer.done[0]) {
                let edge = texels.len().isqrt();
                let row = size_of::<Texel>() * edge;
                let rows = ((PIECE - *offset) / row).min(edge - layer.done[1]);
                if rows == 0 {
                    return;
                }
                let first = layer.done[1];
                // SAFETY: guaranteed by the caller.
                unsafe { buffer.write(*offset, &texels[first * edge..][..rows * edge]) };
                let region = vk::BufferImageCopy::default()
                    .buffer_offset(*offset as u64)
                    .image_subresource(vk::ImageSubresourceLayers {
                        aspect_mask: COLOUR.aspect_mask,
                        mip_level: layer.done[0] as u32,
                        base_array_layer: index as u32,
                        layer_count: 1,
                    })
                    .image_offset(vk::Offset3D {
                        x: 0,
                        y: first as i32,
                        z: 0,
                    })
                    .image_extent(vk::Extent3D {
                        width: edge as u32,
                        height: rows as u32,
                        depth: 1,
                    });
                copies.regions.push((self.image.handle, region));
                *offset += rows * row;
                layer.done[1] += rows;
                if layer.done[1] == edge {
                    layer.done = [layer.done[0] + 1, 0];
                }
            }
            layer.whole.get_or_insert_with(Instant::now);
        }
    }
    /// Which layer has the map of a galaxy, and how much of it shows.
    fn shown(&self, seed: u64) -> [f32; 2] {
        let found = (self.layers.iter()).position(|layer| layer.galaxy == Some(seed));
        found.map_or([0.0; 2], |index| [index as f32, self.layers[index].share()])
    }
}
impl Layer {
    fn share(&self) -> f32 {
        let seconds = self
            .whole
            .map_or(0.0, |since| since.elapsed().as_secs_f64());
        (seconds / FADE).min(1.0) as f32
    }
    fn is_changing(&self) -> bool {
        self.galaxy.is_some() && self.share() < 1.0
    }
}
impl Textures {
    /// Waits until the swirls and the wisps are there. O(texels).
    ///
    /// # Safety
    /// Only this thread uses the queue.
    pub unsafe fn new(gpu: &Arc<Gpu>) -> Result<Self> {
        let textures = Self {
            small: MapLayers::new(gpu, SMALL_MAP_EDGE, SMALL_MAPS)?,
            large: MapLayers::new(gpu, MAP_EDGE, LARGE_MAPS)?,
            // SAFETY: guaranteed by the caller.
            swirls: unsafe { cube(gpu, EDGE as u32, &SWIRLS.levels)? },
            // SAFETY: the same.
            wisps: unsafe { cube(gpu, EDGE as u32, &WISPS)? },
        };
        let ready = [&textures.small, &textures.large].map(|maps| {
            layout_change(
                &maps.image,
                [vk::ImageLayout::UNDEFINED, vk::ImageLayout::GENERAL],
            )
        });
        let ready = vk::DependencyInfo::default().image_memory_barriers(&ready);
        // SAFETY: the images are new, and the caller guarantees the rest.
        unsafe { gpu.run_now(|device, commands| device.cmd_pipeline_barrier2(commands, &ready))? };
        Ok(textures)
    }
    /// A buffer that has room for what a frame copies.
    pub fn buffer(gpu: &Arc<Gpu>) -> Result<Buffer> {
        Buffer::new(gpu, PIECE as u64, Reader::Gpu)
    }
    /// Has the next frame copy pieces of maps that are not all there. O(bytes + maps^2).
    ///
    /// # Safety
    /// No frame that is not finished reads the buffer.
    pub unsafe fn copy(&mut self, maps: &Maps, frames: FrameProgress, buffer: &Buffer) -> Copies {
        let (mut offset, mut copies) = (0, Copies::default());
        let large = (maps.large.iter()).map(|host| (host.galaxy.seed, &host.anatomy));
        let small = (maps.small.iter()).map(|(seed, anatomy)| (*seed, &**anatomy));
        // SAFETY: guaranteed by the caller.
        unsafe {
            (self.small).copy(small, frames, buffer, &mut offset, &mut copies);
            (self.large).copy(large, frames, buffer, &mut offset, &mut copies);
        }
        copies
    }
    /// Where the maps of a galaxy are.
    pub fn shown(&self, seed: u64) -> Shown {
        Shown {
            small: self.small.shown(seed),
            large: self.large.shown(seed),
        }
    }
    /// Whether the next image would look different even if nothing else changed.
    pub fn is_changing(&self) -> bool {
        let layers = [&self.small, &self.large].map(|maps| maps.layers.iter());
        layers.into_iter().flatten().any(Layer::is_changing)
    }
}

/// Moves a whole image to another layout, after all that came before and before all that follows.
fn layout_change(
    image: &Image,
    [old, new]: [vk::ImageLayout; 2],
) -> vk::ImageMemoryBarrier2<'static> {
    vk::ImageMemoryBarrier2::default()
        .image(image.handle)
        .old_layout(old)
        .new_layout(new)
        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
        .subresource_range(COLOUR)
}
/// A cube of swirls or of wisps, with levels that are each half as wide as the one before, ready to be
/// read by shaders. O(texels).
///
/// # Safety
/// Only this thread uses the queue.
unsafe fn cube(gpu: &Arc<Gpu>, edge: u32, levels: &[Vec<Swirl>]) -> Result<Image> {
    let cube = |edge: u32| vk::Extent3D {
        width: edge,
        height: edge,
        depth: edge,
    };
    let usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST;
    let format = vk::Format::R16G16B16A16_SFLOAT;
    let image = Image::with_levels(gpu, cube(edge), format, usage, [levels.len() as u32, 1])?;
    let bytes: usize = levels.iter().map(|level| size_of_val(&level[..])).sum();
    let buffer = Buffer::new(gpu, bytes as u64, Reader::Gpu)?;
    let mut offset = 0;
    let mut regions = Vec::new();
    for (index, level) in (0u32..).zip(levels) {
        // SAFETY: nothing else uses the buffer yet, and texels have no padding.
        unsafe { buffer.write(offset, level) };
        regions.push(
            vk::BufferImageCopy::default()
                .buffer_offset(offset as u64)
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: COLOUR.aspect_mask,
                    mip_level: index,
                    layer_count: 1,
                    ..Default::default()
                })
                .image_extent(cube(edge >> index)),
        );
        offset += size_of_val(&level[..]);
    }
    let written = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
    let before = [layout_change(&image, [vk::ImageLayout::UNDEFINED, written])];
    let after = [layout_change(&image, [written, vk::ImageLayout::GENERAL])];
    let [before, after] = [&before, &after]
        .map(|barriers| vk::DependencyInfo::default().image_memory_barriers(barriers));
    // SAFETY: the buffer holds every region, both live until the copy is done, and the caller
    // guarantees the rest.
    unsafe {
        gpu.run_now(|device, commands| {
            device.cmd_pipeline_barrier2(commands, &before);
            let (from, to) = (buffer.handle, image.handle);
            device.cmd_copy_buffer_to_image(commands, from, to, written, &regions);
            device.cmd_pipeline_barrier2(commands, &after);
        })?;
    }
    Ok(image)
}
