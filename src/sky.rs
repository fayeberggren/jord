//! What the shaders need to know about the star and the bodies around it.
//!
//! The layout matches `shaders/world.glsl`.

use crate::{
    camera::Camera,
    population::{FAINTEST, brighter},
    universe::{Ball, MOST_BODIES, Sky},
    vector::{Vector, dot, length},
};

/// Light on level ground: from the sun straight above, and from all around. Match the shaders,
/// like the strength of the grain.
const SUNLIGHT: f64 = 0.71;
const SKYLIGHT: f64 = 0.35;
const GRAIN_STRENGTH: f64 = 0.15;
/// How much dim light grows. Matches the shaders.
const STARLIGHT_GAIN: f64 = 20.0;
/// Less light than this leaves a pixel black.
const LEAST_LIGHT: f64 = 0.5 / 255.0 / 12.92;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BallUniform {
    way: [f32; 3],
    radius: f32,
    sun: [f32; 3],
    tangent: f32,
    pixel: [f32; 2],
    size: f32,
    dot_light: f32,
    is_lit: f32,
    glow: f32,
    roughness: f32,
    squeeze: [f32; 3],
    is_irregular: f32,
}
fn single(way: Vector) -> [f32; 3] {
    way.map(|axis| axis as f32)
}

/// The body whose voxels the camera sees, as the ball behind those.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ground {
    pub radius: f64,
    /// It is black otherwise.
    pub is_lit: bool,
}

/// Describes all balls that can be seen in an image of that many pixels, furthest first, and
/// counts them. Ways and directions are those of each ball's round space. O(balls * log balls).
pub fn balls(
    sky: &Sky,
    ground: Ground,
    camera: &Camera,
    image: [u32; 2],
) -> (u32, [BallUniform; MOST_BODIES]) {
    let [width, height] = image.map(f64::from);
    // Pixels covered by something as large as it is far away.
    let focal = 0.5 * height / f64::from(camera.half_height());
    // All of the image lies within this angle around its middle, with some pixels to spare.
    let reach = (0.5 * width.hypot(height) / focal).atan() + 3.0 / focal;
    let mut seen: Vec<_> = (sky.balls.iter().enumerate())
        .filter_map(|(index, ball)| {
            let (ball, is_lit) = if index == sky.ground {
                let radius = ground.radius;
                (Ball { radius, ..*ball }, ground.is_lit)
            } else {
                (*ball, true)
            };
            let tangent = ball.tangent()?;
            let distance = length(ball.way);
            let size = ball.radius / distance * focal;
            let dot_light = dot_light(&ball, distance, sky.stars.least_light);
            if size < 1.0 && dot_light < LEAST_LIGHT {
                return None;
            }
            let [right, above, ahead] =
                [camera.right(), camera.above, camera.ahead].map(|axis| dot(ball.way, axis));
            let middle = (ahead / distance).clamp(-1.0, 1.0).acos();
            let widest = ball.radius * ball.shape.longest();
            if middle - (widest / distance).min(1.0).asin() > reach {
                return None;
            }
            let pixel = if ahead > 0.0 {
                let [x, y] = [right, -above].map(|side| side / ahead * focal);
                [(0.5 * width + x) as f32, (0.5 * height + y) as f32]
            } else {
                [f32::MAX; 2]
            };
            let uniform = BallUniform {
                way: single(ball.shape.round(ball.way)),
                radius: ball.radius as f32,
                sun: ball.sun.map_or([0.0; 3], |sun| single(ball.grid.up(sun))),
                tangent: tangent as f32,
                pixel,
                size: size as f32,
                dot_light: if is_lit { dot_light as f32 } else { 0.0 },
                is_lit: f32::from(is_lit && ball.sun.is_some()),
                glow: f32::from(ball.sun.is_none()),
                roughness: ball.roughness,
                squeeze: single(ball.shape.round([1.0; 3])),
                is_irregular: f32::from(ball.shape != ball.grid),
            };
            Some((tangent, uniform))
        })
        .collect();
    seen.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut balls = [BallUniform::default(); MOST_BODIES];
    for (ball, (_, uniform)) in balls.iter_mut().zip(&seen) {
        *ball = *uniform;
    }
    (seen.len() as u32, balls)
}

/// How bright a dot is shown that gives some light, relative to a star of magnitude zero, where the
/// faintest dots give `least`. Matches the shaders.
fn shown(light: f64, least: f64) -> f64 {
    let light = STARLIGHT_GAIN * (light - least).max(0.0);
    1.0 - 1.0 / (1.0 + light)
}
/// How bright the dot is that stands for a ball too small to be seen as one: as bright as the
/// ball if its light allows for that. Stars that give `least_light` are black.
fn dot_light(ball: &Ball, distance: f64, least_light: f64) -> f64 {
    if ball.sun.is_none() {
        return shown(ball.light, least_light);
    }
    // Of a ball that scatters light evenly, and faces the camera with the side that is lit, the
    // middle is 3/2 times as bright as the mean.
    let sunlight = SUNLIGHT * ball.phase() * 2.0 / 3.0;
    // Hills on it take this much of the mean of `relief_light` away.
    let relief = 1.0 - 0.35 * f64::from(ball.roughness);
    let mean = (1.0 - 0.5 * GRAIN_STRENGTH) * relief * (sunlight + SKYLIGHT);
    let share = ball.radius / distance;
    mean * shown(ball.light * share * share, brighter(FAINTEST, 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        glsl::{self, fields},
        shape::Shape,
        stars::StarsInView,
    };

    /// Looks along z, with x to the right.
    fn camera() -> Camera {
        Camera {
            position: [0.0, 10.0, 0.0],
            shape: Shape::ROUND,
            ahead: [0.0, 0.0, 1.0],
            above: [0.0, 1.0, 0.0],
            fov: 90.0,
        }
    }
    fn seen(balls: Vec<Ball>, ground: Ground) -> Vec<BallUniform> {
        let sky = Sky {
            sun: [0.0, 1.0, 0.0],
            ground: 0,
            balls,
            stars: StarsInView::none(),
        };
        let (count, balls) = super::balls(&sky, ground, &camera(), [200, 100]);
        balls[..count as usize].to_vec()
    }
    fn body(way: Vector, radius: f64, light: f64) -> Ball {
        Ball {
            way,
            radius,
            shape: Shape::ROUND,
            grid: Shape::ROUND,
            sun: Some([0.0, 0.0, -1.0]),
            light,
            roughness: 0.0,
        }
    }
    const GROUND: Ground = Ground {
        radius: 9.0,
        is_lit: false,
    };

    #[test]
    fn the_uniform_matches_the_shaders() {
        let ball = fields!(
            BallUniform: way, radius, sun, tangent, pixel, size, dot_light, is_lit, glow,
            roughness, squeeze, is_irregular
        );
        assert_eq!(glsl::layout("Ball"), (ball, size_of::<BallUniform>()));
        glsl::assert_constants(&[
            ("most_balls", MOST_BODIES as f64),
            ("sunlight", SUNLIGHT),
            ("skylight", SKYLIGHT),
            ("grain_strength", GRAIN_STRENGTH),
            ("starlight_gain", STARLIGHT_GAIN),
        ]);
    }

    #[test]
    fn what_stands_behind_comes_first() {
        // A small body just behind the rim of a large one, whose middle is further away.
        let large = body([0.0, 0.0, 10_000.0], 6000.0, 1.0);
        let small = body([5000.0, 0.0, 7000.0], 10.0, 1e12);
        let here = body([0.0, -10.0, 0.0], 9.5, 1.0);
        let radii = |balls| -> Vec<f32> {
            let seen: Vec<_> = seen(balls, GROUND);
            seen.iter().map(|ball| ball.radius).collect()
        };
        assert_eq!(radii(vec![here, large, small]), [10.0, 6000.0, 9.0]);
        // From inside, the ground is no ball.
        let inside = body([0.0, -8.0, 0.0], 9.5, 1.0);
        assert_eq!(radii(vec![inside, small, large]), [10.0, 6000.0]);
    }

    #[test]
    fn small_balls_are_dots_that_fade_with_their_light() {
        let here = body([0.0, -10.0, 0.0], 9.5, 1.0);
        let at = |distance: f64, light: f64| {
            let ball = body([0.0, 0.5 * distance, distance], 1.0, light);
            seen(vec![here, ball], GROUND).first().copied()
        };
        let mean = 0.925 * (0.71 * 2.0 / 3.0 * 0.9048 + 0.35);
        let near = at(1e3, 1e12).unwrap();
        assert!((f64::from(near.dot_light) - mean).abs() < 1e-3);
        // A quarter of the image above its middle.
        assert!((near.pixel[0] - 100.0).abs() < 1e-3 && (near.pixel[1] - 25.0).abs() < 1e-3);
        assert!((near.size - 50.0 / 1.25f32.sqrt() / 1e3).abs() < 1e-6);
        // As much light as from a star of magnitude 5.
        let far = at(1e6, 1.25e10).unwrap();
        let light = 20.0 * (1e-2 - 1e-3);
        assert!((f64::from(far.dot_light) - mean * light / (1.0 + light)).abs() < 1e-5);
        // The black ground is all that is left.
        assert_eq!(at(1e8, 1e10).unwrap().radius, 9.0);
    }

    #[test]
    fn balls_beside_the_image_are_left_out() {
        let here = body([0.0, -10.0, 0.0], 9.5, 1.0);
        let count = |way: Vector, radius: f64| {
            let balls = vec![here, body(way, radius, 1e12)];
            seen(balls, GROUND).len() - 1
        };
        // The right edge of the image is twice as far aside as ahead.
        assert_eq!(count([190.0, 0.0, 100.0], 1.0), 1);
        assert_eq!(count([300.0, 0.0, 100.0], 1.0), 0);
        assert_eq!(count([300.0, 0.0, 100.0], 100.0), 1);
        assert_eq!(count([0.0, 0.0, -100.0], 90.0), 0);
    }
}
