//! Shows finished images in a window, one per display refresh.

use crate::{
    gpu::{COLOUR, Gpu, Instance, Result},
    renderer::{FRAMES_IN_FLIGHT, Output},
};
use ash::vk;
use std::sync::Arc;

/// Longest wait for the display, in nanoseconds, so that a hidden window still
/// closes promptly.
const PATIENCE: u64 = 100_000_000;

/// A window as Vulkan sees it.
pub struct Surface {
    loader: ash::khr::surface::Instance,
    handle: vk::SurfaceKHR,
    pub instance: Arc<Instance>,
}
impl Surface {
    /// # Safety
    /// `handle` was made with `instance` and has no other owner. Its window lives
    /// longer than the result.
    pub unsafe fn new(instance: Arc<Instance>, handle: vk::SurfaceKHR) -> Self {
        Self {
            loader: ash::khr::surface::Instance::new(&instance.entry, &instance.handle),
            handle,
            instance,
        }
    }

    /// The best device that can show images in this window.
    pub fn gpu(&self) -> Result<Arc<Gpu>> {
        Gpu::new(self.instance.clone(), Some((&self.loader, self.handle)))
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: the swapchain goes first; nothing else refers to the surface.
        unsafe { self.loader.destroy_surface(self.handle, None) };
    }
}

struct SwapchainImage {
    handle: vk::Image,
    view: vk::ImageView,
    /// Signalled when the frame drawn into this image is ready to be shown.
    finished: vk::Semaphore,
}

/// An image to draw the next frame into.
pub struct Acquired {
    index: u32,
    pub output: Output,
    pub acquired: vk::Semaphore,
    pub finished: vk::Semaphore,
}

pub struct Presenter {
    format: vk::SurfaceFormatKHR,
    swapchains: ash::khr::swapchain::Device,
    present_wait: Option<ash::khr::present_wait::Device>,
    swapchain: vk::SwapchainKHR,
    images: Vec<SwapchainImage>,
    extent: vk::Extent2D,
    /// The first frame shown by the current swapchain.
    first_frame: u64,
    is_outdated: bool,
    acquired: Vec<vk::Semaphore>,
    gpu: Arc<Gpu>,
    surface: Surface,
}
impl Presenter {
    pub fn new(gpu: Arc<Gpu>, surface: Surface) -> Result<Self> {
        // SAFETY: all handles are live.
        unsafe {
            let formats = (surface.loader)
                .get_physical_device_surface_formats(gpu.physical, surface.handle)?;
            let format = *formats
                .iter()
                .find(|format| {
                    let is_srgb = [vk::Format::B8G8R8A8_SRGB, vk::Format::R8G8B8A8_SRGB]
                        .contains(&format.format);
                    is_srgb && format.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
                })
                .ok_or("The window cannot show sRGB images")?;
            let acquired = (0..FRAMES_IN_FLIGHT)
                .map(|_| (gpu.device).create_semaphore(&vk::SemaphoreCreateInfo::default(), None))
                .collect::<std::result::Result<_, _>>()?;
            let instance = &gpu.instance.handle;
            Ok(Self {
                format,
                swapchains: ash::khr::swapchain::Device::new(instance, &gpu.device),
                present_wait: (gpu.has_present_wait)
                    .then(|| ash::khr::present_wait::Device::new(instance, &gpu.device)),
                swapchain: vk::SwapchainKHR::null(),
                images: Vec::new(),
                extent: vk::Extent2D::default(),
                first_frame: 0,
                is_outdated: true,
                acquired,
                gpu,
                surface,
            })
        }
    }

    pub fn format(&self) -> vk::Format {
        self.format.format
    }

    /// Prepares images for a window of `size` pixels, which must not be empty. Returns
    /// their actual size and whether they are new, so that the window shows nothing
    /// until a frame is drawn. `frame` is the number of the next frame.
    pub fn resize(&mut self, size: [u32; 2], frame: u64) -> Result<(vk::Extent2D, bool)> {
        // SAFETY: all handles are live.
        let capabilities = unsafe {
            (self.surface.loader)
                .get_physical_device_surface_capabilities(self.gpu.physical, self.surface.handle)?
        };
        let (least, most) = (capabilities.min_image_extent, capabilities.max_image_extent);
        // Wayland leaves the size to the program.
        let extent = if capabilities.current_extent.width == u32::MAX {
            vk::Extent2D {
                width: size[0].clamp(least.width, most.width),
                height: size[1].clamp(least.height, most.height),
            }
        } else {
            capabilities.current_extent
        };
        let is_right = !self.is_outdated && extent == self.extent;
        if is_right || extent.width == 0 || extent.height == 0 {
            return Ok((extent, false));
        }
        let mut image_count = capabilities.min_image_count.max(FRAMES_IN_FLIGHT as u32) + 1;
        if capabilities.max_image_count > 0 {
            image_count = image_count.min(capabilities.max_image_count);
        }
        let opaque = vk::CompositeAlphaFlagsKHR::OPAQUE;
        let alpha = if capabilities.supported_composite_alpha.contains(opaque) {
            opaque
        } else {
            vk::CompositeAlphaFlagsKHR::INHERIT
        };
        // SAFETY: the device is idle before anything is released, and create infos
        // outlive their calls.
        unsafe {
            self.gpu.device.device_wait_idle()?;
            let old = self.swapchain;
            let created = self.swapchains.create_swapchain(
                &vk::SwapchainCreateInfoKHR::default()
                    .surface(self.surface.handle)
                    .min_image_count(image_count)
                    .image_format(self.format.format)
                    .image_color_space(self.format.color_space)
                    .image_extent(extent)
                    .image_array_layers(1)
                    .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
                    .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .pre_transform(capabilities.current_transform)
                    .composite_alpha(alpha)
                    .present_mode(vk::PresentModeKHR::FIFO)
                    .clipped(true)
                    .old_swapchain(old),
                None,
            );
            self.release();
            self.swapchain = created?;
            for handle in self.swapchains.get_swapchain_images(self.swapchain)? {
                let view = self.gpu.device.create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(handle)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(self.format.format)
                        .subresource_range(COLOUR),
                    None,
                )?;
                let finished = (self.gpu.device)
                    .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?;
                self.images.push(SwapchainImage {
                    handle,
                    view,
                    finished,
                });
            }
        }
        self.extent = extent;
        self.first_frame = frame;
        self.is_outdated = false;
        Ok((extent, true))
    }

    /// The image for frame number `frame`, or `None` when there is none yet: try again
    /// after [`Self::resize`]. All but the last `FRAMES_IN_FLIGHT - 1` frames must
    /// have finished.
    pub fn acquire(&mut self, frame: u64) -> Result<Option<Acquired>> {
        let acquired = self.acquired[(frame % FRAMES_IN_FLIGHT) as usize];
        // SAFETY: the frame that last waited for this semaphore has finished.
        let result = unsafe {
            (self.swapchains).acquire_next_image(
                self.swapchain,
                PATIENCE,
                acquired,
                vk::Fence::null(),
            )
        };
        let index = match result {
            Ok((index, is_suboptimal)) => {
                self.is_outdated |= is_suboptimal;
                index
            }
            Err(vk::Result::TIMEOUT | vk::Result::NOT_READY) => return Ok(None),
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                self.is_outdated = true;
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        let image = &self.images[index as usize];
        Ok(Some(Acquired {
            index,
            output: Output {
                image: image.handle,
                view: image.view,
                layout: vk::ImageLayout::PRESENT_SRC_KHR,
            },
            acquired,
            finished: image.finished,
        }))
    }

    /// Queues the submitted frame number `frame` for the next free display refresh.
    pub fn present(&mut self, image: &Acquired, frame: u64) -> Result<()> {
        let (swapchains, indices) = ([self.swapchain], [image.index]);
        let finished = [image.finished];
        // Zero stands for no identifier.
        let ids = [frame + 1];
        let mut id = vk::PresentIdKHR::default().present_ids(&ids);
        let mut info = vk::PresentInfoKHR::default()
            .wait_semaphores(&finished)
            .swapchains(&swapchains)
            .image_indices(&indices);
        if self.present_wait.is_some() {
            info = info.push_next(&mut id);
        }
        // SAFETY: the image was acquired from this swapchain, and a submitted frame
        // signals the semaphore.
        let result = unsafe {
            let queue = self.gpu.queue.lock().unwrap();
            self.swapchains.queue_present(*queue, &info)
        };
        match result {
            Ok(is_suboptimal) => self.is_outdated |= is_suboptimal,
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => self.is_outdated = true,
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// Waits until frame number `frame` is on the display, where that can be known, so
    /// that finished frames do not queue up and delay the reaction to input.
    pub fn wait_until_shown(&self, frame: u64) {
        let Some(present_wait) = &self.present_wait else {
            return;
        };
        if self.is_outdated || frame < self.first_frame {
            return;
        }
        // SAFETY: the swapchain is live and has been given this frame. Any failure
        // only means that there is nothing to wait for; acquiring reports the cause.
        let _ = unsafe { present_wait.wait_for_present(self.swapchain, frame + 1, PATIENCE) };
    }

    /// Destroys the swapchain and what belongs to it.
    ///
    /// # Safety
    /// The device is idle.
    unsafe fn release(&mut self) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            for image in self.images.drain(..) {
                self.gpu.device.destroy_image_view(image.view, None);
                self.gpu.device.destroy_semaphore(image.finished, None);
            }
            self.swapchains.destroy_swapchain(self.swapchain, None);
        }
        self.swapchain = vk::SwapchainKHR::null();
    }
}
impl Drop for Presenter {
    fn drop(&mut self) {
        // SAFETY: the device is idle afterwards, so nothing uses these handles.
        unsafe {
            let _ = self.gpu.device.device_wait_idle();
            self.release();
            for semaphore in self.acquired.drain(..) {
                self.gpu.device.destroy_semaphore(semaphore, None);
            }
        }
    }
}
