#version 450
#extension GL_GOOGLE_include_directive : require

#include "terrain_constants.glsl"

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

struct FeedbackRecord {
    uvec4 data;
    vec4 priority;
};

layout(set = 0, binding = 0, std430) readonly buffer PagePool {
    FilteredCell cells[];
} page_pool;

layout(set = 0, binding = 1, std430) readonly buffer PageTable {
    PageEntry pages[];
} page_table;

layout(set = 0, binding = 2, std430) buffer FeedbackBuffer {
    uvec4 header;
    FeedbackRecord records[];
} feedback;

layout(push_constant) uniform RenderParameters {
    vec4 camera_position;
    float camera_yaw_radians;
    float camera_pitch_radians;
    float aspect_ratio;
    float vertical_fov_degrees;
    float framebuffer_height;
    float maximum_projected_error_pixels;
    uint render_mode;
    uint feedback_capacity;
    uint page_count;
    uint root_count;
    uint frame_index;
    uint page_capacity;
    float planet_radius;
    float padding_1;
    float padding_2;
    float padding_3;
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
const uint maximum_stack_size = 64u;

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
    float distance;
    vec3 normal;
    vec4 colour;
    uint lod;
};

struct ExactReference {
    vec4 colour;
    vec3 encoded_normal;
    float depth;
    float coverage;
    bool incomplete;
};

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

bool intersect_page_interval(PageEntry page,
                             Ray ray,
                             float maximum_distance,
                             out float entry,
                             out float exit)
{
    LocalRay local = local_ray(page, ray);
    vec3 half_extent = page_half_extent(page)
        + vec3(page.centre_and_curvature_error.w);
    ivec3 normal;
    return intersect_box(local, -half_extent, half_extent, entry, exit, normal)
        && entry <= maximum_distance;
}

bool intersect_page_bound(PageEntry page, Ray ray, float maximum_distance, out float entry)
{
    float exit;
    return intersect_page_interval(page, ray, maximum_distance, entry, exit);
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
    float exit;
    ivec3 normal;
    return intersect_box(local, lower - vec3(margin), upper + vec3(margin), entry, exit, normal)
        && entry <= maximum_distance;
}

void emit_feedback(uint parent_index,
                   uint child_ordinal,
                   uint desired_lod,
                   float projected_error,
                   float entry_distance,
                   float motion_alignment)
{
    uint request_index = atomicAdd(feedback.header.x, 1u);
    if (request_index >= render_parameters.feedback_capacity) {
        atomicExchange(feedback.header.y, 1u);
        return;
    }
    feedback.records[request_index].data = uvec4(
        parent_index,
        child_ordinal,
        desired_lod,
        floatBitsToUint(projected_error)
    );
    feedback.records[request_index].priority = vec4(
        projected_error,
        max(projected_error * 4.0, 1.0),
        motion_alignment,
        entry_distance
    );
}

bool should_refine(PageEntry page, float entry_distance, uint lod_rounding, bool exact_mode)
{
    uint lod = page.data.y;
    if (lod == 0u) {
        return false;
    }
    if ((page.data.z & page_flag_curved_top_only) != 0u) {
        return false;
    }
    if (exact_mode) {
        return (page.data.z & page_flag_uniform) == 0u;
    }
    float projection_scale = tan(radians(render_parameters.vertical_fov_degrees) * 0.5);
    float footprint = max(2.0 * max(entry_distance, voxel_edge_length) * projection_scale
                              / render_parameters.framebuffer_height,
                          voxel_edge_length);
    float desired_lod = clamp(log2(footprint / voxel_edge_length), 0.0, 30.0);
    float projected_error = (page.metrics.x + page.centre_and_curvature_error.w) / footprint;
    bool has_resident_child = false;
    for (uint ordinal = 0u; ordinal < 8u; ++ordinal) {
        has_resident_child = has_resident_child || child_index(page, ordinal) != invalid_page;
    }
    float refinement_threshold = has_resident_child
        ? render_parameters.maximum_projected_error_pixels * 0.8
        : render_parameters.maximum_projected_error_pixels;
    bool footprint_requires_finer = float(lod) > floor(desired_lod) + float(lod_rounding);
    bool error_requires_finer = projected_error > refinement_threshold;
    bool detail_requires_finer = (page.data.z & page_flag_unbounded_error) != 0u;
    return footprint_requires_finer || error_requires_finer || detail_requires_finer;
}

bool intersect_curved_elevation(Ray ray,
                                float surface_elevation,
                                out float distance,
                                out vec3 position,
                                out vec2 logical_horizontal)
{
    if (ray.origin.y < surface_elevation) {
        return false;
    }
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
    result.normal = normalize(vec3(
        position.x, position.y + render_parameters.planet_radius, position.z));
    result.colour = colour * coverage * (float(occupancy) / 255.0);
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
    float interval_entry;
    float interval_exit;
    if (!intersect_page_interval(
            page, ray, result.distance, interval_entry, interval_exit)) {
        return;
    }
    interval_exit = min(interval_exit, result.distance);

    const uint interval_steps = 12u;
    bool have_above_sample = false;
    float above_distance = interval_entry;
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
        if (residual >= 0.0) {
            have_above_sample = true;
            above_distance = distance;
            continue;
        }
        if (!have_above_sample) {
            continue;
        }

        float below_distance = distance;
        for (uint iteration = 0u; iteration < 8u; ++iteration) {
            float midpoint = (above_distance + below_distance) * 0.5;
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
            if (midpoint_elevation >= terrain_elevation) {
                above_distance = midpoint;
            } else {
                below_distance = midpoint;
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
        float page_minimum_y = page.logical_bounds.w - page_width;
        float vertical_margin = page.metrics.y
            + (terrain_maximum_height_voxels - terrain_minimum_height_voxels)
                * voxel_edge_length / 255.0;
        if (any(lessThan(logical_horizontal, minimum - vec2(horizontal_margin)))
            || any(greaterThan(
                logical_horizontal,
                minimum + vec2(page_width + horizontal_margin)))
            || terrain_elevation + vertical_margin < page_minimum_y
            || terrain_elevation - vertical_margin >= page.logical_bounds.w) {
            return;
        }
        result.hit = true;
        result.distance = distance;
        result.normal = normalize(
            page.y_axis_and_half_extent.xyz
            - page.x_axis_and_half_extent.xyz * gradient.x
            - page.z_axis_and_half_extent.xyz * gradient.y);
        result.colour = vec4(1.0);
        return;
    }
}

Hit trace_uniform_page(PageEntry page, Ray ray)
{
    Hit result = Hit(false, false, maximum_float, vec3(0.0), vec4(0.0), page.data.y);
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
        result.normal = world_normal(page, local_normal);
        result.colour = colour * coverage * (float(occupancy) / 255.0);
    }
    return result;
}

Hit trace_page(PageEntry page, Ray ray)
{
    if ((page.data.z & page_flag_uniform) != 0u) {
        return trace_uniform_page(page, ray);
    }
    Hit result = Hit(false, false, maximum_float, vec3(0.0), vec4(0.0), page.data.y);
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
            maximum_t[axis] = (next_boundary - local.origin[axis]) / local.direction[axis];
            delta_t[axis] = abs(cell_edge / local.direction[axis]);
        }
    }

    for (uint visited = 0u; visited < brick_edge * 3u; ++visited) {
        FilteredCell filtered = page_pool.cells[
            page.data.x * brick_cell_count + cell_index(cell)];
        uint occupancy = filtered.metadata & 0xffu;
        uint filtered_flags = (filtered.metadata >> 16u) & 0xffu;
        float coverage = cell_face_coverage(filtered, surface_normal);
        bool starts_inside_uncertain_cell = all(equal(surface_normal, ivec3(0)))
            && (filtered_flags & ((1u << 0u) | (1u << 1u))) == 0u;
        bool curved_top_face = page.data.y != 0u
            && (page.data.z & page_flag_procedural_heightfield) != 0u
            && (page.data.z & page_flag_unbounded_error) == 0u
            && surface_normal.y > 0;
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
            result.normal = all(equal(surface_normal, ivec3(0)))
                ? normalize(-ray.direction)
                : world_normal(page, surface_normal);
            result.colour = colour;
            return result;
        }

        int axis;
        if (maximum_t.x < maximum_t.y) {
            axis = maximum_t.x < maximum_t.z ? 0 : 2;
        } else {
            axis = maximum_t.y < maximum_t.z ? 1 : 2;
        }
        if (maximum_t[axis] > exit) {
            return result;
        }
        cell[axis] += step[axis];
        if (any(lessThan(cell, ivec3(0)))
            || any(greaterThanEqual(cell, ivec3(int(brick_edge))))) {
            return result;
        }
        entry = maximum_t[axis];
        surface_normal = ivec3(0);
        surface_normal[axis] = -step[axis];
        maximum_t[axis] += delta_t[axis];
    }
    return result;
}

Hit trace_scene(Ray ray, uint lod_rounding, bool exact_mode)
{
    Hit closest = Hit(false, false, maximum_float, vec3(0.0), vec4(0.0), 0u);
    Hit resident_fallback = closest;
    for (uint root = 0u; root < render_parameters.root_count; ++root) {
        uint stack[maximum_stack_size];
        uint stack_size = 1u;
        stack[0] = root;
        while (stack_size > 0u) {
            uint page_index = stack[--stack_size];
            PageEntry page = page_table.pages[page_index];
            if ((page.data.z & page_flag_empty) != 0u) {
                continue;
            }
            float entry_distance;
            if (!intersect_page_bound(page, ray, closest.distance, entry_distance)) {
                continue;
            }

            if (should_refine(page, entry_distance, lod_rounding, exact_mode)) {
                uint intersected_children[8];
                uint intersected_count = 0u;
                bool missing_child = false;
                float projection_scale = tan(radians(render_parameters.vertical_fov_degrees) * 0.5);
                float footprint = max(2.0 * max(entry_distance, voxel_edge_length) * projection_scale
                                          / render_parameters.framebuffer_height,
                                      voxel_edge_length);
                float projected_error = (page.metrics.x + page.centre_and_curvature_error.w)
                    / footprint;

                bool procedural_heightfield =
                    (page.data.z & page_flag_procedural_heightfield) != 0u
                    && (page.data.z & page_flag_unbounded_error) == 0u;
                if (procedural_heightfield) {
                    Hit surface_hit = trace_page(page, ray);
                    if (!surface_hit.hit || surface_hit.distance >= closest.distance) {
                        if (!exact_mode) {
                            continue;
                        }
                    } else {
                        vec3 surface_position = ray.origin
                            + ray.direction * surface_hit.distance;
                        float horizontal = length(surface_position.xz);
                        float theta = atan(
                            horizontal,
                            surface_position.y + render_parameters.planet_radius);
                        vec2 logical_horizontal = horizontal > 0.0
                            ? surface_position.xz
                                * (render_parameters.planet_radius * theta / horizontal)
                            : vec2(0.0);
                        float logical_elevation = curved_elevation(surface_position);
                        vec2 logical_middle = page.logical_bounds.xy
                            + vec2(page.logical_bounds.z * 0.5);
                        float logical_middle_y = page.logical_bounds.w
                            - page.logical_bounds.z * 0.5;
                        uint horizontal_ordinal = uint(
                            logical_horizontal.x >= logical_middle.x)
                            | (uint(logical_horizontal.y >= logical_middle.y) << 2u);
                        float cell_edge = voxel_edge_length * exp2(float(page.data.y));
                        float vertical_uncertainty = page.metrics.y + cell_edge * 0.5;
                        bool visit_lower = logical_elevation - vertical_uncertainty
                            < logical_middle_y;
                        bool visit_upper = logical_elevation + vertical_uncertainty
                            >= logical_middle_y;
                        for (uint y_half = 0u; y_half < 2u; ++y_half) {
                            if ((y_half == 0u && !visit_lower)
                                || (y_half == 1u && !visit_upper)) {
                                continue;
                            }
                            uint surface_child_ordinal = horizontal_ordinal | (y_half << 1u);
                            uint surface_child = child_index(page, surface_child_ordinal);
                            if (surface_child == invalid_page) {
                                missing_child = true;
                                emit_feedback(page_index,
                                              surface_child_ordinal,
                                              page.data.y - 1u,
                                              projected_error,
                                              surface_hit.distance,
                                              0.0);
                            } else {
                                intersected_children[intersected_count++] = surface_child;
                            }
                        }
                        if (!missing_child && intersected_count != 0u
                            && stack_size + intersected_count <= maximum_stack_size) {
                            if (!exact_mode
                                && surface_hit.distance < resident_fallback.distance) {
                                resident_fallback = surface_hit;
                            }
                            for (uint index = 0u; index < intersected_count; ++index) {
                                stack[stack_size++] = intersected_children[index];
                            }
                        } else if (exact_mode) {
                            closest.incomplete = true;
                        } else {
                            surface_hit.incomplete = closest.incomplete;
                            closest = surface_hit;
                        }
                        continue;
                    }
                }

                if ((page.data.z & page_flag_uniform) != 0u) {
                    Hit uniform_hit = trace_uniform_page(page, ray);
                    if (!uniform_hit.hit || uniform_hit.distance >= closest.distance) {
                        continue;
                    }
                    LocalRay uniform_local_ray = local_ray(page, ray);
                    vec3 hit_position = uniform_local_ray.origin
                        + uniform_local_ray.direction * uniform_hit.distance;
                    uint surface_child_ordinal = uint(hit_position.x >= 0.0)
                        | (uint(hit_position.y >= 0.0) << 1u)
                        | (uint(hit_position.z >= 0.0) << 2u);
                    if (dot(uniform_hit.normal, page.y_axis_and_half_extent.xyz) > 0.5) {
                        vec3 curved_position = ray.origin
                            + ray.direction * uniform_hit.distance;
                        float horizontal = length(curved_position.xz);
                        float theta = atan(
                            horizontal,
                            curved_position.y + render_parameters.planet_radius);
                        vec2 logical_horizontal = horizontal > 0.0
                            ? curved_position.xz
                                * (render_parameters.planet_radius * theta / horizontal)
                            : vec2(0.0);
                        vec2 logical_middle = page.logical_bounds.xy
                            + vec2(page.logical_bounds.z * 0.5);
                        surface_child_ordinal = uint(logical_horizontal.x >= logical_middle.x)
                            | 2u
                            | (uint(logical_horizontal.y >= logical_middle.y) << 2u);
                    }
                    uint nearest_child = child_index(page, surface_child_ordinal);
                    if (nearest_child == invalid_page) {
                        emit_feedback(page_index,
                                      surface_child_ordinal,
                                      page.data.y - 1u,
                                      projected_error,
                                      uniform_hit.distance,
                                      0.0);
                        if (exact_mode) {
                            closest.incomplete = true;
                        } else {
                            uniform_hit.incomplete = closest.incomplete;
                            closest = uniform_hit;
                        }
                    } else if (stack_size < maximum_stack_size) {
                        if (!exact_mode && uniform_hit.distance < resident_fallback.distance) {
                            resident_fallback = uniform_hit;
                        }
                        stack[stack_size++] = nearest_child;
                    } else {
                        if (exact_mode) {
                            closest.incomplete = true;
                        } else {
                            uniform_hit.incomplete = closest.incomplete;
                            closest = uniform_hit;
                        }
                    }
                    continue;
                }

                for (uint ordinal = 0u; ordinal < 8u; ++ordinal) {
                    float child_entry;
                    if (!intersect_parent_octant(
                            page,
                            ray,
                            ordinal,
                            closest.distance,
                            page.centre_and_curvature_error.w,
                            child_entry)) {
                        continue;
                    }
                    uint child = child_index(page, ordinal);
                    if (child == invalid_page) {
                        missing_child = true;
                        if (exact_mode || render_parameters.render_mode != 4u) {
                            emit_feedback(
                                page_index,
                                ordinal,
                                page.data.y - 1u,
                                projected_error,
                                entry_distance,
                                max(dot(
                                        ray.direction,
                                        normalize(vec3(
                                            sin(render_parameters.camera_yaw_radians),
                                            0.0,
                                            cos(render_parameters.camera_yaw_radians)))),
                                    0.0));
                        }
                    } else {
                        intersected_children[intersected_count++] = child;
                    }
                }
                if (!missing_child && intersected_count > 0u
                    && stack_size + intersected_count <= maximum_stack_size) {
                    if (!exact_mode) {
                        Hit fallback = trace_page(page, ray);
                        if (fallback.hit && fallback.distance < resident_fallback.distance) {
                            resident_fallback = fallback;
                        }
                    }
                    for (uint index = 0u; index < intersected_count; ++index) {
                        stack[stack_size++] = intersected_children[index];
                    }
                    continue;
                }
                if (exact_mode) {
                    closest.incomplete = closest.incomplete || missing_child
                        || stack_size + intersected_count > maximum_stack_size;
                    continue;
                }
            }

            Hit candidate = trace_page(page, ray);
            if (candidate.hit && candidate.distance < closest.distance) {
                candidate.incomplete = closest.incomplete;
                closest = candidate;
            }
        }
    }
    return !closest.hit && resident_fallback.hit ? resident_fallback : closest;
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
    Hit finer = trace_scene(ray, 0u, false);
    Hit coarser = trace_scene(ray, 1u, false);
    if (!finer.hit) return coarser;
    if (!coarser.hit) return finer;
    float reference_distance = min(finer.distance, coarser.distance);
    float footprint = max(2.0 * reference_distance
                              * tan(radians(render_parameters.vertical_fov_degrees) * 0.5)
                              / render_parameters.framebuffer_height,
                          voxel_edge_length);
    float level_blend = fract(clamp(log2(footprint / voxel_edge_length), 0.0, 30.0));
    Hit blended = finer;
    blended.distance = mix(finer.distance, coarser.distance, level_blend);
    blended.normal = normalize(mix(finer.normal, coarser.normal, level_blend));
    blended.colour = mix(finer.colour, coarser.colour, level_blend);
    blended.lod = level_blend < 0.5 ? finer.lod : coarser.lod;
    blended.incomplete = finer.incomplete || coarser.incomplete;
    return blended;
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
        Hit hit_sample = trace_scene(
            make_ray(position + offsets[sample_index] * pixel_size), 0u, true);
        reference.colour += shade(hit_sample) * 0.25;
        if (hit_sample.hit) {
            reference.encoded_normal += (hit_sample.normal * 0.5 + 0.5) * 0.25;
            reference.depth += 1.0 / (1.0 + hit_sample.distance * 0.01) * 0.25;
            reference.coverage += 0.25;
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
        fragment_colour = exact.incomplete
            ? mix(exact.colour, vec4(1.0, 0.0, 1.0, 1.0), 0.5)
            : exact.colour;
        return;
    }
    Hit perceptual = perceptual_hit(centre_ray);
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
        float perceptual_coverage = perceptual.hit ? 1.0 : 0.0;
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
