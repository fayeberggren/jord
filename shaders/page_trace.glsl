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

float cell_edge_for_lod(uint lod)
{
    // voxel_edge_length = 2^-4; exact IEEE-754 power-of-two exponent without SFU exp2.
    return uintBitsToFloat((123u + lod) << 23u);
}

bool intersect_box_interval(LocalRay ray,
                            vec3 lower_bound,
                            vec3 upper_bound,
                            out float entry,
                            out float exit)
{
    if (!ray.reference_search && selected_render_mode != 11u) {
        entry = 0.0;
        exit = 0.0;
    }
    if (ray.reference_search) {
        ivec3 unused_normal;
        return intersect_box_reference(ray, lower_bound, upper_bound, entry, exit, unused_normal);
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
    entry = max(0.0, max(entries.x, max(entries.y, entries.z)));
    exit = min(exits.x, min(exits.y, exits.z));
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

bool solid_voxel(PageEntry page, ivec3 cell, uvec2 payload_address)
{
    if (selected_render_mode == 6u && (page.data.z & page_flag_height_samples) != 0u) {
        atomicAdd(traversal_diagnostics.page_search_mismatches, 1u);
    }
    uvec3 bordered = uvec3(cell + ivec3(1));
    uint column = bordered.x + bordered.z * height_grid_edge;
    if ((page.data.z & page_flag_packed_columns) != 0u) {
        uint packed = payload_word(payload_address, page.data.x
            + column / packed_columns_per_word);
        uint count = (packed >> ((column % packed_columns_per_word) * packed_column_bits))
            & ((1u << packed_column_bits) - 1u);
        return bordered.y < count;
    }
    uint mask = payload_word(payload_address, page.data.x + column);
    return (mask & (1u << bordered.y)) != 0u;
}



float cell_face_coverage(PageEntry page, ivec3 cell, ivec3 normal)
{
    uvec2 payload_address = page_payload_address(page);
    if (!solid_voxel(page, cell, payload_address)) {
        return 0.0;
    }
    return all(equal(normal, ivec3(0)))
        || !solid_voxel(page, cell + normal, payload_address) ? 1.0 : 0.0;
}

float decoded_surface_height(uint encoded_height)
{
    return uintBitsToFloat(encoded_height) * voxel_edge_length;
}

float page_height_sample(PageEntry page, ivec2 grid_position, uvec2 payload_address)
{
    if (selected_render_mode == 6u && (page.data.z & page_flag_height_samples) == 0u) {
        atomicAdd(traversal_diagnostics.page_search_mismatches, 1u);
    }
    uint sample_index = uint(grid_position.x + 1)
        + uint(grid_position.y + 1) * height_grid_edge;
    return decoded_surface_height(
        payload_word(payload_address, page.data.x + sample_index));
}

float coarse_surface_height(PageEntry page,
                            vec2 logical_horizontal,
                            uvec2 payload_address)
{
    float cell_edge = page.logical_bounds.z / float(brick_edge);
    vec2 grid_position = (logical_horizontal - page.logical_bounds.xy) / cell_edge;
    ivec2 lower = clamp(
        ivec2(floor(grid_position)), ivec2(0), ivec2(int(brick_edge) - 1));
    vec2 interpolation = clamp(grid_position - vec2(lower), vec2(0.0), vec2(1.0));
    float h0 = page_height_sample(page, lower, payload_address);
    float h1 = page_height_sample(page, lower + ivec2(1, 0), payload_address);
    float h2 = page_height_sample(page, lower + ivec2(0, 1), payload_address);
    float h3 = page_height_sample(page, lower + ivec2(1, 1), payload_address);
    return mix(mix(h0, h1, interpolation.x),
               mix(h2, h3, interpolation.x),
               interpolation.y);
}

bool coarse_surface_sample_addr(PageEntry page,
                                vec2 logical_horizontal,
                                uvec2 payload_address,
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
    float h0 = page_height_sample(page, lower, payload_address);
    float h1 = page_height_sample(page, lower + ivec2(1, 0), payload_address);
    float h2 = page_height_sample(page, lower + ivec2(0, 1), payload_address);
    float h3 = page_height_sample(page, lower + ivec2(1, 1), payload_address);
    height = mix(mix(h0, h1, interpolation.x),
                 mix(h2, h3, interpolation.x),
                 interpolation.y);
    gradient = vec2(
        mix(h1 - h0, h3 - h2, interpolation.y),
        mix(h2 - h0, h3 - h1, interpolation.x)
    ) / cell_edge;
    coverage = 1.0;
    return true;
}

bool coarse_surface_sample(PageEntry page,
                           vec2 logical_horizontal,
                           out float height,
                           out float coverage,
                           out vec2 gradient)
{
    return coarse_surface_sample_addr(
        page, logical_horizontal, page_payload_address(page), height, coverage, gradient);
}

bool logical_horizontal_overlap_reference(vec2 lower, vec2 upper, Ray ray)
{
    if (ray.origin.y <= -render_parameters.planet_radius) {
        return true;
    }
    float entry = ray.logical_interval.x;
    float exit = ray.logical_interval.y;
    vec2 origin_xz = ray.origin.xz;
    float pad = ray.horizontal_pad;
    lower = lower - origin_xz - vec2(pad);
    upper = upper - origin_xz + vec2(pad);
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
    vec2 origin_xz = ray.origin.xz;
    float pad = ray.horizontal_pad;
    lower = lower - origin_xz - vec2(pad);
    upper = upper - origin_xz + vec2(pad);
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

float page_seam_margin(PageEntry page)
{
    return max(page.centre_and_curvature_error.w, cell_edge_for_lod(page.data.y) * 1.0e-4);
}

bool intersect_page_interval_local(PageEntry page,
                                   Ray ray,
                                   LocalRay local,
                                   vec3 half_extent,
                                   float seam_margin,
                                   uvec2 payload_address,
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
    vec3 lower = -half_extent;
    vec3 upper = half_extent;
    page_surface_bounds_addr(page, 0xfu, payload_address, lower, upper);
    if (lower.y > upper.y) {
        return false;
    }
    vec3 margin = vec3(seam_margin);
    if (!intersect_box_interval(local, lower - margin, upper + margin, entry, exit)) {
        return false;
    }
    entry = max(entry, ray.minimum_distance);
    exit = min(exit, ray.maximum_distance);
    return entry <= exit && entry <= maximum_distance;
}

bool intersect_page_interval(PageEntry page,
                             Ray ray,
                             float maximum_distance,
                             out float entry,
                             out float exit)
{
    return intersect_page_interval_local(
        page, ray, local_ray(page, ray), page_half_extent(page),
        page_seam_margin(page), page_payload_address(page),
        maximum_distance, entry, exit);
}

uint horizontal_quadrant_mask(vec2 lower, float width, Ray ray)
{
    if (ray.origin.y <= -render_parameters.planet_radius) {
        return 15u;
    }
    vec2 origin_xz = ray.origin.xz;
    float pad = ray.horizontal_pad;
    vec4 lower_x = (lower.x - origin_xz.x) + vec4(0.0, 1.0, 0.0, 1.0) * width * 0.5;
    vec4 lower_z = (lower.y - origin_xz.y) + vec4(0.0, 0.0, 1.0, 1.0) * width * 0.5;
    vec4 upper_x = lower_x + width * 0.5 + pad;
    vec4 upper_z = lower_z + width * 0.5 + pad;
    lower_x -= pad;
    lower_z -= pad;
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
                             LocalRay local,
                             vec3 half_extent,
                             uvec2 payload_address,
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
    vec3 lower = -half_extent;
    if ((ordinal & 1u) != 0u) lower.x = 0.0;
    if ((ordinal & 2u) != 0u) lower.y = 0.0;
    if ((ordinal & 4u) != 0u) lower.z = 0.0;
    vec3 upper = lower + half_extent;
    if (ray.reference_search || selected_render_mode == 10u) {
        page_surface_bounds_addr(page, 1u << horizontal_quadrant, payload_address, lower, upper);
    } else {
        page_quadrant_surface_bounds_addr(page, horizontal_quadrant, payload_address, lower, upper);
    }
    if (lower.y > upper.y) {
        return false;
    }
    float exit;
    if (!intersect_box_interval(local, lower - vec3(margin), upper + vec3(margin), entry, exit)) {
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
        : -half_b;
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
    return curved_elevation(ray.origin) >= surface_elevation
        && intersect_curved_elevation_from_either_side(
            ray, surface_elevation, distance, position, logical_horizontal);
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
    vec3 normal = normalize(
        page.y_axis_and_half_extent.xyz
        - page.x_axis_and_half_extent.xyz * gradient.x
        - page.z_axis_and_half_extent.xyz * gradient.y);
    if (dot(ray.direction, normal) >= 0.0) {
        return;
    }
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
    result.normal = normal;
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

    uvec2 payload_address = page_payload_address(page);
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
    vec2 min_bound = minimum - vec2(horizontal_margin);
    vec2 max_bound = minimum + vec2(page_width + horizontal_margin);
    float global_min_y = max(page_minimum_y, terrain_minimum_height_voxels * voxel_edge_length);
    float global_max_y = min(page.logical_bounds.w, terrain_maximum_height_voxels * voxel_edge_length);
    float radius = render_parameters.planet_radius;
    for (uint step_index = 0u; step_index <= interval_steps; ++step_index) {
        float distance = mix(
            interval_entry, interval_exit, float(step_index) / float(interval_steps));
        vec3 position = ray.origin + ray.direction * distance;
        float horizontal = length(position.xz);
        float theta = atan(horizontal, position.y + radius);
        vec2 logical_horizontal = horizontal > 0.0
            ? position.xz * (radius * theta / horizontal)
            : vec2(0.0);
        bool inside_horizontal = all(greaterThanEqual(logical_horizontal, min_bound))
            && all(lessThanEqual(logical_horizontal, max_bound));
        if (!inside_horizontal) {
            have_possible_surface_interval = false;
            have_above_sample = false;
            continue;
        }
        float elevation = curved_elevation(position);
        float terrain_elevation = coarse_surface_height(page, logical_horizontal, payload_address);
        float residual = elevation - terrain_elevation;
        float possible_minimum_elevation = max(terrain_elevation - surface_uncertainty, global_min_y);
        float possible_maximum_elevation = min(terrain_elevation + surface_uncertainty, global_max_y);
        if (possible_minimum_elevation <= possible_maximum_elevation) {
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
        if (abs(residual) < nearest_residual) {
            nearest_residual = abs(residual);
            nearest_residual_distance = distance;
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
            float midpoint_theta = atan(midpoint_horizontal, midpoint_position.y + radius);
            vec2 midpoint_logical = midpoint_horizontal > 0.0
                ? midpoint_position.xz * (radius * midpoint_theta / midpoint_horizontal)
                : vec2(0.0);
            float midpoint_elevation = curved_elevation(midpoint_position);
            terrain_elevation = coarse_surface_height(page, midpoint_logical, payload_address);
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
        theta = atan(horizontal, position.y + radius);
        logical_horizontal = horizontal > 0.0
            ? position.xz * (radius * theta / horizontal)
            : vec2(0.0);
        float coverage;
        vec2 gradient;
        coarse_surface_sample_addr(
            page, logical_horizontal, payload_address, terrain_elevation, coverage, gradient);
        if (any(lessThan(logical_horizontal, min_bound))
            || any(greaterThan(logical_horizontal, max_bound))
            || terrain_elevation < page_minimum_y
            || terrain_elevation >= page.logical_bounds.w) {
            have_above_sample = false;
            continue;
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
    float tangential_margin = page_seam_margin(page);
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

Hit trace_page_local(PageEntry page,
                     Ray ray,
                     LocalRay local,
                     vec3 half_extent,
                     float seam_margin,
                     uvec2 payload_address,
                     float interval_entry,
                     float interval_exit)
{
    if ((page.data.z & page_flag_uniform) != 0u) {
        return trace_uniform_page(page, ray);
    }
    Hit result = empty_hit(page.data.y);
    if ((page.data.z & page_flag_height_samples) != 0u) {
        trace_coarse_curved_terrain(page, ray, interval_entry, interval_exit, result);
        return result;
    }
    float entry;
    float exit;
    ivec3 surface_normal;
    // Include the curvature seam margin directly so steep rays grazing a curved
    // page boundary enter at the air-to-solid transition instead of sliding into
    // a buried voxel beneath it.
    if (!intersect_box(local,
                       -half_extent - vec3(seam_margin),
                       half_extent + vec3(seam_margin),
                       entry,
                       exit,
                       surface_normal)) {
        return result;
    }

    float cell_edge = cell_edge_for_lod(page.data.y);
    vec3 entry_position = clamp(local.origin + local.direction * entry,
                                -half_extent,
                                half_extent);
    ivec3 step = ivec3(
        abs(local.direction.x) < 1.0e-8 ? 0 : (local.direction.x > 0.0 ? 1 : -1),
        abs(local.direction.y) < 1.0e-8 ? 0 : (local.direction.y > 0.0 ? 1 : -1),
        abs(local.direction.z) < 1.0e-8 ? 0 : (local.direction.z > 0.0 ? 1 : -1));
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

    bool is_packed = (page.data.z & page_flag_packed_columns) != 0u;
    uint payload_base = page.data.x;
    uint cached_column = 0xffffffffu;
    uint cached_column_data = 0u;
    uint stepped_axes = 0u;
    bool previous_was_air = false;
    for (uint visited = 0u; visited < brick_edge * 3u; ++visited) {
        record_dda_cell_step();
        uint column = uint(cell.x + 1) + uint(cell.z + 1) * height_grid_edge;
        if (column != cached_column) {
            cached_column = column;
            if (is_packed) {
                uint packed = payload_word(payload_address,
                    payload_base + column / packed_columns_per_word);
                cached_column_data = (packed >> ((column % packed_columns_per_word) * packed_column_bits))
                    & ((1u << packed_column_bits) - 1u);
            } else {
                cached_column_data = payload_word(payload_address, payload_base + column);
            }
        }
        uint bordered_y = uint(cell.y + 1);
        bool is_solid = is_packed
            ? (bordered_y < cached_column_data)
            : ((cached_column_data & (1u << bordered_y)) != 0u);
        if (is_solid) {
            bool entered_face = visited == 0u && !all(equal(surface_normal, ivec3(0)));
            bool exposed = (entered_face || previous_was_air)
                && !solid_voxel(page, cell + surface_normal, payload_address);
            if (!exposed && (entered_face || previous_was_air)) {
                // On a tied multi-axis DDA step from air or a page-boundary seam/wedge
                // entry, surface_normal may pick an axis whose neighbour is solid while
                // another ray-facing face of this voxel is exposed to air.
                if (entered_face) {
                    // Upward or bottom-face entries from underground must not snap to
                    // an unrelated exposed side face far from the entry point.
                    float best_distance = (surface_normal.y < 0 || step.y > 0)
                        ? max(seam_margin * 4.0, cell_edge * 0.01)
                        : maximum_float;
                    for (int axis = 0; axis < 3; ++axis) {
                        if (step[axis] == 0) {
                            continue;
                        }
                        ivec3 candidate_normal = ivec3(0);
                        candidate_normal[axis] = -step[axis];
                        if (!solid_voxel(page, cell + candidate_normal, payload_address)) {
                            float face_coord = -half_extent[axis]
                                + float(cell[axis] + (step[axis] < 0 ? 1 : 0)) * cell_edge;
                            float face_distance = abs(entry_position[axis] - face_coord);
                            if (face_distance <= best_distance) {
                                best_distance = face_distance;
                                surface_normal = candidate_normal;
                                exposed = true;
                            }
                        }
                    }
                    // If the ray grazed an exposed stair edge or corner right at a curved
                    // page seam, one of the incoming diagonal neighbours is air even when
                    // all three face neighbours are solid. Buried underground rock has solid
                    // diagonals too, so underground rays never hit internal page walls.
                    if (!exposed && surface_normal.y >= 0 && step.y <= 0) {
                        bool diag_air =
                            (step.x != 0 && step.y != 0
                                && !solid_voxel(page, cell - ivec3(step.x, step.y, 0), payload_address))
                            || (step.z != 0 && step.y != 0
                                && !solid_voxel(page, cell - ivec3(0, step.y, step.z), payload_address))
                            || (step.x != 0 && step.z != 0
                                && !solid_voxel(page, cell - ivec3(step.x, 0, step.z), payload_address))
                            || (step.x != 0 && step.y != 0 && step.z != 0
                                && !solid_voxel(page, cell - step, payload_address));
                        if (diag_air) {
                            exposed = true;
                        }
                    }
                } else {
                    for (int axis = 0; axis < 3; ++axis) {
                        if ((stepped_axes & (1u << uint(axis))) == 0u || step[axis] == 0) {
                            continue;
                        }
                        ivec3 candidate_normal = ivec3(0);
                        candidate_normal[axis] = -step[axis];
                        if (!solid_voxel(page, cell + candidate_normal, payload_address)) {
                            surface_normal = candidate_normal;
                            exposed = true;
                            break;
                        }
                    }
                }
            }
            // Only force a hit when stepping out of an air cell into a solid cell;
            // upward rays traversing buried rock from underground must not hit internal faces.
            if ((exposed || previous_was_air) && entry < result.distance) {
                result.hit = true;
                result.distance = entry;
                result.coverage = 1.0;
                result.error_radius = page.metrics.x + page.centre_and_curvature_error.w;
                result.unsafe_approximation = page.data.y != 0u;
                result.normal = all(equal(surface_normal, ivec3(0)))
                    ? normalize(-ray.direction)
                    : world_normal(page, surface_normal);
                return result;
            }
            previous_was_air = false;
        } else {
            previous_was_air = true;
        }

        float next_crossing = min(maximum_t.x, min(maximum_t.y, maximum_t.z));
        if (next_crossing > exit) {
            return result;
        }
        float tie_tolerance = max(1.0e-6, abs(next_crossing) * 1.0e-6);
        entry = max(entry, next_crossing);
        surface_normal = ivec3(0);
        stepped_axes = 0u;
        bool have_surface_normal = false;
        for (int axis = 0; axis < 3; ++axis) {
            if (maximum_t[axis] > next_crossing + tie_tolerance) {
                continue;
            }
            stepped_axes |= 1u << uint(axis);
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

Hit trace_page(PageEntry page, Ray ray, float interval_entry, float interval_exit)
{
    return trace_page_local(
        page, ray, local_ray(page, ray), page_half_extent(page),
        page_seam_margin(page), page_payload_address(page),
        interval_entry, interval_exit);
}


void page_lod_decision(PageEntry page,
                       Hit candidate,
                       float entry_distance,
                       float footprint_scale,
                       out uint coarser_level,
                       out bool bounded_candidate,
                       out bool refine)
{
    float evaluation_distance = candidate.hit ? candidate.distance : entry_distance;
    float footprint = max(max(evaluation_distance, 0.0) * footprint_scale, voxel_edge_length);
    float continuous_level = jord_shared_continuous_lod(footprint, voxel_edge_length, 30u);
    uint finer_level = jord_shared_finer_lod(continuous_level);
    coarser_level = jord_shared_coarser_lod(continuous_level, 30u);

    float conservative_error = candidate.hit
        ? candidate.error_radius
        : page.metrics.x + page.centre_and_curvature_error.w;
    bool unsafe = candidate.hit
        ? candidate.unsafe_approximation
        : (page.data.z & page_flag_unbounded_error) != 0u;
    float projected_error = conservative_error / footprint;
    bool has_resident_child = any(notEqual(page.child_indices_0_to_3, uvec4(invalid_page)))
        || any(notEqual(page.child_indices_4_to_7, uvec4(invalid_page)));
    float refinement_threshold = has_resident_child
        ? render_parameters.maximum_projected_error_pixels * 0.8
        : render_parameters.maximum_projected_error_pixels;
    bounded_candidate = candidate.hit && !candidate.unsafe_approximation
        && projected_error <= render_parameters.maximum_projected_error_pixels;
    bool exact_representation = (page.data.z & (page_flag_uniform | page_flag_curved_top_only)) != 0u;
    refine = page.data.y != 0u && !exact_representation
        && (page.data.y > finer_level
            || projected_error > refinement_threshold
            || unsafe);
}
