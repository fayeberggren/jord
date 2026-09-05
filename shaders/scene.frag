#version 450
#extension GL_GOOGLE_include_directive : require

#include "terrain_constants.glsl"

#define JORD_LOD_SCALAR float
#define JORD_LOD_UINT uint
#define JORD_LOD_MAX max
#define JORD_LOD_MIN min
#define JORD_LOD_CLAMP clamp
#define JORD_LOD_TAN tan
#define JORD_LOD_LOG2 log2
#define JORD_LOD_FLOOR floor
#define JORD_LOD_ABS abs
#define JORD_LOD_RADIANS radians
#define JORD_LOD_TO_UINT(value) uint(value)
#define JORD_LOD_FROM_UINT(value) float(value)
#include "lod_policy_shared.inc"
#undef JORD_LOD_FROM_UINT
#undef JORD_LOD_TO_UINT
#undef JORD_LOD_RADIANS
#undef JORD_LOD_ABS
#undef JORD_LOD_FLOOR
#undef JORD_LOD_LOG2
#undef JORD_LOD_TAN
#undef JORD_LOD_CLAMP
#undef JORD_LOD_MIN
#undef JORD_LOD_MAX
#undef JORD_LOD_UINT
#undef JORD_LOD_SCALAR

layout(location = 0) in vec2 screen_position;
layout(location = 0) out vec4 fragment_colour;

struct FilteredCell {
    uint premultiplied_rgba;
    float geometric_error;
    uint packed_face_coverage;
    uint metadata;
};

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

layout(set = 0, binding = 0, std430) readonly buffer PagePool {
    FilteredCell cells[];
} page_pool;

layout(set = 0, binding = 1, std430) readonly buffer PageTable {
    PageEntry pages[];
} page_table;

layout(set = 0, binding = 2, std430) buffer RefinementRequests {
    uint child_masks[];
} refinement_requests;

layout(set = 0, binding = 4, std430) buffer TraversalDiagnostics {
    uint page_intersections;
    uint dda_cell_steps;
    uint hierarchy_descents;
    uint refinement_requests;
    uint frontier_overflows;
    uint traced_rays;
    uint finest_reached_lod;
    uint exact_incomplete_pixels;
    uint projected_error_violations;
    uint maximum_projected_error_bits;
    uint surface_residual_violations;
    uint maximum_surface_residual_bits;
} traversal_diagnostics;

layout(push_constant) uniform RenderParameters {
    vec4 camera_position;
    float camera_yaw_radians;
    float camera_pitch_radians;
    float aspect_ratio;
    float vertical_fov_degrees;
    float framebuffer_height;
    float maximum_projected_error_pixels;
    uint render_mode;
    uint page_count;
    uint root_count;
    uint frame_index;
    uint page_capacity;
    float planet_radius;
    uint diagnostics_enabled;
} render_parameters;

const float voxel_edge_length = 1.0 / 16.0;
const float maximum_float = 3.402823466e+38;
const uint brick_edge = 16u;
const uint brick_cell_count = 16u * 16u * 16u;
const uint height_grid_edge = brick_edge + 1u;
const uint height_grid_sample_count = height_grid_edge * height_grid_edge;
const uint invalid_page = 0xffffffffu;
const uint page_flag_root = 1u << 0u;
const uint page_flag_empty = 1u << 1u;
const uint page_flag_uniform = 1u << 2u;
const uint page_flag_unbounded_error = 1u << 3u;
const uint page_flag_curved_top_only = 1u << 4u;
const uint page_flag_procedural_heightfield = 1u << 5u;
const uint cell_flag_exact_empty = 1u << 0u;
const uint cell_flag_exact_uniform = 1u << 1u;
const uint cell_flag_appearance_variation = 1u << 2u;
const uint cell_flag_high_contrast = 1u << 3u;
const uint cell_flag_unbounded_visual_error = 1u << 4u;
const uint page_feedback_used = 1u << 31u;
const uint maximum_frontier_size = 48u;
const uint frontier_field_mask = 0xffffu;

bool diagnostic_sample()
{
    return render_parameters.diagnostics_enabled != 0u
        && (uint(gl_FragCoord.x) & 7u) == 0u
        && (uint(gl_FragCoord.y) & 7u) == 0u;
}

void record_page_intersection()
{
    if (diagnostic_sample()) {
        atomicAdd(traversal_diagnostics.page_intersections, 1u);
    }
}

void record_dda_cell_step()
{
    if (diagnostic_sample()) {
        atomicAdd(traversal_diagnostics.dda_cell_steps, 1u);
    }
}

void record_hierarchy_descent()
{
    if (diagnostic_sample()) {
        atomicAdd(traversal_diagnostics.hierarchy_descents, 1u);
    }
}

void record_refinement_request()
{
    if (diagnostic_sample()) {
        atomicAdd(traversal_diagnostics.refinement_requests, 1u);
    }
}

void record_frontier_overflow()
{
    if (diagnostic_sample()) {
        atomicAdd(traversal_diagnostics.frontier_overflows, 1u);
    }
}

void record_traced_ray()
{
    if (diagnostic_sample()) {
        atomicAdd(traversal_diagnostics.traced_rays, 1u);
    }
}

void record_reached_lod(uint lod)
{
    if (diagnostic_sample()) {
        atomicMin(traversal_diagnostics.finest_reached_lod, lod);
    }
}

void record_exact_incomplete(bool incomplete)
{
    if (render_parameters.diagnostics_enabled != 0u && incomplete) {
        atomicAdd(traversal_diagnostics.exact_incomplete_pixels, 1u);
    }
}

struct Ray {
    vec3 origin;
    vec3 direction;
};

struct LocalRay {
    vec3 origin;
    vec3 direction;
};

struct Hit {
    bool hit;
    bool incomplete;
    bool unsafe_approximation;
    float distance;
    float coverage;
    float error_radius;
    vec3 normal;
    vec4 colour;
    uint lod;
    uint page_index;
};

struct TraversalResult {
    Hit fine;
    Hit coarse;
    float blend;
    uint fine_lineage;
    uint coarse_page;
    bool fine_complete;
};

struct ExactReference {
    vec4 colour;
    vec3 encoded_normal;
    float depth;
    float coverage;
    bool incomplete;
};

Hit empty_hit(uint lod)
{
    return Hit(false,
               false,
               false,
               maximum_float,
               0.0,
               0.0,
               vec3(0.0),
               vec4(0.0),
               lod,
               invalid_page);
}

bool intersect_axis(float origin,
                    float direction,
                    float lower_bound,
                    float upper_bound,
                    int axis,
                    inout float entry,
                    inout float exit,
                    inout ivec3 entry_normal)
{
    if (abs(direction) < 1.0e-8) {
        return origin >= lower_bound && origin <= upper_bound;
    }
    float first = (lower_bound - origin) / direction;
    float second = (upper_bound - origin) / direction;
    float axis_entry = min(first, second);
    float axis_exit = max(first, second);
    if (axis_entry > entry) {
        entry = axis_entry;
        entry_normal = ivec3(0);
        entry_normal[axis] = direction > 0.0 ? -1 : 1;
    }
    exit = min(exit, axis_exit);
    return entry <= exit;
}

bool intersect_box(LocalRay ray,
                   vec3 lower_bound,
                   vec3 upper_bound,
                   out float entry,
                   out float exit,
                   out ivec3 entry_normal)
{
    entry = -maximum_float;
    exit = maximum_float;
    entry_normal = ivec3(0);
    for (int axis = 0; axis < 3; ++axis) {
        if (!intersect_axis(ray.origin[axis],
                            ray.direction[axis],
                            lower_bound[axis],
                            upper_bound[axis],
                            axis,
                            entry,
                            exit,
                            entry_normal)) {
            return false;
        }
    }
    if (exit < 0.0) {
        return false;
    }
    if (entry < 0.0) {
        entry = 0.0;
        entry_normal = ivec3(0);
    }
    return exit >= entry;
}

LocalRay local_ray(PageEntry page, Ray ray)
{
    vec3 from_centre = ray.origin - page.centre_and_curvature_error.xyz;
    LocalRay local;
    local.origin = vec3(
        dot(from_centre, page.x_axis_and_half_extent.xyz),
        dot(from_centre, page.y_axis_and_half_extent.xyz),
        dot(from_centre, page.z_axis_and_half_extent.xyz)
    );
    local.direction = vec3(
        dot(ray.direction, page.x_axis_and_half_extent.xyz),
        dot(ray.direction, page.y_axis_and_half_extent.xyz),
        dot(ray.direction, page.z_axis_and_half_extent.xyz)
    );
    return local;
}

vec3 page_half_extent(PageEntry page)
{
    return vec3(page.x_axis_and_half_extent.w,
                page.y_axis_and_half_extent.w,
                page.z_axis_and_half_extent.w);
}

vec3 world_normal(PageEntry page, ivec3 local_normal)
{
    return normalize(page.x_axis_and_half_extent.xyz * float(local_normal.x)
                     + page.y_axis_and_half_extent.xyz * float(local_normal.y)
                     + page.z_axis_and_half_extent.xyz * float(local_normal.z));
}

uint child_index(PageEntry page, uint ordinal)
{
    return ordinal < 4u ? page.child_indices_0_to_3[ordinal]
                        : page.child_indices_4_to_7[ordinal - 4u];
}

uint cell_index(ivec3 cell)
{
    return uint(cell.x + cell.y * int(brick_edge)
                + cell.z * int(brick_edge * brick_edge));
}

uint face_for_normal(ivec3 normal)
{
    if (normal.x < 0) return 0u;
    if (normal.x > 0) return 1u;
    if (normal.y < 0) return 2u;
    if (normal.y > 0) return 3u;
    if (normal.z < 0) return 4u;
    return 5u;
}

float cell_face_coverage(FilteredCell cell, ivec3 normal)
{
    if (all(equal(normal, ivec3(0)))) {
        return float(cell.metadata & 0xffu) / 255.0;
    }
    uint face = face_for_normal(normal);
    return float((cell.packed_face_coverage >> (face * 4u)) & 0xfu) / 15.0;
}

float decoded_surface_height(uint encoded_height)
{
    float encoded = float(encoded_height & 0xffu) / 255.0;
    return mix(terrain_minimum_height_voxels,
               terrain_maximum_height_voxels,
               encoded) * voxel_edge_length;
}

float page_height_sample(PageEntry page, ivec2 grid_position)
{
    uint cell_region_size = render_parameters.page_capacity * brick_cell_count;
    uint sample_index = uint(grid_position.x) + uint(grid_position.y) * height_grid_edge;
    return decoded_surface_height(page_pool.cells[
        cell_region_size + page.data.x * height_grid_sample_count
            + sample_index].premultiplied_rgba);
}

bool coarse_surface_sample(PageEntry page,
                           vec2 logical_horizontal,
                           out float height,
                           out float coverage,
                           out vec2 gradient)
{
    float page_width = page.logical_bounds.z;
    float cell_edge = page_width / float(brick_edge);
    vec2 grid_position = (logical_horizontal - page.logical_bounds.xy) / cell_edge;
    ivec2 lower = clamp(
        ivec2(floor(grid_position)), ivec2(0), ivec2(int(brick_edge) - 1));
    vec2 interpolation = clamp(grid_position - vec2(lower), vec2(0.0), vec2(1.0));
    float heights[4];
    for (uint corner = 0u; corner < 4u; ++corner) {
        ivec2 offset = ivec2(int(corner & 1u), int(corner >> 1u));
        heights[corner] = page_height_sample(page, lower + offset);
    }
    height = mix(mix(heights[0], heights[1], interpolation.x),
                 mix(heights[2], heights[3], interpolation.x),
                 interpolation.y);
    gradient = vec2(
        mix(heights[1] - heights[0], heights[3] - heights[2], interpolation.y),
        mix(heights[2] - heights[0], heights[3] - heights[1], interpolation.x)
    ) / cell_edge;
    coverage = 1.0;
    return true;
}

void page_surface_bounds(PageEntry page, uint quadrants, inout vec3 lower, inout vec3 upper)
{
    if ((page.data.z & page_flag_procedural_heightfield) == 0u
        || (page.data.z & page_flag_unbounded_error) != 0u) {
        return;
    }
    uint base = render_parameters.page_capacity * brick_cell_count
        + page.data.x * height_grid_sample_count;
    float minimum_height = maximum_float;
    float maximum_height = -maximum_float;
    for (uint quadrant = 0u; quadrant < 4u; ++quadrant) {
        if ((quadrants & (1u << quadrant)) == 0u) {
            continue;
        }
        uint offset = (quadrant & 1u) * 8u + (quadrant >> 1u) * 8u * height_grid_edge;
        FilteredCell bounds = page_pool.cells[base + offset];
        minimum_height = min(minimum_height, uintBitsToFloat(bounds.packed_face_coverage));
        maximum_height = max(maximum_height, uintBitsToFloat(bounds.metadata));
    }
    float centre_elevation = page.logical_bounds.w - page.logical_bounds.z * 0.5;
    lower.y = max(lower.y, minimum_height - page.metrics.z - centre_elevation);
    upper.y = min(upper.y, maximum_height + page.metrics.z - centre_elevation);
}

bool intersect_page_interval(PageEntry page,
                             Ray ray,
                             float maximum_distance,
                             out float entry,
                             out float exit)
{
    record_page_intersection();
    LocalRay local = local_ray(page, ray);
    vec3 lower = -page_half_extent(page);
    vec3 upper = page_half_extent(page);
    page_surface_bounds(page, 0xfu, lower, upper);
    if (lower.y > upper.y) {
        return false;
    }
    vec3 margin = vec3(page.centre_and_curvature_error.w);
    ivec3 normal;
    return intersect_box(local, lower - margin, upper + margin, entry, exit, normal)
        && entry <= maximum_distance;
}

bool intersect_parent_octant(PageEntry page,
                             Ray ray,
                             uint ordinal,
                             float maximum_distance,
                             float margin,
                             out float entry)
{
    LocalRay local = local_ray(page, ray);
    vec3 half_extent = page_half_extent(page);
    vec3 lower = -half_extent;
    if ((ordinal & 1u) != 0u) lower.x = 0.0;
    if ((ordinal & 2u) != 0u) lower.y = 0.0;
    if ((ordinal & 4u) != 0u) lower.z = 0.0;
    vec3 upper = lower + half_extent;
    uint horizontal_quadrant = (ordinal & 1u) | ((ordinal & 4u) >> 1u);
    page_surface_bounds(page, 1u << horizontal_quadrant, lower, upper);
    if (lower.y > upper.y) {
        return false;
    }
    float exit;
    ivec3 normal;
    return intersect_box(local, lower - vec3(margin), upper + vec3(margin), entry, exit, normal)
        && entry <= maximum_distance;
}

void request_refinement(uint parent_index, uint child_ordinal)
{
    record_refinement_request();
    atomicOr(refinement_requests.child_masks[parent_index], 1u << child_ordinal);
}

void retain_page(uint page_index)
{
    atomicOr(refinement_requests.child_masks[page_index], page_feedback_used);
}

bool intersect_curved_elevation_from_either_side(
    Ray ray,
    float surface_elevation,
    out float distance,
    out vec3 position,
    out vec2 logical_horizontal)
{
    float radius = render_parameters.planet_radius;
    float half_b = dot(ray.origin, ray.direction) + radius * ray.direction.y;
    float constant = dot(ray.origin, ray.origin)
        + 2.0 * radius * (ray.origin.y - surface_elevation)
        - surface_elevation * surface_elevation;
    float discriminant = half_b * half_b - constant;
    if (discriminant < 0.0) {
        return false;
    }
    float root = sqrt(discriminant);
    float stable_root = -half_b - (half_b >= 0.0 ? root : -root);
    float first_distance = stable_root;
    float second_distance = abs(stable_root) > 1.0e-8
        ? constant / stable_root
        : maximum_float;
    distance = maximum_float;
    if (first_distance >= 0.0) {
        distance = first_distance;
    }
    if (second_distance >= 0.0) {
        distance = min(distance, second_distance);
    }
    if (distance == maximum_float) {
        return false;
    }

    position = ray.origin + ray.direction * distance;
    float horizontal = length(position.xz);
    float theta = atan(horizontal, position.y + radius);
    logical_horizontal = horizontal > 0.0
        ? position.xz * (radius * theta / horizontal)
        : vec2(0.0);
    return true;
}

bool intersect_curved_elevation(Ray ray,
                                float surface_elevation,
                                out float distance,
                                out vec3 position,
                                out vec2 logical_horizontal)
{
    return ray.origin.y >= surface_elevation
        && intersect_curved_elevation_from_either_side(
            ray, surface_elevation, distance, position, logical_horizontal);
}

float curved_elevation(vec3 position)
{
    float radius = render_parameters.planet_radius;
    float radial_length = length(vec3(position.x, position.y + radius, position.z));
    return (dot(position, position) + 2.0 * radius * position.y)
        / (radial_length + radius);
}

void trace_curved_top(PageEntry page, Ray ray, inout Hit result)
{
    float distance;
    vec3 position;
    vec2 logical_horizontal;
    if (!intersect_curved_elevation(
            ray, page.logical_bounds.w, distance, position, logical_horizontal)
        || distance >= result.distance) {
        return;
    }
    float margin = max(page.centre_and_curvature_error.w, voxel_edge_length);
    vec2 minimum = page.logical_bounds.xy;
    float width = page.logical_bounds.z;
    if (any(lessThan(logical_horizontal, minimum - vec2(margin)))
        || any(greaterThan(logical_horizontal, minimum + vec2(width + margin)))) {
        return;
    }

    vec2 cell_position = clamp(
        (logical_horizontal - minimum) / width, vec2(0.0), vec2(0.999999));
    ivec3 cell = ivec3(floor(cell_position.x * float(brick_edge)),
                       int(brick_edge) - 1,
                       floor(cell_position.y * float(brick_edge)));
    FilteredCell filtered = page_pool.cells[
        page.data.x * brick_cell_count + cell_index(cell)];
    ivec3 local_normal = ivec3(0, 1, 0);
    float coverage = cell_face_coverage(filtered, local_normal);
    uint occupancy = filtered.metadata & 0xffu;
    if (coverage == 0.0 || occupancy == 0u) {
        return;
    }
    vec4 colour = unpackUnorm4x8(filtered.premultiplied_rgba);
    if (filtered.premultiplied_rgba == 0u) {
        colour = vec4(1.0);
    }
    result.hit = true;
    result.distance = distance;
    result.coverage = coverage * (float(occupancy) / 255.0);
    result.error_radius = 0.0;
    result.unsafe_approximation = false;
    result.normal = normalize(vec3(
        position.x, position.y + render_parameters.planet_radius, position.z));
    result.colour = colour * result.coverage;
}

void set_refinement_surface_proxy(PageEntry page, float distance, inout Hit result)
{
    result.hit = true;
    result.distance = distance;
    result.coverage = 1.0;
    result.error_radius = page.metrics.x + page.centre_and_curvature_error.w;
    result.unsafe_approximation = true;
    result.normal = page.y_axis_and_half_extent.xyz;
    result.colour = vec4(1.0);
}

float surface_intersection_tolerance(float distance)
{
    return max(0.001, distance * 1.0e-6);
}

void trace_coarse_fixed_point(PageEntry page, Ray ray, inout Hit result)
{
    float page_width = page.logical_bounds.z;
    float minimum_elevation = max(
        page.logical_bounds.w - page_width,
        terrain_minimum_height_voxels * voxel_edge_length);
    float maximum_elevation = min(
        page.logical_bounds.w,
        terrain_maximum_height_voxels * voxel_edge_length);
    float surface_uncertainty = page.metrics.z;
    if (minimum_elevation > maximum_elevation) {
        return;
    }

    float horizontal_margin = page_width * 1.0e-5;
    vec2 minimum_horizontal = page.logical_bounds.xy - vec2(horizontal_margin);
    vec2 maximum_horizontal = page.logical_bounds.xy
        + vec2(page_width + horizontal_margin);
    float base_elevation = terrain_base_height_voxels * voxel_edge_length;
    float elevation = clamp(base_elevation, minimum_elevation, maximum_elevation);
    float distance;
    vec3 position;
    vec2 logical_horizontal;
    float terrain_elevation = elevation;
    float coverage = 1.0;
    vec2 gradient = vec2(0.0);
    for (uint iteration = 0u; iteration < 4u; ++iteration) {
        if (!intersect_curved_elevation_from_either_side(
                ray, elevation, distance, position, logical_horizontal)) {
            return;
        }
        if (any(lessThan(logical_horizontal, minimum_horizontal))
            || any(greaterThan(logical_horizontal, maximum_horizontal))) {
            return;
        }
        coarse_surface_sample(
            page, logical_horizontal, terrain_elevation, coverage, gradient);
        if (terrain_elevation + surface_uncertainty < minimum_elevation
            || terrain_elevation - surface_uncertainty > maximum_elevation) {
            return;
        }
        elevation = clamp(terrain_elevation, minimum_elevation, maximum_elevation);
    }
    if (!intersect_curved_elevation_from_either_side(
            ray, elevation, distance, position, logical_horizontal)
        || distance >= result.distance
        || any(lessThan(logical_horizontal, minimum_horizontal))
        || any(greaterThan(logical_horizontal, maximum_horizontal))) {
        return;
    }
    coarse_surface_sample(
        page, logical_horizontal, terrain_elevation, coverage, gradient);
    bool owns_approximation = terrain_elevation >= minimum_elevation
        && terrain_elevation < maximum_elevation;
    result.hit = true;
    result.distance = distance;
    result.coverage = coverage;
    result.error_radius = page.metrics.x
        + page.centre_and_curvature_error.w
        + abs(elevation - terrain_elevation);
    result.unsafe_approximation = !owns_approximation
        || abs(curved_elevation(position) - terrain_elevation)
            > surface_intersection_tolerance(distance);
    result.normal = normalize(
        page.y_axis_and_half_extent.xyz
        - page.x_axis_and_half_extent.xyz * gradient.x
        - page.z_axis_and_half_extent.xyz * gradient.y);
    result.colour = vec4(1.0);
}

void trace_coarse_curved_terrain(PageEntry page, Ray ray, inout Hit result)
{
    if (page.data.y == 0u
        || (page.data.z & page_flag_procedural_heightfield) == 0u
        || (page.data.z & page_flag_unbounded_error) != 0u) {
        return;
    }
    float page_width = page.logical_bounds.z;
    float horizontal_margin = page_width * 1.0e-5;
    vec2 minimum = page.logical_bounds.xy;
    float page_minimum_y = page.logical_bounds.w - page_width;
    float surface_uncertainty = page.metrics.z;
    float interval_entry;
    float interval_exit;
    if (!intersect_page_interval(
            page, ray, result.distance, interval_entry, interval_exit)) {
        return;
    }
    interval_exit = min(interval_exit, result.distance);

    const uint interval_steps = 12u;
    bool have_above_sample = false;
    bool may_intersect_surface = false;
    bool have_possible_surface_interval = false;
    float previous_elevation = 0.0;
    float previous_possible_minimum = 0.0;
    float previous_possible_maximum = 0.0;
    float above_distance = interval_entry;
    float above_residual = 0.0;
    float nearest_residual = maximum_float;
    float nearest_residual_distance = interval_entry;
    for (uint step_index = 0u; step_index <= interval_steps; ++step_index) {
        float distance = mix(
            interval_entry, interval_exit, float(step_index) / float(interval_steps));
        vec3 position = ray.origin + ray.direction * distance;
        float horizontal = length(position.xz);
        float theta = atan(horizontal, position.y + render_parameters.planet_radius);
        vec2 logical_horizontal = horizontal > 0.0
            ? position.xz
                * (render_parameters.planet_radius * theta / horizontal)
            : vec2(0.0);
        float elevation = curved_elevation(position);
        float terrain_elevation;
        float coverage;
        vec2 gradient;
        coarse_surface_sample(
            page, logical_horizontal, terrain_elevation, coverage, gradient);
        float residual = elevation - terrain_elevation;
        bool inside_horizontal = all(greaterThanEqual(
            logical_horizontal, minimum - vec2(horizontal_margin)))
            && all(lessThanEqual(
                logical_horizontal,
                minimum + vec2(page_width + horizontal_margin)));
        float possible_minimum_elevation = max(
            max(terrain_elevation - surface_uncertainty, page_minimum_y),
            terrain_minimum_height_voxels * voxel_edge_length);
        float possible_maximum_elevation = min(
            min(terrain_elevation + surface_uncertainty, page.logical_bounds.w),
            terrain_maximum_height_voxels * voxel_edge_length);
        bool valid_possible_interval = inside_horizontal
            && possible_minimum_elevation <= possible_maximum_elevation;
        if (valid_possible_interval) {
            bool inside_possible_interval = elevation >= possible_minimum_elevation
                && elevation <= possible_maximum_elevation;
            bool crossed_possible_interval = have_possible_surface_interval
                && ((previous_elevation > previous_possible_maximum
                     && elevation < possible_minimum_elevation)
                    || (previous_elevation < previous_possible_minimum
                        && elevation > possible_maximum_elevation));
            may_intersect_surface = may_intersect_surface
                || inside_possible_interval
                || crossed_possible_interval;
            have_possible_surface_interval = true;
            previous_elevation = elevation;
            previous_possible_minimum = possible_minimum_elevation;
            previous_possible_maximum = possible_maximum_elevation;
        } else {
            have_possible_surface_interval = false;
        }
        if (inside_horizontal && abs(residual) < nearest_residual) {
            nearest_residual = abs(residual);
            nearest_residual_distance = distance;
        }
        if (!inside_horizontal) {
            have_above_sample = false;
            continue;
        }
        if (residual >= 0.0) {
            have_above_sample = true;
            above_distance = distance;
            above_residual = residual;
            continue;
        }
        if (!have_above_sample) {
            continue;
        }

        float below_distance = distance;
        float below_residual = residual;
        for (uint iteration = 0u; iteration < 24u; ++iteration) {
            if (below_distance - above_distance
                <= surface_intersection_tolerance(below_distance)) {
                break;
            }
            float midpoint = mix(above_distance, below_distance,
                clamp(above_residual / (above_residual - below_residual), 0.05, 0.95));
            vec3 midpoint_position = ray.origin + ray.direction * midpoint;
            float midpoint_horizontal = length(midpoint_position.xz);
            float midpoint_theta = atan(
                midpoint_horizontal,
                midpoint_position.y + render_parameters.planet_radius);
            vec2 midpoint_logical = midpoint_horizontal > 0.0
                ? midpoint_position.xz
                    * (render_parameters.planet_radius * midpoint_theta / midpoint_horizontal)
                : vec2(0.0);
            float midpoint_elevation = curved_elevation(midpoint_position);
            coarse_surface_sample(
                page, midpoint_logical, terrain_elevation, coverage, gradient);
            float midpoint_residual = midpoint_elevation - terrain_elevation;
            if (abs(midpoint_residual) <= surface_intersection_tolerance(midpoint)) {
                above_distance = midpoint;
                below_distance = midpoint;
                break;
            }
            if (midpoint_residual >= 0.0) {
                above_distance = midpoint;
                above_residual = midpoint_residual;
            } else {
                below_distance = midpoint;
                below_residual = midpoint_residual;
            }
        }

        distance = (above_distance + below_distance) * 0.5;
        position = ray.origin + ray.direction * distance;
        horizontal = length(position.xz);
        theta = atan(horizontal, position.y + render_parameters.planet_radius);
        logical_horizontal = horizontal > 0.0
            ? position.xz * (render_parameters.planet_radius * theta / horizontal)
            : vec2(0.0);
        coarse_surface_sample(page, logical_horizontal, terrain_elevation, coverage, gradient);
        if (any(lessThan(logical_horizontal, minimum - vec2(horizontal_margin)))
            || any(greaterThan(
                logical_horizontal,
                minimum + vec2(page_width + horizontal_margin)))
            || terrain_elevation < page_minimum_y
            || terrain_elevation >= page.logical_bounds.w) {
            trace_coarse_fixed_point(page, ray, result);
            if (may_intersect_surface) {
                if (!result.hit) {
                    set_refinement_surface_proxy(page, nearest_residual_distance, result);
                }
            }
            return;
        }
        result.hit = true;
        result.distance = distance;
        result.coverage = coverage;
        result.error_radius = page.metrics.x + page.centre_and_curvature_error.w;
        result.unsafe_approximation = abs(curved_elevation(position) - terrain_elevation)
            > surface_intersection_tolerance(distance);
        result.normal = normalize(
            page.y_axis_and_half_extent.xyz
            - page.x_axis_and_half_extent.xyz * gradient.x
            - page.z_axis_and_half_extent.xyz * gradient.y);
        result.colour = vec4(1.0);
        return;
    }
    trace_coarse_fixed_point(page, ray, result);
    if (!result.hit && may_intersect_surface) {
        set_refinement_surface_proxy(page, nearest_residual_distance, result);
    }
}

Hit trace_uniform_page(PageEntry page, Ray ray)
{
    Hit result = empty_hit(page.data.y);
    trace_curved_top(page, ray, result);
    LocalRay local = local_ray(page, ray);
    vec3 half_extent = page_half_extent(page);
    float tangential_margin = max(page.centre_and_curvature_error.w,
                                  voxel_edge_length * exp2(float(page.data.y)) * 1.0e-5);
    for (uint face = 0u; face < 6u; ++face) {
        if (face == 3u) {
            continue;
        }
        int axis = int(face / 2u);
        float direction = local.direction[axis];
        if (abs(direction) < 1.0e-8) {
            continue;
        }
        float side = (face & 1u) == 0u ? -1.0 : 1.0;
        float candidate_distance = (side * half_extent[axis] - local.origin[axis]) / direction;
        if (candidate_distance < 0.0 || candidate_distance >= result.distance) {
            continue;
        }
        vec3 position = local.origin + local.direction * candidate_distance;
        bool inside = true;
        for (int other_axis = 0; other_axis < 3; ++other_axis) {
            if (other_axis != axis
                && abs(position[other_axis]) > half_extent[other_axis] + tangential_margin) {
                inside = false;
            }
        }
        if (!inside) {
            continue;
        }

        vec3 normalized_position = clamp(
            (position + half_extent) / (2.0 * half_extent), vec3(0.0), vec3(0.999999));
        ivec3 cell_position = ivec3(floor(normalized_position * float(brick_edge)));
        cell_position[axis] = side < 0.0 ? 0 : int(brick_edge) - 1;
        FilteredCell cell = page_pool.cells[
            page.data.x * brick_cell_count + cell_index(cell_position)];
        ivec3 local_normal = ivec3(0);
        local_normal[axis] = side < 0.0 ? -1 : 1;
        float coverage = cell_face_coverage(cell, local_normal);
        uint occupancy = cell.metadata & 0xffu;
        if (coverage == 0.0 || occupancy == 0u) {
            continue;
        }
        vec4 colour = unpackUnorm4x8(cell.premultiplied_rgba);
        if (cell.premultiplied_rgba == 0u) {
            colour = vec4(1.0);
        }
        result.hit = true;
        result.distance = candidate_distance;
        result.coverage = coverage * (float(occupancy) / 255.0);
        result.error_radius = 0.0;
        result.unsafe_approximation = false;
        result.normal = world_normal(page, local_normal);
        result.colour = colour * result.coverage;
    }
    return result;
}

Hit trace_page(PageEntry page, Ray ray)
{
    if ((page.data.z & page_flag_uniform) != 0u) {
        return trace_uniform_page(page, ray);
    }
    Hit result = empty_hit(page.data.y);
    trace_coarse_curved_terrain(page, ray, result);
    if (page.data.y != 0u
        && (page.data.z & page_flag_procedural_heightfield) != 0u
        && (page.data.z & page_flag_unbounded_error) == 0u) {
        return result;
    }
    LocalRay local = local_ray(page, ray);
    vec3 half_extent = page_half_extent(page);
    float seam_margin = max(page.centre_and_curvature_error.w,
                            voxel_edge_length * exp2(float(page.data.y)) * 1.0e-5);
    float entry;
    float exit;
    ivec3 surface_normal;
    if (!intersect_box(local,
                       -half_extent - vec3(seam_margin),
                       half_extent + vec3(seam_margin),
                       entry,
                       exit,
                       surface_normal)) {
        return result;
    }
    float brick_entry;
    float brick_exit;
    ivec3 brick_normal;
    if (intersect_box(local,
                      -half_extent,
                      half_extent,
                      brick_entry,
                      brick_exit,
                      brick_normal)) {
        entry = brick_entry;
        exit = brick_exit;
        surface_normal = brick_normal;
    }

    float cell_edge = voxel_edge_length * exp2(float(page.data.y));
    vec3 entry_position = clamp(local.origin + local.direction * entry,
                                -half_extent,
                                half_extent);
    ivec3 step = ivec3(sign(local.direction));
    ivec3 cell = ivec3(floor((entry_position + half_extent) / cell_edge));
    for (int axis = 0; axis < 3; ++axis) {
        float boundary = -half_extent[axis] + float(cell[axis]) * cell_edge;
        if (step[axis] < 0 && abs(entry_position[axis] - boundary) < cell_edge * 1.0e-5) {
            --cell[axis];
        }
    }
    cell = clamp(cell, ivec3(0), ivec3(int(brick_edge) - 1));

    vec3 maximum_t;
    vec3 delta_t;
    for (int axis = 0; axis < 3; ++axis) {
        if (step[axis] == 0) {
            maximum_t[axis] = maximum_float;
            delta_t[axis] = maximum_float;
        } else {
            float next_boundary = -half_extent[axis]
                + float(cell[axis] + (step[axis] > 0 ? 1 : 0)) * cell_edge;
            maximum_t[axis] = max(
                entry, (next_boundary - local.origin[axis]) / local.direction[axis]);
            delta_t[axis] = abs(cell_edge / local.direction[axis]);
        }
    }

    for (uint visited = 0u; visited < brick_edge * 3u; ++visited) {
        record_dda_cell_step();
        FilteredCell filtered = page_pool.cells[
            page.data.x * brick_cell_count + cell_index(cell)];
        uint occupancy = filtered.metadata & 0xffu;
        uint filtered_flags = (filtered.metadata >> 16u) & 0xffu;
        uint emissive_importance = (filtered.metadata >> 8u) & 0xffu;
        float coverage = cell_face_coverage(filtered, surface_normal);
        bool unsafe_filtered_cell = page.data.y != 0u
            && ((filtered_flags
                 & (cell_flag_appearance_variation
                    | cell_flag_high_contrast
                    | cell_flag_unbounded_visual_error)) != 0u
                || emissive_importance != 0u);
        bool starts_inside_uncertain_cell = all(equal(surface_normal, ivec3(0)))
            && (filtered_flags & (cell_flag_exact_empty | cell_flag_exact_uniform)) == 0u;
        bool curved_top_face = page.data.y != 0u
            && (page.data.z & page_flag_procedural_heightfield) != 0u
            && (page.data.z & page_flag_unbounded_error) == 0u
            && surface_normal.y > 0;
        if (unsafe_filtered_cell && entry < result.distance) {
            vec4 colour = unpackUnorm4x8(filtered.premultiplied_rgba);
            if (filtered.premultiplied_rgba == 0u) {
                colour = vec4(1.0);
            }
            result.hit = true;
            result.distance = entry;
            result.coverage = max(
                coverage * (float(occupancy) / 255.0), 1.0 / 255.0);
            result.error_radius = filtered.geometric_error
                + page.metrics.y + page.centre_and_curvature_error.w;
            result.unsafe_approximation = true;
            result.normal = all(equal(surface_normal, ivec3(0)))
                ? normalize(-ray.direction)
                : world_normal(page, surface_normal);
            result.colour = colour * result.coverage;
            return result;
        }
        if (!curved_top_face && !starts_inside_uncertain_cell
            && occupancy != 0u && coverage > 0.0
            && entry < result.distance) {
            vec4 colour = unpackUnorm4x8(filtered.premultiplied_rgba);
            if (filtered.premultiplied_rgba == 0u) {
                colour = vec4(1.0);
            }
            colour *= coverage * (float(occupancy) / 255.0);
            result.hit = true;
            result.distance = entry;
            result.coverage = coverage * (float(occupancy) / 255.0);
            result.error_radius = filtered.geometric_error
                + page.metrics.y + page.centre_and_curvature_error.w;
            result.unsafe_approximation = false;
            result.normal = all(equal(surface_normal, ivec3(0)))
                ? normalize(-ray.direction)
                : world_normal(page, surface_normal);
            result.colour = colour;
            return result;
        }

        float next_crossing = min(maximum_t.x, min(maximum_t.y, maximum_t.z));
        if (next_crossing > exit) {
            return result;
        }
        float tie_tolerance = max(1.0e-6, abs(next_crossing) * 1.0e-6);
        entry = max(entry, next_crossing);
        surface_normal = ivec3(0);
        bool have_surface_normal = false;
        for (int axis = 0; axis < 3; ++axis) {
            if (maximum_t[axis] > next_crossing + tie_tolerance) {
                continue;
            }
            cell[axis] += step[axis];
            if (cell[axis] < 0 || cell[axis] >= int(brick_edge)) {
                return result;
            }
            if (!have_surface_normal) {
                surface_normal[axis] = -step[axis];
                have_surface_normal = true;
            }
            maximum_t[axis] += delta_t[axis];
        }
    }
    return result;
}

bool frontier_precedes(float left_entry,
                       uint left_page,
                       float right_entry,
                       uint right_page)
{
    return left_entry < right_entry
        || (left_entry == right_entry && left_page < right_page);
}

void frontier_swap(uint left,
                   uint right,
                   inout uint nodes[maximum_frontier_size],
                   inout float entries[maximum_frontier_size])
{
    uint node = nodes[left];
    float entry = entries[left];
    nodes[left] = nodes[right];
    entries[left] = entries[right];
    nodes[right] = node;
    entries[right] = entry;
}

bool frontier_push(uint page,
                   float entry,
                   uint lineage,
                   inout uint size,
                   inout uint nodes[maximum_frontier_size],
                   inout float entries[maximum_frontier_size])
{
    if (size == maximum_frontier_size) {
        return false;
    }
    uint position = size++;
    uint packed_lineage = lineage == invalid_page ? frontier_field_mask : lineage;
    nodes[position] = page | (packed_lineage << 16u);
    entries[position] = entry;
    while (position != 0u) {
        uint parent = (position - 1u) / 2u;
        if (!frontier_precedes(entries[position],
                               nodes[position] & frontier_field_mask,
                               entries[parent],
                               nodes[parent] & frontier_field_mask)) {
            break;
        }
        frontier_swap(position, parent, nodes, entries);
        position = parent;
    }
    return true;
}

bool frontier_pop(inout uint size,
                  inout uint nodes[maximum_frontier_size],
                  inout float entries[maximum_frontier_size],
                  out uint page,
                  out float entry,
                  out uint lineage)
{
    if (size == 0u) {
        return false;
    }
    uint node = nodes[0];
    page = node & frontier_field_mask;
    entry = entries[0];
    uint packed_lineage = node >> 16u;
    lineage = packed_lineage == frontier_field_mask ? invalid_page : packed_lineage;
    --size;
    if (size == 0u) {
        return true;
    }
    nodes[0] = nodes[size];
    entries[0] = entries[size];
    uint position = 0u;
    for (;;) {
        uint left = position * 2u + 1u;
        if (left >= size) {
            break;
        }
        uint right = left + 1u;
        uint nearer = left;
        if (right < size
            && frontier_precedes(entries[right],
                                 nodes[right] & frontier_field_mask,
                                 entries[left],
                                 nodes[left] & frontier_field_mask)) {
            nearer = right;
        }
        if (!frontier_precedes(entries[nearer],
                               nodes[nearer] & frontier_field_mask,
                               entries[position],
                               nodes[position] & frontier_field_mask)) {
            break;
        }
        frontier_swap(position, nearer, nodes, entries);
        position = nearer;
    }
    return true;
}

void page_lod_decision(PageEntry page,
                       Hit candidate,
                       float entry_distance,
                       out float continuous_level,
                       out uint finer_level,
                       out uint coarser_level,
                       out float blend,
                       out bool bounded_candidate,
                       out bool refine)
{
    float evaluation_distance = candidate.hit ? candidate.distance : entry_distance;
    float footprint = jord_shared_pixel_footprint(
        max(evaluation_distance, 0.0),
        render_parameters.vertical_fov_degrees,
        render_parameters.framebuffer_height,
        voxel_edge_length);
    continuous_level = jord_shared_continuous_lod(footprint, voxel_edge_length, 30u);
    finer_level = jord_shared_finer_lod(continuous_level);
    coarser_level = jord_shared_coarser_lod(continuous_level, 30u);
    blend = jord_shared_level_blend(continuous_level);

    float conservative_error = candidate.hit
        ? candidate.error_radius
        : page.metrics.x + page.centre_and_curvature_error.w;
    bool unsafe = candidate.hit
        ? candidate.unsafe_approximation
        : (page.data.z & page_flag_unbounded_error) != 0u;
    float projected_error = conservative_error / footprint;
    bool has_resident_child = false;
    for (uint ordinal = 0u; ordinal < 8u; ++ordinal) {
        has_resident_child = has_resident_child
            || child_index(page, ordinal) != invalid_page;
    }
    float refinement_threshold = has_resident_child
        ? render_parameters.maximum_projected_error_pixels * 0.8
        : render_parameters.maximum_projected_error_pixels;
    bounded_candidate = candidate.hit && !candidate.unsafe_approximation
        && projected_error <= render_parameters.maximum_projected_error_pixels;
    bool exact_representation = (page.data.z & page_flag_uniform) != 0u
        || (page.data.z & page_flag_curved_top_only) != 0u;
    refine = page.data.y != 0u && !exact_representation
        && (page.data.y > finer_level
            || projected_error > refinement_threshold
            || unsafe);
}

TraversalResult trace_hierarchy(Ray ray, bool exact_mode)
{
    record_traced_ray();
    Hit empty = empty_hit(0u);
    TraversalResult result = TraversalResult(
        empty, empty, 0.0, invalid_page, invalid_page, true);
    uint frontier_nodes[maximum_frontier_size];
    float frontier_entries[maximum_frontier_size];
    uint frontier_size = 0u;
    bool frontier_overflow = false;
    float nearest_missing_entry = maximum_float;

    for (uint root = 0u; root < render_parameters.root_count; ++root) {
        PageEntry page = page_table.pages[root];
        if ((page.data.z & page_flag_empty) != 0u) {
            continue;
        }
        float entry;
        float exit;
        if (!intersect_page_interval(page, ray, maximum_float, entry, exit)) {
            continue;
        }
        if (!frontier_push(root,
                           entry,
                           invalid_page,
                           frontier_size,
                           frontier_nodes,
                           frontier_entries)) {
            record_frontier_overflow();
            frontier_overflow = true;
            nearest_missing_entry = min(nearest_missing_entry, entry);
        }
    }

    for (uint visited = 0u;
         visited < render_parameters.page_count && frontier_size != 0u;
         ++visited) {
        if (result.fine.hit) {
            float final_distance = result.fine.distance + result.fine.error_radius;
            if (frontier_entries[0] > final_distance
                && nearest_missing_entry > final_distance) {
                break;
            }
        }

        uint page_index;
        float entry_distance;
        uint inherited_lineage;
        if (!frontier_pop(frontier_size,
                          frontier_nodes,
                          frontier_entries,
                          page_index,
                          entry_distance,
                          inherited_lineage)) {
            break;
        }
        PageEntry page = page_table.pages[page_index];
        record_reached_lod(page.data.y);
        if ((page.data.z & page_flag_empty) != 0u) {
            continue;
        }

        Hit candidate = trace_page(page, ray);
        candidate.page_index = page_index;
        if (!candidate.hit) {
            continue;
        }
        bool exact_representation = page.data.y == 0u
            || (page.data.z & page_flag_uniform) != 0u
            || (page.data.z & page_flag_curved_top_only) != 0u;
        if (exact_mode && exact_representation) {
            if (candidate.hit && candidate.distance < result.fine.distance) {
                result.fine = candidate;
                result.fine_lineage = inherited_lineage;
                retain_page(page_index);
            }
            continue;
        }

        float continuous_level;
        uint finer_level;
        uint coarser_level;
        float candidate_blend;
        bool bounded_candidate;
        bool refine;
        page_lod_decision(page,
                          candidate,
                          entry_distance,
                          continuous_level,
                          finer_level,
                          coarser_level,
                          candidate_blend,
                          bounded_candidate,
                          refine);
        if (exact_mode) {
            refine = page.data.y != 0u;
        }

        uint descendant_lineage = inherited_lineage;
        if (!exact_mode && bounded_candidate && page.data.y == coarser_level) {
            descendant_lineage = page_index;
            if (candidate.distance < result.coarse.distance) {
                result.coarse = candidate;
                result.coarse_page = page_index;
                retain_page(page_index);
            }
        }

        bool competing_surface = result.fine.hit && candidate.hit
            && descendant_lineage != result.fine_lineage
            && jord_shared_surface_intervals_overlap(
                result.fine.distance,
                result.fine.error_radius,
                candidate.distance,
                candidate.error_radius);
        if (!exact_mode && competing_surface && page.data.y != 0u) {
            refine = true;
        }
        bool pending_first_occluder = candidate.hit && frontier_size != 0u
            && frontier_entries[0] <= candidate.distance + candidate.error_radius;
        if (!exact_mode && pending_first_occluder && page.data.y != 0u) {
            refine = true;
        }

        if (!refine) {
            if (candidate.hit && candidate.distance < result.fine.distance) {
                result.fine = candidate;
                result.fine_lineage = descendant_lineage;
                result.blend = candidate_blend;
                retain_page(page_index);
            }
            continue;
        }

        record_hierarchy_descent();

        float maximum_child_distance = result.fine.hit
            ? result.fine.distance + result.fine.error_radius
            : maximum_float;
        if (candidate.hit) {
            maximum_child_distance = min(
                maximum_child_distance,
                candidate.distance + max(candidate.error_radius, page.logical_bounds.z));
        }
        for (uint ordinal = 0u; ordinal < 8u; ++ordinal) {
            float parent_child_entry;
            if (!intersect_parent_octant(page,
                                         ray,
                                         ordinal,
                                         maximum_child_distance,
                                         page.centre_and_curvature_error.w,
                                         parent_child_entry)) {
                continue;
            }
            uint child = child_index(page, ordinal);
            if (child == invalid_page) {
                nearest_missing_entry = min(nearest_missing_entry, parent_child_entry);
                request_refinement(page_index, ordinal);
                continue;
            }
            PageEntry child_page = page_table.pages[child];
            if ((child_page.data.z & page_flag_empty) != 0u) {
                continue;
            }
            float child_entry;
            float child_exit;
            if (!intersect_page_interval(
                    child_page, ray, maximum_child_distance, child_entry, child_exit)) {
                continue;
            }
            if (!frontier_push(child,
                               child_entry,
                               descendant_lineage,
                               frontier_size,
                               frontier_nodes,
                               frontier_entries)) {
                record_frontier_overflow();
                frontier_overflow = true;
                nearest_missing_entry = min(nearest_missing_entry, child_entry);
            }
        }
    }

    float fine_final_distance = result.fine.hit
        ? result.fine.distance + result.fine.error_radius
        : maximum_float;
    result.fine_complete = !frontier_overflow
        && (nearest_missing_entry == maximum_float
            || (result.fine.hit && fine_final_distance < nearest_missing_entry));
    result.fine.incomplete = !result.fine_complete;
    return result;
}

Ray make_ray(vec2 position)
{
    float yaw_sine = sin(render_parameters.camera_yaw_radians);
    float yaw_cosine = cos(render_parameters.camera_yaw_radians);
    float pitch_sine = sin(render_parameters.camera_pitch_radians);
    float pitch_cosine = cos(render_parameters.camera_pitch_radians);
    vec3 camera_right = vec3(yaw_cosine, 0.0, -yaw_sine);
    vec3 camera_forward = vec3(
        yaw_sine * pitch_cosine,
        pitch_sine,
        yaw_cosine * pitch_cosine
    );
    vec3 camera_down = cross(camera_right, camera_forward);
    float projection_scale = tan(radians(render_parameters.vertical_fov_degrees) * 0.5);
    return Ray(
        render_parameters.camera_position.xyz,
        normalize(camera_forward
                  + position.x * render_parameters.aspect_ratio * projection_scale * camera_right
                  + position.y * projection_scale * camera_down)
    );
}

vec4 shade(Hit hit)
{
    if (!hit.hit) {
        return vec4(0.0, 0.0, 0.0, 1.0);
    }
    const vec3 direction_to_light = normalize(vec3(-0.6, 0.8, -1.0));
    const float ambient_light = 0.18;
    float diffuse_light = max(dot(hit.normal, direction_to_light), 0.0);
    float brightness = ambient_light + (1.0 - ambient_light) * diffuse_light;
    return vec4(hit.colour.rgb * brightness, 1.0);
}

Hit perceptual_hit(Ray ray)
{
    TraversalResult traversal = trace_hierarchy(ray, false);
    if (!traversal.fine_complete) {
        return traversal.fine;
    }
    if (!traversal.fine.hit || !traversal.coarse.hit
        || traversal.fine_lineage != traversal.coarse_page) {
        return traversal.fine;
    }

    float footprint = jord_shared_pixel_footprint(
        traversal.fine.distance,
        render_parameters.vertical_fov_degrees,
        render_parameters.framebuffer_height,
        voxel_edge_length);
    float continuous_level = jord_shared_continuous_lod(footprint, voxel_edge_length, 30u);
    uint coarser_level = jord_shared_coarser_lod(continuous_level, 30u);
    float blend = jord_shared_level_blend(continuous_level);
    bool same_surface_interval = traversal.coarse.lod == coarser_level
        && !traversal.fine.unsafe_approximation
        && !traversal.coarse.unsafe_approximation
        && jord_shared_surface_intervals_overlap(
            traversal.fine.distance,
            traversal.fine.error_radius,
            traversal.coarse.distance,
            traversal.coarse.error_radius);
    if (!same_surface_interval || blend == 0.0) {
        return traversal.fine;
    }

    Hit blended = traversal.fine;
    blended.distance = mix(traversal.fine.distance, traversal.coarse.distance, blend);
    blended.coverage = mix(traversal.fine.coverage, traversal.coarse.coverage, blend);
    blended.error_radius = mix(
        traversal.fine.error_radius, traversal.coarse.error_radius, blend);
    blended.normal = normalize(mix(traversal.fine.normal, traversal.coarse.normal, blend));
    blended.colour = mix(traversal.fine.colour, traversal.coarse.colour, blend);
    blended.lod = blend < 0.5 ? traversal.fine.lod : traversal.coarse.lod;
    return blended;
}

void record_projected_error(Hit hit)
{
    if (render_parameters.diagnostics_enabled == 0u || !hit.hit
        || hit.incomplete || hit.unsafe_approximation) {
        return;
    }
    float footprint = jord_shared_pixel_footprint(
        hit.distance,
        render_parameters.vertical_fov_degrees,
        render_parameters.framebuffer_height,
        voxel_edge_length);
    float projected_error = hit.error_radius / footprint;
    if (diagnostic_sample()) {
        atomicMax(traversal_diagnostics.maximum_projected_error_bits,
                  floatBitsToUint(projected_error));
    }
    if (projected_error > render_parameters.maximum_projected_error_pixels) {
        atomicAdd(traversal_diagnostics.projected_error_violations, 1u);
    }
}

void record_surface_residual(Ray ray, Hit hit)
{
    if (!diagnostic_sample() || !hit.hit || hit.lod == 0u
        || hit.page_index == invalid_page) {
        return;
    }
    PageEntry page = page_table.pages[hit.page_index];
    if ((page.data.z & page_flag_procedural_heightfield) == 0u
        || (page.data.z & (page_flag_uniform | page_flag_unbounded_error)) != 0u) {
        return;
    }
    vec3 position = ray.origin + ray.direction * hit.distance;
    float horizontal = length(position.xz);
    float theta = atan(horizontal, position.y + render_parameters.planet_radius);
    vec2 logical_horizontal = horizontal > 0.0
        ? position.xz * (render_parameters.planet_radius * theta / horizontal)
        : vec2(0.0);
    float height;
    float coverage;
    vec2 gradient;
    coarse_surface_sample(page, logical_horizontal, height, coverage, gradient);
    float residual = abs(curved_elevation(position) - height);
    atomicMax(traversal_diagnostics.maximum_surface_residual_bits, floatBitsToUint(residual));
    if (residual > surface_intersection_tolerance(hit.distance)) {
        atomicAdd(traversal_diagnostics.surface_residual_violations, 1u);
    }
}

ExactReference supersampled_exact_reference(vec2 position)
{
    vec2 pixel_size = vec2(2.0 / (render_parameters.framebuffer_height
                                 * render_parameters.aspect_ratio),
                           2.0 / render_parameters.framebuffer_height);
    const vec2 offsets[4] = vec2[](
        vec2(-0.25, -0.25), vec2(0.25, -0.25),
        vec2(-0.25, 0.25), vec2(0.25, 0.25)
    );
    ExactReference reference = ExactReference(
        vec4(0.0), vec3(0.0), 0.0, 0.0, false);
    for (uint sample_index = 0u; sample_index < 4u; ++sample_index) {
        TraversalResult traversal = trace_hierarchy(
            make_ray(position + offsets[sample_index] * pixel_size), true);
        Hit hit_sample = traversal.fine;
        reference.colour += shade(hit_sample) * 0.25;
        if (hit_sample.hit) {
            reference.encoded_normal += (hit_sample.normal * 0.5 + 0.5) * 0.25;
            reference.depth += 1.0 / (1.0 + hit_sample.distance * 0.01) * 0.25;
            reference.coverage += hit_sample.coverage * 0.25;
        }
        reference.incomplete = reference.incomplete || hit_sample.incomplete;
    }
    return reference;
}

void main()
{
    Ray centre_ray = make_ray(screen_position);

    if (render_parameters.render_mode == 1u) {
        ExactReference exact = supersampled_exact_reference(screen_position);
        record_exact_incomplete(exact.incomplete);
        fragment_colour = exact.incomplete
            ? mix(exact.colour, vec4(1.0, 0.0, 1.0, 1.0), 0.5)
            : exact.colour;
        return;
    }
    Hit perceptual = perceptual_hit(centre_ray);
    record_surface_residual(centre_ray, perceptual);
    record_projected_error(perceptual);
    if (render_parameters.render_mode == 2u) {
        fragment_colour = perceptual.hit
            ? vec4(perceptual.normal * 0.5 + 0.5, 1.0)
            : vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }
    if (render_parameters.render_mode == 3u) {
        float depth = perceptual.hit ? 1.0 / (1.0 + perceptual.distance * 0.01) : 0.0;
        fragment_colour = vec4(vec3(depth), 1.0);
        return;
    }
    if (render_parameters.render_mode == 4u) {
        ExactReference exact = supersampled_exact_reference(screen_position);
        record_exact_incomplete(exact.incomplete);
        if (exact.incomplete) {
            fragment_colour = vec4(1.0, 0.0, 1.0, 1.0);
            return;
        }
        vec4 perceptual_colour = shade(perceptual);
        float perceptual_depth = perceptual.hit
            ? 1.0 / (1.0 + perceptual.distance * 0.01)
            : 0.0;
        vec3 perceptual_normal = perceptual.hit
            ? perceptual.normal * 0.5 + 0.5
            : vec3(0.0);
        float perceptual_coverage = perceptual.hit ? perceptual.coverage : 0.0;
        vec4 colour_error = abs(exact.colour - perceptual_colour);
        float depth_error = abs(exact.depth - perceptual_depth);
        float normal_error = length(exact.encoded_normal - perceptual_normal);
        float coverage_error = abs(exact.coverage - perceptual_coverage);
        fragment_colour = vec4(
            max(colour_error.rgb, vec3(depth_error, normal_error, coverage_error)), 1.0);
        return;
    }
    fragment_colour = shade(perceptual);
}
