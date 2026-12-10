use crate::{voxel_hierarchy::MAXIMUM_LOD, world_coordinates::VOXEL_EDGE_LENGTH};
pub const MAXIMUM_ERROR_PIXELS: f64 = 0.25;
pub const RESIDENT_CHILD_ERROR_PIXELS: f64 = 0.20;
pub fn pixel_footprint(distance: f64, fov: f64, height: u32) -> f64 {
    assert!(
        distance.is_finite()
            && distance >= 0.0
            && fov.is_finite()
            && fov > 0.0
            && fov < 180.0
            && height > 0
    );
    (2.0 * distance * (fov.to_radians() * 0.5).tan() / height as f64).max(VOXEL_EDGE_LENGTH)
}
pub fn continuous_lod(footprint: f64, edge: f64) -> f64 {
    assert!(footprint.is_finite() && footprint >= 0.0 && edge.is_finite() && edge > 0.0);
    (footprint.max(edge) / edge)
        .log2()
        .clamp(0.0, MAXIMUM_LOD as f64)
}
pub fn finer_lod(level: f64) -> u32 {
    assert!(level.is_finite() && (0.0..=MAXIMUM_LOD as f64).contains(&level));
    level.floor() as u32
}
pub fn coarser_lod(level: f64) -> u32 {
    (finer_lod(level) + u32::from(level > level.floor())).min(MAXIMUM_LOD)
}
pub fn level_blend(level: f64) -> f64 {
    assert!(level.is_finite());
    level - level.floor()
}
pub fn surface_intervals_overlap(a: f64, ae: f64, b: f64, be: f64) -> bool {
    assert!([a, ae, b, be].iter().all(|v| v.is_finite()));
    (a - b).abs() <= ae.max(0.0) + be.max(0.0)
}
#[derive(Clone, Copy, Debug)]
pub struct LodSelectionInput {
    pub ray_distance: f64,
    pub vertical_fov_degrees: f64,
    pub framebuffer_height: u32,
    pub node_lod: u32,
    pub geometric_error: f64,
    pub curvature_error: f64,
    pub appearance_variation: bool,
    pub emissive_importance: f64,
    pub has_resident_child: bool,
}
pub struct LodDecision {
    pub continuous_level: f64,
    pub finer_level: u32,
    pub coarser_level: u32,
    pub blend: f64,
    pub projected_error_pixels: f64,
    pub refinement_threshold_pixels: f64,
    pub force_finer_for_error: bool,
    pub force_finer_for_appearance: bool,
    pub refine: bool,
    pub render_page: bool,
}
pub struct LodPolicy;
impl LodPolicy {
    pub fn choose(input: LodSelectionInput) -> LodDecision {
        assert!(
            input.geometric_error.is_finite()
                && input.curvature_error.is_finite()
                && input.emissive_importance.is_finite(),
            "LOD error and importance inputs must be finite"
        );
        let footprint = pixel_footprint(
            input.ray_distance,
            input.vertical_fov_degrees,
            input.framebuffer_height,
        );
        let level = continuous_lod(footprint, VOXEL_EDGE_LENGTH);
        let finer = finer_lod(level);
        let error = (input.geometric_error.max(0.0) + input.curvature_error.max(0.0)) / footprint;
        let threshold = if input.has_resident_child {
            RESIDENT_CHILD_ERROR_PIXELS
        } else {
            MAXIMUM_ERROR_PIXELS
        };
        let force_error = error > threshold;
        let force_appearance = input.appearance_variation || input.emissive_importance > 0.0;
        let refine =
            input.node_lod > 0 && (input.node_lod > finer || force_error || force_appearance);
        LodDecision {
            continuous_level: level,
            finer_level: finer,
            coarser_level: coarser_lod(level),
            blend: level_blend(level),
            projected_error_pixels: error,
            refinement_threshold_pixels: threshold,
            force_finer_for_error: force_error,
            force_finer_for_appearance: force_appearance,
            refine,
            render_page: !refine,
        }
    }
}
