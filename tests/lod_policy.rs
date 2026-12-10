use jord::lod_policy::*;
#[test]
fn footprint_levels_and_surface_identity() {
    assert_eq!(MAXIMUM_ERROR_PIXELS, 0.25);
    assert_eq!(pixel_footprint(0.0, 85.0, 720), 0.0625);
    let footprint = pixel_footprint(1000.0, 85.0, 720);
    assert!((footprint - 2.0 * pixel_footprint(1000.0, 85.0, 1440)).abs() < 1e-12);
    assert!(pixel_footprint(1000.0, 50.0, 720) < footprint);
    let level = continuous_lod(footprint, 0.0625);
    assert!(level > 5.0 && level < 6.0);
    assert_eq!(level_blend(level), level - level.floor());
    assert_eq!(
        (finer_lod(2.0), coarser_lod(2.0), level_blend(2.0)),
        (2, 2, 0.0)
    );
    assert_eq!((finer_lod(2.25), coarser_lod(2.25)), (2, 3));
    assert!(surface_intervals_overlap(100.0, 0.2, 100.3, 0.1));
    assert!(!surface_intervals_overlap(100.0, 0.1, 100.3, 0.1));
    assert!(continuous_lod(pixel_footprint(25.0, 85.0, 720), 0.0625) < 0.1);
    for (distance, lod) in [(100.0, 2), (1000.0, 5), (5000.0, 7)] {
        assert_eq!(
            finer_lod(continuous_lod(pixel_footprint(distance, 85.0, 720), 0.0625)),
            lod
        );
    }
}
#[test]
fn missing_detail_is_not_parent_filler() {
    let mut input = LodSelectionInput {
        node_lod: 8,
        ray_distance: 4000.0,
        vertical_fov_degrees: 85.0,
        framebuffer_height: 720,
        geometric_error: 0.1,
        curvature_error: 0.1,
        appearance_variation: false,
        emissive_importance: 0.0,
        has_resident_child: true,
    };
    let decision = LodPolicy::choose(input);
    assert!(!decision.force_finer_for_error);
    assert!(decision.refine && !decision.render_page);
    input.geometric_error = 4.0;
    input.curvature_error = 1.0;
    input.has_resident_child = false;
    let d = LodPolicy::choose(input);
    assert!(d.refine && !d.render_page && d.force_finer_for_error);
    input.geometric_error = 0.0;
    input.curvature_error = 0.0;
    input.appearance_variation = true;
    assert!(LodPolicy::choose(input).force_finer_for_appearance);
    input.appearance_variation = false;
    input.emissive_importance = 1.0;
    assert!(LodPolicy::choose(input).force_finer_for_appearance);
    input.emissive_importance = 0.0;
    input.geometric_error = 1.0;
    let missing = LodPolicy::choose(input);
    input.has_resident_child = true;
    assert!(
        LodPolicy::choose(input).refinement_threshold_pixels < missing.refinement_threshold_pixels
    );
    input.geometric_error = f64::NAN;
    assert!(std::panic::catch_unwind(|| LodPolicy::choose(input)).is_err());
}
