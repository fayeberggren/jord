JORD_LOD_SCALAR jord_shared_pixel_footprint(JORD_LOD_SCALAR ray_distance,
                                             JORD_LOD_SCALAR vertical_fov_degrees,
                                             JORD_LOD_SCALAR framebuffer_height,
                                             JORD_LOD_SCALAR voxel_edge)
{
    return JORD_LOD_MAX(
        JORD_LOD_SCALAR(2.0) * ray_distance
            * JORD_LOD_TAN(JORD_LOD_RADIANS(vertical_fov_degrees)
                           * JORD_LOD_SCALAR(0.5))
            / framebuffer_height,
        voxel_edge);
}

JORD_LOD_SCALAR jord_shared_continuous_lod(JORD_LOD_SCALAR footprint,
                                            JORD_LOD_SCALAR voxel_edge,
                                            JORD_LOD_UINT maximum_lod)
{
    return JORD_LOD_CLAMP(
        JORD_LOD_LOG2(JORD_LOD_MAX(footprint, voxel_edge) / voxel_edge),
        JORD_LOD_SCALAR(0.0),
        JORD_LOD_FROM_UINT(maximum_lod));
}

JORD_LOD_UINT jord_shared_finer_lod(JORD_LOD_SCALAR continuous_level)
{
    return JORD_LOD_TO_UINT(JORD_LOD_FLOOR(continuous_level));
}

JORD_LOD_UINT jord_shared_coarser_lod(JORD_LOD_SCALAR continuous_level,
                                      JORD_LOD_UINT maximum_lod)
{
    JORD_LOD_UINT finer = jord_shared_finer_lod(continuous_level);
    JORD_LOD_UINT coarser = finer
        + JORD_LOD_UINT(continuous_level > JORD_LOD_FROM_UINT(finer));
    return JORD_LOD_MIN(coarser, maximum_lod);
}

JORD_LOD_SCALAR jord_shared_level_blend(JORD_LOD_SCALAR continuous_level)
{
    return continuous_level - JORD_LOD_FLOOR(continuous_level);
}

bool jord_shared_surface_intervals_overlap(JORD_LOD_SCALAR first_distance,
                                           JORD_LOD_SCALAR first_error,
                                           JORD_LOD_SCALAR second_distance,
                                           JORD_LOD_SCALAR second_error)
{
    return JORD_LOD_ABS(first_distance - second_distance)
        <= JORD_LOD_MAX(first_error, JORD_LOD_SCALAR(0.0))
            + JORD_LOD_MAX(second_error, JORD_LOD_SCALAR(0.0));
}
