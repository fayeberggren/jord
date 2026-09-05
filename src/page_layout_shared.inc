const JORD_PAGE_UINT brick_edge = 16u;
const JORD_PAGE_UINT height_grid_edge = brick_edge + 2u;
const JORD_PAGE_UINT height_grid_sample_count = height_grid_edge * height_grid_edge;
const JORD_PAGE_UINT height_bounds_edge = brick_edge / 8u;
const JORD_PAGE_UINT height_bounds_offset = height_grid_sample_count * 2u;
const JORD_PAGE_UINT page_word_count = height_bounds_offset
    + height_bounds_edge * height_bounds_edge * 2u;
const JORD_PAGE_UINT page_generation_job_capacity = 2048u;
