const SCENE: &str = concat!(
    include_str!("../shaders/trace_state.glsl"),
    include_str!("../shaders/page_trace.glsl"),
    include_str!("../shaders/scene_trace.glsl"),
    include_str!("../shaders/scene.frag"),
);
const BUILD: &str = include_str!("../shaders/page_build.comp");
#[test]
fn rendering_does_not_control_terrain_generation() {
    assert!(
        !SCENE.contains("refinement_requests.child_masks"),
        "Visible fragments must not request or retain terrain pages"
    );
}
fn body<'a>(source: &'a str, signature: &str) -> &'a str {
    let signature = source
        .find(signature)
        .expect("Required shader function absent");
    let opening = signature + source[signature..].find('{').unwrap();
    let mut depth = 0;
    for (i, b) in source.as_bytes().iter().enumerate().skip(opening) {
        if *b == b'{' {
            depth += 1;
        } else if *b == b'}' {
            depth -= 1;
            if depth == 0 {
                return &source[opening + 1..i];
            }
        }
    }
    panic!("Unterminated shader body")
}
#[test]
fn production_shader_traversal_contract() {
    assert!(
        SCENE.contains("layout(constant_id = 0)")
            && !SCENE.contains("render_parameters.render_mode")
    );
    assert!(!BUILD.contains("write_reduced_height_grid") && !BUILD.contains("reduced_height_code"));
    for term in ["precise float result", "terrain_lerp", "page_audit.words"] {
        assert!(BUILD.contains(term));
    }
    let perceptual = body(SCENE, "Hit perceptual_hit(Ray ray)");
    assert_eq!(perceptual.matches("trace_hierarchy(").count(), 1);
    assert!(!perceptual.contains("trace_scene("));
    let exact = body(
        SCENE,
        "ExactReference supersampled_exact_reference(vec2 position)",
    );
    assert!(exact.contains("trace_hierarchy(") && exact.contains("true"));
    let hierarchy = body(
        SCENE,
        "TraversalResult trace_hierarchy_impl(Ray ray, bool exact_mode,",
    );
    assert!(hierarchy.contains("(completed_child ^ near_mask) + 1u"));
    assert!(hierarchy.contains("floatBitsToUint(page.metrics.w)"));
    assert!(hierarchy.contains("next_child < 8u"));
    assert!(hierarchy.contains("uint cohort = subgroupMin(current)"));
    assert!(hierarchy.contains("if (cohort == invalid_page)"));
    assert!(hierarchy.contains("if (current != cohort)"));
    assert!(hierarchy.contains("page_index = cohort"));
    for term in [
        "current == root ? invalid_page : page.data.w",
        "completed_child",
        "record_refinement_request",
        "intersect_parent_octant",
        "position < 8u",
        "page_flag_empty",
        "if (!candidate.hit)",
        "trace_page(page, ray, entry, exit)",
        "page_flag_uniform",
    ] {
        assert!(hierarchy.contains(term), "Missing {term}");
    }
    assert!(!SCENE.contains("frontier_push") && !hierarchy.contains("parent_fallback"));
    let coarse = body(
        SCENE,
        "void trace_coarse_curved_terrain(PageEntry page, Ray ray,",
    );
    for term in [
        "trace_coarse_fixed_point",
        "if (!inside_horizontal)",
        "have_above_sample = false",
        "if (ray.reference_search || selected_render_mode == 14u)",
        "interval_exit = min(interval_exit, result.distance)",
    ] {
        assert!(coarse.contains(term));
    }
    let fixed = body(
        SCENE,
        "void trace_coarse_fixed_point(PageEntry page, Ray ray, inout Hit result)",
    );
    for term in [
        "terrain_elevation + surface_uncertainty",
        "terrain_elevation - surface_uncertainty",
        "clamp(terrain_elevation",
        "owns_approximation",
        "result.unsafe_approximation",
    ] {
        assert!(fixed.contains(term));
    }
}
#[test]
fn gpu_layout_matches_shader_storage_contract() {
    use jord::gpu_data::*;
    assert_eq!(
        layout::BRICK_EDGE,
        jord::voxel_hierarchy::RENDER_BRICK_EDGE as usize
    );
    assert_eq!(layout::HEIGHT_BOUNDS_EDGE, 2);
    assert_eq!(JOB_CAPACITY, 2048);
    assert_eq!(PAGE_BYTES, 1328);
    assert_eq!(HEIGHT_GRID_EDGE, 18);
    assert_eq!(HEIGHT_GRID_SAMPLES, 324);
    assert_eq!(std::mem::size_of::<RenderParameters>(), 68);
    assert_eq!(std::mem::size_of::<GpuPageEntry>(), 144);
}
