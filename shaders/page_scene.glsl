struct PageEntry {
    vec4 centre_and_curvature_error;
    vec4 x_axis_and_half_extent;
    vec4 y_axis_and_half_extent;
    vec4 z_axis_and_half_extent;
    vec4 metrics;
    vec4 logical_bounds;
    uvec4 data;
    uvec4 child_indices_0_to_3;
    uvec4 child_indices_4_to_7;
};

#ifdef JORD_BANKED_PAYLOADS
#ifdef JORD_BANKED_ORIGINAL_POOL
layout(constant_id = 0) const uint selected_render_mode = 0u;
#endif
#include "payload_banks.glsl"

uvec2 page_payload_address(PageEntry page)
{
#ifdef JORD_BANKED_ORIGINAL_POOL
    if (selected_render_mode == 6u && (page.data.z & (1u << 20u)) != 0u) {
        return uvec2(0xffffffffu, 0u);
    }
#endif
    uint bank = (page.data.z >> 16u) & 15u;
    return uvec2(bank, payload_bank_starts.starts[bank]);
}
#else
layout(set = 0, binding = 0, std430) readonly buffer PagePool {
    uint words[];
} page_pool;
#endif

layout(set = 0, binding = 1, std430) readonly buffer PageTable {
    PageEntry pages[];
} page_table;

layout(push_constant) uniform RenderParameters {
    vec4 camera_position;
    float camera_yaw_radians;
    float camera_pitch_radians;
    float aspect_ratio;
    float vertical_fov_degrees;
    float framebuffer_height;
    float maximum_projected_error_pixels;
    uint page_count;
    uint root_count;
    uint frame_index;
    uint page_capacity;
    float planet_radius;
    float minimum_surface_elevation;
    float maximum_surface_elevation;
} render_parameters;

const float voxel_edge_length = 1.0 / 16.0;
const float maximum_float = 3.402823466e+38;
#include "page_layout.glsl"
const uint invalid_page = 0xffffffffu;
const uint page_flag_root = 1u << 0u;
const uint page_flag_empty = 1u << 1u;
const uint page_flag_uniform = 1u << 2u;
const uint page_flag_unbounded_error = 1u << 3u;
const uint page_flag_curved_top_only = 1u << 4u;
const uint page_flag_procedural_heightfield = 1u << 5u;
const uint page_feedback_used = 1u << 31u;

vec3 page_half_extent(PageEntry page)
{
    return vec3(page.x_axis_and_half_extent.w,
                page.y_axis_and_half_extent.w,
                page.z_axis_and_half_extent.w);
}

uint child_index(PageEntry page, uint ordinal)
{
    return ordinal < 4u ? page.child_indices_0_to_3[ordinal]
                        : page.child_indices_4_to_7[ordinal - 4u];
}

void page_surface_bounds(PageEntry page, uint quadrants, inout vec3 lower, inout vec3 upper)
{
    if ((page.data.z & page_flag_procedural_heightfield) == 0u
        || (page.data.z & page_flag_unbounded_error) != 0u) {
        return;
    }
    uint base = page.data.x + ((page.data.z & page_flag_packed_columns) != 0u
        ? packed_height_bounds_offset : height_bounds_offset);
#ifdef JORD_BANKED_PAYLOADS
    uvec2 payload_address = page_payload_address(page);
#endif
    float minimum_height = maximum_float;
    float maximum_height = -maximum_float;
    for (uint quadrant = 0u; quadrant < 4u; ++quadrant) {
        if ((quadrants & (1u << quadrant)) != 0u) {
            minimum_height = min(minimum_height,
#ifdef JORD_BANKED_PAYLOADS
                uintBitsToFloat(payload_word(payload_address, base + quadrant * 2u)));
#else
                uintBitsToFloat(page_pool.words[base + quadrant * 2u]));
#endif
            maximum_height = max(maximum_height,
#ifdef JORD_BANKED_PAYLOADS
                uintBitsToFloat(payload_word(payload_address, base + quadrant * 2u + 1u)));
#else
                uintBitsToFloat(page_pool.words[base + quadrant * 2u + 1u]));
#endif
        }
    }
    float centre_elevation = page.logical_bounds.w - page.logical_bounds.z * 0.5;
    lower.y = max(lower.y, minimum_height - page.metrics.z - centre_elevation);
    upper.y = min(upper.y, maximum_height + page.metrics.z - centre_elevation);
}

void page_quadrant_surface_bounds(PageEntry page, uint quadrant, inout vec3 lower, inout vec3 upper)
{
    if ((page.data.z & page_flag_procedural_heightfield) == 0u
        || (page.data.z & page_flag_unbounded_error) != 0u) {
        return;
    }
    uint base = page.data.x + ((page.data.z & page_flag_packed_columns) != 0u
        ? packed_height_bounds_offset : height_bounds_offset) + quadrant * 2u;
#ifdef JORD_BANKED_PAYLOADS
    uvec2 payload_address = page_payload_address(page);
    float minimum_height = min(maximum_float,
        uintBitsToFloat(payload_word(payload_address, base)));
    float maximum_height = max(-maximum_float,
        uintBitsToFloat(payload_word(payload_address, base + 1u)));
#else
    float minimum_height = min(maximum_float, uintBitsToFloat(page_pool.words[base]));
    float maximum_height = max(-maximum_float, uintBitsToFloat(page_pool.words[base + 1u]));
#endif
    float centre_elevation = page.logical_bounds.w - page.logical_bounds.z * 0.5;
    lower.y = max(lower.y, minimum_height - page.metrics.z - centre_elevation);
    upper.y = min(upper.y, maximum_height + page.metrics.z - centre_elevation);
}
