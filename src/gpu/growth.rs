use super::{Buffer, BufferMemory, DeviceContext, Result, buffer_memory_type};
use crate::{
    gpu_data::{GpuPageEntry, PAGE_BYTES, layout},
    residency::ResidencyConfig,
};
use ash::vk;
use std::{
    ptr,
    sync::Arc,
    thread::{self, JoinHandle},
};

impl BufferMemory {
    pub(super) fn usage_flags(self) -> vk::BufferUsageFlags {
        vk::BufferUsageFlags::STORAGE_BUFFER
            | match self {
                Self::Device => {
                    vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST
                }
                Self::Readback => vk::BufferUsageFlags::TRANSFER_DST,
                Self::Upload => vk::BufferUsageFlags::empty(),
            }
    }
}

// SAFETY: Buffer uniquely owns its allocation and mapping. Moving it transfers
// that ownership without sharing mapped access. Allocation workers never submit
// GPU work; the rendering owner must complete GPU access before dropping a Buffer.
// DeviceContext remains alive through Arc. Buffer is deliberately not Sync.
unsafe impl Send for Buffer {}

type Replacement = ([Buffer; 3], ResidencyConfig);

pub(super) fn next_config(current: ResidencyConfig, storage_limit: u32) -> Option<ResidencyConfig> {
    let maximum_slabs = storage_limit as usize / PAGE_BYTES;
    if current.payload_slab_capacity >= maximum_slabs {
        return None;
    }
    let payload_slab_capacity = current
        .payload_slab_capacity
        .checked_add(current.payload_slab_capacity.div_ceil(2).max(1))?
        .min(maximum_slabs);
    let resident_page_capacity = current
        .resident_page_capacity
        .checked_add(current.resident_page_capacity.div_ceil(2).max(1))?
        .min(storage_limit as usize / size_of::<GpuPageEntry>())
        .min(payload_slab_capacity.checked_mul(layout::PACKED_PAGES_PER_SLAB)?);
    if resident_page_capacity < current.resident_page_capacity {
        return None;
    }
    let target = ResidencyConfig {
        resident_page_capacity,
        payload_slab_capacity,
        request_capacity: current
            .request_capacity
            .max(resident_page_capacity.checked_mul(8)?),
    };
    replacement_sizes(target, storage_limit).ok()?;
    Some(target)
}

enum State {
    Allocating(JoinHandle<Result<Replacement>>),
    Copying {
        replacement: Replacement,
        progress: CopyProgress,
    },
    Failed,
}

pub(super) struct Growth {
    state: State,
    old_pool_bytes: usize,
}

impl Growth {
    /// `old_pool_bytes` must be the active payload buffer's valid byte size.
    /// The caller retains that buffer until every reserved copy has completed.
    pub(super) fn start(
        context: Arc<DeviceContext>,
        old_pool_bytes: usize,
        target: ResidencyConfig,
        supports_budget: bool,
    ) -> Result<Self> {
        if !supports_budget {
            return Err("Capacity growth denied: VK_EXT_memory_budget is unavailable".into());
        }
        let sizes = replacement_sizes(target, context.properties.limits.max_storage_buffer_range)?;
        if old_pool_bytes == 0 || !old_pool_bytes.is_multiple_of(4) || sizes[0] <= old_pool_bytes {
            return Err(
                "Capacity growth denied: replacement pool must grow the aligned old pool".into(),
            );
        }
        let allocation = thread::Builder::new()
            .name("jord-pool-allocation".into())
            .spawn(move || allocate(context, sizes).map(|buffers| (buffers, target)))?;
        Ok(Self {
            state: State::Allocating(allocation),
            old_pool_bytes,
        })
    }

    pub(super) fn poll_allocation(&mut self) -> Result<bool> {
        match &self.state {
            State::Allocating(allocation) if !allocation.is_finished() => return Ok(false),
            State::Copying { .. } => return Ok(true),
            State::Failed => return Err("Capacity growth allocation has failed".into()),
            State::Allocating(_) => {}
        }
        let State::Allocating(allocation) = std::mem::replace(&mut self.state, State::Failed)
        else {
            unreachable!();
        };
        let replacement = allocation
            .join()
            .map_err(|_| "Capacity growth allocation worker panicked")??;
        self.state = State::Copying {
            replacement,
            progress: CopyProgress::new(self.old_pool_bytes),
        };
        Ok(true)
    }

    /// Reserve one copy. Complete it only after the containing submission's fence.
    /// A pending copy keeps the replacement allocation in GPU use: do not drop
    /// this Growth, including on a submission error, until that use has ended.
    pub(super) fn copy_region(
        &mut self,
        maximum_bytes: usize,
    ) -> Option<(vk::Buffer, vk::BufferCopy)> {
        let State::Copying {
            replacement,
            progress,
        } = &mut self.state
        else {
            return None;
        };
        progress
            .reserve(maximum_bytes)
            .map(|region| (replacement.0[0].handle, region))
    }

    pub(super) fn complete_copy(&mut self, bytes: usize) -> Result<()> {
        let State::Copying { progress, .. } = &mut self.state else {
            return Err("Capacity growth copy has not started".into());
        };
        progress.complete(bytes)
    }

    pub(super) fn is_complete(&self) -> bool {
        matches!(&self.state, State::Copying { progress, .. } if progress.is_complete())
    }

    /// The caller must have acknowledged the final copy after its fence signaled.
    pub(super) fn into_buffers(mut self) -> Result<Replacement> {
        match std::mem::replace(&mut self.state, State::Failed) {
            State::Copying {
                replacement,
                progress,
            } if progress.is_complete() => Ok(replacement),
            _ => Err("Capacity growth copy is incomplete".into()),
        }
    }
}

impl Drop for Growth {
    fn drop(&mut self) {
        // Allocation retains the Vulkan instance and its native window surface.
        // Join before the rendering owner returns and GLFW tears that window down.
        if let State::Allocating(allocation) = std::mem::replace(&mut self.state, State::Failed) {
            let _ = allocation.join();
        }
    }
}

struct CopyProgress {
    total: usize,
    completed: usize,
    pending: Option<vk::BufferCopy>,
}

impl CopyProgress {
    fn new(total: usize) -> Self {
        assert!(total > 0 && total.is_multiple_of(4));
        Self {
            total,
            completed: 0,
            pending: None,
        }
    }

    fn reserve(&mut self, maximum_bytes: usize) -> Option<vk::BufferCopy> {
        if self.pending.is_some() || self.is_complete() {
            return None;
        }
        let bytes = (maximum_bytes - maximum_bytes % 4).min(self.total - self.completed);
        if bytes == 0 {
            return None;
        }
        let region = vk::BufferCopy {
            src_offset: self.completed as u64,
            dst_offset: self.completed as u64,
            size: bytes as u64,
        };
        self.pending = Some(region);
        Some(region)
    }

    fn complete(&mut self, bytes: usize) -> Result<()> {
        let region = self.pending.ok_or("Capacity growth has no pending copy")?;
        if bytes as u64 != region.size {
            return Err("Capacity growth copy completion size differs from its reservation".into());
        }
        self.completed += bytes;
        self.pending = None;
        Ok(())
    }

    fn is_complete(&self) -> bool {
        self.completed == self.total && self.pending.is_none()
    }
}

fn replacement_sizes(target: ResidencyConfig, storage_limit: u32) -> Result<[usize; 3]> {
    let sizes = [
        target.payload_slab_capacity.checked_mul(PAGE_BYTES),
        target
            .resident_page_capacity
            .checked_mul(size_of::<GpuPageEntry>()),
        target.resident_page_capacity.checked_mul(size_of::<u32>()),
    ];
    let payload_units = target
        .payload_slab_capacity
        .checked_mul(layout::PACKED_PAGES_PER_SLAB);
    let minimum_requests = target.resident_page_capacity.checked_mul(8);
    if u32::try_from(target.resident_page_capacity).is_err()
        || minimum_requests.is_none_or(|minimum| target.request_capacity < minimum)
        || payload_units.is_none_or(|units| target.resident_page_capacity > units)
        || sizes
            .iter()
            .any(|size| size.is_none_or(|size| size == 0 || size as u64 > storage_limit as u64))
    {
        return Err(
            "Capacity growth denied: target exceeds the current storage-buffer layout".into(),
        );
    }
    Ok(sizes.map(Option::unwrap))
}

struct PendingBuffer {
    buffer: Buffer,
    requirements: vk::MemoryRequirements,
    memory_type: u32,
    usage: BufferMemory,
}

impl PendingBuffer {
    fn new(context: Arc<DeviceContext>, size: usize, usage: BufferMemory) -> Result<Self> {
        // SAFETY: This unbound handle remains uniquely owned by Buffer, including
        // on every error path. It is never published to descriptors or queues.
        let handle = unsafe {
            context.device.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(size as u64)
                    .usage(usage.usage_flags())
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )?
        };
        let buffer = Buffer {
            handle,
            memory: vk::DeviceMemory::null(),
            mapped: ptr::null_mut(),
            size,
            context,
        };
        // SAFETY: The handle belongs to the live device held by buffer.context.
        let requirements = unsafe { buffer.context.device.get_buffer_memory_requirements(handle) };
        let memory_type = buffer_memory_type(
            &buffer.context.memory.memory_types[..buffer.context.memory.memory_type_count as usize],
            requirements.memory_type_bits,
            usage,
        )
        .ok_or("Capacity growth denied: no suitable memory type for a replacement buffer")?;
        Ok(Self {
            buffer,
            requirements,
            memory_type,
            usage,
        })
    }

    fn allocate(mut self) -> Result<Buffer> {
        // SAFETY: Budget checks use this exact handle's requirements and selected
        // type. Buffer owns all partial allocation/binding/mapping state and frees
        // it on failure. The initialized mapping is not shared with another thread.
        unsafe {
            let d = &self.buffer.context.device;
            self.buffer.memory = d.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(self.requirements.size)
                    .memory_type_index(self.memory_type),
                None,
            )?;
            d.bind_buffer_memory(self.buffer.handle, self.buffer.memory, 0)?;
            if !matches!(self.usage, BufferMemory::Device) {
                self.buffer.mapped = d
                    .map_memory(
                        self.buffer.memory,
                        0,
                        self.buffer.size as u64,
                        vk::MemoryMapFlags::empty(),
                    )?
                    .cast();
                ptr::write_bytes(self.buffer.mapped, 0, self.buffer.size);
            }
        }
        Ok(self.buffer)
    }
}

fn heap_fits(budget: u64, usage: u64, replacement_bytes: u64) -> bool {
    budget > 0
        && usage
            .checked_add(replacement_bytes)
            .is_some_and(|total| total <= budget - budget.div_ceil(10))
}

fn allocate(context: Arc<DeviceContext>, sizes: [usize; 3]) -> Result<[Buffer; 3]> {
    let pending = [
        PendingBuffer::new(context.clone(), sizes[0], BufferMemory::Device)?,
        PendingBuffer::new(context.clone(), sizes[1], BufferMemory::Upload)?,
        PendingBuffer::new(context.clone(), sizes[2], BufferMemory::Readback)?,
    ];
    let mut maintenance = vk::PhysicalDeviceMaintenance3Properties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut maintenance);
    // SAFETY: Vulkan 1.1 provides this properties query; the output chain lives
    // through the call and the worker retains the instance and physical device.
    unsafe {
        context
            .surface
            .instance
            .get_physical_device_properties2(context.physical, &mut properties)
    };
    let mut planned = [0u64; vk::MAX_MEMORY_HEAPS];
    for buffer in &pending {
        if buffer.requirements.size > maintenance.max_memory_allocation_size {
            return Err(
                "Capacity growth denied: replacement exceeds the device allocation-size limit"
                    .into(),
            );
        }
        let heap = context.memory.memory_types[buffer.memory_type as usize].heap_index as usize;
        planned[heap] = planned[heap]
            .checked_add(buffer.requirements.size)
            .ok_or("Capacity growth denied: heap allocation size overflow")?;
    }
    let query = || {
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
        // SAFETY: start rejected unsupported VK_EXT_memory_budget. No memory
        // object or queue is modified; this queries current per-process usage.
        unsafe {
            context
                .surface
                .instance
                .get_physical_device_memory_properties2(context.physical, &mut properties)
        };
        budget
    };
    let initial = query();
    let mut allocated = [0u64; vk::MAX_MEMORY_HEAPS];
    let mut buffers = Vec::with_capacity(3);
    for buffer in pending {
        let current = query();
        for heap in 0..context.memory.memory_heap_count as usize {
            if planned[heap] == 0 {
                continue;
            }
            // The old active buffers are already included in heapUsage. Retain
            // our own allocations as well if the driver's estimate updates late.
            let usage = current.heap_usage[heap]
                .max(initial.heap_usage[heap].saturating_add(allocated[heap]));
            if !heap_fits(
                current.heap_budget[heap],
                usage,
                planned[heap] - allocated[heap],
            ) {
                return Err("Capacity growth denied: replacement buffers exceed 90% of the current heap budget".into());
            }
        }
        let heap = context.memory.memory_types[buffer.memory_type as usize].heap_index as usize;
        let size = buffer.requirements.size;
        buffers.push(buffer.allocate()?);
        allocated[heap] += size;
    }
    Ok(buffers.try_into().unwrap_or_else(|_| unreachable!()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_waits_for_allocation_cleanup_before_releasing_the_surface_owner() {
        use std::{sync::mpsc, time::Duration};
        let (release, allocation) = mpsc::channel();
        let worker = thread::spawn(move || {
            allocation.recv().unwrap();
            Err("Controlled allocation failure".into())
        });
        let growth = Growth {
            state: State::Allocating(worker),
            old_pool_bytes: 4,
        };
        let (started, waiting) = mpsc::channel();
        let (finished, result) = mpsc::channel();
        let shutdown = thread::spawn(move || {
            started.send(()).unwrap();
            drop(growth);
            finished.send(()).unwrap();
        });
        waiting.recv().unwrap();
        let early = result.recv_timeout(Duration::from_millis(20));
        release.send(()).unwrap();
        shutdown.join().unwrap();
        assert!(matches!(early, Err(mpsc::RecvTimeoutError::Timeout)));
        result.recv_timeout(Duration::from_secs(1)).unwrap();
    }

    #[test]
    fn next_config_grows_initial_capacities_and_the_request_producer_bound() {
        let current = ResidencyConfig {
            resident_page_capacity: 5_120,
            payload_slab_capacity: 1_024,
            request_capacity: 40_960,
        };
        let target = next_config(current, u32::MAX).unwrap();
        assert_eq!(target.payload_slab_capacity, 1_536);
        assert_eq!(target.resident_page_capacity, 7_680);
        assert_eq!(target.request_capacity, 61_440);
        assert!(replacement_sizes(target, u32::MAX).is_ok());
        let tiny = next_config(
            ResidencyConfig {
                resident_page_capacity: 1,
                payload_slab_capacity: 1,
                request_capacity: 8,
            },
            u32::MAX,
        )
        .unwrap();
        assert_eq!(tiny.payload_slab_capacity, 2);
        assert_eq!(tiny.resident_page_capacity, 2);
        assert_eq!(tiny.request_capacity, 16);
    }

    #[test]
    fn next_config_clamps_near_the_payload_ceiling_without_shrinking() {
        let current = ResidencyConfig {
            resident_page_capacity: 6 * layout::PACKED_PAGES_PER_SLAB,
            payload_slab_capacity: 6,
            request_capacity: 1_000,
        };
        let limit = (7 * PAGE_BYTES) as u32;
        let target = next_config(current, limit).unwrap();
        assert_eq!(target.payload_slab_capacity, 7);
        assert_eq!(
            target.resident_page_capacity,
            7 * layout::PACKED_PAGES_PER_SLAB
        );
        assert_eq!(target.request_capacity, 1_000);
        assert!(replacement_sizes(target, limit).is_ok());
        assert!(next_config(target, limit).is_none());
        assert!(next_config(current, (5 * PAGE_BYTES) as u32).is_none());
        assert!(
            next_config(
                ResidencyConfig {
                    resident_page_capacity: usize::MAX,
                    ..current
                },
                u32::MAX,
            )
            .is_none()
        );
    }

    #[test]
    fn copy_progress_only_advances_after_the_exact_reserved_completion() {
        let mut progress = CopyProgress::new(20);
        assert!(progress.reserve(3).is_none());
        let first = progress.reserve(11).unwrap();
        assert_eq!((first.src_offset, first.dst_offset, first.size), (0, 0, 8));
        assert!(progress.reserve(8).is_none());
        assert!(progress.complete(4).is_err());
        assert!(progress.reserve(8).is_none());
        assert!(!progress.is_complete());
        progress.complete(8).unwrap();
        let second = progress.reserve(8).unwrap();
        assert_eq!(
            (second.src_offset, second.dst_offset, second.size),
            (8, 8, 8)
        );
        progress.complete(8).unwrap();
        let final_region = progress.reserve(8).unwrap();
        assert_eq!(
            (
                final_region.src_offset,
                final_region.dst_offset,
                final_region.size
            ),
            (16, 16, 4)
        );
        assert!(!progress.is_complete());
        progress.complete(4).unwrap();
        assert!(progress.is_complete());
        assert!(progress.reserve(8).is_none());
        assert!(progress.complete(4).is_err());
    }

    #[test]
    fn heap_budget_preserves_the_margin_with_old_and_new_allocations_live() {
        assert!(heap_fits(1000, 400, 500));
        assert!(!heap_fits(1000, 400, 501));
        assert!(!heap_fits(0, 0, 0));
        assert!(!heap_fits(u64::MAX, u64::MAX - 1, 2));
        assert!(heap_fits(101, 40, 50));
        assert!(!heap_fits(101, 40, 51));
    }

    #[test]
    fn replacement_layout_rejects_storage_limits_and_integer_overflow() {
        let target = ResidencyConfig {
            resident_page_capacity: 8,
            payload_slab_capacity: 2,
            request_capacity: 64,
        };
        let sizes = replacement_sizes(target, u32::MAX).unwrap();
        assert_eq!(sizes, [2 * PAGE_BYTES, 8 * size_of::<GpuPageEntry>(), 32]);
        assert!(replacement_sizes(target, 31).is_err());
        for invalid in [
            ResidencyConfig {
                resident_page_capacity: 0,
                ..target
            },
            ResidencyConfig {
                resident_page_capacity: layout::PACKED_PAGES_PER_SLAB * 2 + 1,
                ..target
            },
            ResidencyConfig {
                request_capacity: 0,
                ..target
            },
            ResidencyConfig {
                request_capacity: 63,
                ..target
            },
        ] {
            assert!(replacement_sizes(invalid, u32::MAX).is_err());
        }
        assert!(
            replacement_sizes(
                ResidencyConfig {
                    payload_slab_capacity: usize::MAX,
                    ..target
                },
                u32::MAX
            )
            .is_err()
        );
    }
}
