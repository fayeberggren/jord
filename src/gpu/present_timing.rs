use super::*;
use std::{ffi::c_void, time::Duration};

// VK_EXT_present_timing revision 3 is newer than ash 0.38's generated bindings.
// These structures match Vulkan-Headers' vulkan_core.h.
pub(super) const EXTENSIONS: [&CStr; 3] = [
    c"VK_EXT_present_timing",
    c"VK_KHR_present_id2",
    c"VK_KHR_calibrated_timestamps",
];
pub(super) const SWAPCHAIN_FLAG: vk::SwapchainCreateFlagsKHR =
    vk::SwapchainCreateFlagsKHR::from_raw(0x200);

#[repr(C)]
pub(super) struct Features {
    s_type: vk::StructureType,
    p_next: *mut c_void,
    pub present_timing: vk::Bool32,
    present_at_absolute_time: vk::Bool32,
    present_at_relative_time: vk::Bool32,
}

#[repr(C)]
struct SurfaceCapabilities {
    s_type: vk::StructureType,
    p_next: *mut c_void,
    present_timing_supported: vk::Bool32,
    present_at_absolute_time_supported: vk::Bool32,
    present_at_relative_time_supported: vk::Bool32,
    present_stage_queries: vk::Flags,
}
impl Default for SurfaceCapabilities {
    fn default() -> Self {
        Self {
            s_type: vk::StructureType::from_raw(1_000_208_008),
            p_next: ptr::null_mut(),
            present_timing_supported: 0,
            present_at_absolute_time_supported: 0,
            present_at_relative_time_supported: 0,
            present_stage_queries: 0,
        }
    }
}
// SAFETY: SurfaceCapabilities matches VkPresentTimingSurfaceCapabilitiesEXT in
// Vulkan-Headers and extends VkSurfaceCapabilities2KHR.
unsafe impl vk::ExtendsSurfaceCapabilities2KHR for SurfaceCapabilities {}

pub(super) fn surface_supported(
    entry: &ash::Entry,
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
) -> Result<bool> {
    let loader = ash::khr::get_surface_capabilities2::Instance::new(entry, instance);
    let info = vk::PhysicalDeviceSurfaceInfo2KHR::default().surface(surface);
    let mut timing = SurfaceCapabilities::default();
    let mut caps = vk::SurfaceCapabilities2KHR::default().push_next(&mut timing);
    // SAFETY: Caller enabled VK_KHR_get_surface_capabilities2 and holds live
    // instance, physical device, and surface handles for the duration of the call.
    unsafe {
        loader.get_physical_device_surface_capabilities2(physical, &info, &mut caps)?;
    }
    Ok(timing.present_timing_supported != 0)
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn abi_matches_the_vulkan_headers() {
        assert_eq!(size_of::<Features>(), 32);
        assert_eq!(size_of::<SurfaceCapabilities>(), 32);
        assert_eq!(size_of::<PresentInfo>(), 48);
        assert_eq!(offset_of!(PresentInfo, target_time), 24);
        assert_eq!(size_of::<PresentInfos<'_>>(), 32);
        assert_eq!(size_of::<TimeDomains>(), 40);
        assert_eq!(size_of::<SwapchainTimingProperties>(), 32);
    }
}
impl Default for Features {
    fn default() -> Self {
        Self {
            s_type: vk::StructureType::from_raw(1_000_208_000),
            p_next: ptr::null_mut(),
            present_timing: 0,
            present_at_absolute_time: 0,
            present_at_relative_time: 0,
        }
    }
}
// SAFETY: Features has the Vulkan structure header and is specified to extend
// both query and device-create chains.
unsafe impl vk::ExtendsPhysicalDeviceFeatures2 for Features {}
unsafe impl vk::ExtendsDeviceCreateInfo for Features {}

#[repr(C)]
pub(super) struct PresentInfo {
    s_type: vk::StructureType,
    p_next: *const c_void,
    flags: vk::Flags,
    target_time: u64,
    time_domain_id: u64,
    present_stage_queries: vk::Flags,
    target_time_domain_present_stage: vk::Flags,
}
impl Default for PresentInfo {
    fn default() -> Self {
        Self {
            s_type: vk::StructureType::from_raw(1_000_208_004),
            p_next: ptr::null(),
            flags: 0,
            target_time: 0,
            time_domain_id: 0,
            present_stage_queries: 0,
            target_time_domain_present_stage: 0,
        }
    }
}
impl PresentInfo {
    pub fn new(time_domain_id: u64) -> Self {
        Self {
            time_domain_id,
            ..Self::default()
        }
    }
}

#[repr(C)]
pub(super) struct PresentInfos<'a> {
    s_type: vk::StructureType,
    p_next: *const c_void,
    swapchain_count: u32,
    infos: &'a PresentInfo,
}
impl<'a> PresentInfos<'a> {
    pub fn new(info: &'a PresentInfo) -> Self {
        Self {
            s_type: vk::StructureType::from_raw(1_000_208_003),
            p_next: ptr::null(),
            swapchain_count: 1,
            infos: info,
        }
    }
}
// SAFETY: The repr(C) structure has the specified Vulkan header and extends
// VkPresentInfoKHR. The reference keeps its one-element input alive.
unsafe impl vk::ExtendsPresentInfoKHR for PresentInfos<'_> {}

#[repr(C)]
struct SwapchainTimingProperties {
    s_type: vk::StructureType,
    p_next: *mut c_void,
    refresh_duration: u64,
    refresh_interval: u64,
}

type GetProperties = unsafe extern "system" fn(
    vk::Device,
    vk::SwapchainKHR,
    *mut SwapchainTimingProperties,
    *mut u64,
) -> vk::Result;

#[repr(C)]
struct TimeDomains {
    s_type: vk::StructureType,
    p_next: *mut c_void,
    count: u32,
    domains: *mut vk::TimeDomainKHR,
    ids: *mut u64,
}
type GetTimeDomains = unsafe extern "system" fn(
    vk::Device,
    vk::SwapchainKHR,
    *mut TimeDomains,
    *mut u64,
) -> vk::Result;

pub(super) struct PresentTiming {
    properties: GetProperties,
    domains: GetTimeDomains,
}

impl PresentTiming {
    pub fn load(instance: &ash::Instance, device: &ash::Device) -> Result<Self> {
        // SAFETY: The caller enabled this extension on the live device. The
        // function signature and repr(C) structure match Vulkan-Headers.
        unsafe {
            let address = instance
                .get_device_proc_addr(
                    device.handle(),
                    c"vkGetSwapchainTimingPropertiesEXT".as_ptr(),
                )
                .ok_or("Enabled present timing extension has no timing query")?;
            let domains = instance
                .get_device_proc_addr(
                    device.handle(),
                    c"vkGetSwapchainTimeDomainPropertiesEXT".as_ptr(),
                )
                .ok_or("Enabled present timing extension has no time domain query")?;
            Ok(Self {
                properties: std::mem::transmute::<unsafe extern "system" fn(), GetProperties>(
                    address,
                ),
                domains: std::mem::transmute::<unsafe extern "system" fn(), GetTimeDomains>(
                    domains,
                ),
            })
        }
    }

    pub fn refresh_period(
        &self,
        device: vk::Device,
        swapchain: vk::SwapchainKHR,
    ) -> Result<Option<Duration>> {
        let mut properties = SwapchainTimingProperties {
            s_type: vk::StructureType::from_raw(1_000_208_001),
            p_next: ptr::null_mut(),
            refresh_duration: 0,
            refresh_interval: 0,
        };
        // SAFETY: Only the render thread accesses its live swapchain; the output
        // structure remains valid for the call. This query needs no timing feature.
        let result =
            unsafe { (self.properties)(device, swapchain, &mut properties, ptr::null_mut()) };
        match result {
            vk::Result::SUCCESS => Ok((properties.refresh_duration > 0)
                .then(|| Duration::from_nanos(properties.refresh_duration))),
            vk::Result::NOT_READY => Ok(None),
            error => Err(error.into()),
        }
    }

    pub fn time_domain(&self, device: vk::Device, swapchain: vk::SwapchainKHR) -> Result<u64> {
        // Query-only refresh feedback still requires a real, previously queried
        // time-domain ID in VkPresentTimingInfoEXT, even with a zero target time.
        loop {
            let mut properties = TimeDomains {
                s_type: vk::StructureType::from_raw(1_000_208_002),
                p_next: ptr::null_mut(),
                count: 0,
                domains: ptr::null_mut(),
                ids: ptr::null_mut(),
            };
            // SAFETY: The live swapchain is render-thread owned, and all outputs
            // point to allocated arrays of the reported capacity during each call.
            unsafe {
                (self.domains)(device, swapchain, &mut properties, ptr::null_mut()).result()?;
                if properties.count == 0 {
                    return Err("Display timing has no time domain".into());
                }
                let mut ids = vec![0; properties.count as usize];
                let mut domains = vec![vk::TimeDomainKHR::DEVICE; properties.count as usize];
                properties.domains = domains.as_mut_ptr();
                properties.ids = ids.as_mut_ptr();
                let status = (self.domains)(device, swapchain, &mut properties, ptr::null_mut());
                if status == vk::Result::INCOMPLETE {
                    continue;
                }
                status.result()?;
                return ids
                    .first()
                    .copied()
                    .ok_or_else(|| "Display timing has no time domain".into());
            }
        }
    }
}
