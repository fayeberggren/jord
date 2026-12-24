//! The Vulkan device, and the buffers and images made on it.

use crate::storage::{BLOCK_BYTES, BlockMemory, Place};
use ash::vk;
use std::{
    ffi::CStr,
    ptr::NonNull,
    sync::{Arc, Mutex},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The Vulkan loader and instance.
pub struct Instance {
    _entry: ash::Entry,
    pub handle: ash::Instance,
}
impl Instance {
    pub fn new() -> Result<Arc<Self>> {
        // SAFETY: the loader outlives the instance: both live in `Self`.
        unsafe {
            let entry = ash::Entry::load()?;
            let application = vk::ApplicationInfo::default()
                .application_name(c"Jord")
                .engine_name(c"Jord")
                .api_version(vk::API_VERSION_1_3);
            let handle = entry.create_instance(
                &vk::InstanceCreateInfo::default().application_info(&application),
                None,
            )?;
            Ok(Arc::new(Self {
                _entry: entry,
                handle,
            }))
        }
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: everything made from the instance holds an `Arc` to it.
        unsafe { self.handle.destroy_instance(None) };
    }
}

/// Storage images that the compute passes use at once.
pub const STORAGE_IMAGES: u32 = 24;

/// What showing images in a window takes: sharing them and their fences as files.
const WINDOW_EXTENSIONS: [&CStr; 5] = [
    ash::khr::external_memory_fd::NAME,
    ash::khr::external_semaphore_fd::NAME,
    ash::ext::external_memory_dma_buf::NAME,
    ash::ext::image_drm_format_modifier::NAME,
    ash::ext::queue_family_foreign::NAME,
];

/// A logical device with one queue that computes and copies.
pub struct Gpu {
    pub instance: Arc<Instance>,
    pub physical: vk::PhysicalDevice,
    pub device: ash::Device,
    pub queue_family: u32,
    /// Only the render thread may use it.
    pub queue: vk::Queue,
    pub timestamp_period: f32,
    /// Invocations in each of the subgroups that share out the work of a shader.
    pub subgroup_size: u32,
    /// Longest edge of a two-dimensional image.
    pub largest_image: u32,
    /// The compositor draws with this device too.
    pub is_compositors: bool,
    /// The number of the file through which the kernel offers the device for drawing only.
    pub render_node: Option<u64>,
    has_memory_budget: bool,
    memory: vk::PhysicalDeviceMemoryProperties,
}

impl Gpu {
    /// Picks a device: for a window the one that the compositor draws with, by its device
    /// number, and otherwise the fastest kind.
    pub fn new(instance: Arc<Instance>, compositor: Option<u64>) -> Result<Arc<Self>> {
        // SAFETY: plain queries and creation on a live instance; the feature
        // chain outlives the call that reads it.
        unsafe {
            let mut candidates = Vec::new();
            for physical in instance.handle.enumerate_physical_devices()? {
                let Some(family) = suitable_queue_family(&instance.handle, physical) else {
                    continue;
                };
                let extensions = Extensions::of(&instance.handle, physical)?;
                if compositor.is_none() || WINDOW_EXTENSIONS.iter().all(|name| extensions.has(name))
                {
                    let properties = instance.handle.get_physical_device_properties(physical);
                    candidates.push((physical, family, extensions, properties));
                }
            }
            let numbers = |physical, extensions: &Extensions| {
                if extensions.has(ash::ext::physical_device_drm::NAME) {
                    device_numbers(&instance.handle, physical)
                } else {
                    [None; 2]
                }
            };
            let is_compositors = |numbers: [Option<u64>; 2]| {
                compositor.is_some_and(|compositor| numbers.contains(&Some(compositor)))
            };
            let (physical, queue_family, extensions, properties) = candidates
                .into_iter()
                // Of equal devices this takes the last one, but the driver puts the best first.
                .rev()
                .max_by_key(|(physical, _, extensions, properties)| {
                    let speed = match properties.device_type {
                        vk::PhysicalDeviceType::DISCRETE_GPU => 3,
                        vk::PhysicalDeviceType::INTEGRATED_GPU => 2,
                        vk::PhysicalDeviceType::VIRTUAL_GPU => 1,
                        _ => 0,
                    };
                    (is_compositors(numbers(*physical, extensions)), speed)
                })
                .ok_or_else(|| {
                    format!(
                        "No graphics card supports Vulkan 1.3 with 64-bit shader integers, scalar \
                         block layout, anisotropic filtering, {STORAGE_IMAGES} storage images, \
                         compute groups of 512 that share 40 KiB, and, for a window, sharing \
                         images with other programs"
                    )
                })?;

            let numbers = numbers(physical, &extensions);

            let mut names = Vec::new();
            if compositor.is_some() {
                names.extend(WINDOW_EXTENSIONS.map(CStr::as_ptr));
            }
            let has_memory_budget = extensions.has(ash::ext::memory_budget::NAME);
            if has_memory_budget {
                names.push(ash::ext::memory_budget::NAME.as_ptr());
            }

            let priorities = [1.0];
            let queues = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(queue_family)
                .queue_priorities(&priorities)];
            let mut features12 = vk::PhysicalDeviceVulkan12Features::default()
                .buffer_device_address(true)
                .scalar_block_layout(true)
                .timeline_semaphore(true);
            let mut features13 = vk::PhysicalDeviceVulkan13Features::default()
                .compute_full_subgroups(true)
                .subgroup_size_control(true)
                .synchronization2(true);
            let mut features = vk::PhysicalDeviceFeatures2::default()
                .features(
                    vk::PhysicalDeviceFeatures::default()
                        .sampler_anisotropy(true)
                        .shader_int64(true)
                        .shader_storage_image_extended_formats(true)
                        .shader_storage_image_array_dynamic_indexing(true)
                        .shader_sampled_image_array_dynamic_indexing(true),
                )
                .push_next(&mut features12)
                .push_next(&mut features13);
            let device = instance.handle.create_device(
                physical,
                &vk::DeviceCreateInfo::default()
                    .queue_create_infos(&queues)
                    .enabled_extension_names(&names)
                    .push_next(&mut features),
                None,
            )?;
            let mut properties13 = vk::PhysicalDeviceVulkan13Properties::default();
            let mut properties2 =
                vk::PhysicalDeviceProperties2::default().push_next(&mut properties13);
            (instance.handle).get_physical_device_properties2(physical, &mut properties2);
            // Few of 32 invocations have nothing to do where a part of a brick is small.
            let subgroup_size = 32.clamp(
                properties13.min_subgroup_size,
                properties13.max_subgroup_size,
            );
            Ok(Arc::new(Self {
                subgroup_size,
                physical,
                queue_family,
                queue: device.get_device_queue(queue_family, 0),
                timestamp_period: properties.limits.timestamp_period,
                largest_image: properties.limits.max_image_dimension2_d,
                is_compositors: is_compositors(numbers),
                render_node: numbers[1],
                has_memory_budget,
                memory: instance
                    .handle
                    .get_physical_device_memory_properties(physical),
                device,
                instance,
            }))
        }
    }

    /// The first memory type in `allowed` with all `wanted` properties.
    pub fn memory_type(&self, allowed: u32, wanted: vk::MemoryPropertyFlags) -> Option<u32> {
        (0..self.memory.memory_type_count).find(|&index| {
            let properties = self.memory.memory_types[index as usize].property_flags;
            allowed >> index & 1 == 1 && properties.contains(wanted)
        })
    }

    /// Whether a memory type covers all of the device's own memory, not just a window.
    fn is_reachable(&self, memory_type: u32) -> bool {
        let heap = self.memory.memory_types[memory_type as usize].heap_index as usize;
        (self.memory.memory_heaps_as_slice().iter())
            .filter(|heap| heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
            .all(|other| other.size / 2 <= self.memory.memory_heaps[heap].size)
    }

    /// Whether `size` more bytes of a memory type fit without crowding out other
    /// programs.
    fn has_room(&self, memory_type: u32, size: u64) -> bool {
        if !self.has_memory_budget {
            return true;
        }
        let heap = self.memory.memory_types[memory_type as usize].heap_index as usize;
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
        // SAFETY: a plain query with a valid chain.
        unsafe {
            (self.instance.handle)
                .get_physical_device_memory_properties2(self.physical, &mut properties);
        }
        budget.heap_usage[heap] + size <= budget.heap_budget[heap] / 10 * 9
    }

    /// Submits what `record` records and waits until the device has done it, and all else
    /// that was submitted before.
    ///
    /// # Safety
    /// The commands are valid, and only this thread uses the queue.
    pub unsafe fn run_now(
        &self,
        record: impl FnOnce(&ash::Device, vk::CommandBuffer),
    ) -> Result<()> {
        // SAFETY: create infos outlive their calls, the pool is released only after its
        // commands have run, and the caller guarantees the rest. On an error the process
        // ends, which releases the pool.
        unsafe {
            let device = &self.device;
            let info = vk::CommandPoolCreateInfo::default().queue_family_index(self.queue_family);
            let pool = device.create_command_pool(&info, None)?;
            let info = vk::CommandBufferAllocateInfo::default()
                .command_pool(pool)
                .command_buffer_count(1);
            let commands = device.allocate_command_buffers(&info)?;
            device.begin_command_buffer(commands[0], &vk::CommandBufferBeginInfo::default())?;
            record(device, commands[0]);
            device.end_command_buffer(commands[0])?;
            let submit = vk::SubmitInfo::default().command_buffers(&commands);
            device.queue_submit(self.queue, &[submit], vk::Fence::null())?;
            device.queue_wait_idle(self.queue)?;
            device.destroy_command_pool(pool, None);
        }
        Ok(())
    }
}
impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: everything made on the device holds an `Arc` to it, and whoever
        // submits work waits for it before releasing its resources.
        unsafe { self.device.destroy_device(None) };
    }
}

/// The extensions that a device supports.
struct Extensions(Vec<vk::ExtensionProperties>);
impl Extensions {
    /// # Safety
    /// `physical` belongs to the live `instance`.
    unsafe fn of(instance: &ash::Instance, physical: vk::PhysicalDevice) -> Result<Self> {
        // SAFETY: guaranteed by the caller.
        let extensions = unsafe { instance.enumerate_device_extension_properties(physical)? };
        Ok(Self(extensions))
    }
    /// O(extensions).
    fn has(&self, name: &CStr) -> bool {
        (self.0.iter()).any(|extension| extension.extension_name_as_c_str() == Ok(name))
    }
}

/// The numbers of the files through which the kernel offers a device: one for all of it,
/// and one for drawing only.
///
/// # Safety
/// `physical` belongs to the live `instance` and supports `VK_EXT_physical_device_drm`.
unsafe fn device_numbers(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> [Option<u64>; 2] {
    let mut files = vk::PhysicalDeviceDrmPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut files);
    // SAFETY: guaranteed by the caller.
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    [
        (files.has_primary, files.primary_major, files.primary_minor),
        (files.has_render, files.render_major, files.render_minor),
    ]
    .map(|(exists, major, minor)| (exists != 0).then(|| device_number(major as u64, minor as u64)))
}

/// Linux's number of a device file.
fn device_number(major: u64, minor: u64) -> u64 {
    (major >> 12 << 44) | ((major & 0xfff) << 8) | (minor >> 8 << 20) | (minor & 0xff)
}

/// A queue family that can compute and measure time, if the device qualifies: where there is a
/// choice, one that the desktop does not draw on.
///
/// # Safety
/// `physical` belongs to the live `instance`.
unsafe fn suitable_queue_family(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
) -> Option<u32> {
    // SAFETY: guaranteed by the caller.
    unsafe {
        let properties = instance.get_physical_device_properties(physical);
        if properties.api_version < vk::API_VERSION_1_3
            || properties.limits.max_compute_work_group_invocations < 512
            || properties.limits.max_compute_shared_memory_size < 40 << 10
            || properties.limits.max_per_stage_descriptor_storage_images < STORAGE_IMAGES
        {
            return None;
        }
        // Vulkan 1.3 guarantees the other features this program enables.
        let mut features12 = vk::PhysicalDeviceVulkan12Features::default();
        let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut features12);
        instance.get_physical_device_features2(physical, &mut features);
        let features = features.features;
        let needed = [
            features.sampler_anisotropy,
            features.shader_int64,
            features.shader_storage_image_extended_formats,
            features.shader_storage_image_array_dynamic_indexing,
            features.shader_sampled_image_array_dynamic_indexing,
            features12.scalar_block_layout,
        ];
        if needed.contains(&vk::FALSE) {
            return None;
        }
        let families = instance.get_physical_device_queue_family_properties(physical);
        (0..)
            .zip(&families)
            .filter(|(_, family)| {
                family.queue_flags.contains(vk::QueueFlags::COMPUTE)
                    && family.timestamp_valid_bits > 0
            })
            // The compositor would wait for whole frames on a queue that also draws.
            .min_by_key(|(_, family)| family.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            .map(|(index, _)| index)
    }
}

/// Memory that both the CPU and the GPU reach.
pub struct Buffer {
    gpu: Arc<Gpu>,
    pub handle: vk::Buffer,
    memory: vk::DeviceMemory,
    pub address: u64,
    pub mapped: NonNull<u8>,
    pub size: u64,
}
// SAFETY: a mapped pointer has no thread affinity, and Vulkan allows using the
// handles from any thread.
unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}

/// Which side reads a buffer, and so has its memory near.
#[derive(Clone, Copy)]
pub enum Reader {
    Gpu,
    Cpu,
}

/// What all memory of buffers offers: the CPU can write it without telling the GPU.
const MAPPED: vk::MemoryPropertyFlags = vk::MemoryPropertyFlags::from_raw(
    vk::MemoryPropertyFlags::HOST_VISIBLE.as_raw()
        | vk::MemoryPropertyFlags::HOST_COHERENT.as_raw(),
);

impl Buffer {
    /// Creates a buffer. What it holds at first is not defined.
    pub fn new(gpu: &Arc<Gpu>, size: u64, reader: Reader) -> Result<Self> {
        let near = match reader {
            Reader::Gpu => vk::MemoryPropertyFlags::DEVICE_LOCAL,
            Reader::Cpu => vk::MemoryPropertyFlags::HOST_CACHED,
        };
        let buffer = Self::in_first_of(gpu, size, |needs| {
            [MAPPED | near, MAPPED].map(|wanted| gpu.memory_type(needs.memory_type_bits, wanted))
        });
        Ok(buffer?.ok_or("Out of graphics memory")?)
    }

    /// Creates a buffer for the GPU that holds zeros. O(size).
    pub fn zeroed(gpu: &Arc<Gpu>, size: u64) -> Result<Self> {
        let buffer = Self::new(gpu, size, Reader::Gpu)?;
        // SAFETY: the mapping covers `size` bytes and nothing else uses it yet.
        unsafe { buffer.mapped.write_bytes(0, size as usize) };
        Ok(buffer)
    }

    /// Creates a buffer that the GPU reads often but the game can do without: `None` when it
    /// would take memory that others need. What it holds at first is not defined.
    pub fn if_room(gpu: &Arc<Gpu>, size: u64) -> Result<Option<Self>> {
        Self::in_first_of(gpu, size, |needs| {
            let find = |wanted| gpu.memory_type(needs.memory_type_bits, wanted);
            let near = find(MAPPED | vk::MemoryPropertyFlags::DEVICE_LOCAL);
            // System memory is slow, so it only has to do where the CPU reaches no more than a
            // window of the graphics card's own.
            let far = find(MAPPED).filter(|_| !near.is_some_and(|near| gpu.is_reachable(near)));
            [near, far].map(|memory_type| {
                memory_type.filter(|memory_type| gpu.has_room(*memory_type, needs.size))
            })
        })
    }

    /// Creates a mapped buffer in the first of some types of memory that has room for it.
    fn in_first_of(
        gpu: &Arc<Gpu>,
        size: u64,
        memory_types: impl Fn(&vk::MemoryRequirements) -> [Option<u32>; 2],
    ) -> Result<Option<Self>> {
        // SAFETY: every handle is live, and each failure path releases what the
        // steps before it created.
        unsafe {
            let handle = gpu.device.create_buffer(
                &vk::BufferCreateInfo::default().size(size).usage(
                    vk::BufferUsageFlags::STORAGE_BUFFER
                        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                        | vk::BufferUsageFlags::INDIRECT_BUFFER
                        | vk::BufferUsageFlags::TRANSFER_SRC
                        | vk::BufferUsageFlags::TRANSFER_DST,
                ),
                None,
            )?;
            let requirements = gpu.device.get_buffer_memory_requirements(handle);
            for memory_type in memory_types(&requirements).into_iter().flatten() {
                let mut flags = vk::MemoryAllocateFlagsInfo::default()
                    .flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
                let allocation = vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(memory_type)
                    .push_next(&mut flags);
                let Ok(memory) = gpu.device.allocate_memory(&allocation, None) else {
                    continue;
                };
                let mapped = gpu
                    .device
                    .bind_buffer_memory(handle, memory, 0)
                    .and_then(|()| {
                        gpu.device.map_memory(
                            memory,
                            0,
                            vk::WHOLE_SIZE,
                            vk::MemoryMapFlags::empty(),
                        )
                    });
                match mapped {
                    Ok(mapped) => {
                        let info = vk::BufferDeviceAddressInfo::default().buffer(handle);
                        return Ok(Some(Self {
                            address: gpu.device.get_buffer_device_address(&info),
                            mapped: NonNull::new(mapped.cast()).ok_or("Mapping is null")?,
                            gpu: gpu.clone(),
                            handle,
                            memory,
                            size,
                        }));
                    }
                    Err(error) => {
                        gpu.device.destroy_buffer(handle, None);
                        gpu.device.free_memory(memory, None);
                        return Err(error.into());
                    }
                }
            }
            gpu.device.destroy_buffer(handle, None);
            Ok(None)
        }
    }

    /// Copies plain data to a byte offset. O(bytes).
    ///
    /// # Safety
    /// No GPU work in flight reads the range, and `T` has no padding that matters.
    pub unsafe fn write<T: Copy>(&self, offset: usize, data: &[T]) {
        let bytes = size_of_val(data);
        assert!(offset + bytes <= self.size as usize);
        // SAFETY: in bounds as asserted; exclusivity is guaranteed by the caller.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr().cast::<u8>(),
                self.mapped.as_ptr().add(offset),
                bytes,
            );
        }
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: owners drop buffers only after the GPU has finished with them.
        unsafe {
            self.gpu.device.destroy_buffer(self.handle, None);
            self.gpu.device.free_memory(self.memory, None);
        }
    }
}

/// Hands out sector storage blocks and keeps them until it is dropped.
pub struct GpuBlocks {
    gpu: Arc<Gpu>,
    blocks: Mutex<Vec<Buffer>>,
}
impl GpuBlocks {
    pub fn new(gpu: Arc<Gpu>) -> Self {
        Self {
            gpu,
            blocks: Mutex::default(),
        }
    }
}
impl BlockMemory for GpuBlocks {
    fn allocate_block(&self) -> Option<Place> {
        let buffer = Buffer::if_room(&self.gpu, BLOCK_BYTES as u64).ok()??;
        let block = Place {
            words: buffer.mapped.as_ptr().cast(),
            address: buffer.address,
        };
        self.blocks.lock().unwrap().push(buffer);
        Some(block)
    }
}
impl Drop for GpuBlocks {
    fn drop(&mut self) {
        // Frames in flight may still read the blocks.
        // SAFETY: the render thread owns the streamer and with it the blocks, so nobody
        // submits meanwhile.
        let _ = unsafe { self.gpu.device.device_wait_idle() };
    }
}

/// A two- or three-dimensional colour image in graphics memory.
pub struct Image {
    gpu: Arc<Gpu>,
    pub handle: vk::Image,
    memory: vk::DeviceMemory,
    /// For shaders: null for an image that is only copied.
    pub view: vk::ImageView,
}
impl Image {
    pub fn new(
        gpu: &Arc<Gpu>,
        extent: vk::Extent3D,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
    ) -> Result<Self> {
        Self::with_levels(gpu, extent, format, usage, [1, 1])
    }
    /// One that is there several times, each half as wide as the one before. Of a flat one, there may
    /// be several layers with all of that.
    pub fn with_levels(
        gpu: &Arc<Gpu>,
        extent: vk::Extent3D,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
        parts: [u32; 2],
    ) -> Result<Self> {
        Self::made(
            gpu,
            extent,
            format,
            usage,
            parts,
            vk::ImageCreateFlags::empty(),
        )
    }
    /// One of 8 bits for each of four parts, which shaders write as they are. They read them as
    /// sRGB-encoded values through the view that comes with it, so that what is between two texels is
    /// between their light.
    pub fn read_decoded(gpu: &Arc<Gpu>, extent: vk::Extent3D) -> Result<(Self, View)> {
        let (written, read) = (vk::ImageUsageFlags::STORAGE, vk::ImageUsageFlags::SAMPLED);
        let flags = vk::ImageCreateFlags::MUTABLE_FORMAT | vk::ImageCreateFlags::EXTENDED_USAGE;
        let format = vk::Format::R8G8B8A8_UNORM;
        let image = Self::made(gpu, extent, format, written | read, [1, 1], flags)?;
        let mut usage = vk::ImageViewUsageCreateInfo::default().usage(read);
        let info = vk::ImageViewCreateInfo::default()
            .image(image.handle)
            .view_type(vk::ImageViewType::TYPE_3D)
            .format(vk::Format::R8G8B8A8_SRGB)
            .subresource_range(COLOUR)
            .push_next(&mut usage);
        // SAFETY: the image is live and allows views of other formats.
        let handle = unsafe { gpu.device.create_image_view(&info, None)? };
        let view = View {
            gpu: gpu.clone(),
            handle,
        };
        Ok((image, view))
    }
    fn made(
        gpu: &Arc<Gpu>,
        extent: vk::Extent3D,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
        [levels, layers]: [u32; 2],
        flags: vk::ImageCreateFlags,
    ) -> Result<Self> {
        let (image_type, view_type) = if extent.depth > 1 {
            (vk::ImageType::TYPE_3D, vk::ImageViewType::TYPE_3D)
        } else if layers > 1 {
            (vk::ImageType::TYPE_2D, vk::ImageViewType::TYPE_2D_ARRAY)
        } else {
            (vk::ImageType::TYPE_2D, vk::ImageViewType::TYPE_2D)
        };
        // SAFETY: every handle is live; `image` releases whatever was created when
        // a later step fails.
        unsafe {
            let handle = gpu.device.create_image(
                &vk::ImageCreateInfo::default()
                    .flags(flags)
                    .image_type(image_type)
                    .format(format)
                    .extent(extent)
                    .mip_levels(levels)
                    .array_layers(layers)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(usage),
                None,
            )?;
            let mut image = Self {
                gpu: gpu.clone(),
                handle,
                memory: vk::DeviceMemory::null(),
                view: vk::ImageView::null(),
            };
            let requirements = gpu.device.get_image_memory_requirements(handle);
            let memory_type = gpu
                .memory_type(
                    requirements.memory_type_bits,
                    vk::MemoryPropertyFlags::DEVICE_LOCAL,
                )
                .ok_or("No graphics memory for images")?;
            image.memory = gpu.device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(memory_type),
                None,
            )?;
            gpu.device.bind_image_memory(handle, image.memory, 0)?;
            if usage.intersects(vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED) {
                image.view = gpu.device.create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(handle)
                        .view_type(view_type)
                        .format(format)
                        .subresource_range(COLOUR),
                    None,
                )?;
            }
            Ok(image)
        }
    }
}
impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: owners drop images only after the GPU has finished with them.
        unsafe {
            self.gpu.device.destroy_image_view(self.view, None);
            self.gpu.device.destroy_image(self.handle, None);
            self.gpu.device.free_memory(self.memory, None);
        }
    }
}

/// Another way to read an image, which lives as long.
pub struct View {
    gpu: Arc<Gpu>,
    pub handle: vk::ImageView,
}
impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: owners drop views only after the GPU has finished with them.
        unsafe { self.gpu.device.destroy_image_view(self.handle, None) };
    }
}

pub const COLOUR: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: vk::REMAINING_MIP_LEVELS,
    base_array_layer: 0,
    layer_count: vk::REMAINING_ARRAY_LAYERS,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn device_numbers_match_the_kernel() {
        let numbers = std::fs::read_to_string("/sys/class/mem/null/dev").unwrap();
        let (major, minor) = numbers.trim().split_once(':').unwrap();
        let number = device_number(major.parse().unwrap(), minor.parse().unwrap());
        assert_eq!(number, std::fs::metadata("/dev/null").unwrap().rdev());
        assert_eq!(device_number(0x12345, 0x5678), 0x1_2000_0563_4578);
    }
}
