use super::{
    Buffer, BufferMemory, DeviceContext, Result, buffer_memory_type, payload_pool::BANK_COUNT,
};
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

pub(super) struct AllocatedAppend {
    pub(super) bank: Buffer,
    pub(super) metadata: Option<[Buffer; 2]>,
    pub(super) target: ResidencyConfig,
}

#[derive(Debug, PartialEq, Eq)]
struct AppendPlan {
    bank_bytes: usize,
    metadata_bytes: Option<[usize; 2]>,
}

pub(super) const MAX_PAYLOAD_BANK_BYTES: usize = 1024 * 1024 * 1024;

pub(super) fn next_config(
    current: ResidencyConfig,
    storage_limit: u32,
    bank_count: usize,
) -> Option<ResidencyConfig> {
    if bank_count >= BANK_COUNT {
        return None;
    }
    let maximum_bank_slabs = (storage_limit as usize).min(MAX_PAYLOAD_BANK_BYTES) / PAGE_BYTES;
    let maximum_pool_slabs = u32::MAX as usize / layout::PAGE_WORD_COUNT;
    let additional_slabs = current
        .payload_slab_capacity
        .div_ceil(2)
        .max(1)
        .min(maximum_bank_slabs)
        .min(maximum_pool_slabs.checked_sub(current.payload_slab_capacity)?);
    if additional_slabs == 0 {
        return None;
    }
    let payload_slab_capacity = current
        .payload_slab_capacity
        .checked_add(additional_slabs)?;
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
    replacement_sizes(current, target, storage_limit).ok()?;
    Some(target)
}

enum State {
    Allocating(JoinHandle<Result<AllocatedAppend>>),
    Ready(AllocatedAppend),
    Failed,
}

pub(super) struct Growth {
    state: State,
}

impl Growth {
    pub(super) fn start(
        context: Arc<DeviceContext>,
        current: ResidencyConfig,
        target: ResidencyConfig,
        supports_budget: bool,
    ) -> Result<Self> {
        if !supports_budget {
            return Err("Capacity growth denied: VK_EXT_memory_budget is unavailable".into());
        }
        let plan = replacement_sizes(
            current,
            target,
            context.properties.limits.max_storage_buffer_range,
        )?;
        let allocation = thread::Builder::new()
            .name("jord-pool-allocation".into())
            .spawn(move || allocate(context, plan, target))?;
        Ok(Self {
            state: State::Allocating(allocation),
        })
    }

    pub(super) fn poll_allocation(&mut self) -> Result<bool> {
        match &self.state {
            State::Allocating(allocation) if !allocation.is_finished() => return Ok(false),
            State::Ready(_) => return Ok(true),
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
        self.state = State::Ready(replacement);
        Ok(true)
    }

    pub(super) fn into_buffers(mut self) -> Result<AllocatedAppend> {
        match std::mem::replace(&mut self.state, State::Failed) {
            State::Ready(replacement) => Ok(replacement),
            State::Allocating(allocation) => {
                let _ = allocation.join();
                Err("Capacity growth allocation is not ready".into())
            }
            State::Failed => Err("Capacity growth allocation has failed".into()),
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

fn replacement_sizes(
    current: ResidencyConfig,
    target: ResidencyConfig,
    storage_limit: u32,
) -> Result<AppendPlan> {
    if target.payload_slab_capacity <= current.payload_slab_capacity
        || target.resident_page_capacity < current.resident_page_capacity
        || target.request_capacity < current.request_capacity
    {
        return Err("Capacity growth denied: append cannot shrink existing capacities".into());
    }
    let sizes = [
        target
            .payload_slab_capacity
            .checked_sub(current.payload_slab_capacity)
            .and_then(|slabs| slabs.checked_mul(PAGE_BYTES)),
        target
            .resident_page_capacity
            .checked_mul(size_of::<GpuPageEntry>()),
        target.resident_page_capacity.checked_mul(size_of::<u32>()),
    ];
    let payload_units = target
        .payload_slab_capacity
        .checked_mul(layout::PACKED_PAGES_PER_SLAB);
    let minimum_requests = target.resident_page_capacity.checked_mul(8);
    let payload_words = target
        .payload_slab_capacity
        .checked_mul(layout::PAGE_WORD_COUNT);
    if payload_words.is_none_or(|words| words > u32::MAX as usize)
        || sizes[0].is_none_or(|bytes| bytes > MAX_PAYLOAD_BANK_BYTES)
        || u32::try_from(target.resident_page_capacity).is_err()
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
    let [bank_bytes, table_bytes, feedback_bytes] = sizes.map(Option::unwrap);
    Ok(AppendPlan {
        bank_bytes,
        metadata_bytes: (target.resident_page_capacity > current.resident_page_capacity)
            .then_some([table_bytes, feedback_bytes]),
    })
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

fn allocate(
    context: Arc<DeviceContext>,
    plan: AppendPlan,
    target: ResidencyConfig,
) -> Result<AllocatedAppend> {
    let mut pending = Vec::with_capacity(if plan.metadata_bytes.is_some() { 3 } else { 1 });
    pending.push(PendingBuffer::new(
        context.clone(),
        plan.bank_bytes,
        BufferMemory::Device,
    )?);
    if let Some([table_bytes, feedback_bytes]) = plan.metadata_bytes {
        pending.push(PendingBuffer::new(
            context.clone(),
            table_bytes,
            BufferMemory::Upload,
        )?);
        pending.push(PendingBuffer::new(
            context.clone(),
            feedback_bytes,
            BufferMemory::Readback,
        )?);
    }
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
    let mut buffers = Vec::with_capacity(pending.len());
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
    let mut buffers = buffers.into_iter();
    let bank = buffers.next().unwrap();
    let metadata = plan
        .metadata_bytes
        .map(|_| [buffers.next().unwrap(), buffers.next().unwrap()]);
    Ok(AllocatedAppend {
        bank,
        metadata,
        target,
    })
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
        let target = next_config(current, u32::MAX, 1).unwrap();
        assert_eq!(target.payload_slab_capacity, 1_536);
        assert_eq!(target.resident_page_capacity, 7_680);
        assert_eq!(target.request_capacity, 61_440);
        assert!(replacement_sizes(current, target, u32::MAX).is_ok());
        let tiny = next_config(
            ResidencyConfig {
                resident_page_capacity: 1,
                payload_slab_capacity: 1,
                request_capacity: 8,
            },
            u32::MAX,
            1,
        )
        .unwrap();
        assert_eq!(tiny.payload_slab_capacity, 2);
        assert_eq!(tiny.resident_page_capacity, 2);
        assert_eq!(tiny.request_capacity, 16);
    }

    #[test]
    fn next_config_clamps_the_appended_bank_without_shrinking_existing_storage() {
        let current = ResidencyConfig {
            resident_page_capacity: 20,
            payload_slab_capacity: 20,
            request_capacity: 1_000,
        };
        let limit = (7 * PAGE_BYTES) as u32;
        let target = next_config(current, limit, 1).unwrap();
        assert_eq!(target.payload_slab_capacity, 27);
        assert_eq!(target.resident_page_capacity, 30);
        assert_eq!(target.request_capacity, 1_000);
        assert_eq!(
            replacement_sizes(current, target, limit)
                .unwrap()
                .bank_bytes,
            7 * PAGE_BYTES
        );
        assert!(next_config(target, limit, 1).is_some());
        assert!(next_config(target, limit, BANK_COUNT).is_none());
        assert!(
            next_config(
                ResidencyConfig {
                    resident_page_capacity: usize::MAX,
                    ..current
                },
                u32::MAX,
                1,
            )
            .is_none()
        );
    }

    #[test]
    fn bank_append_accepts_more_than_four_gib_total_with_bounded_buffers() {
        let limit = 1024 * 1024 * 1024;
        let bank_slabs = limit as usize / PAGE_BYTES;
        let current = ResidencyConfig {
            resident_page_capacity: 1_000_000,
            payload_slab_capacity: 4 * bank_slabs,
            request_capacity: 8_000_000,
        };
        let target = next_config(current, limit, 4).expect("a fifth bank fits the layout");
        let added_bytes =
            (target.payload_slab_capacity - current.payload_slab_capacity) * PAGE_BYTES;
        assert_eq!(target.payload_slab_capacity, 5 * bank_slabs);
        assert!(added_bytes <= limit as usize);
        assert!(target.payload_slab_capacity as u64 * PAGE_BYTES as u64 > 4 * 1024 * 1024 * 1024);
        assert!(target.resident_page_capacity * size_of::<GpuPageEntry>() <= limit as usize);
        assert!(target.resident_page_capacity * 4 <= limit as usize);
        assert_eq!(target.resident_page_capacity, 1_500_000);
        assert_eq!(target.request_capacity, 12_000_000);
        let plan = replacement_sizes(current, target, limit).unwrap();
        assert_eq!(
            plan,
            AppendPlan {
                bank_bytes: added_bytes,
                metadata_bytes: Some([1_500_000 * size_of::<GpuPageEntry>(), 6_000_000]),
            },
        );
    }

    #[test]
    fn bank_append_preserves_existing_metadata_when_logical_capacity_is_unchanged() {
        let limit = (7 * PAGE_BYTES) as u32;
        let capacity = limit as usize / size_of::<GpuPageEntry>();
        let current = ResidencyConfig {
            resident_page_capacity: capacity,
            payload_slab_capacity: 20,
            request_capacity: capacity * 8,
        };
        let target = next_config(current, limit, 1).unwrap();
        assert_eq!(
            target.resident_page_capacity,
            current.resident_page_capacity
        );
        assert_eq!(target.request_capacity, current.request_capacity);
        assert!(target.payload_slab_capacity > current.payload_slab_capacity);
        assert_eq!(
            replacement_sizes(current, target, limit).unwrap(),
            AppendPlan {
                bank_bytes: 7 * PAGE_BYTES,
                metadata_bytes: None,
            },
        );
    }

    #[test]
    fn bank_append_rejects_full_descriptor_arrays() {
        let current = ResidencyConfig {
            resident_page_capacity: 10,
            payload_slab_capacity: 2,
            request_capacity: 80,
        };
        for count in [16, 17, usize::MAX] {
            assert!(next_config(current, u32::MAX, count).is_none());
        }
    }

    #[test]
    fn bank_append_clamps_the_total_word_offset_and_then_stops() {
        let maximum_slabs = u32::MAX as usize / (PAGE_BYTES / 4);
        let current = ResidencyConfig {
            resident_page_capacity: 1_000_000,
            payload_slab_capacity: maximum_slabs - 1,
            request_capacity: 8_000_000,
        };
        let target = next_config(current, u32::MAX, 15).expect("the last whole slab fits");
        assert_eq!(target.payload_slab_capacity, maximum_slabs);
        assert!(target.payload_slab_capacity * (PAGE_BYTES / 4) <= u32::MAX as usize);
        assert!(next_config(target, u32::MAX, 15).is_none());
    }

    #[test]
    fn bank_append_rejects_overflow_and_never_shrinks_existing_capacities() {
        let current = ResidencyConfig {
            resident_page_capacity: 10,
            payload_slab_capacity: 2,
            request_capacity: 1_000,
        };
        let target = next_config(current, u32::MAX, 1).unwrap();
        assert!(target.resident_page_capacity >= current.resident_page_capacity);
        assert!(target.payload_slab_capacity > current.payload_slab_capacity);
        assert_eq!(target.request_capacity, current.request_capacity);
        for invalid in [
            ResidencyConfig {
                payload_slab_capacity: usize::MAX,
                ..current
            },
            ResidencyConfig {
                resident_page_capacity: usize::MAX,
                ..current
            },
        ] {
            assert!(next_config(invalid, u32::MAX, 1).is_none());
        }
        assert!(next_config(current, size_of::<GpuPageEntry>() as u32, 1).is_none());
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
        let current = ResidencyConfig {
            resident_page_capacity: 4,
            payload_slab_capacity: 1,
            request_capacity: 32,
        };
        let plan = replacement_sizes(current, target, u32::MAX).unwrap();
        assert_eq!(
            plan,
            AppendPlan {
                bank_bytes: PAGE_BYTES,
                metadata_bytes: Some([8 * size_of::<GpuPageEntry>(), 32]),
            },
        );
        assert!(replacement_sizes(current, target, 31).is_err());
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
            ResidencyConfig {
                payload_slab_capacity: current.payload_slab_capacity
                    + MAX_PAYLOAD_BANK_BYTES / PAGE_BYTES
                    + 1,
                ..target
            },
        ] {
            assert!(replacement_sizes(current, invalid, u32::MAX).is_err());
        }
        assert!(
            replacement_sizes(
                current,
                ResidencyConfig {
                    payload_slab_capacity: usize::MAX,
                    ..target
                },
                u32::MAX
            )
            .is_err()
        );
        for invalid in [
            current,
            ResidencyConfig {
                resident_page_capacity: current.resident_page_capacity - 1,
                ..target
            },
            ResidencyConfig {
                request_capacity: current.request_capacity - 1,
                ..target
            },
        ] {
            assert!(replacement_sizes(current, invalid, u32::MAX).is_err());
        }
    }
}
