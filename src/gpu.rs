use crate::{
    gpu_data::*,
    residency::{PayloadMove, ResidencyConfig},
};
use ash::{vk, vk::Handle};
use std::{
    ffi::{CStr, CString},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
mod dispatch;
mod growth;
mod payload_pool;
mod present_timing;
#[cfg(test)]
mod replay;
mod request_cache;

pub struct SurfaceContext {
    _entry: ash::Entry,
    instance: ash::Instance,
    surface_loader: ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    surface_capabilities2: bool,
}
impl SurfaceContext {
    pub fn new(glfw: &glfw::Glfw, window: &glfw::Window) -> Result<Self> {
        // SAFETY: The Vulkan loader remains owned by this context until all its
        // objects are destroyed. GLFW's window outlives the rendering thread.
        unsafe {
            let entry = ash::Entry::load()?;
            let extensions: Vec<_> = glfw
                .get_required_instance_extensions()
                .ok_or("GLFW has no Vulkan surface extensions")?
                .into_iter()
                .map(CString::new)
                .collect::<std::result::Result<_, _>>()?;
            let mut names: Vec<_> = extensions.iter().map(|n| n.as_ptr()).collect();
            let surface_capabilities2 = entry
                .enumerate_instance_extension_properties(None)?
                .iter()
                .any(|e| {
                    CStr::from_ptr(e.extension_name.as_ptr())
                        == ash::khr::get_surface_capabilities2::NAME
                });
            if surface_capabilities2 {
                names.push(ash::khr::get_surface_capabilities2::NAME.as_ptr());
            }
            let app = vk::ApplicationInfo::default()
                .application_name(c"Jord")
                .engine_name(c"Jord")
                .api_version(vk::API_VERSION_1_1);
            let instance = entry.create_instance(
                &vk::InstanceCreateInfo::default()
                    .application_info(&app)
                    .enabled_extension_names(&names),
                None,
            )?;
            let loader = ash::khr::surface::Instance::new(&entry, &instance);
            let mut context = Self {
                _entry: entry,
                instance,
                surface_loader: loader,
                surface: vk::SurfaceKHR::null(),
                surface_capabilities2,
            };
            let mut surface = std::mem::zeroed();
            let result = window.create_window_surface(
                context.instance.handle().as_raw() as _,
                ptr::null(),
                &mut surface,
            );
            if result != 0 {
                return Err(format!("Creating window surface failed: {result}").into());
            }
            context.surface = vk::SurfaceKHR::from_raw(surface as u64);
            Ok(context)
        }
    }

    #[cfg(test)]
    pub fn new_headless() -> Result<Self> {
        // SAFETY: The Vulkan loader remains owned by this context until all its
        // objects are destroyed. VK_EXT_headless_surface creates a windowless surface.
        unsafe {
            let entry = ash::Entry::load()?;
            let available = entry.enumerate_instance_extension_properties(None)?;
            let has_extension = |target: &CStr| {
                available
                    .iter()
                    .any(|e| CStr::from_ptr(e.extension_name.as_ptr()) == target)
            };
            if !has_extension(ash::ext::headless_surface::NAME) {
                return Err("VK_EXT_headless_surface is not available".into());
            }
            let surface_capabilities2 = has_extension(ash::khr::get_surface_capabilities2::NAME);
            let mut names = vec![
                ash::khr::surface::NAME.as_ptr(),
                ash::ext::headless_surface::NAME.as_ptr(),
            ];
            if surface_capabilities2 {
                names.push(ash::khr::get_surface_capabilities2::NAME.as_ptr());
            }
            let app = vk::ApplicationInfo::default()
                .application_name(c"Jord")
                .engine_name(c"Jord")
                .api_version(vk::API_VERSION_1_1);
            let instance = entry.create_instance(
                &vk::InstanceCreateInfo::default()
                    .application_info(&app)
                    .enabled_extension_names(&names),
                None,
            )?;
            let loader = ash::khr::surface::Instance::new(&entry, &instance);
            let headless = ash::ext::headless_surface::Instance::new(&entry, &instance);
            let mut context = Self {
                _entry: entry,
                instance,
                surface_loader: loader,
                surface: vk::SurfaceKHR::null(),
                surface_capabilities2,
            };
            context.surface = headless
                .create_headless_surface(&vk::HeadlessSurfaceCreateInfoEXT::default(), None)?;
            Ok(context)
        }
    }
}
impl Drop for SurfaceContext {
    fn drop(&mut self) {
        // SAFETY: DeviceContext holds this context until the device is destroyed.
        unsafe {
            self.surface_loader.destroy_surface(self.surface, None);
            self.instance.destroy_instance(None);
        }
    }
}
struct DeviceContext {
    device: ash::Device,
    physical: vk::PhysicalDevice,
    properties: vk::PhysicalDeviceProperties,
    memory: vk::PhysicalDeviceMemoryProperties,
    graphics_family: u32,
    present_family: u32,
    graphics_queue: vk::Queue,
    present_queue: vk::Queue,
    timestamp_bits: u32,
    memory_budget: bool,
    present_timing: Option<present_timing::PresentTiming>,
    surface: SurfaceContext,
}
impl DeviceContext {
    fn new(surface: SurfaceContext) -> Result<Arc<Self>> {
        // SAFETY: Queries use live instance and surface handles. Queue arrays and
        // feature structs remain alive for their Vulkan calls.
        unsafe {
            let mut selected = None;
            for physical in surface.instance.enumerate_physical_devices()? {
                let base_properties = surface
                    .instance
                    .get_physical_device_properties(physical);
                if base_properties.api_version < vk::API_VERSION_1_1 {
                    continue;
                }
                let families = surface
                    .instance
                    .get_physical_device_queue_family_properties(physical);
                let graphics = families.iter().position(|q| {
                    q.queue_flags
                        .contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
                        && q.timestamp_valid_bits > 0
                });
                let Some(graphics) = graphics else {
                    continue;
                };
                // Prefer presenting on the graphics family so the swapchain uses EXCLUSIVE sharing.
                let mut present = if surface.surface_loader.get_physical_device_surface_support(
                    physical,
                    graphics as u32,
                    surface.surface,
                )? {
                    Some(graphics)
                } else {
                    None
                };
                if present.is_none() {
                    for i in 0..families.len() {
                        if i == graphics {
                            continue;
                        }
                        if surface.surface_loader.get_physical_device_surface_support(
                            physical,
                            i as u32,
                            surface.surface,
                        )? {
                            present = Some(i);
                            break;
                        }
                    }
                }
                let Some(present) = present else {
                    continue;
                };
                let extensions = surface
                    .instance
                    .enumerate_device_extension_properties(physical)?;
                if !extensions
                    .iter()
                    .any(|e| CStr::from_ptr(e.extension_name.as_ptr()) == ash::khr::swapchain::NAME)
                {
                    continue;
                }
                if !extensions.iter().any(|e| {
                    CStr::from_ptr(e.extension_name.as_ptr()) == ash::ext::descriptor_indexing::NAME
                }) {
                    continue;
                }
                let mut indexing = vk::PhysicalDeviceDescriptorIndexingFeatures::default();
                surface.instance.get_physical_device_features2(
                    physical,
                    &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut indexing),
                );
                if indexing.shader_storage_buffer_array_non_uniform_indexing == 0 {
                    continue;
                }
                if surface
                    .instance
                    .get_physical_device_features(physical)
                    .fragment_stores_and_atomics
                    == 0
                {
                    continue;
                }
                let mut subgroup = vk::PhysicalDeviceSubgroupProperties::default();
                let mut properties =
                    vk::PhysicalDeviceProperties2::default().push_next(&mut subgroup);
                surface
                    .instance
                    .get_physical_device_properties2(physical, &mut properties);
                let properties = properties.properties;
                let limits = properties.limits;
                if properties.api_version < vk::API_VERSION_1_1
                    || !subgroup
                        .supported_stages
                        .contains(vk::ShaderStageFlags::FRAGMENT)
                    || !subgroup.supported_operations.contains(
                        vk::SubgroupFeatureFlags::BASIC | vk::SubgroupFeatureFlags::ARITHMETIC,
                    )
                    || limits.max_compute_work_group_invocations < 64
                    || limits.max_compute_work_group_size[0] < 64
                    || limits.max_compute_work_group_size[1] < 8
                    || limits.max_compute_shared_memory_size < 2992
                    || limits.max_push_constants_size < 68
                    || limits.max_storage_buffer_range < PAGE_BYTES as u32
                    || limits.max_per_stage_descriptor_storage_buffers < 25
                    || limits.max_descriptor_set_storage_buffers < 25
                    || limits.max_per_stage_resources < 25
                {
                    continue;
                }
                if surface
                    .surface_loader
                    .get_physical_device_surface_formats(physical, surface.surface)?
                    .is_empty()
                    || surface
                        .surface_loader
                        .get_physical_device_surface_present_modes(physical, surface.surface)?
                        .is_empty()
                {
                    continue;
                }
                let score = limits.max_image_dimension2_d
                    + if properties.device_type == vk::PhysicalDeviceType::DISCRETE_GPU {
                        100_000
                    } else {
                        0
                    };
                if selected
                    .as_ref()
                    .is_none_or(|(best, _, _, _, _, _)| score > *best)
                {
                    selected = Some((
                        score,
                        physical,
                        properties,
                        graphics as u32,
                        present as u32,
                        families[graphics].timestamp_valid_bits,
                    ));
                }
            }
            let (_,physical,properties,graphics_family,present_family,timestamp_bits)=selected.ok_or("No Vulkan 1.1 device supports fragment subgroup arithmetic, page generation, presentation, and 16 payload banks with VK_EXT_descriptor_indexing nonuniform storage-buffer indexing and 25 storage descriptors")?;
            let mut families = vec![graphics_family, present_family];
            families.sort_unstable();
            families.dedup();
            let priorities = [1.0];
            let queues: Vec<_> = families
                .iter()
                .map(|f| {
                    vk::DeviceQueueCreateInfo::default()
                        .queue_family_index(*f)
                        .queue_priorities(&priorities)
                })
                .collect();
            let available = surface
                .instance
                .enumerate_device_extension_properties(physical)?;
            let mut present_timing = surface.surface_capabilities2
                && present_timing::EXTENSIONS.iter().all(|name| {
                    available
                        .iter()
                        .any(|e| CStr::from_ptr(e.extension_name.as_ptr()) == *name)
                });
            let mut timing_features = present_timing::Features::default();
            if present_timing {
                surface.instance.get_physical_device_features2(
                    physical,
                    &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut timing_features),
                );
                present_timing = timing_features.present_timing != 0
                    && present_timing::surface_supported(
                        &surface._entry,
                        &surface.instance,
                        physical,
                        surface.surface,
                    )?;
            }
            // Scheduling stays FIFO. Enable feedback, not target presentation times.
            timing_features = present_timing::Features::default();
            timing_features.present_timing = u32::from(present_timing);
            let mut extensions = vec![
                ash::khr::swapchain::NAME.as_ptr(),
                ash::ext::descriptor_indexing::NAME.as_ptr(),
            ];
            let memory_budget = available.iter().any(|extension| {
                CStr::from_ptr(extension.extension_name.as_ptr()) == ash::ext::memory_budget::NAME
            });
            if memory_budget {
                extensions.push(ash::ext::memory_budget::NAME.as_ptr());
            }
            if present_timing {
                extensions.extend(present_timing::EXTENSIONS.iter().map(|name| name.as_ptr()));
            }
            let mut indexing_features = vk::PhysicalDeviceDescriptorIndexingFeatures::default()
                .shader_storage_buffer_array_non_uniform_indexing(true);
            let features = vk::PhysicalDeviceFeatures::default().fragment_stores_and_atomics(true);
            let mut create_info = vk::DeviceCreateInfo::default()
                .queue_create_infos(&queues)
                .enabled_extension_names(&extensions)
                .enabled_features(&features);
            if present_timing {
                create_info = create_info.push_next(&mut timing_features);
            }
            create_info = create_info.push_next(&mut indexing_features);
            let device = surface
                .instance
                .create_device(physical, &create_info, None)?;
            let memory = surface
                .instance
                .get_physical_device_memory_properties(physical);
            let graphics_queue = device.get_device_queue(graphics_family, 0);
            let present_queue = device.get_device_queue(present_family, 0);
            let mut context = Self {
                device,
                physical,
                properties,
                memory,
                graphics_family,
                present_family,
                graphics_queue,
                present_queue,
                timestamp_bits,
                memory_budget,
                present_timing: None,
                surface,
            };
            if present_timing {
                context.present_timing = Some(present_timing::PresentTiming::load(
                    &context.surface.instance,
                    &context.device,
                )?);
            }
            Ok(Arc::new(context))
        }
    }
}
impl Drop for DeviceContext {
    fn drop(&mut self) {
        // SAFETY: All device resources retain this owner and have already dropped.
        unsafe {
            self.device.destroy_device(None);
        }
    }
}
struct Buffer {
    handle: vk::Buffer,
    memory: vk::DeviceMemory,
    mapped: *mut u8,
    size: usize,
    context: Arc<DeviceContext>,
}
#[derive(Clone, Copy)]
enum BufferMemory {
    Device,
    Upload,
    Readback,
}
fn buffer_memory_type(types: &[vk::MemoryType], allowed: u32, usage: BufferMemory) -> Option<u32> {
    let required = match usage {
        BufferMemory::Device => vk::MemoryPropertyFlags::DEVICE_LOCAL,
        BufferMemory::Upload | BufferMemory::Readback => {
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT
        }
    };
    let preferred = match usage {
        BufferMemory::Device | BufferMemory::Upload => vk::MemoryPropertyFlags::DEVICE_LOCAL,
        BufferMemory::Readback => vk::MemoryPropertyFlags::HOST_CACHED,
    };
    types
        .iter()
        .enumerate()
        .filter(|(i, t)| allowed & (1 << i) != 0 && t.property_flags.contains(required))
        .min_by_key(|(i, t)| (!t.property_flags.contains(preferred), *i))
        .map(|(i, _)| i as u32)
}
impl Buffer {
    fn descriptor(&self) -> vk::DescriptorBufferInfo {
        vk::DescriptorBufferInfo::default()
            .buffer(self.handle)
            .range(self.size as u64)
    }
    fn new(context: Arc<DeviceContext>, size: usize, usage: BufferMemory) -> Result<Self> {
        // SAFETY: Allocation, binding, and mapping use queried memory requirements.
        // This owner cleans up every successfully created handle on failure.
        unsafe {
            let handle = context.device.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(size as u64)
                    .usage(usage.usage_flags())
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )?;
            let mut buffer = Self {
                handle,
                memory: vk::DeviceMemory::null(),
                mapped: ptr::null_mut(),
                size,
                context,
            };
            let d = &buffer.context.device;
            let requirements = d.get_buffer_memory_requirements(handle);
            let memory_type = buffer_memory_type(
                &buffer.context.memory.memory_types
                    [..buffer.context.memory.memory_type_count as usize],
                requirements.memory_type_bits,
                usage,
            )
            .ok_or("No suitable Vulkan memory type")?;
            buffer.memory = d.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(memory_type),
                None,
            )?;
            d.bind_buffer_memory(handle, buffer.memory, 0)?;
            if !matches!(usage, BufferMemory::Device) {
                buffer.mapped = d
                    .map_memory(buffer.memory, 0, size as u64, vk::MemoryMapFlags::empty())?
                    .cast();
                ptr::write_bytes(buffer.mapped, 0, size);
            }
            Ok(buffer)
        }
    }
    fn write<T: GpuData>(&mut self, offset: usize, values: &[T]) {
        let bytes = bytes(values);
        assert!(!self.mapped.is_null() && offset <= self.size && bytes.len() <= self.size - offset);
        // SAFETY: Range checked above. Gpu only exposes uploads after its fence
        // signals, so no GPU operation accesses this mapping during the copy.
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), self.mapped.add(offset), bytes.len());
        }
    }
    fn words(&self, count: usize) -> Vec<u32> {
        assert!(!self.mapped.is_null() && count <= self.size / 4);
        // SAFETY: Vulkan mappings are aligned, the range is initialized and in
        // bounds, and the caller has waited for GPU completion.
        unsafe { std::slice::from_raw_parts(self.mapped.cast::<u32>(), count).to_vec() }
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: Gpu waits for device completion before releasing its buffers.
        unsafe {
            let d = &self.context.device;
            if !self.mapped.is_null() {
                d.unmap_memory(self.memory);
            }
            d.destroy_buffer(self.handle, None);
            d.free_memory(self.memory, None);
        }
    }
}
struct Shader {
    handle: vk::ShaderModule,
    context: Arc<DeviceContext>,
}
impl Shader {
    fn new(context: Arc<DeviceContext>, bytes: &[u8]) -> Result<Self> {
        let code = ash::util::read_spv(&mut std::io::Cursor::new(bytes))?;
        // SAFETY: read_spv supplies aligned SPIR-V words and checks the header.
        let handle = unsafe {
            context
                .device
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None)?
        };
        Ok(Self { handle, context })
    }
}
impl Drop for Shader {
    fn drop(&mut self) {
        unsafe {
            self.context.device.destroy_shader_module(self.handle, None);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Diagnostics {
    Disabled,
    Timing,
    Traversal,
}

struct GpuBuffers {
    table: Buffer,
    feedback: Buffer,
    jobs: Buffer,
    diagnostics: Buffer,
}

impl GpuBuffers {
    fn new(context: &Arc<DeviceContext>, capacity: usize) -> Result<Self> {
        Ok(Self {
            table: Buffer::new(
                context.clone(),
                capacity * size_of::<GpuPageEntry>(),
                BufferMemory::Upload,
            )?,
            feedback: Buffer::new(context.clone(), capacity * 4, BufferMemory::Readback)?,
            jobs: Buffer::new(
                context.clone(),
                JOB_CAPACITY * size_of::<GpuGenerationJob>()
                    + EDIT_CAPACITY * size_of::<GpuSparseEdit>(),
                BufferMemory::Upload,
            )?,
            diagnostics: Buffer::new(
                context.clone(),
                DIAGNOSTIC_WORDS * 4 + PAGE_BYTES,
                BufferMemory::Readback,
            )?,
        })
    }
}

pub struct Gpu {
    payload: payload_pool::PayloadPool,
    buffers: GpuBuffers,
    context: Arc<DeviceContext>,
    swap_loader: ash::khr::swapchain::Device,
    swapchain: vk::SwapchainKHR,
    views: Vec<vk::ImageView>,
    framebuffers: Vec<vk::Framebuffer>,
    finished: Vec<vk::Semaphore>,
    render_pass: vk::RenderPass,
    swapchain_format: vk::Format,
    pipeline_cache: vk::PipelineCache,
    graphics: vk::Pipeline,
    scene_layout: vk::PipelineLayout,
    compute: vk::Pipeline,
    requests: vk::Pipeline,
    request_cache: request_cache::RequestCache,
    compute_layout: vk::PipelineLayout,
    descriptor_layout: vk::DescriptorSetLayout,
    descriptor_pool: vk::DescriptorPool,
    descriptor_set: vk::DescriptorSet,
    command_pool: vk::CommandPool,
    command: vk::CommandBuffer,
    available: vk::Semaphore,
    fence: vk::Fence,
    queries: vk::QueryPool,
    present_time_domain: u64,
    pub extent: vk::Extent2D,
    pub capacity: usize,
    pub payload_slab_capacity: usize,
    pub job_budget: usize,
    mode: u32,
    diagnostics: Diagnostics,
    in_flight: bool,
    host_dirty: bool,
    growth: Option<growth::Growth>,
}
impl Gpu {
    pub fn new(surface: SurfaceContext, mode: u32, diagnostics: Diagnostics) -> Result<Self> {
        let context = DeviceContext::new(surface)?;
        let swap_loader =
            ash::khr::swapchain::Device::new(&context.surface.instance, &context.device);
        let heap = context.memory.memory_heaps[..context.memory.memory_heap_count as usize]
            .iter()
            .filter(|h| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
            .map(|h| h.size)
            .max()
            .unwrap_or(0);
        let payload_slab_capacity = ((heap / 64).clamp(PAGE_BYTES as u64, 256 * 1024 * 1024)
            / PAGE_BYTES as u64)
            .min(context.properties.limits.max_storage_buffer_range as u64 / PAGE_BYTES as u64)
            as usize;
        let capacity = (payload_slab_capacity * layout::PACKED_PAGES_PER_SLAB).min(
            context.properties.limits.max_storage_buffer_range as usize / size_of::<GpuPageEntry>(),
        );
        let job_budget = (capacity / 32)
            .clamp(64, JOB_CAPACITY)
            .min(capacity)
            .min(context.properties.limits.max_compute_work_group_count[2] as usize);
        let payload = payload_pool::PayloadPool::new(context.clone(), payload_slab_capacity)?;
        let buffers = GpuBuffers::new(&context, capacity)?;
        let mut gpu = Self {
            payload,
            buffers,
            context,
            swap_loader,
            swapchain: vk::SwapchainKHR::null(),
            views: Vec::new(),
            framebuffers: Vec::new(),
            finished: Vec::new(),
            render_pass: vk::RenderPass::null(),
            swapchain_format: vk::Format::UNDEFINED,
            pipeline_cache: vk::PipelineCache::null(),
            graphics: vk::Pipeline::null(),
            scene_layout: vk::PipelineLayout::null(),
            compute: vk::Pipeline::null(),
            requests: vk::Pipeline::null(),
            request_cache: request_cache::RequestCache::default(),
            compute_layout: vk::PipelineLayout::null(),
            descriptor_layout: vk::DescriptorSetLayout::null(),
            descriptor_pool: vk::DescriptorPool::null(),
            descriptor_set: vk::DescriptorSet::null(),
            command_pool: vk::CommandPool::null(),
            command: vk::CommandBuffer::null(),
            available: vk::Semaphore::null(),
            fence: vk::Fence::null(),
            queries: vk::QueryPool::null(),
            present_time_domain: 0,
            extent: vk::Extent2D::default(),
            capacity,
            payload_slab_capacity,
            job_budget,
            mode,
            diagnostics,
            in_flight: false,
            host_dirty: true,
            growth: None,
        };
        gpu.initialize()?;
        Ok(gpu)
    }
    pub fn residency_config(&self) -> ResidencyConfig {
        ResidencyConfig {
            resident_page_capacity: self.capacity,
            payload_slab_capacity: self.payload.slab_capacity(),
            request_capacity: self.capacity * 8,
        }
    }
    pub fn is_growing(&self) -> bool {
        self.growth.is_some()
    }
    pub fn begin_growth(&mut self) -> Result<()> {
        assert!(!self.in_flight && !self.is_growing());
        let target = growth::next_config(
            self.residency_config(),
            self.context.properties.limits.max_storage_buffer_range,
            self.payload.bank_count(),
        )
        .ok_or("Capacity growth denied: payload bank or metadata storage limit reached")?;
        self.growth = Some(growth::Growth::start(
            Arc::clone(&self.context),
            self.residency_config(),
            target,
            self.context.memory_budget,
        )?);
        Ok(())
    }
    /// Append storage only after the preceding submission's fence. The caller
    /// must upload the current table and render before consuming fresh feedback.
    pub fn poll_growth(&mut self) -> Result<bool> {
        assert!(!self.in_flight);
        let Some(growth) = self.growth.as_mut() else {
            return Ok(false);
        };
        match growth.poll_allocation() {
            Ok(false) => return Ok(false),
            Ok(true) => {}
            Err(error) => {
                self.growth = None;
                return Err(error);
            }
        }
        let growth::AllocatedAppend {
            bank,
            metadata,
            target,
        } = self.growth.take().unwrap().into_buffers()?;
        self.payload.append(bank)?;
        if let Some([table, feedback]) = metadata {
            self.buffers.table = table;
            self.buffers.feedback = feedback;
        }
        self.capacity = target.resident_page_capacity;
        self.payload_slab_capacity = target.payload_slab_capacity;
        self.update_buffer_descriptors();
        self.request_cache.invalidate();
        self.host_dirty = true;
        Ok(true)
    }
    fn update_buffer_descriptors(&self) {
        let banks = self.payload.descriptors();
        let table = [self.buffers.table.descriptor()];
        let feedback = [self.buffers.feedback.descriptor()];
        let jobs = [self.buffers.jobs.descriptor()];
        let diagnostics = [self.buffers.diagnostics.descriptor()];
        let starts = [self.payload.starts_descriptor()];
        let writes = [
            (0, &banks[..]),
            (1, &table[..]),
            (2, &feedback[..]),
            (3, &jobs[..]),
            (4, &diagnostics[..]),
            (9, &starts[..]),
        ]
        .map(|(binding, info)| {
            vk::WriteDescriptorSet::default()
                .dst_set(self.descriptor_set)
                .dst_binding(binding)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(info)
        });
        // SAFETY: No submission references this set while it is updated. Every
        // buffer range is live, storage-compatible, and owned by this Gpu.
        unsafe { self.context.device.update_descriptor_sets(&writes, &[]) };
    }
    fn initialize(&mut self) -> Result<()> {
        // SAFETY: All handles belong to the same device and remain owned by Gpu.
        unsafe {
            let d = &self.context.device;
            let stages = [
                vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE,
                vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE,
                vk::ShaderStageFlags::COMPUTE,
                vk::ShaderStageFlags::COMPUTE,
                vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE,
                vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE,
            ];
            let bindings: Vec<_> = [0, 1, 2, 3, 4, 9]
                .into_iter()
                .zip(stages)
                .map(|(binding, stages)| {
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(binding)
                        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                        .descriptor_count(if binding == 0 {
                            payload_pool::BANK_COUNT as u32
                        } else {
                            1
                        })
                        .stage_flags(stages)
                })
                .collect();
            self.descriptor_layout = d.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?;
            self.descriptor_pool = d.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(1)
                    .pool_sizes(&[vk::DescriptorPoolSize {
                        ty: vk::DescriptorType::STORAGE_BUFFER,
                        descriptor_count: 21,
                    }]),
                None,
            )?;
            self.descriptor_set = d.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(self.descriptor_pool)
                    .set_layouts(&[self.descriptor_layout]),
            )?[0];
            self.update_buffer_descriptors();
            self.compute_layout = d.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&[self.descriptor_layout])
                    .push_constant_ranges(&[vk::PushConstantRange {
                        stage_flags: vk::ShaderStageFlags::COMPUTE,
                        offset: 0,
                        size: 16,
                    }]),
                None,
            )?;
            self.scene_layout = d.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&[self.descriptor_layout])
                    .push_constant_ranges(&[vk::PushConstantRange {
                        stage_flags: vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE,
                        offset: 0,
                        size: 68,
                    }]),
                None,
            )?;
            self.pipeline_cache =
                d.create_pipeline_cache(&vk::PipelineCacheCreateInfo::default(), None)?;
            self.compute = self.create_generation_pipeline_from(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/page_build.comp.spv"
            )))?;
            self.requests = self.create_request_pipeline_from(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/page_requests.comp.spv"
            )))?;
            self.command_pool = d.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(self.context.graphics_family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            self.command = d.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(self.command_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?[0];
            self.available = d.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?;
            self.fence = d.create_fence(
                &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                None,
            )?;
            {
                if self.context.timestamp_bits == 0 {
                    return Err("Graphics queue has no timestamps for generation budgeting".into());
                }
                self.queries = d.create_query_pool(
                    &vk::QueryPoolCreateInfo::default()
                        .query_type(vk::QueryType::TIMESTAMP)
                        .query_count(4),
                    None,
                )?;
            }
            eprintln!(
                "Jord: {}, up to {} resident pages, {} MiB payload pool",
                CStr::from_ptr(self.context.properties.device_name.as_ptr()).to_string_lossy(),
                self.capacity,
                self.payload.byte_len() / (1024 * 1024)
            );
        }
        Ok(())
    }
    fn create_generation_pipeline_from(&self, shader_bytes: &[u8]) -> Result<vk::Pipeline> {
        let shader = Shader::new(self.context.clone(), shader_bytes)?;
        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(shader.handle)
            .name(c"main");
        // SAFETY: The module and generation layout belong to this device. On
        // failure, destroy any partial pipeline handles before returning.
        unsafe {
            let d = &self.context.device;
            match d.create_compute_pipelines(
                self.pipeline_cache,
                &[vk::ComputePipelineCreateInfo::default()
                    .stage(stage)
                    .layout(self.compute_layout)],
                None,
            ) {
                Ok(pipelines) => Ok(pipelines[0]),
                Err((pipelines, error)) => {
                    for pipeline in pipelines {
                        d.destroy_pipeline(pipeline, None);
                    }
                    Err(error.into())
                }
            }
        }
    }
    fn create_request_pipeline_from(&self, shader_bytes: &[u8]) -> Result<vk::Pipeline> {
        let shader = Shader::new(self.context.clone(), shader_bytes)?;
        let values = [self.mode];
        let entries = [vk::SpecializationMapEntry {
            constant_id: 0,
            offset: 0,
            size: 4,
        }];
        let specialization = vk::SpecializationInfo::default()
            .map_entries(&entries)
            .data(bytes(&values));
        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(shader.handle)
            .name(c"main")
            .specialization_info(&specialization);
        // SAFETY: The shader module and scene layout belong to this device.
        // Failed creation leaves any partial handles owned by this function.
        unsafe {
            let d = &self.context.device;
            match d.create_compute_pipelines(
                self.pipeline_cache,
                &[vk::ComputePipelineCreateInfo::default()
                    .stage(stage)
                    .layout(self.scene_layout)],
                None,
            ) {
                Ok(pipelines) => Ok(pipelines[0]),
                Err((pipelines, error)) => {
                    for pipeline in pipelines {
                        d.destroy_pipeline(pipeline, None);
                    }
                    Err(error.into())
                }
            }
        }
    }
    fn clear_swapchain_views(&mut self, keep_render_pass: bool) {
        // SAFETY: Caller waits for device idle. Null handles are valid to destroy.
        unsafe {
            let d = &self.context.device;
            for f in self.framebuffers.drain(..) {
                d.destroy_framebuffer(f, None);
            }
            for s in self.finished.drain(..) {
                d.destroy_semaphore(s, None);
            }
            if !keep_render_pass {
                d.destroy_pipeline(self.graphics, None);
                self.graphics = vk::Pipeline::null();
                d.destroy_render_pass(self.render_pass, None);
                self.render_pass = vk::RenderPass::null();
                self.swapchain_format = vk::Format::UNDEFINED;
            }
            for v in self.views.drain(..) {
                d.destroy_image_view(v, None);
            }
        }
    }
    fn clear_swapchain(&mut self) {
        self.clear_swapchain_views(false);
        // SAFETY: Caller waits for device idle. Null handles are valid to destroy.
        unsafe {
            self.swap_loader.destroy_swapchain(self.swapchain, None);
            self.swapchain = vk::SwapchainKHR::null();
        }
    }
    pub fn resize(&mut self, width: u32, height: u32) -> Result<bool> {
        if width == 0 || height == 0 {
            return Ok(false);
        }
        self.wait_idle()?;
        // SAFETY: The previous swapchain is idle. Query extent before tearing down
        // views so a zero-extent minimize leaves existing state intact.
        unsafe {
            let c = &self.context;
            let s = &c.surface;
            let caps = s
                .surface_loader
                .get_physical_device_surface_capabilities(c.physical, s.surface)?;
            let extent = if caps.current_extent.width != u32::MAX {
                caps.current_extent
            } else {
                vk::Extent2D {
                    width: width.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                    height: height
                        .clamp(caps.min_image_extent.height, caps.max_image_extent.height),
                }
            };
            if extent.width == 0 || extent.height == 0 {
                return Ok(false);
            }
            let formats = s
                .surface_loader
                .get_physical_device_surface_formats(c.physical, s.surface)?;
            let mut format = *formats
                .iter()
                .find(|f| {
                    f.format == vk::Format::B8G8R8A8_SRGB
                        && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
                })
                .or(formats.first())
                .ok_or("Surface has no formats")?;
            if format.format == vk::Format::UNDEFINED {
                format.format = vk::Format::B8G8R8A8_SRGB;
            }
            let mut count = caps.min_image_count + 1;
            if caps.max_image_count > 0 {
                count = count.min(caps.max_image_count);
            }
            let alpha = [
                vk::CompositeAlphaFlagsKHR::OPAQUE,
                vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::INHERIT,
            ]
            .into_iter()
            .find(|a| caps.supported_composite_alpha.contains(*a))
            .ok_or("Surface has no alpha mode")?;
            let current_transform = caps.current_transform;
            let reuse_pipeline = self.swapchain_format == format.format
                && self.render_pass != vk::RenderPass::null()
                && self.graphics != vk::Pipeline::null();
            self.clear_swapchain_views(reuse_pipeline);
            let c = &self.context;
            let s = &c.surface;
            let d = &c.device;
            let old_swapchain = self.swapchain;
            let families = [c.graphics_family, c.present_family];
            let mut info = vk::SwapchainCreateInfoKHR::default()
                .surface(s.surface)
                .min_image_count(count)
                .image_format(format.format)
                .image_color_space(format.color_space)
                .image_extent(extent)
                .image_array_layers(1)
                .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
                .pre_transform(current_transform)
                .composite_alpha(alpha)
                .present_mode(vk::PresentModeKHR::FIFO)
                .clipped(true)
                .old_swapchain(old_swapchain);
            if c.present_timing.is_some() {
                info.flags |= present_timing::SWAPCHAIN_FLAG;
            }
            if families[0] != families[1] {
                info = info
                    .image_sharing_mode(vk::SharingMode::CONCURRENT)
                    .queue_family_indices(&families);
            } else {
                info = info.image_sharing_mode(vk::SharingMode::EXCLUSIVE);
            }
            let created = self.swap_loader.create_swapchain(&info, None);
            // Passing old_swapchain retires it regardless of create_swapchain outcome.
            if old_swapchain != vk::SwapchainKHR::null() {
                self.swap_loader.destroy_swapchain(old_swapchain, None);
            }
            self.swapchain = match created {
                Ok(swapchain) => swapchain,
                Err(error) => {
                    self.swapchain = vk::SwapchainKHR::null();
                    return Err(error.into());
                }
            };
            self.extent = extent;
            if let Some(timing) = &c.present_timing {
                self.present_time_domain = timing.time_domain(d.handle(), self.swapchain)?;
            }
            for image in self.swap_loader.get_swapchain_images(self.swapchain)? {
                self.views.push(
                    d.create_image_view(
                        &vk::ImageViewCreateInfo::default()
                            .image(image)
                            .view_type(vk::ImageViewType::TYPE_2D)
                            .format(format.format)
                            .subresource_range(
                                vk::ImageSubresourceRange::default()
                                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                                    .level_count(1)
                                    .layer_count(1),
                            ),
                        None,
                    )?,
                );
                self.finished
                    .push(d.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?);
            }
            if !reuse_pipeline {
                // The fullscreen triangle writes every pixel without discard, so
                // DONT_CARE avoids a redundant full-framebuffer clear every frame.
                let attachments = [vk::AttachmentDescription::default()
                    .format(format.format)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .load_op(vk::AttachmentLoadOp::DONT_CARE)
                    .store_op(vk::AttachmentStoreOp::STORE)
                    .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                    .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                    .initial_layout(vk::ImageLayout::UNDEFINED)
                    .final_layout(vk::ImageLayout::PRESENT_SRC_KHR)];
                let colours = [vk::AttachmentReference {
                    attachment: 0,
                    layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                }];
                let subpasses = [vk::SubpassDescription::default()
                    .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                    .color_attachments(&colours)];
                let dependencies = [vk::SubpassDependency::default()
                    .src_subpass(vk::SUBPASS_EXTERNAL)
                    .dst_subpass(0)
                    .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                    .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                    .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)];
                self.render_pass = d.create_render_pass(
                    &vk::RenderPassCreateInfo::default()
                        .attachments(&attachments)
                        .subpasses(&subpasses)
                        .dependencies(&dependencies),
                    None,
                )?;
                self.swapchain_format = format.format;
            }
            for view in &self.views {
                self.framebuffers.push(
                    d.create_framebuffer(
                        &vk::FramebufferCreateInfo::default()
                            .render_pass(self.render_pass)
                            .attachments(&[*view])
                            .width(self.extent.width)
                            .height(self.extent.height)
                            .layers(1),
                        None,
                    )?,
                );
            }
        }
        if self.graphics == vk::Pipeline::null() {
            self.create_graphics_pipeline()?;
        }
        eprintln!(
            "Jord: presentation mode fifo, native {}x{}",
            self.extent.width, self.extent.height
        );
        Ok(true)
    }
    fn create_graphics_pipeline(&mut self) -> Result<()> {
        self.create_graphics_pipeline_from(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/scene.frag.spv"
        )))
    }
    fn create_graphics_pipeline_from(&mut self, fragment_bytes: &[u8]) -> Result<()> {
        let vertex = Shader::new(
            self.context.clone(),
            include_bytes!(concat!(env!("OUT_DIR"), "/scene.vert.spv")),
        )?;
        let fragment = Shader::new(self.context.clone(), fragment_bytes)?;
        let values = [
            self.mode,
            u32::from(self.diagnostics == Diagnostics::Traversal),
        ];
        let entries = [
            vk::SpecializationMapEntry {
                constant_id: 0,
                offset: 0,
                size: 4,
            },
            vk::SpecializationMapEntry {
                constant_id: 1,
                offset: 4,
                size: 4,
            },
        ];
        let specialization = vk::SpecializationInfo::default()
            .map_entries(&entries)
            .data(bytes(&values));
        let stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(vertex.handle)
                .name(c"main"),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(fragment.handle)
                .name(c"main")
                .specialization_info(&specialization),
        ];
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewport = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(vk::CullModeFlags::NONE)
            .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
            .line_width(1.0);
        let multisample = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let attachments = [vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(vk::ColorComponentFlags::RGBA)];
        let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
        let dynamics = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamics);
        let pipeline = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex_input)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&multisample)
            .color_blend_state(&blend)
            .dynamic_state(&dynamic)
            .layout(self.scene_layout)
            .render_pass(self.render_pass);
        // SAFETY: All referenced descriptors, shaders, and pipeline state live
        // through creation. Failed partial pipelines are destroyed explicitly.
        unsafe {
            self.graphics = match self.context.device.create_graphics_pipelines(
                self.pipeline_cache,
                &[pipeline],
                None,
            ) {
                Ok(p) => p[0],
                Err((pipelines, e)) => {
                    for p in pipelines {
                        self.context.device.destroy_pipeline(p, None);
                    }
                    return Err(e.into());
                }
            };
        }
        Ok(())
    }
    pub fn wait(&mut self, stop: &AtomicBool) -> Result<bool> {
        if !self.in_flight {
            return Ok(true);
        }
        loop {
            // SAFETY: Fence belongs to the single rendering queue submission.
            match unsafe {
                self.context
                    .device
                    .wait_for_fences(&[self.fence], true, 50_000_000)
            } {
                Ok(()) => {
                    self.in_flight = false;
                    return Ok(true);
                }
                Err(vk::Result::TIMEOUT) => {
                    if stop.load(Ordering::Relaxed) {
                        return Ok(false);
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    pub fn wait_idle(&mut self) -> Result<()> {
        // SAFETY: Only this rendering thread submits to either queue.
        unsafe {
            self.context.device.device_wait_idle()?;
        }
        self.in_flight = false;
        Ok(())
    }
    pub fn acquire(&self) -> Result<Acquire> {
        assert!(!self.in_flight);
        // SAFETY: The previous graphics fence has signaled, consuming available.
        match unsafe {
            self.swap_loader.acquire_next_image(
                self.swapchain,
                50_000_000,
                self.available,
                vk::Fence::null(),
            )
        } {
            Ok((index, suboptimal)) => Ok(Acquire::Image { index, suboptimal }),
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(Acquire::Resize),
            Err(vk::Result::TIMEOUT | vk::Result::NOT_READY) => Ok(Acquire::Timeout),
            Err(e) => Err(e.into()),
        }
    }
    pub fn feedback(&mut self, count: usize) -> Vec<u32> {
        assert!(!self.in_flight);
        // Request masks persist until their input parameters, table, or pool change.
        self.buffers.feedback.words(count)
    }
    #[cfg(test)]
    pub fn upload(
        &mut self,
        table: &[GpuPageEntry],
        jobs: &[GpuGenerationJob],
        edits: &[GpuSparseEdit],
    ) -> Result<()> {
        self.upload_ranges(table, None, jobs, edits)
    }
    /// Upload either the full `table` (`dirty_ranges == None`) or only the dirty
    /// index ranges of `table`, using sequential bulk writes into mapped memory.
    /// Time complexity: O(U + J + E) where `U` is uploaded table entries, `J = jobs.len()`, `E = edits.len()`.
    pub fn upload_ranges(
        &mut self,
        table: &[GpuPageEntry],
        dirty_ranges: Option<&[std::ops::Range<usize>]>,
        jobs: &[GpuGenerationJob],
        edits: &[GpuSparseEdit],
    ) -> Result<()> {
        assert!(!self.in_flight && jobs.len() <= JOB_CAPACITY && edits.len() <= EDIT_CAPACITY);
        assert!(table.len() <= self.capacity);
        assert!(!self.is_growing() || jobs.is_empty());
        let full_range = 0..table.len();
        let ranges: &[std::ops::Range<usize>] = match dirty_ranges {
            Some(ranges) => ranges,
            None if table.is_empty() => &[],
            None => std::slice::from_ref(&full_range),
        };
        let mut table_written = false;
        let single_bank_end = self.payload.single_bank_end_word();
        let mut needs_bank_rewrite = single_bank_end.is_none();
        // Validate payload bank ranges before mutating mapped GPU memory so a
        // failed upload leaves the previously uploaded buffers intact.
        for range in ranges {
            assert!(range.end <= table.len());
            if range.is_empty() {
                continue;
            }
            table_written = true;
            if let Some(end_word) = single_bank_end {
                for &source in &table[range.clone()] {
                    payload_pool::PayloadPool::validate_single_bank_entry(
                        end_word,
                        source.data[0],
                        source.data[2],
                    )?;
                    if source.data[2] & payload_pool::BANK_MASK != 0 {
                        needs_bank_rewrite = true;
                    }
                }
            } else {
                for &source in &table[range.clone()] {
                    self.payload.encode_flags(source.data[0], source.data[2])?;
                }
            }
        }
        let mut encoded_jobs = Vec::with_capacity(jobs.len());
        for &source in jobs {
            let mut job = source;
            if job.page[1] != INVALID_PAGE {
                job.page[0] = self
                    .payload
                    .encode_generation_flags(job.page[1], job.page[0])?;
            }
            encoded_jobs.push(job);
        }
        if table_written || !jobs.is_empty() || !edits.is_empty() {
            self.request_cache.invalidate();
            self.host_dirty = true;
        }
        // Upload mappings may be write-combined device memory: copy sequential
        // bursts instead of scattered per-entry writes or readbacks.
        for range in ranges {
            if range.is_empty() {
                continue;
            }
            if !needs_bank_rewrite {
                self.buffers.table.write(
                    range.start * size_of::<GpuPageEntry>(),
                    &table[range.clone()],
                );
            } else {
                let mut staging = [GpuPageEntry::default(); 256];
                let mut offset = range.start;
                for chunk in table[range.clone()].chunks(staging.len()) {
                    for (dst, &src) in staging[..chunk.len()].iter_mut().zip(chunk) {
                        let mut entry = src;
                        entry.data[2] = self.payload.encode_flags(entry.data[0], entry.data[2])?;
                        *dst = entry;
                    }
                    self.buffers
                        .table
                        .write(offset * size_of::<GpuPageEntry>(), &staging[..chunk.len()]);
                    offset += chunk.len();
                }
            }
        }
        if !encoded_jobs.is_empty() {
            self.buffers.jobs.write(0, &encoded_jobs);
        }
        if !edits.is_empty() {
            self.buffers
                .jobs
                .write(JOB_CAPACITY * size_of::<GpuGenerationJob>(), edits);
        }
        if self.diagnostics != Diagnostics::Disabled || self.mode == 6 {
            let mut counters = [0u32; DIAGNOSTIC_WORDS];
            counters[5] = 30;
            self.buffers.diagnostics.write(0, &counters);
            self.host_dirty = true;
        }
        Ok(())
    }
    pub fn diagnostics(&self) -> Result<(Vec<u32>, [f64; 3])> {
        assert!(!self.in_flight && self.diagnostics != Diagnostics::Disabled);
        Ok((
            self.buffers
                .diagnostics
                .words(DIAGNOSTIC_WORDS + PAGE_BYTES / 4),
            self.timings()?,
        ))
    }
    pub fn refresh_period(&self) -> Result<Option<std::time::Duration>> {
        self.context
            .present_timing
            .as_ref()
            .map_or(Ok(None), |timing| {
                timing.refresh_period(self.context.device.handle(), self.swapchain)
            })
    }
    /// Total elapsed GPU work, request completion, and generation completion,
    /// measured from frame start in milliseconds. Requests and drawing may overlap.
    pub fn timings(&self) -> Result<[f64; 3]> {
        assert!(!self.in_flight);
        let mut times = [0u64; 4];
        // SAFETY: Fence completion guarantees all four queries have finished.
        unsafe {
            self.context.device.get_query_pool_results(
                self.queries,
                0,
                &mut times,
                vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
            )?;
        }
        let mask = u64::MAX >> (64 - self.context.timestamp_bits);
        let scale = self.context.properties.limits.timestamp_period as f64 / 1_000_000.0;
        let elapsed = |end: u64| {
            let delta = end.wrapping_sub(times[0]) & mask;
            // Guard against signed clock skew wrapping near 2^timestamp_bits.
            if delta > (mask >> 1) {
                0.0
            } else {
                delta as f64 * scale
            }
        };
        Ok([elapsed(times[3]), elapsed(times[2]), elapsed(times[1])])
    }
    pub fn submit(
        &mut self,
        index: u32,
        build_count: usize,
        payload_moves: &[Vec<PayloadMove>],
        parameters: RenderParameters,
    ) -> Result<Submission> {
        assert!(!self.in_flight);
        assert!(!self.is_growing() || (build_count == 0 && payload_moves.is_empty()));
        let recording_start = std::time::Instant::now();
        if build_count > 0 || !payload_moves.is_empty() {
            self.request_cache.invalidate();
        }
        let dispatch_requests = self
            .request_cache
            .needs_dispatch(parameters, self.requests.as_raw());
        let request_groups = dispatch::request_groups(
            parameters.page_count,
            self.context.properties.limits.max_compute_work_group_count,
        )?;
        // SAFETY: All mapped uploads are complete. One command buffer and fence
        // serialize page writes and feedback reads. Presentation has one finished
        // semaphore per swapchain image to avoid reusing a pending present wait.
        unsafe {
            let d = &self.context.device;
            let command = self.command;
            d.reset_command_buffer(command, vk::CommandBufferResetFlags::empty())?;
            d.begin_command_buffer(command, &vk::CommandBufferBeginInfo::default())?;
            d.cmd_reset_query_pool(command, self.queries, 0, 4);
            d.cmd_write_timestamp(
                command,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                self.queries,
                0,
            );
            if self.host_dirty {
                let host = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::HOST_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
                d.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::HOST,
                    vk::PipelineStageFlags::COMPUTE_SHADER
                        | vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &host,
                    &[],
                    &[],
                );
                self.host_dirty = false;
            }
            let terrain_recording_start = std::time::Instant::now();
            let non_empty_batches: Vec<&[PayloadMove]> = payload_moves
                .iter()
                .map(Vec::as_slice)
                .filter(|b| !b.is_empty())
                .collect();
            let has_moves = !non_empty_batches.is_empty();
            if has_moves {
                let before = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(
                        vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE,
                    )];
                d.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::COMPUTE_SHADER
                        | vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &before,
                    &[],
                    &[],
                );
                let mut grouped: Vec<(vk::Buffer, vk::Buffer, Vec<vk::BufferCopy>)> = Vec::new();
                for (batch_idx, batch) in non_empty_batches.iter().enumerate() {
                    // Each allocator transaction selects all source slabs before
                    // choosing destinations, so regions in one batch never overlap.
                    grouped.clear();
                    for movement in *batch {
                        let (source, source_offset) = self
                            .payload
                            .resolve(movement.source_word, movement.word_count as usize)?;
                        let (destination, destination_offset) = self
                            .payload
                            .resolve(movement.destination_word, movement.word_count as usize)?;
                        let copy = vk::BufferCopy {
                            src_offset: source_offset,
                            dst_offset: destination_offset,
                            size: u64::from(movement.word_count) * 4,
                        };
                        if let Some((_, _, regions)) = grouped
                            .iter_mut()
                            .find(|(s, dst, _)| *s == source && *dst == destination)
                        {
                            regions.push(copy);
                        } else {
                            grouped.push((source, destination, vec![copy]));
                        }
                    }
                    for (source, destination, regions) in &grouped {
                        d.cmd_copy_buffer(command, *source, *destination, regions);
                    }
                    // A later transaction may move the destination of an earlier one.
                    // Skip the trailing TRANSFER->TRANSFER barrier on the final batch.
                    if batch_idx + 1 < non_empty_batches.len() {
                        let between = [vk::MemoryBarrier::default()
                            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                            .dst_access_mask(
                                vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE,
                            )];
                        d.cmd_pipeline_barrier(
                            command,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::DependencyFlags::empty(),
                            &between,
                            &[],
                            &[],
                        );
                    }
                }
                let after = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
                d.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::COMPUTE_SHADER
                        | vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &after,
                    &[],
                    &[],
                );
            }
            if build_count > 0 {
                d.cmd_bind_pipeline(command, vk::PipelineBindPoint::COMPUTE, self.compute);
                d.cmd_bind_descriptor_sets(
                    command,
                    vk::PipelineBindPoint::COMPUTE,
                    self.compute_layout,
                    0,
                    &[self.descriptor_set],
                    &[],
                );
                d.cmd_push_constants(
                    command,
                    self.compute_layout,
                    vk::ShaderStageFlags::COMPUTE,
                    0,
                    bytes(&[[0, self.capacity as u32, 0, 0]]),
                );
                d.cmd_dispatch(
                    command,
                    layout::HEIGHT_BOUNDS_EDGE as u32,
                    layout::HEIGHT_BOUNDS_EDGE as u32,
                    build_count as u32,
                );
                let barrier = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ)];
                d.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::PipelineStageFlags::COMPUTE_SHADER
                        | vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &barrier,
                    &[],
                    &[],
                );
            }
            d.cmd_write_timestamp(
                command,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                self.queries,
                1,
            );
            // Only drain generation consumers when generation or payload moves ran.
            if has_moves || build_count > 0 {
                d.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                    vk::PipelineStageFlags::COMPUTE_SHADER
                        | vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[],
                );
            }
            let ran_requests = dispatch_requests && parameters.page_count > 0;
            if ran_requests {
                d.cmd_bind_pipeline(command, vk::PipelineBindPoint::COMPUTE, self.requests);
                d.cmd_bind_descriptor_sets(
                    command,
                    vk::PipelineBindPoint::COMPUTE,
                    self.scene_layout,
                    0,
                    &[self.descriptor_set],
                    &[],
                );
                d.cmd_push_constants(
                    command,
                    self.scene_layout,
                    vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE,
                    0,
                    bytes(&[parameters]),
                );
                d.cmd_dispatch(
                    command,
                    request_groups[0],
                    request_groups[1],
                    request_groups[2],
                );
            }
            d.cmd_write_timestamp(
                command,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                self.queries,
                2,
            );
            let terrain_command_cpu_ms = terrain_recording_start.elapsed().as_secs_f64() * 1000.0;
            let area = vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: self.extent,
            };
            let begin = vk::RenderPassBeginInfo::default()
                .render_pass(self.render_pass)
                .framebuffer(self.framebuffers[index as usize])
                .render_area(area);
            d.cmd_begin_render_pass(command, &begin, vk::SubpassContents::INLINE);
            d.cmd_bind_pipeline(command, vk::PipelineBindPoint::GRAPHICS, self.graphics);
            d.cmd_bind_descriptor_sets(
                command,
                vk::PipelineBindPoint::GRAPHICS,
                self.scene_layout,
                0,
                &[self.descriptor_set],
                &[],
            );
            d.cmd_set_viewport(
                command,
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: self.extent.width as f32,
                    height: self.extent.height as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            d.cmd_set_scissor(command, 0, &[area]);
            d.cmd_push_constants(
                command,
                self.scene_layout,
                vk::ShaderStageFlags::FRAGMENT | vk::ShaderStageFlags::COMPUTE,
                0,
                bytes(&[parameters]),
            );
            d.cmd_draw(command, 3, 1, 0, 0);
            d.cmd_end_render_pass(command);
            if ran_requests
                || build_count > 0
                || self.diagnostics != Diagnostics::Disabled
                || self.mode == 6
            {
                let readback = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::HOST_READ)];
                d.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::COMPUTE_SHADER
                        | vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::PipelineStageFlags::HOST,
                    vk::DependencyFlags::empty(),
                    &readback,
                    &[],
                    &[],
                );
            }
            d.cmd_write_timestamp(
                command,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                self.queries,
                3,
            );
            d.end_command_buffer(command)?;
            d.reset_fences(&[self.fence])?;
            let wait = [self.available];
            let stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let commands = [command];
            let signal = [self.finished[index as usize]];
            d.queue_submit(
                self.context.graphics_queue,
                &[vk::SubmitInfo::default()
                    .wait_semaphores(&wait)
                    .wait_dst_stage_mask(&stages)
                    .command_buffers(&commands)
                    .signal_semaphores(&signal)],
                self.fence,
            )?;
            self.in_flight = true;
            if dispatch_requests {
                // Cache hits are only considered after this submission's fence
                // completes, as required by submit's !in_flight assertion.
                self.request_cache
                    .record(parameters, self.requests.as_raw());
            }
            let command_cpu_ms = recording_start.elapsed().as_secs_f64() * 1000.0;
            let timing = present_timing::PresentInfo::new(self.present_time_domain);
            let mut timings = present_timing::PresentInfos::new(&timing);
            let swapchains = [self.swapchain];
            let indices = [index];
            let mut present = vk::PresentInfoKHR::default()
                .wait_semaphores(&signal)
                .swapchains(&swapchains)
                .image_indices(&indices);
            if self.context.present_timing.is_some() {
                // Request refresh feedback without per-present history or target
                // times. Mesa's Wayland backend needs a timing request to obtain
                // wp_presentation feedback when present IDs are not used.
                present = present.push_next(&mut timings);
            }
            match self
                .swap_loader
                .queue_present(self.context.present_queue, &present)
            {
                Ok(suboptimal) => Ok(Submission {
                    suboptimal,
                    command_cpu_ms,
                    terrain_command_cpu_ms,
                }),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(Submission {
                    suboptimal: true,
                    command_cpu_ms,
                    terrain_command_cpu_ms,
                }),
                Err(e) => Err(e.into()),
            }
        }
    }
}
pub struct Submission {
    pub suboptimal: bool,
    /// CPU command recording and queue submission, excluding presentation waits.
    pub command_cpu_ms: f64,
    /// CPU recording of payload relocation, generation, and request commands.
    pub terrain_command_cpu_ms: f64,
}
pub enum Acquire {
    Image { index: u32, suboptimal: bool },
    Resize,
    Timeout,
}
impl Drop for Gpu {
    fn drop(&mut self) {
        let _ = self.wait_idle();
        self.clear_swapchain();
        // SAFETY: Device is idle or lost. Resources are destroyed before buffers
        // release their shared device owner, including partial initialization.
        unsafe {
            let d = &self.context.device;
            d.destroy_fence(self.fence, None);
            d.destroy_semaphore(self.available, None);
            d.destroy_query_pool(self.queries, None);
            d.destroy_command_pool(self.command_pool, None);
            d.destroy_pipeline(self.compute, None);
            d.destroy_pipeline(self.requests, None);
            d.destroy_pipeline_cache(self.pipeline_cache, None);
            d.destroy_pipeline_layout(self.compute_layout, None);
            d.destroy_pipeline_layout(self.scene_layout, None);
            d.destroy_descriptor_pool(self.descriptor_pool, None);
            d.destroy_descriptor_set_layout(self.descriptor_layout, None);
        }
    }
}

#[cfg(test)]
mod tests;
