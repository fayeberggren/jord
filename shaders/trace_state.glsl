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

#ifndef JORD_BANKED_ORIGINAL_POOL
layout(constant_id = 0) const uint selected_render_mode = 0u;
#endif
layout(constant_id = 1) const uint diagnostics_enabled = 0u;

struct Ray {
    vec3 origin;
    vec3 direction;
    float minimum_distance;
    float maximum_distance;
    vec2 logical_interval;
    float horizontal_pad;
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
