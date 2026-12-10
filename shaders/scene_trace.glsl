TraversalResult trace_hierarchy_impl(Ray ray, bool exact_mode,
                                    bool optimized_search, bool coherent_schedule)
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
    float footprint_scale = jord_shared_pixel_footprint_scale(
        render_parameters.vertical_fov_degrees, render_parameters.framebuffer_height);
    for (uint root = 0u; root < render_parameters.root_count; ++root) {
        if ((page_table.pages[root].data.z & page_flag_empty) != 0u) {
            continue;
        }
        uint current = root;
        uint current_lod = page_table.pages[root].data.y;
        uint completed_child = invalid_page;
#if !defined(JORD_UNCACHED_PARENT_MASKS) && !defined(JORD_INDEPENDENT_REFERENCE)
        uvec4 horizontal_masks = uvec4(0u);
#endif
        while (
#ifndef JORD_INDEPENDENT_REFERENCE
            coherent_schedule ||
#endif
            current != invalid_page) {
#ifndef JORD_INDEPENDENT_REFERENCE
            uint page_index = current;
            if (coherent_schedule) {
                // Pack (lod, page_index) so subgroupMin always schedules finest LOD first
                // regardless of dense-table append order (up to 2^27 = 134M pages).
                uint cohort_key = subgroupMin(
                    current == invalid_page ? invalid_page : ((current_lod << 27u) | current));
                if (cohort_key == invalid_page) {
                    break;
                }
                uint cohort = cohort_key & 0x07ffffffu;
                if (current != cohort) {
                    continue;
                }
                page_index = cohort;
            }
            PageEntry page = page_table.pages[page_index];
#else
            PageEntry page = page_table.pages[current];
#endif
#ifdef JORD_BANKED_ORIGINAL_POOL
            if (!coherent_schedule && selected_render_mode == 6u) {
                page.data.z |= 1u << 20u;
            }
#endif
            LocalRay local = local_ray(page, ray);
            vec3 half_extent = page_half_extent(page);
            float seam_margin = page_seam_margin(page);
            uvec2 payload_address = page_payload_address(page);
            uint near_mask = (local.direction.x < 0.0 ? 1u : 0u)
                | (local.direction.y < 0.0 ? 2u : 0u)
                | (local.direction.z < 0.0 ? 4u : 0u);
            uint next_child = 0u;
            bool refine = true;
            if (completed_child == invalid_page) {
                record_reached_lod(page.data.y);
                float entry;
                float exit;
                if (!intersect_page_interval_local(page, ray, local, half_extent, seam_margin,
                        payload_address, result.fine.distance + result.fine.error_radius,
                        entry, exit)) {
                    refine = false;
                } else {
                    bool exact_representation = page.data.y == 0u
                        || (page.data.z & (page_flag_uniform | page_flag_curved_top_only)) != 0u;
                    float footprint = max(entry * footprint_scale, voxel_edge_length);
                    uint coarser = jord_shared_coarser_lod(
                        jord_shared_continuous_lod(footprint, voxel_edge_length, 30u), 30u);
                    bool requires_descendants = !exact_representation
                        && (exact_mode || page.data.y > coarser
                            || (page.data.z & page_flag_unbounded_error) != 0u
                            || page.metrics.x + page.centre_and_curvature_error.w
                                > footprint * render_parameters.maximum_projected_error_pixels);
                    if (!requires_descendants) {
                        Hit candidate = trace_page_local(page, ray, local, half_extent,
                                                         seam_margin, payload_address,
                                                         entry, exit);
                        candidate.page_index = current;
#ifdef JORD_RECORD_PAGE_TRACE
                        JORD_RECORD_PAGE_TRACE(current, ray, entry, exit, candidate);
#endif
                        if (!candidate.hit) {
                            refine = false;
                        } else {
                            uint coarser_level;
                            bool bounded;
                            page_lod_decision(page, candidate, entry, footprint_scale,
                                              coarser_level, bounded, refine);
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
#if !defined(JORD_UNCACHED_PARENT_MASKS) && !defined(JORD_INDEPENDENT_REFERENCE)
                bool cache_mask = coherent_schedule && page.data.y < 32u
                    && selected_render_mode != 8u && selected_render_mode != 9u;
                uint word = page.data.y >> 3u;
                uint shift = (page.data.y & 7u) << 2u;
                uint horizontal_mask;
                if (cache_mask && completed_child != invalid_page) {
                    horizontal_mask = (horizontal_masks[word] >> shift) & 15u;
                } else {
                    horizontal_mask = ray.reference_search
                        || selected_render_mode == 8u || selected_render_mode == 9u ? 15u
                        : horizontal_quadrant_mask(page.logical_bounds.xy, page.logical_bounds.z, ray);
                    if (cache_mask) {
                        horizontal_masks[word] = (horizontal_masks[word] & ~(15u << shift))
                            | ((horizontal_mask & 15u) << shift);
                    }
                }
#else
                uint horizontal_mask = ray.reference_search
                    || selected_render_mode == 8u || selected_render_mode == 9u ? 15u
                    : horizontal_quadrant_mask(page.logical_bounds.xy, page.logical_bounds.z, ray);
#endif
                for (uint position = next_child; position < 8u; ++position) {
                    uint ordinal = position ^ near_mask;
                    float entry;
                    if (!intersect_parent_octant(page, ray, local, half_extent, payload_address,
                                                 ordinal, horizontal_mask,
                                                 result.fine.distance + result.fine.error_radius,
                                                 seam_margin, entry)) {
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
                --current_lod;
                completed_child = invalid_page;
            } else {
                completed_child = cached_parent_ordinal ? floatBitsToUint(page.metrics.w) : current;
                current = current == root ? invalid_page : page.data.w;
                ++current_lod;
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
    bool optimized_search = selected_render_mode != 5u && selected_render_mode != 7u;
    return trace_hierarchy_impl(ray, exact_mode, optimized_search, optimized_search);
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
        0.0, maximum_float, vec2(0.0, maximum_float), voxel_edge_length, false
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
    float radius = render_parameters.planet_radius;
    if (minimum_elevation > -radius
        && curved_elevation(ray.origin) > minimum_elevation
        && curved_sphere_interval(ray, minimum_elevation, entry, exit)) {
        ray.maximum_distance = min(ray.maximum_distance, entry);
    }
    float horizontal_speed = length(ray.direction.xz);
    bool centered_origin = all(equal(ray.origin.xz, vec2(0.0)));
    if (horizontal_speed > 1.0e-8) {
        vec2 distances = vec2(ray.minimum_distance, ray.maximum_distance);
        if (centered_origin) {
            ray.logical_interval = radius / horizontal_speed
                * atan(horizontal_speed * distances,
                       vec2(radius + ray.origin.y) + ray.direction.y * distances);
        } else {
            vec3 p0 = ray.origin + ray.direction * distances.x;
            vec3 p1 = ray.origin + ray.direction * distances.y;
            float h0 = length(p0.xz);
            float h1 = length(p1.xz);
            float s0 = h0 > 1.0e-8
                ? radius * atan(h0, p0.y + radius) / h0
                : radius / max(p0.y + radius, 1.0);
            float s1 = h1 > 1.0e-8
                ? radius * atan(h1, p1.y + radius) / h1
                : radius / max(p1.y + radius, 1.0);
            ray.logical_interval = vec2(min(s0, s1) * distances.x,
                                        max(s0, s1) * distances.y);
            float offset_scale = minimum_elevation <= -radius
                ? 0.6
                : max(abs(s0 - 1.0), abs(s1 - 1.0)) + 0.05;
            ray.horizontal_pad = voxel_edge_length
                + max(abs(ray.origin.x), abs(ray.origin.z)) * offset_scale;
        }
    } else if (!centered_origin) {
        float h0 = length(ray.origin.xz);
        float s0 = radius * atan(h0, ray.origin.y + radius) / h0;
        float offset_scale = minimum_elevation <= -radius
            ? 0.6
            : abs(s0 - 1.0) + 0.05;
        ray.horizontal_pad = voxel_edge_length
            + max(abs(ray.origin.x), abs(ray.origin.z)) * offset_scale;
    }
    return ray;
}

vec2 heightfield_vertex_gradient(PageEntry page, ivec2 vertex, float cell_edge, uvec2 payload_address)
{
    int xl = max(vertex.x - 1, -1);
    int xr = min(vertex.x + 1, int(brick_edge));
    int zl = max(vertex.y - 1, -1);
    int zr = min(vertex.y + 1, int(brick_edge));
    float h_xl = page_height_sample(page, ivec2(xl, vertex.y), payload_address);
    float h_xr = page_height_sample(page, ivec2(xr, vertex.y), payload_address);
    float h_zl = page_height_sample(page, ivec2(vertex.x, zl), payload_address);
    float h_zr = page_height_sample(page, ivec2(vertex.x, zr), payload_address);
    return vec2(
        (h_xr - h_xl) / (float(xr - xl) * cell_edge),
        (h_zr - h_zl) / (float(zr - zl) * cell_edge));
}

vec3 smooth_heightfield_normal(PageEntry page, vec2 logical_horizontal, uvec2 payload_address)
{
    // Bilinearly interpolate vertex central-difference gradients so normals stay
    // C0-continuous across every heightfield quad instead of showing 2x2 cell facets
    // along sharp ridges.
    float cell_edge = page.logical_bounds.z / float(brick_edge);
    vec2 grid_pos = (logical_horizontal - page.logical_bounds.xy) / cell_edge;
    ivec2 lower = clamp(ivec2(floor(grid_pos)), ivec2(0), ivec2(int(brick_edge) - 1));
    vec2 t = clamp(grid_pos - vec2(lower), vec2(0.0), vec2(1.0));
    vec2 g00 = heightfield_vertex_gradient(page, lower, cell_edge, payload_address);
    vec2 g10 = heightfield_vertex_gradient(page, lower + ivec2(1, 0), cell_edge, payload_address);
    vec2 g01 = heightfield_vertex_gradient(page, lower + ivec2(0, 1), cell_edge, payload_address);
    vec2 g11 = heightfield_vertex_gradient(page, lower + ivec2(1, 1), cell_edge, payload_address);
    vec2 gradient = mix(mix(g00, g10, t.x), mix(g01, g11, t.x), t.y);
    return normalize(
        page.y_axis_and_half_extent.xyz
        - page.x_axis_and_half_extent.xyz * gradient.x
        - page.z_axis_and_half_extent.xyz * gradient.y);
}

float heightfield_macro_ao(PageEntry page, vec2 logical_horizontal, uvec2 payload_address)
{
    // Clamp the stencil centre (not the outer taps) so left/right and back/front
    // offsets stay strictly symmetric everywhere in the page. Asymmetric clamping
    // at page borders turns linear slopes into false curvature and creates a chunk grid.
    float cell_edge = cell_edge_for_lod(page.data.y);
    float s = cell_edge * 3.0;
    vec2 lo = page.logical_bounds.xy;
    vec2 hi = lo + vec2(page.logical_bounds.z);
    vec2 c = clamp(logical_horizontal, lo + vec2(s), hi - vec2(s));
    float h_c = coarse_surface_height(page, c, payload_address);
    float avg = 0.25 * (
        coarse_surface_height(page, c - vec2(s, 0.0), payload_address)
        + coarse_surface_height(page, c + vec2(s, 0.0), payload_address)
        + coarse_surface_height(page, c - vec2(0.0, s), payload_address)
        + coarse_surface_height(page, c + vec2(0.0, s), payload_address));
    float depression = max(avg - h_c, 0.0) / s;
    return clamp(1.0 - depression * 2.4, 0.35, 1.0);
}

float voxel_corner_ao(bool side1, bool side2, bool corner)
{
    float occlusion = (side1 && side2) ? 3.0 : (float(side1) + float(side2) + float(corner));
    // Strong in linear space so 1-voxel crevices stay clearly legible after sRGB encoding.
    return 1.0 - occlusion * 0.28;
}

float voxel_cell_hash(ivec3 cell)
{
    uvec3 v = uvec3(cell) * uvec3(1664525u, 1013904223u, 2246822519u);
    uint h = v.x ^ (v.y * 374761393u) ^ (v.z * 668265263u);
    h ^= h >> 15u;
    h *= 2246822519u;
    h ^= h >> 13u;
    return float(h & 0xffffu) * (1.0 / 65535.0);
}

void surface_shading_terms(Ray ray, Hit hit,
                           out vec3 shading_normal,
                           out vec3 macro_normal,
                           out float normal_blend,
                           out float ao,
                           out float micro_detail,
                           out vec3 surface_up)
{
    shading_normal = hit.normal;
    macro_normal = hit.normal;
    normal_blend = 1.0;
    ao = 1.0;
    micro_detail = 1.0;
    vec3 hit_pos = ray.origin + ray.direction * hit.distance;
    surface_up = normalize(hit_pos + vec3(0.0, render_parameters.planet_radius, 0.0));
    if (!hit.hit || hit.page_index == invalid_page) {
        return;
    }
    PageEntry page = page_table.pages[hit.page_index];
    uint flags = page.data.z;
    if ((flags & page_flag_uniform) != 0u) {
        return;
    }
    float cell_edge = cell_edge_for_lod(page.data.y);
    uvec2 payload_address = page_payload_address(page);
    if ((flags & page_flag_height_samples) != 0u) {
        float horizontal = length(hit_pos.xz);
        float theta = atan(horizontal, hit_pos.y + render_parameters.planet_radius);
        vec2 logical_horizontal = horizontal > 0.0
            ? hit_pos.xz * (render_parameters.planet_radius * theta / horizontal)
            : vec2(0.0);
        shading_normal = smooth_heightfield_normal(page, logical_horizontal, payload_address);
        macro_normal = shading_normal;
        ao = heightfield_macro_ao(page, logical_horizontal, payload_address);
        return;
    }
    vec3 from_centre = hit_pos - page.centre_and_curvature_error.xyz;
    vec3 local_pos = vec3(
        dot(from_centre, page.x_axis_and_half_extent.xyz),
        dot(from_centre, page.y_axis_and_half_extent.xyz),
        dot(from_centre, page.z_axis_and_half_extent.xyz)
    );
    vec3 local_n = vec3(
        dot(hit.normal, page.x_axis_and_half_extent.xyz),
        dot(hit.normal, page.y_axis_and_half_extent.xyz),
        dot(hit.normal, page.z_axis_and_half_extent.xyz)
    );
    vec3 abs_n = abs(local_n);
    ivec3 n = ivec3(0);
    ivec3 t1 = ivec3(0);
    ivec3 t2 = ivec3(0);
    int u_axis;
    int v_axis;
    if (abs_n.y >= abs_n.x && abs_n.y >= abs_n.z) {
        n.y = local_n.y >= 0.0 ? 1 : -1;
        t1.x = 1;
        t2.z = 1;
        u_axis = 0;
        v_axis = 2;
    } else if (abs_n.x >= abs_n.z) {
        n.x = local_n.x >= 0.0 ? 1 : -1;
        t1.z = 1;
        t2.y = 1;
        u_axis = 2;
        v_axis = 1;
    } else {
        n.z = local_n.z >= 0.0 ? 1 : -1;
        t1.x = 1;
        t2.y = 1;
        u_axis = 0;
        v_axis = 1;
    }
    vec3 grid = (local_pos + page_half_extent(page)) / cell_edge;
    ivec3 cell = clamp(ivec3(floor(grid - vec3(n) * 0.01)), ivec3(0), ivec3(int(brick_edge) - 1));

    // Filter sub-pixel voxel steps only once a voxel actually approaches sub-pixel
    // screen size so close and mid-range voxels stay razor-sharp and clearly visible.
    float footprint = jord_shared_pixel_footprint(
        hit.distance,
        render_parameters.vertical_fov_degrees,
        render_parameters.framebuffer_height,
        voxel_edge_length);
    float ndotv = max(abs(dot(page.y_axis_and_half_extent.xyz, ray.direction)), 0.45);
    float filter_footprint = footprint / ndotv;
    float ao_fade = 1.0 - smoothstep(cell_edge * 0.80, cell_edge * 1.75, filter_footprint);

    float voxel_ao = 1.0;
    if (ao_fade > 0.001) {
        float u = clamp(grid[u_axis] - float(cell[u_axis]), 0.0, 1.0);
        float v = clamp(grid[v_axis] - float(cell[v_axis]), 0.0, 1.0);
        ivec3 base = cell + n;
        bool s_nu = solid_voxel(page, base - t1, payload_address);
        bool s_pu = solid_voxel(page, base + t1, payload_address);
        bool s_nv = solid_voxel(page, base - t2, payload_address);
        bool s_pv = solid_voxel(page, base + t2, payload_address);
        bool c00 = solid_voxel(page, base - t1 - t2, payload_address);
        bool c10 = solid_voxel(page, base + t1 - t2, payload_address);
        bool c01 = solid_voxel(page, base - t1 + t2, payload_address);
        bool c11 = solid_voxel(page, base + t1 + t2, payload_address);
        float ao00 = voxel_corner_ao(s_nu, s_nv, c00);
        float ao10 = voxel_corner_ao(s_pu, s_nv, c10);
        float ao01 = voxel_corner_ao(s_nu, s_pv, c01);
        float ao11 = voxel_corner_ao(s_pu, s_pv, c11);
        voxel_ao = mix(mix(ao00, ao10, u), mix(ao01, ao11, u), v);

        // Give each individual 1x1 voxel clear edge definition and subtle tonal
        // variation whenever voxels span multiple pixels on screen.
        float detail_fade = 1.0 - smoothstep(cell_edge * 0.28, cell_edge * 0.85, footprint);
        if (detail_fade > 0.001) {
            float edge_dist = min(min(u, 1.0 - u), min(v, 1.0 - v));
            float edge_bevel = mix(0.80, 1.0, smoothstep(0.0, 0.08, edge_dist));
            float tint = 1.0 + (voxel_cell_hash(cell) - 0.5) * 0.10;
            float face_bias = abs_n.y >= 0.5 ? 1.04 : (abs_n.x >= 0.5 ? 0.90 : 0.78);
            micro_detail = mix(1.0, edge_bevel * tint * face_bias, detail_fade);
        }
    }

    ao = mix(1.0, voxel_ao, ao_fade);
    normal_blend = 0.0;
    // Unedited procedural LOD 0 pages have a resident LOD 1 heightfield parent whose
    // continuous float gradient anti-aliases sub-pixel voxel steps at distance.
    uint parent_index = page.data.w;
    if ((flags & page_flag_packed_columns) != 0u
        && parent_index != invalid_page
        && parent_index < render_parameters.page_count) {
        PageEntry parent = page_table.pages[parent_index];
        if ((parent.data.z & page_flag_height_samples) != 0u) {
            float horizontal = length(hit_pos.xz);
            float theta = atan(horizontal, hit_pos.y + render_parameters.planet_radius);
            vec2 logical_horizontal = horizontal > 0.0
                ? hit_pos.xz * (render_parameters.planet_radius * theta / horizontal)
                : vec2(0.0);
            uvec2 parent_payload = page_payload_address(parent);
            macro_normal = smooth_heightfield_normal(parent, logical_horizontal, parent_payload);
            float macro_ao = heightfield_macro_ao(parent, logical_horizontal, parent_payload);
            ao *= macro_ao;
            normal_blend = smoothstep(cell_edge * 0.70, cell_edge * 1.55, filter_footprint);
            shading_normal = normalize(mix(hit.normal, macro_normal, normal_blend));
        }
    }
}

vec4 shade(Ray ray, Hit hit)
{
    if (!hit.hit) {
        return vec4(0.0, 0.0, 0.0, 1.0);
    }
    const vec3 direction_to_light = normalize(vec3(-0.72, 0.52, -0.78));
    vec3 shading_normal;
    vec3 macro_normal;
    float normal_blend;
    float ao;
    float micro_detail;
    vec3 surface_up;
    surface_shading_terms(
        ray, hit, shading_normal, macro_normal, normal_blend, ao, micro_detail, surface_up);

    float sun_diffuse = max(dot(shading_normal, direction_to_light), 0.0);
    float macro_diffuse = max(dot(macro_normal, direction_to_light), 0.0);
    // Modulate flat voxel tops gently by the macro slope so hills remain readable
    // without washing out individual voxel face contrast.
    float effective_diffuse = mix(
        sun_diffuse * mix(0.78, 1.15, macro_diffuse),
        sun_diffuse,
        normal_blend);
    float slope = 1.0 - clamp(dot(macro_normal, surface_up), 0.0, 1.0);
    vec3 albedo = mix(vec3(0.84, 0.85, 0.82), vec3(0.58, 0.61, 0.64), smoothstep(0.04, 0.40, slope))
        * micro_detail;
    float hemi = dot(shading_normal, surface_up) * 0.5 + 0.5;
    vec3 ambient = mix(vec3(0.08, 0.09, 0.11), vec3(0.26, 0.30, 0.36), hemi) * ao;
    vec3 sun = vec3(1.10, 1.06, 0.98) * effective_diffuse * mix(0.35, 1.0, ao);
    float back = max(dot(shading_normal, -direction_to_light), 0.0);
    vec3 rim_fill = vec3(0.08, 0.10, 0.13) * back * ao;
    vec3 colour = albedo * (ambient + sun + rim_fill);
    float haze = min(1.0 - exp(-hit.distance * 0.00035), 0.45);
    colour = mix(colour, vec3(0.26, 0.31, 0.38), haze);
    return vec4(clamp(colour, 0.0, 1.0), 1.0);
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
#ifndef JORD_INDEPENDENT_REFERENCE
    return left.hit == right.hit && left.incomplete == right.incomplete
        && left.unsafe_approximation == right.unsafe_approximation
        && floatBitsToUint(left.distance) == floatBitsToUint(right.distance)
        && floatBitsToUint(left.coverage) == floatBitsToUint(right.coverage)
        && floatBitsToUint(left.error_radius) == floatBitsToUint(right.error_radius)
        && all(equal(floatBitsToUint(left.normal), floatBitsToUint(right.normal)))
        && left.lod == right.lod && left.page_index == right.page_index;
#else
    return left.hit == right.hit && left.incomplete == right.incomplete
        && left.unsafe_approximation == right.unsafe_approximation
        && left.distance == right.distance && left.coverage == right.coverage
        && left.error_radius == right.error_radius
        && all(equal(left.normal, right.normal))
        && left.lod == right.lod && left.page_index == right.page_index;
#endif
}

Hit perceptual_hit(Ray ray)
{
    TraversalResult traversal = trace_hierarchy(ray, false);
    Hit result = blend_loaded_lods(traversal);
    // Mode 6 compares every pixel during the GPU regression without changing
    // the displayed view. Production diagnostics compare their usual samples.
    if (selected_render_mode == 6u || diagnostic_sample()) {
#ifndef JORD_INDEPENDENT_REFERENCE
        // Keep the same per-ray arithmetic and cursor path, without scheduling.
        TraversalResult reference = trace_hierarchy_impl(ray, false, true, false);
#else
        TraversalResult reference = trace_hierarchy_impl(ray, false, false, false);
#endif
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
        Ray sample_ray = make_ray(position + offsets[sample_index] * pixel_size);
        TraversalResult traversal = trace_hierarchy(sample_ray, true);
        Hit hit_sample = traversal.fine;
        reference.colour += shade(sample_ray, hit_sample) * 0.25;
        if (hit_sample.hit) {
            reference.encoded_normal += (hit_sample.normal * 0.5 + 0.5) * 0.25;
            reference.depth += 1.0 / (1.0 + hit_sample.distance * 0.01) * 0.25;
            reference.coverage += hit_sample.coverage * 0.25;
        }
        reference.incomplete = reference.incomplete || hit_sample.incomplete;
    }
    return reference;
}
