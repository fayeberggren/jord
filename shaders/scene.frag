#version 450
#extension GL_GOOGLE_include_directive : require

#include "terrain_constants.glsl"

#include "lod_policy.glsl"
#include "page_scene.glsl"

layout(location = 0) in vec2 screen_position;
layout(location = 0) out vec4 fragment_colour;

layout(set = 0, binding = 4, std430) buffer TraversalDiagnostics {
    uint page_intersections;
    uint dda_cell_steps;
    uint hierarchy_descents;
    uint refinement_requests;
    uint traced_rays;
    uint finest_reached_lod;
    uint exact_incomplete_pixels;
    uint projected_error_violations;
    uint maximum_projected_error_bits;
    uint surface_residual_violations;
    uint maximum_surface_residual_bits;
    uint page_search_mismatches;
} traversal_diagnostics;

layout(constant_id = 0) const uint selected_render_mode = 0u;
layout(constant_id = 1) const uint diagnostics_enabled = 0u;

bool diagnostic_sample()
{
    return diagnostics_enabled != 0u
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
    if (diagnostics_enabled != 0u && incomplete) {
        atomicAdd(traversal_diagnostics.exact_incomplete_pixels, 1u);
    }
}

struct Ray {
    vec3 origin;
    vec3 direction;
    float minimum_distance;
    float maximum_distance;
    vec2 logical_interval;
    bool reference_search;
};

struct LocalRay {
    vec3 origin;
    vec3 direction;
    bool reference_search;
};

struct Hit {
    bool hit;
    bool incomplete;
    bool unsafe_approximation;
    float distance;
    float coverage;
    float error_radius;
    vec3 normal;
    uint lod;
    uint page_index;
};

struct TraversalResult {
    Hit fine;
    Hit coarse;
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

bool intersect_box_reference(LocalRay ray,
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

bool intersect_box(LocalRay ray,
                   vec3 lower_bound,
                   vec3 upper_bound,
                   out float entry,
                   out float exit,
                   out ivec3 entry_normal)
{
    // Callers ignore outputs on a miss. Define them so inlined calls need not
    // preserve unused values across the surrounding traversal loops.
    if (!ray.reference_search && selected_render_mode != 11u) {
        entry = 0.0;
        exit = 0.0;
        entry_normal = ivec3(0);
    }
    if (ray.reference_search) {
        return intersect_box_reference(ray, lower_bound, upper_bound, entry, exit, entry_normal);
    }
    bvec3 parallel = lessThan(abs(ray.direction), vec3(1.0e-8));
    if (any(bvec3(
            parallel.x && (ray.origin.x < lower_bound.x || ray.origin.x > upper_bound.x),
            parallel.y && (ray.origin.y < lower_bound.y || ray.origin.y > upper_bound.y),
            parallel.z && (ray.origin.z < lower_bound.z || ray.origin.z > upper_bound.z)))) {
        return false;
    }
    vec3 direction = mix(ray.direction, vec3(1.0), parallel);
    vec3 first = (lower_bound - ray.origin) / direction;
    vec3 second = (upper_bound - ray.origin) / direction;
    vec3 entries = mix(min(first, second), vec3(-maximum_float), parallel);
    vec3 exits = mix(max(first, second), vec3(maximum_float), parallel);
    float raw_entry = max(entries.x, max(entries.y, entries.z));
    entry = max(0.0, raw_entry);
    exit = min(exits.x, min(exits.y, exits.z));
    entry_normal = ivec3(0);
    if (raw_entry >= 0.0) {
        int axis = entries.x >= entries.y && entries.x >= entries.z ? 0
            : (entries.y >= entries.z ? 1 : 2);
        entry_normal[axis] = ray.direction[axis] > 0.0 ? -1 : 1;
    }
    return entry <= exit;
}

LocalRay local_ray(PageEntry page, Ray ray)
{
    vec3 from_centre = ray.origin - page.centre_and_curvature_error.xyz;
    LocalRay local;
    local.reference_search = ray.reference_search;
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

vec3 world_normal(PageEntry page, ivec3 local_normal)
{
    return normalize(page.x_axis_and_half_extent.xyz * float(local_normal.x)
                     + page.y_axis_and_half_extent.xyz * float(local_normal.y)
                     + page.z_axis_and_half_extent.xyz * float(local_normal.z));
}

bool solid_voxel(PageEntry page, ivec3 cell)
{
    if (selected_render_mode == 6u && (page.data.z & page_flag_height_samples) != 0u) {
        atomicAdd(traversal_diagnostics.page_search_mismatches, 1u);
    }
    uvec3 bordered = uvec3(cell + ivec3(1));
    uint column = bordered.x + bordered.z * height_grid_edge;
    if ((page.data.z & page_flag_packed_columns) != 0u) {
        uint packed = page_pool.words[page.data.x
            + column / packed_columns_per_word];
        uint count = (packed >> ((column % packed_columns_per_word) * packed_column_bits))
            & ((1u << packed_column_bits) - 1u);
        return bordered.y < count;
    }
    uint mask = page_pool.words[page.data.x + column];
    return (mask & (1u << bordered.y)) != 0u;
}



float cell_face_coverage(PageEntry page, ivec3 cell, ivec3 normal)
{
    if (!solid_voxel(page, cell)) {
        return 0.0;
    }
    return all(equal(normal, ivec3(0))) || !solid_voxel(page, cell + normal) ? 1.0 : 0.0;
}

float decoded_surface_height(uint encoded_height)
{
    return uintBitsToFloat(encoded_height) * voxel_edge_length;
}

float page_height_sample(PageEntry page, ivec2 grid_position)
{
    if (selected_render_mode == 6u && (page.data.z & page_flag_height_samples) == 0u) {
        atomicAdd(traversal_diagnostics.page_search_mismatches, 1u);
    }
    uint sample_index = uint(grid_position.x + 1)
        + uint(grid_position.y + 1) * height_grid_edge;
    return decoded_surface_height(
        page_pool.words[page.data.x + sample_index]);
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

bool logical_horizontal_overlap_reference(vec2 lower, vec2 upper, Ray ray)
{
    if (ray.origin.y <= -render_parameters.planet_radius) {
        return true;
    }
    float entry = ray.logical_interval.x;
    float exit = ray.logical_interval.y;
    lower -= vec2(voxel_edge_length);
    upper += vec2(voxel_edge_length);
    for (uint axis = 0u; axis < 2u; ++axis) {
        float direction = ray.direction.xz[axis];
        if (abs(direction) < 1.0e-8) {
            if (lower[axis] > 0.0 || upper[axis] < 0.0) {
                return false;
            }
        } else {
            float first = lower[axis] / direction;
            float second = upper[axis] / direction;
            entry = max(entry, min(first, second));
            exit = min(exit, max(first, second));
        }
    }
    return entry <= exit;
}

bool logical_horizontal_overlap(vec2 lower, vec2 upper, Ray ray)
{
    if (ray.reference_search || selected_render_mode == 8u) {
        return logical_horizontal_overlap_reference(lower, upper, ray);
    }
    if (ray.origin.y <= -render_parameters.planet_radius) {
        return true;
    }
    lower -= vec2(voxel_edge_length);
    upper += vec2(voxel_edge_length);
    bvec2 parallel = lessThan(abs(ray.direction.xz), vec2(1.0e-8));
    if ((parallel.x && (lower.x > 0.0 || upper.x < 0.0))
        || (parallel.y && (lower.y > 0.0 || upper.y < 0.0))) {
        return false;
    }
    vec2 direction = mix(ray.direction.xz, vec2(1.0), parallel);
    vec2 first = lower / direction;
    vec2 second = upper / direction;
    vec2 entries = mix(min(first, second), vec2(-maximum_float), parallel);
    vec2 exits = mix(max(first, second), vec2(maximum_float), parallel);
    return max(ray.logical_interval.x, max(entries.x, entries.y))
        <= min(ray.logical_interval.y, min(exits.x, exits.y));
}

bool intersect_page_interval(PageEntry page,
                             Ray ray,
                             float maximum_distance,
                             out float entry,
                             out float exit)
{
    if (!ray.reference_search && selected_render_mode != 11u) {
        entry = 0.0;
        exit = 0.0;
    }
    record_page_intersection();
    if (!logical_horizontal_overlap(page.logical_bounds.xy,
                                    page.logical_bounds.xy + vec2(page.logical_bounds.z), ray)) {
        return false;
    }
    LocalRay local = local_ray(page, ray);
    vec3 lower = -page_half_extent(page);
    vec3 upper = page_half_extent(page);
    page_surface_bounds(page, 0xfu, lower, upper);
    if (lower.y > upper.y) {
        return false;
    }
    vec3 margin = vec3(page.centre_and_curvature_error.w);
    ivec3 normal;
    if (!intersect_box(local, lower - margin, upper + margin, entry, exit, normal)) {
        return false;
    }
    entry = max(entry, ray.minimum_distance);
    exit = min(exit, ray.maximum_distance);
    return entry <= exit && entry <= maximum_distance;
}

uint horizontal_quadrant_mask(vec2 lower, float width, Ray ray)
{
    if (ray.origin.y <= -render_parameters.planet_radius) {
        return 15u;
    }
    vec4 lower_x = lower.x + vec4(0.0, 1.0, 0.0, 1.0) * width * 0.5;
    vec4 lower_z = lower.y + vec4(0.0, 0.0, 1.0, 1.0) * width * 0.5;
    vec4 upper_x = lower_x + width * 0.5 + voxel_edge_length;
    vec4 upper_z = lower_z + width * 0.5 + voxel_edge_length;
    lower_x -= voxel_edge_length;
    lower_z -= voxel_edge_length;
    bvec2 parallel = lessThan(abs(ray.direction.xz), vec2(1.0e-8));
    vec2 direction = mix(ray.direction.xz, vec2(1.0), parallel);
    vec4 first_x = lower_x / direction.x;
    vec4 second_x = upper_x / direction.x;
    vec4 first_z = lower_z / direction.y;
    vec4 second_z = upper_z / direction.y;
    vec4 entry_x = parallel.x ? vec4(-maximum_float) : min(first_x, second_x);
    vec4 exit_x = parallel.x ? vec4(maximum_float) : max(first_x, second_x);
    vec4 entry_z = parallel.y ? vec4(-maximum_float) : min(first_z, second_z);
    vec4 exit_z = parallel.y ? vec4(maximum_float) : max(first_z, second_z);
    bvec4 overlap = lessThanEqual(max(vec4(ray.logical_interval.x), max(entry_x, entry_z)),
                                 min(vec4(ray.logical_interval.y), min(exit_x, exit_z)));
    uint mask = 0u;
    for (uint quadrant = 0u; quadrant < 4u; ++quadrant) {
        if (overlap[quadrant]
            && !(parallel.x && (lower_x[quadrant] > 0.0 || upper_x[quadrant] < 0.0))
            && !(parallel.y && (lower_z[quadrant] > 0.0 || upper_z[quadrant] < 0.0))) {
            mask |= 1u << quadrant;
        }
    }
    return mask;
}

bool intersect_parent_octant(PageEntry page,
                             Ray ray,
                             uint ordinal,
                             uint horizontal_mask,
                             float maximum_distance,
                             float margin,
                             out float entry)
{
    if (!ray.reference_search && selected_render_mode != 11u) {
        entry = 0.0;
    }
    uint horizontal_quadrant = (ordinal & 1u) | ((ordinal & 4u) >> 1u);
    if (ray.reference_search || selected_render_mode == 8u || selected_render_mode == 9u) {
        vec2 logical_lower = page.logical_bounds.xy
            + vec2(float(ordinal & 1u), float((ordinal & 4u) >> 2u))
                * page.logical_bounds.z * 0.5;
        if (!logical_horizontal_overlap(logical_lower,
                                        logical_lower + vec2(page.logical_bounds.z * 0.5), ray)) {
            return false;
        }
    } else if ((horizontal_mask & (1u << horizontal_quadrant)) == 0u) {
        return false;
    }
    LocalRay local = local_ray(page, ray);
    vec3 half_extent = page_half_extent(page);
    vec3 lower = -half_extent;
    if ((ordinal & 1u) != 0u) lower.x = 0.0;
    if ((ordinal & 2u) != 0u) lower.y = 0.0;
    if ((ordinal & 4u) != 0u) lower.z = 0.0;
    vec3 upper = lower + half_extent;
    if (ray.reference_search || selected_render_mode == 10u) {
        page_surface_bounds(page, 1u << horizontal_quadrant, lower, upper);
    } else {
        page_quadrant_surface_bounds(page, horizontal_quadrant, lower, upper);
    }
    if (lower.y > upper.y) {
        return false;
    }
    float exit;
    ivec3 normal;
    if (!intersect_box(local, lower - vec3(margin), upper + vec3(margin), entry, exit, normal)) {
        return false;
    }
    entry = max(entry, ray.minimum_distance);
    exit = min(exit, ray.maximum_distance);
    return entry <= exit && entry <= maximum_distance;
}

bool intersect_curved_elevation_from_either_side(
    Ray ray,
    float surface_elevation,
    out float distance,
    out vec3 position,
    out vec2 logical_horizontal)
{
    if (!ray.reference_search && selected_render_mode != 11u) {
        distance = maximum_float;
        position = vec3(0.0);
        logical_horizontal = vec2(0.0);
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

bool intersect_curved_elevation(Ray ray,
                                float surface_elevation,
                                out float distance,
                                out vec3 position,
                                out vec2 logical_horizontal)
{
    if (!ray.reference_search && selected_render_mode != 11u) {
        distance = maximum_float;
        position = vec3(0.0);
        logical_horizontal = vec2(0.0);
    }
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
    float coverage = cell_face_coverage(page, cell, ivec3(0, 1, 0));
    if (coverage == 0.0) {
        return;
    }
    result.hit = true;
    result.distance = distance;
    result.coverage = coverage;
    result.error_radius = 0.0;
    result.unsafe_approximation = false;
    result.normal = normalize(vec3(
        position.x, position.y + render_parameters.planet_radius, position.z));
}

void set_refinement_surface_proxy(PageEntry page, float distance, inout Hit result)
{
    result.hit = true;
    result.distance = distance;
    result.coverage = 1.0;
    result.error_radius = page.metrics.x + page.centre_and_curvature_error.w;
    result.unsafe_approximation = true;
    result.normal = page.y_axis_and_half_extent.xyz;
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
}

void trace_coarse_curved_terrain(PageEntry page, Ray ray,
                                float interval_entry, float interval_exit, inout Hit result)
{
    if ((page.data.z & page_flag_height_samples) == 0u) {
        return;
    }
    float page_width = page.logical_bounds.z;
    float horizontal_margin = page_width * 1.0e-5;
    vec2 minimum = page.logical_bounds.xy;
    float page_minimum_y = page.logical_bounds.w - page_width;
    float surface_uncertainty = page.metrics.z;
    // The caller already intersected this page. Its nearest-hit cutoff only
    // rejects entry; the returned exit is not shortened by that cutoff.
    if (ray.reference_search || selected_render_mode == 14u) {
        if (!intersect_page_interval(
                page, ray, result.distance, interval_entry, interval_exit)) {
            return;
        }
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
        ivec3 local_normal = ivec3(0);
        local_normal[axis] = side < 0.0 ? -1 : 1;
        float coverage = cell_face_coverage(page, cell_position, local_normal);
        if (coverage == 0.0) {
            continue;
        }
        result.hit = true;
        result.distance = candidate_distance;
        result.coverage = coverage;
        result.error_radius = 0.0;
        result.unsafe_approximation = false;
        result.normal = world_normal(page, local_normal);
    }
    return result;
}

Hit trace_page(PageEntry page, Ray ray, float interval_entry, float interval_exit)
{
    if ((page.data.z & page_flag_uniform) != 0u) {
        return trace_uniform_page(page, ray);
    }
    Hit result = empty_hit(page.data.y);
    trace_coarse_curved_terrain(page, ray, interval_entry, interval_exit, result);
    if ((page.data.z & page_flag_height_samples) != 0u) {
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
        float coverage = cell_face_coverage(page, cell, surface_normal);
        if (coverage > 0.0 && entry < result.distance) {
            result.hit = true;
            result.distance = entry;
            result.coverage = coverage;
            result.error_radius = page.metrics.x + page.centre_and_curvature_error.w;
            result.unsafe_approximation = page.data.y != 0u;
            result.normal = all(equal(surface_normal, ivec3(0)))
                ? normalize(-ray.direction)
                : world_normal(page, surface_normal);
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

TraversalResult trace_hierarchy_impl(Ray ray, bool exact_mode, bool optimized_search)
{
    ray.reference_search = !optimized_search;
    bool cached_parent_ordinal = optimized_search || selected_render_mode == 7u;
    record_traced_ray();
    Hit empty = empty_hit(0u);
    TraversalResult result = TraversalResult(
        empty, empty, invalid_page, invalid_page, true);
    if (ray.maximum_distance < ray.minimum_distance) {
        return result;
    }
    float nearest_missing_entry = maximum_float;
    for (uint root = 0u; root < render_parameters.root_count; ++root) {
        if ((page_table.pages[root].data.z & page_flag_empty) != 0u) {
            continue;
        }
        uint current = root;
        uint completed_child = invalid_page;
        while (current != invalid_page) {
            PageEntry page = page_table.pages[current];
            LocalRay local = local_ray(page, ray);
            uint near_mask = (local.direction.x < 0.0 ? 1u : 0u)
                | (local.direction.y < 0.0 ? 2u : 0u)
                | (local.direction.z < 0.0 ? 4u : 0u);
            uint next_child = 0u;
            bool refine = true;
            if (completed_child == invalid_page) {
                record_reached_lod(page.data.y);
                float entry;
                float exit;
                if (!intersect_page_interval(page, ray,
                        result.fine.distance + result.fine.error_radius, entry, exit)) {
                    refine = false;
                } else {
                    bool exact_representation = page.data.y == 0u
                        || (page.data.z & (page_flag_uniform | page_flag_curved_top_only)) != 0u;
                    float footprint = jord_shared_pixel_footprint(
                        entry, render_parameters.vertical_fov_degrees,
                        render_parameters.framebuffer_height, voxel_edge_length);
                    uint coarser = jord_shared_coarser_lod(
                        jord_shared_continuous_lod(footprint, voxel_edge_length, 30u), 30u);
                    bool requires_descendants = !exact_representation
                        && (exact_mode || page.data.y > coarser
                            || (page.data.z & page_flag_unbounded_error) != 0u
                            || page.metrics.x + page.centre_and_curvature_error.w
                                > footprint * render_parameters.maximum_projected_error_pixels);
                    if (!requires_descendants) {
                        Hit candidate = trace_page(page, ray, entry, exit);
                        candidate.page_index = current;
                        if (!candidate.hit) {
                            refine = false;
                        } else {
                            float continuous_level;
                            uint finer_level;
                            uint coarser_level;
                            float blend;
                            bool bounded;
                            page_lod_decision(page, candidate, entry, continuous_level,
                                              finer_level, coarser_level, blend, bounded, refine);
                            if (exact_mode) {
                                refine = !exact_representation;
                            }
                            if (!exact_mode && bounded && page.data.y == coarser_level
                                && candidate.distance < result.coarse.distance) {
                                result.coarse = candidate;
                                result.coarse_page = current;

                            }
                            if (!refine
                                && (candidate.distance < result.fine.distance
                                    || (candidate.distance == result.fine.distance
                                        && current < result.fine.page_index))) {
                                result.fine = candidate;

                            }
                        }
                    }
                    if (refine) {
                        record_hierarchy_descent();
                    }
                }
            } else if (cached_parent_ordinal) {
                next_child = (completed_child ^ near_mask) + 1u;
            } else {
                for (uint position = 0u; position < 8u; ++position) {
                    if (child_index(page, position ^ near_mask) == completed_child) {
                        next_child = position + 1u;
                        break;
                    }
                }
            }

            uint next = invalid_page;
            if (refine && (selected_render_mode == 16u || next_child < 8u)) {
                uint horizontal_mask = ray.reference_search
                    || selected_render_mode == 8u || selected_render_mode == 9u ? 15u
                    : horizontal_quadrant_mask(page.logical_bounds.xy, page.logical_bounds.z, ray);
                for (uint position = next_child; position < 8u; ++position) {
                    uint ordinal = position ^ near_mask;
                    float entry;
                    if (!intersect_parent_octant(page, ray, ordinal, horizontal_mask,
                                                 result.fine.distance + result.fine.error_radius,
                                                 page.centre_and_curvature_error.w, entry)) {
                        continue;
                    }
                    uint child = child_index(page, ordinal);
                    if (child == invalid_page) {
                        nearest_missing_entry = min(nearest_missing_entry, entry);
                        record_refinement_request();
                        continue;
                    }
                    if ((page_table.pages[child].data.z & page_flag_empty) == 0u) {
                        next = child;
                        break;
                    }
                }
            }
            if (next != invalid_page) {
                current = next;
                completed_child = invalid_page;
            } else {
                completed_child = cached_parent_ordinal ? floatBitsToUint(page.metrics.w) : current;
                current = current == root ? invalid_page : page.data.w;
            }
        }
    }
    result.fine_complete = nearest_missing_entry == maximum_float
        || (result.fine.hit
            && result.fine.distance + result.fine.error_radius < nearest_missing_entry);
    result.fine.incomplete = !result.fine_complete;
    if (result.fine.hit && result.coarse_page != invalid_page) {
        for (uint ancestor = result.fine.page_index; ancestor != invalid_page;
             ancestor = page_table.pages[ancestor].data.w) {
            if (ancestor == result.coarse_page) {
                result.fine_lineage = ancestor;
                break;
            }
        }
    }
    return result;
}

TraversalResult trace_hierarchy(Ray ray, bool exact_mode)
{
    // GPU-test references: mode 5 also scans parent links; mode 7 keeps cached
    // parent links with scalar intersections; mode 8 only uses scalar horizontal
    // bounds, isolating their cost from the three-axis box intersection. Mode 9
    // checks each child horizontally instead of sharing a four-quadrant mask.
    // Mode 10 isolates the general quadrant-mask bounds loop. Mode 11 keeps
    // unspecified intersection outputs on misses to compare their live-state cost.
    return trace_hierarchy_impl(ray, exact_mode,
        selected_render_mode != 5u && selected_render_mode != 7u);
}

bool curved_sphere_interval(Ray ray, float elevation, out float entry, out float exit)
{
    float radius = render_parameters.planet_radius;
    float half_b = dot(ray.origin, ray.direction) + radius * ray.direction.y;
    float constant = dot(ray.origin, ray.origin)
        + 2.0 * radius * (ray.origin.y - elevation) - elevation * elevation;
    float discriminant = half_b * half_b - constant;
    if (discriminant < 0.0) {
        return false;
    }
    float root = sqrt(discriminant);
    float first = -half_b - (half_b >= 0.0 ? root : -root);
    float second = abs(first) > 1.0e-8 ? constant / first : -half_b;
    entry = max(0.0, min(first, second));
    exit = max(first, second);
    return entry <= exit;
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
    Ray ray = Ray(
        render_parameters.camera_position.xyz,
        normalize(camera_forward
                  + position.x * render_parameters.aspect_ratio * projection_scale * camera_right
                  + position.y * projection_scale * camera_down),
        0.0, maximum_float, vec2(0.0, maximum_float), false
    );
    float entry;
    float exit;
    if (!curved_sphere_interval(ray, render_parameters.maximum_surface_elevation, entry, exit)) {
        ray.maximum_distance = -1.0;
        return ray;
    }
    ray.minimum_distance = entry;
    ray.maximum_distance = exit;
    float minimum_elevation = render_parameters.minimum_surface_elevation;
    if (minimum_elevation > -render_parameters.planet_radius
        && ray.origin.y >= minimum_elevation
        && curved_sphere_interval(ray, minimum_elevation, entry, exit)) {
        ray.maximum_distance = min(ray.maximum_distance, entry);
    }
    float horizontal_speed = length(ray.direction.xz);
    if (horizontal_speed > 1.0e-8) {
        float radius = render_parameters.planet_radius;
        vec2 distances = vec2(ray.minimum_distance, ray.maximum_distance);
        ray.logical_interval = radius / horizontal_speed
            * atan(horizontal_speed * distances,
                   vec2(radius + ray.origin.y) + ray.direction.y * distances);
    }
    return ray;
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
    return vec4(vec3(brightness), 1.0);
}

Hit blend_loaded_lods(TraversalResult traversal)
{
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
    blended.lod = blend < 0.5 ? traversal.fine.lod : traversal.coarse.lod;
    return blended;
}

bool same_hit(Hit left, Hit right)
{
    return left.hit == right.hit && left.incomplete == right.incomplete
        && left.unsafe_approximation == right.unsafe_approximation
        && left.distance == right.distance && left.coverage == right.coverage
        && left.error_radius == right.error_radius
        && all(equal(left.normal, right.normal))
        && left.lod == right.lod && left.page_index == right.page_index;
}

Hit perceptual_hit(Ray ray)
{
    TraversalResult traversal = trace_hierarchy(ray, false);
    Hit result = blend_loaded_lods(traversal);
    // Mode 6 compares every pixel during the GPU regression without changing
    // the displayed view. Production diagnostics compare their usual samples.
    if (selected_render_mode == 6u || diagnostic_sample()) {
        TraversalResult reference = trace_hierarchy_impl(ray, false, false);
        if (!same_hit(traversal.fine, reference.fine)
            || !same_hit(traversal.coarse, reference.coarse)
            || traversal.fine_lineage != reference.fine_lineage
            || traversal.coarse_page != reference.coarse_page
            || traversal.fine_complete != reference.fine_complete
            || !same_hit(result, blend_loaded_lods(reference))) {
            atomicAdd(traversal_diagnostics.page_search_mismatches, 1u);
        }
    }
    return result;
}

void record_projected_error(Hit hit)
{
    if (diagnostics_enabled == 0u || !hit.hit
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
    if ((page.data.z & page_flag_height_samples) == 0u) {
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
    if (selected_render_mode == 6u) {
        uint test_index = uint(gl_FragCoord.x)
            + uint(gl_FragCoord.y) * uint(render_parameters.framebuffer_height
                * render_parameters.aspect_ratio);
        if (test_index < 15625u) {
            // Every combination of origins on, inside, and outside the box,
            // and positive, negative, zero, or nearly parallel directions.
            LocalRay test_ray;
            test_ray.reference_search = false;
            const float directions[5] = float[](-1.0, -1.0e-9, 0.0, 1.0e-9, 1.0);
            for (uint axis = 0u; axis < 3u; ++axis) {
                test_ray.origin[axis] = float(test_index % 5u) - 2.0;
                test_index /= 5u;
                test_ray.direction[axis] = directions[test_index % 5u];
                test_index /= 5u;
            }
            float entry, exit, reference_entry, reference_exit;
            ivec3 normal, reference_normal;
            bool hit = intersect_box(test_ray, vec3(-1.0), vec3(1.0), entry, exit, normal);
            bool reference_hit = intersect_box_reference(test_ray, vec3(-1.0), vec3(1.0),
                reference_entry, reference_exit, reference_normal);
            if (hit != reference_hit || (hit && (entry != reference_entry
                    || exit != reference_exit || any(notEqual(normal, reference_normal))))) {
                atomicAdd(traversal_diagnostics.page_search_mismatches, 1u);
            }
            Ray logical_ray = Ray(vec3(0.0), test_ray.direction,
                0.0, maximum_float,
                vec2(test_ray.origin.y, test_ray.origin.y + 2.0), false);
            vec2 lower = test_ray.origin.xz - vec2(1.0);
            vec2 upper = test_ray.origin.xz + vec2(1.0);
            if (logical_horizontal_overlap(lower, upper, logical_ray)
                != logical_horizontal_overlap_reference(lower, upper, logical_ray)) {
                atomicAdd(traversal_diagnostics.page_search_mismatches, 1u);
            }
            uint quadrant_mask = horizontal_quadrant_mask(lower, 2.0, logical_ray);
            for (uint quadrant = 0u; quadrant < 4u; ++quadrant) {
                vec2 quadrant_lower = lower + vec2(float(quadrant & 1u), float(quadrant >> 1u));
                if (((quadrant_mask & (1u << quadrant)) != 0u)
                    != logical_horizontal_overlap_reference(quadrant_lower,
                                                            quadrant_lower + vec2(1.0), logical_ray)) {
                    atomicAdd(traversal_diagnostics.page_search_mismatches, 1u);
                }
            }
        }
    }
    Ray centre_ray = make_ray(screen_position);

    if (selected_render_mode == 1u) {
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
    if (selected_render_mode == 2u) {
        fragment_colour = perceptual.hit
            ? vec4(perceptual.normal * 0.5 + 0.5, 1.0)
            : vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }
    if (selected_render_mode == 3u) {
        float depth = perceptual.hit ? 1.0 / (1.0 + perceptual.distance * 0.01) : 0.0;
        fragment_colour = vec4(vec3(depth), 1.0);
        return;
    }
    if (selected_render_mode == 4u) {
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
