float jord_shared_pixel_footprint(float ray_distance,
                                             float vertical_fov_degrees,
                                             float framebuffer_height,
                                             float voxel_edge)
{
    return max(
        float(2.0) * ray_distance
            * tan(radians(vertical_fov_degrees)
                           * float(0.5))
            / framebuffer_height,
        voxel_edge);
}

float jord_shared_pixel_footprint_scale(float vertical_fov_degrees,
                                        float framebuffer_height)
{
    return float(2.0)
        * tan(radians(vertical_fov_degrees) * float(0.5))
        / framebuffer_height;
}

float jord_shared_continuous_lod(float footprint,
                                            float voxel_edge,
                                            uint maximum_lod)
{
    return clamp(
        log2(max(footprint, voxel_edge) / voxel_edge),
        float(0.0),
        float(maximum_lod));
}

uint jord_shared_finer_lod(float continuous_level)
{
    return uint(floor(continuous_level));
}

uint jord_shared_coarser_lod(float continuous_level,
                                      uint maximum_lod)
{
    uint finer = jord_shared_finer_lod(continuous_level);
    uint coarser = finer
        + uint(continuous_level > float(finer));
    return min(coarser, maximum_lod);
}

float jord_shared_level_blend(float continuous_level)
{
    return continuous_level - floor(continuous_level);
}

bool jord_shared_surface_intervals_overlap(float first_distance,
                                           float first_error,
                                           float second_distance,
                                           float second_error)
{
    return abs(first_distance - second_distance)
        <= max(first_error, float(0.0))
            + max(second_error, float(0.0));
}
