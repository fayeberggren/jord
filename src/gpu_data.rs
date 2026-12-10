pub const INVALID_PAGE: u32 = u32::MAX;
pub mod layout {
    include!(concat!(env!("OUT_DIR"), "/page_layout.rs"));
}
pub const PAGE_BYTES: usize = layout::PAGE_WORD_COUNT * 4;
pub const JOB_CAPACITY: usize = layout::PAGE_GENERATION_JOB_CAPACITY;
pub const EDIT_CAPACITY: usize = 8192;
pub const HEIGHT_GRID_EDGE: usize = layout::HEIGHT_GRID_EDGE;
pub const HEIGHT_GRID_SAMPLES: usize = layout::HEIGHT_GRID_SAMPLE_COUNT;
pub const DIAGNOSTIC_WORDS: usize = 12;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct RenderParameters {
    pub camera_position: [f32; 4],
    pub camera_yaw_radians: f32,
    pub camera_pitch_radians: f32,
    pub aspect_ratio: f32,
    pub vertical_fov_degrees: f32,
    pub framebuffer_height: f32,
    pub maximum_projected_error_pixels: f32,
    pub page_count: u32,
    pub root_count: u32,
    pub frame_index: u32,
    pub page_capacity: u32,
    pub planet_radius: f32,
    pub minimum_surface_elevation: f32,
    pub maximum_surface_elevation: f32,
}
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct GpuPageEntry {
    pub centre_and_curvature_error: [f32; 4],
    pub x_axis_and_half_extent: [f32; 4],
    pub y_axis_and_half_extent: [f32; 4],
    pub z_axis_and_half_extent: [f32; 4],
    /// Error metrics in xyz; w stores the parent octant as integer bits.
    pub metrics: [f32; 4],
    pub logical_bounds: [f32; 4],
    pub data: [u32; 4],
    pub child_indices_0_to_3: [u32; 4],
    pub child_indices_4_to_7: [u32; 4],
}
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct GpuGenerationJob {
    /// Page flags, payload word offset, LOD, and generator kind.
    pub page: [u32; 4],
    pub origin_xz: [u32; 4],
    pub origin_y_revision: [u32; 4],
    pub edits: [u32; 4],
}
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct GpuSparseEdit {
    pub x_y: [u32; 4],
    pub z_value: [u32; 4],
}

mod sealed {
    pub trait Sealed {}
}
/// Plain GPU transfer data. Implementations must contain no padding or references,
/// and every bit pattern must be valid.
///
/// # Safety
/// A type violating those requirements would expose uninitialized bytes or make
/// GPU readback produce an invalid Rust value.
pub unsafe trait GpuData: Copy + sealed::Sealed {}
macro_rules! gpu_data {
    ($($ty:ty),*)=>{$(impl sealed::Sealed for $ty {}
        // SAFETY: These types contain only packed 32-bit numeric fields.
        unsafe impl GpuData for $ty {})*};
}
gpu_data!(
    u32,
    RenderParameters,
    GpuPageEntry,
    GpuGenerationJob,
    GpuSparseEdit,
    [u32; 4]
);
pub fn bytes<T: GpuData>(values: &[T]) -> &[u8] {
    // SAFETY: GpuData excludes padding and references, and the returned slice
    // borrows exactly the initialized input allocation.
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast(), std::mem::size_of_val(values)) }
}
const _: () = {
    assert!(std::mem::size_of::<RenderParameters>() == 68);
    assert!(std::mem::offset_of!(RenderParameters, framebuffer_height) == 32);
    assert!(std::mem::offset_of!(RenderParameters, planet_radius) == 56);
    assert!(std::mem::size_of::<GpuPageEntry>() == 144);
    assert!(std::mem::size_of::<GpuGenerationJob>() == 64);
    assert!(std::mem::size_of::<GpuSparseEdit>() == 32);
};
