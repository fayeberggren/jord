//! Images that the graphics card draws and the window shows, by turns.

use crate::{
    gpu::{Gpu, Result},
    offers::Offers,
    renderer::{COLOUR_FORMAT, FRAMES_IN_FLIGHT, Output, Renderer},
    window::{PATIENCE, SharedImage, Size, Window, WindowBuffer},
};
use ash::vk;
use std::{
    os::fd::{AsFd, FromRawFd, IntoRawFd, OwnedFd, RawFd},
    sync::Arc,
};

/// One on the display, one queued behind it, and those that are being drawn.
const IMAGES: usize = 2 + FRAMES_IN_FLIGHT as usize;
/// Memory planes that an image can have.
const MAXIMUM_PLANES: usize = 4;
/// The modifier of rows of pixels one after the other, which means the same to every card.
const LINEAR: u64 = 0;
const USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::TRANSFER_DST;
const DMA_BUF: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
const SYNC_FILE: vk::ExternalSemaphoreHandleTypeFlags =
    vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD;

/// Stands for the file of a fence that nobody has to wait for.
const ALREADY_SIGNALLED: RawFd = -1;

/// A layout of images by its modifier, and how many memory planes it has.
type Layout = (u64, usize);

struct WindowImage {
    handle: vk::Image,
    memory: vk::DeviceMemory,
    buffer: WindowBuffer,
}

/// An image to draw the next frame into.
pub struct Acquired {
    index: usize,
    frame: u64,
    pub output: Output,
    finished: vk::Semaphore,
}

pub struct Presenter {
    images: Vec<WindowImage>,
    extent: vk::Extent2D,
    /// What the compositor took when the layouts were chosen.
    offers: Offers,
    layouts: Vec<Layout>,
    /// Signalled when an image may be written and when it has been, for each frame in
    /// flight.
    semaphores: Vec<[vk::Semaphore; 2]>,
    memory_files: ash::khr::external_memory_fd::Device,
    semaphore_files: ash::khr::external_semaphore_fd::Device,
    modifiers: ash::ext::image_drm_format_modifier::Device,
    gpu: Arc<Gpu>,
}
impl Presenter {
    pub fn new(gpu: Arc<Gpu>, window: &mut Window) -> Result<Self> {
        if let Some(card) = gpu.render_node {
            window.use_timelines(card);
        }
        let (instance, device) = (&gpu.instance.handle, &gpu.device);
        let semaphore = || {
            let mut export = vk::ExportSemaphoreCreateInfo::default().handle_types(SYNC_FILE);
            let info = vk::SemaphoreCreateInfo::default().push_next(&mut export);
            // SAFETY: the device is live.
            unsafe { device.create_semaphore(&info, None) }
        };
        Ok(Self {
            images: Vec::new(),
            extent: vk::Extent2D::default(),
            offers: Offers::new(),
            layouts: Vec::new(),
            semaphores: (0..FRAMES_IN_FLIGHT)
                .map(|_| Ok([semaphore()?, semaphore()?]))
                .collect::<Result<_>>()?,
            memory_files: ash::khr::external_memory_fd::Device::new(instance, device),
            semaphore_files: ash::khr::external_semaphore_fd::Device::new(instance, device),
            modifiers: ash::ext::image_drm_format_modifier::Device::new(instance, device),
            gpu,
        })
    }

    /// Prepares for images of a window of `size`. Returns the images' size and whether the
    /// next one is of a new kind. O(offers · supported layouts + images · buffers in use)
    /// when the size or the offers have changed.
    pub fn resize(&mut self, window: &mut Window, size: Size) -> Result<(vk::Extent2D, bool)> {
        let most = self.gpu.largest_image;
        let [width, height] = size.pixels.map(|axis| axis.min(most));
        let extent = vk::Extent2D { width, height };
        if extent == self.extent && *window.offers() == self.offers {
            return Ok((extent, false));
        }
        self.offers.clone_from(window.offers());
        let layouts = preferred(&self.offers, &supported_layouts(&self.gpu, extent)?);
        if layouts.is_empty() {
            return Err("The compositor cannot show images from this graphics card".into());
        }
        if extent == self.extent && layouts == self.layouts {
            return Ok((extent, false));
        }
        (self.extent, self.layouts) = (extent, layouts);
        // SAFETY: the handle is live.
        unsafe { self.gpu.device.device_wait_idle()? };
        for image in self.images.drain(..) {
            // SAFETY: the device is idle. The memory lives on as long as the compositor
            // uses it.
            unsafe { release(&self.gpu, &image) };
            window.remove_buffer(image.buffer);
        }
        Ok((extent, true))
    }

    /// The image for the renderer's next frame, or `None` when the compositor still uses all
    /// of them. O(images · buffers in use) for each event that it waits for.
    pub fn acquire(
        &mut self,
        window: &mut Window,
        renderer: &Renderer,
    ) -> Result<Option<Acquired>> {
        renderer.wait_until_unfinished(FRAMES_IN_FLIGHT - 1)?;
        let frame = renderer.progress()?.submitted;
        let free = |images: &[WindowImage], window: &Window| {
            (images.iter().enumerate())
                .filter(|(_, image)| window.is_free(&image.buffer))
                .min_by_key(|(_, image)| image.buffer.frame)
                .map(|(index, _)| index)
        };
        let mut index = free(&self.images, window);
        if index.is_none() && self.images.len() < IMAGES {
            index = Some(self.images.len());
            self.images.push(self.create_image(window)?);
        }
        if index.is_none() {
            let images = &self.images;
            window.wait_while(Some(PATIENCE), |window| free(images, window).is_none())?;
            index = free(images, window);
        }
        let Some(index) = index else {
            return Ok(None);
        };
        let image = &self.images[index];
        let [acquired, finished] = self.semaphores[(frame % FRAMES_IN_FLIGHT) as usize];
        let fence = (image.buffer.end_of_use())
            .map_err(|error| format!("Cannot wait for the compositor: {error}"))?;
        // The import takes the descriptor over only when it succeeds.
        let info = vk::ImportSemaphoreFdInfoKHR::default()
            .semaphore(acquired)
            .flags(vk::SemaphoreImportFlags::TEMPORARY)
            .handle_type(SYNC_FILE)
            .fd(fence.map_or(ALREADY_SIGNALLED, IntoRawFd::into_raw_fd));
        // SAFETY: the wait above means that the last frame with this semaphore has finished.
        unsafe { self.semaphore_files.import_semaphore_fd(&info)? };
        Ok(Some(Acquired {
            index,
            frame,
            output: Output {
                image: image.handle,
                layout: vk::ImageLayout::GENERAL,
                next_owner: vk::QUEUE_FAMILY_FOREIGN_EXT,
                acquired: Some(acquired),
                finished: Some(finished),
            },
            finished,
        }))
    }

    /// Shows an image that was drawn for `size`.
    ///
    /// # Safety
    /// The renderer has submitted the image's frame, which signals the output's semaphore
    /// `finished`.
    pub unsafe fn present(
        &mut self,
        window: &mut Window,
        image: Acquired,
        size: Size,
    ) -> Result<()> {
        let info = vk::SemaphoreGetFdInfoKHR::default()
            .semaphore(image.finished)
            .handle_type(SYNC_FILE);
        // SAFETY: guaranteed by the caller, and nobody else owns the resulting file.
        let drawn = unsafe {
            let descriptor = self.semaphore_files.get_semaphore_fd(&info)?;
            (descriptor != ALREADY_SIGNALLED).then(|| OwnedFd::from_raw_fd(descriptor))
        };
        let buffer = &mut self.images[image.index].buffer;
        window.show(buffer, size, image.frame, drawn)
    }

    /// Makes an image in the layout that the driver likes best. O(layouts + planes).
    fn create_image(&self, window: &mut Window) -> Result<WindowImage> {
        let device = &self.gpu.device;
        let modifiers: Vec<_> = self.layouts.iter().map(|(modifier, _)| *modifier).collect();
        let mut list =
            vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(&modifiers);
        let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(DMA_BUF);
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(COLOUR_FORMAT)
            .extent(self.extent.into())
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(USAGE)
            .push_next(&mut list)
            .push_next(&mut external);
        // SAFETY: all handles are live, and create infos outlive their calls. On an error
        // the process ends, which releases what was created before it.
        unsafe {
            let handle = device.create_image(&info, None)?;
            let requirements = device.get_image_memory_requirements(handle);
            let local = vk::MemoryPropertyFlags::DEVICE_LOCAL;
            let memory_type = (self.gpu)
                .memory_type(requirements.memory_type_bits, local)
                .ok_or("No graphics memory for the window's images")?;
            let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(DMA_BUF);
            let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(handle);
            let allocation = vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(memory_type)
                .push_next(&mut export)
                .push_next(&mut dedicated);
            let memory = device.allocate_memory(&allocation, None)?;
            device.bind_image_memory(handle, memory, 0)?;
            let info = vk::MemoryGetFdInfoKHR::default()
                .memory(memory)
                .handle_type(DMA_BUF);
            let dma_buf = OwnedFd::from_raw_fd(self.memory_files.get_memory_fd(&info)?);

            let mut chosen = vk::ImageDrmFormatModifierPropertiesEXT::default();
            (self.modifiers).get_image_drm_format_modifier_properties(handle, &mut chosen)?;
            let modifier = chosen.drm_format_modifier;
            let count = (self.layouts.iter())
                .find(|(offered, _)| *offered == modifier)
                .map(|(_, planes)| *planes)
                .ok_or("The graphics driver chose an image layout that it was not given")?;
            let mut planes = [[0; 2]; MAXIMUM_PLANES];
            for (index, plane) in planes[..count].iter_mut().enumerate() {
                let aspect = vk::ImageAspectFlags::MEMORY_PLANE_0_EXT.as_raw() << index;
                let layout = device.get_image_subresource_layout(
                    handle,
                    vk::ImageSubresource {
                        aspect_mask: vk::ImageAspectFlags::from_raw(aspect),
                        ..Default::default()
                    },
                );
                *plane = [layout.offset.try_into()?, layout.row_pitch.try_into()?];
            }
            let buffer = window.add_buffer(&SharedImage {
                dma_buf: dma_buf.as_fd(),
                size: [self.extent.width, self.extent.height],
                modifier,
                planes: &planes[..count],
            })?;
            Ok(WindowImage {
                handle,
                memory,
                buffer,
            })
        }
    }
}
impl Drop for Presenter {
    fn drop(&mut self) {
        // SAFETY: the device is idle afterwards, so nothing uses these handles.
        unsafe {
            let _ = self.gpu.device.device_wait_idle();
            for image in &self.images {
                release(&self.gpu, image);
            }
            for semaphore in self.semaphores.as_flattened() {
                self.gpu.device.destroy_semaphore(*semaphore, None);
            }
        }
    }
}

/// # Safety
/// The image belongs to `gpu`, which no longer uses it.
unsafe fn release(gpu: &Gpu, image: &WindowImage) {
    // SAFETY: guaranteed by the caller.
    unsafe {
        gpu.device.destroy_image(image.handle, None);
        gpu.device.free_memory(image.memory, None);
    }
}

/// The layouts from the first of the compositor's groups that has any the graphics card
/// supports. O(offers · supported).
fn preferred(offers: &Offers, supported: &[Layout]) -> Vec<Layout> {
    let known = |modifier: &u64| supported.iter().find(|(known, _)| known == modifier);
    (offers.iter())
        .map(|group| group.iter().filter_map(known).copied().collect::<Vec<_>>())
        .find(|layouts| !layouts.is_empty())
        .unwrap_or_default()
}

/// The layouts in which the graphics card can write an image and share it with the one that
/// the compositor draws with. O(layouts).
fn supported_layouts(gpu: &Gpu, extent: vk::Extent2D) -> Result<Vec<Layout>> {
    let instance = &gpu.instance.handle;
    // SAFETY: plain queries with valid chains; the list has room for the count it holds.
    unsafe {
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
        let mut properties = vk::FormatProperties2::default().push_next(&mut list);
        let physical = gpu.physical;
        instance.get_physical_device_format_properties2(physical, COLOUR_FORMAT, &mut properties);
        let mut layouts = vec![
            vk::DrmFormatModifierPropertiesEXT::default();
            list.drm_format_modifier_count as usize
        ];
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default()
            .drm_format_modifier_properties(&mut layouts);
        let mut properties = vk::FormatProperties2::default().push_next(&mut list);
        instance.get_physical_device_format_properties2(physical, COLOUR_FORMAT, &mut properties);

        layouts.retain(|layout| {
            if !gpu.is_compositors && layout.drm_format_modifier != LINEAR {
                return false;
            }
            let mut modifier = vk::PhysicalDeviceImageDrmFormatModifierInfoEXT::default()
                .drm_format_modifier(layout.drm_format_modifier)
                .sharing_mode(vk::SharingMode::EXCLUSIVE);
            let mut external =
                vk::PhysicalDeviceExternalImageFormatInfo::default().handle_type(DMA_BUF);
            let info = vk::PhysicalDeviceImageFormatInfo2::default()
                .format(COLOUR_FORMAT)
                .ty(vk::ImageType::TYPE_2D)
                .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
                .usage(USAGE)
                .push_next(&mut modifier)
                .push_next(&mut external);
            let mut sharing = vk::ExternalImageFormatProperties::default();
            let mut limits = vk::ImageFormatProperties2::default().push_next(&mut sharing);
            let is_supported = instance
                .get_physical_device_image_format_properties2(physical, &info, &mut limits)
                .is_ok();
            let most = limits.image_format_properties.max_extent;
            is_supported
                && layout.drm_format_modifier_plane_count as usize <= MAXIMUM_PLANES
                && (layout.drm_format_modifier_tiling_features)
                    .contains(vk::FormatFeatureFlags::TRANSFER_DST)
                && (extent.width <= most.width && extent.height <= most.height)
                && (sharing.external_memory_properties.external_memory_features)
                    .contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE)
        });
        Ok((layouts.iter())
            .map(|layout| {
                (
                    layout.drm_format_modifier,
                    layout.drm_format_modifier_plane_count as usize,
                )
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_come_from_the_best_group_that_has_any() {
        let supported = [(1, 1), (2, 3), (5, 1)];
        let choose = |offers: &[&[u64]]| {
            preferred(
                &offers.iter().map(|group| group.to_vec()).collect(),
                &supported,
            )
        };
        assert_eq!(choose(&[&[9, 5, 2], &[1]]), [(5, 1), (2, 3)]);
        assert_eq!(choose(&[&[9], &[], &[8, 1], &[2]]), [(1, 1)]);
        assert_eq!(choose(&[&[9], &[7]]), []);
        assert_eq!(choose(&[]), []);
    }
}
