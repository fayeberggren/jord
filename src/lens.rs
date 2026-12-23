//! What the shaders need to know about a black hole: how it bends light, and what its disc looks like.
//!
//! Lengths are in radii of the hole. The layout matches `shaders/world.glsl`, and the way of light
//! `shaders/hole.glsl`.

use crate::{
    camera::Camera,
    galaxies::Seen,
    hole::{Disc, Hole},
    population::PARSEC,
    stellar::brightness,
    universe::Sky,
    vector::{Vector, dot, length, sum, unit},
};
use std::{array, f64::consts::PI};

/// Entries of the table that says where stars appear.
const IMAGES: usize = 128;
/// A hole bends light by less than a pixel if it is so many radii away.
const FURTHEST: f64 = 3e6;
/// From closer than that, light comes into the image from everywhere.
const CLOSE: f64 = 1e4;

/// The hole of the galaxy that has the stars.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoleUniform {
    /// The direction to it, along the axes that count for stars.
    way: [f32; 3],
    /// Zero without a hole.
    pub distance: f32,
    /// Out of the disc.
    axis: [f32; 3],
    /// Metres of its radius.
    radius: f32,
    heat: f32,
    /// Where the disc begins, and where it ends, or zero without one.
    inner: f32,
    outer: f32,
    /// The light of its hottest part.
    brightest: f32,
    /// How much of the disc shows. The rest of its light is that of a dot:
    shown: f32,
    /// how much light that gives, relative to the faintest dots to be shown,
    dot_light: f32,
    /// and in which colour.
    dot_colour: [f32; 3],
    /// Light from straight behind it comes from so many radians beside it.
    ring: f32,
    /// The last place in the table of images, which begins at minus that.
    last_image: f32,
    images: [f32; IMAGES],
}
impl Default for HoleUniform {
    fn default() -> Self {
        // SAFETY: it consists of numbers alone, for which zero is a value.
        unsafe { std::mem::zeroed() }
    }
}

impl HoleUniform {
    /// `least_light` is that of the faintest dots, and a pixel so many radians wide. O(images).
    pub fn new(seen: &Seen, camera: &Camera, sky: &Sky, least_light: f64, pixel: f64) -> Self {
        let neighbour = &*seen.neighbour;
        let Some(hole) = neighbour.build.hole else {
            return Self::default();
        };
        let way = neighbour.galaxy.middle.from(sky.place);
        let metres = length(way);
        let axis = sum(array::from_fn::<_, 3, _>(|index| {
            (hole.axis[index], neighbour.axes[index])
        }));
        let to_hole = unit(way);
        let distance = metres / hole.radius();
        let mut uniform = Self {
            way: single(to_hole),
            distance: distance as f32,
            axis: single(axis),
            radius: hole.radius() as f32,
            ..Self::default()
        };
        if let Some(disc) = hole.disc(1.0) {
            uniform.show(&disc, &hole, dot(axis, to_hole).abs(), distance, pixel);
            let away = metres / PARSEC;
            uniform.dot_light /= (away * away * least_light) as f32;
        }
        // Behind the camera, only light from very close by is bent into the image.
        if distance > 1.0
            && distance < FURTHEST
            && (distance < CLOSE || dot(way, camera.ahead) > 0.0)
        {
            uniform.bend(distance);
        }
        uniform
    }
    /// Whether it bends light into the image that comes from somewhere else.
    pub fn is_close(&self) -> bool {
        self.ring > 0.0 && f64::from(self.distance) < CLOSE
    }
    /// Seen from an angle with that cosine from its axis. The light of the dot is what it would be
    /// from one parsec away.
    fn show(&mut self, disc: &Disc, hole: &Hole, cosine: f64, distance: f64, pixel: f64) {
        let (light, half) = disc.light(hole.radius());
        // Pixels from its middle to where half of its light is, as for balls.
        let size = half / distance / pixel;
        let shown = ((size - 1.0) / 2.0).clamp(0.0, 1.0);
        let most = light.into_iter().fold(0.0, f64::max);
        self.heat = disc.heat as f32;
        self.inner = disc.inner as f32;
        self.outer = disc.outer as f32;
        self.brightest = shine(disc.hottest()) as f32;
        self.shown = (shown * shown * (3.0 - 2.0 * shown)) as f32;
        self.dot_light = (brightness(light) * cosine.max(0.1)) as f32;
        self.dot_colour = single(light.map(|part| part / most));
    }
    /// Tabulates where the light of stars comes from that are far behind the hole.
    ///
    /// If light were bent by twice the reciprocal of its distance at any distance, stars some angle
    /// beside the hole would be seen `ring` * e^t and `ring` * e^-t beside it, where the angle is 2 *
    /// `ring` * sinh(t). The table has the logarithm of the true one relative to `ring` for each t.
    fn bend(&mut self, distance: f64) {
        /// Lines of sight that are followed.
        const LINES: usize = 256;
        /// How close to the shadow the first of them is.
        const CLOSEST: f64 = 1e-5;
        let ring = (2.0 / distance).sqrt();
        let last = (PI / (2.0 * ring)).asinh();
        let shadow = shadow(distance);
        let widest = PI - 1e-4 - shadow;
        let growth = (widest / (CLOSEST * shadow)).ln() / (LINES - 1) as f64;
        let mut lines = (0..LINES).filter_map(|line| {
            let angle = shadow + CLOSEST * shadow * (growth * line as f64).exp();
            let from = PI - swept(distance, angle)?;
            Some([(from / (2.0 * ring)).asinh(), (angle / ring).ln()])
        });
        let mut before = lines.next().unwrap_or_default();
        let mut after = before;
        self.images = array::from_fn(|index| {
            let place = last * (2.0 * index as f64 / (IMAGES - 1) as f64 - 1.0);
            while after[0] < place {
                let Some(next) = lines.next() else { break };
                (before, after) = (after, next);
            }
            let share = (place - before[0]) / (after[0] - before[0]).max(1e-9);
            (before[1] + (after[1] - before[1]) * share.clamp(0.0, 1.0)) as f32
        });
        self.ring = ring as f32;
        self.last_image = last as f32;
    }
}
fn single(numbers: Vector) -> [f32; 3] {
    numbers.map(|number| number as f32)
}

/// How much light something so hot gives of the colour that it gives most of, relative to what a white
/// surface does at 6500 kelvins. Match `shaders/hole.glsl`.
fn shine(temperature: f64) -> f64 {
    /// Kelvins for the middle of red, green, and blue light.
    const WAVES: [f64; 3] = [23_550.0, 26_160.0, 30_940.0];
    let light = |wave: f64| ((wave / 6500.0).exp() - 1.0) / ((wave / temperature).exp() - 1.0);
    WAVES.map(light).into_iter().fold(0.0, f64::max)
}

/// The angle within which a line of sight from somewhere ends in the hole.
fn shadow(distance: f64) -> f64 {
    let sine = 27f64.sqrt() / 2.0 * (1.0 - 1.0 / distance).sqrt() / distance;
    let angle = sine.min(1.0).asin();
    if distance < 1.5 { PI - angle } else { angle }
}
/// Goes along a line of sight that leads some angle past the hole, and returns how far around the hole
/// it is when it is far away again, or nothing if it never is. By Schwarzschild's metric: if u is the
/// reciprocal of the distance, its second derivative by the angle around the hole is 3/2 u^2 - u.
/// O(steps).
fn swept(distance: f64, angle: f64) -> Option<f64> {
    /// What is that far out has a formula.
    const FAR: f64 = 0.01;
    const STEP: f64 = 0.1;
    const MOST_STEPS: u32 = 200;
    let rate = |u: f64| 1.5 * u * u - u;
    let mut u = 1.0 / distance;
    let mut slope = u * (1.0 - u).sqrt() / angle.tan();
    let mut turned = 0.0;
    for _ in 0..MOST_STEPS {
        // Relative to the closest that it comes, if it is far out all the way.
        if slope <= 0.0 && u < FAR || u.hypot(slope) < FAR {
            return Some(turned + asymptote(u, slope));
        }
        if u >= 1.0 {
            return None;
        }
        let step = STEP.min(0.3 * u.max(0.1) / slope.abs());
        let [a, b] = [slope, rate(u)];
        let [c, d] = [slope + 0.5 * step * b, rate(u + 0.5 * step * a)];
        let [e, f] = [slope + 0.5 * step * d, rate(u + 0.5 * step * c)];
        let [g, h] = [slope + step * f, rate(u + step * e)];
        u += step / 6.0 * (a + 2.0 * (c + e) + g);
        slope += step / 6.0 * (b + 2.0 * (d + f) + h);
        turned += step;
    }
    None
}
/// How much further around the hole a line of sight gets that is far out. O(1).
fn asymptote(u: f64, slope: f64) -> f64 {
    let ahead = |[across, along]: [f64; 2]| {
        let angle = across.atan2(along);
        if angle < 0.0 { angle + 2.0 * PI } else { angle }
    };
    let angle = ahead([u, -slope]);
    // The first of a series.
    let square = u * u + slope * slope;
    let (sine, cosine) = angle.sin_cos();
    ahead([
        u - square * (0.5 - cosine + 0.5 * cosine * cosine),
        -slope - square * sine * (1.0 - cosine),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::{self, fields};

    #[test]
    fn the_uniform_matches_the_shaders() {
        let hole = fields!(
            HoleUniform: way, distance, axis, radius, heat, inner, outer, brightest, shown,
            dot_light, dot_colour, ring, last_image, images
        );
        assert_eq!(glsl::layout("Hole"), (hole, size_of::<HoleUniform>()));
        glsl::assert_constants(&[("image_count", IMAGES as f64)]);
    }

    /// By how much light is bent that comes no closer than some radii, from and to far away.
    fn bent(closest: f64) -> f64 {
        let distance = 1e7;
        let across = closest / (1.0 - 1.0 / closest).sqrt();
        let angle = (across / distance).asin();
        swept(distance, angle).unwrap() - (PI - angle)
    }

    #[test]
    fn light_is_bent_as_by_the_theory_of_relativity() {
        // The sun bends the light at its rim by 1,75 seconds of arc.
        let sun = 6.957e8 / 2953.25;
        assert!((bent(sun).to_degrees() * 3600.0 - 1.75).abs() < 0.01);
        // Two terms of the series, by the distance across.
        for closest in [30.0, 99.0, 101.0, 1000.0] {
            let across: f64 = closest / (1.0 - 1.0 / f64::sqrt(1.0) / closest).sqrt();
            let expected = 2.0 / across + 15.0 * PI / 16.0 / (across * across);
            let relative = bent(closest) / expected - 1.0;
            assert!(relative.abs() < 0.01, "{closest}: {relative}");
        }
        // One and a half radii from the middle, it goes around for ever.
        assert!(bent(1.5001) > 2.0 * PI);
        for distance in [1.2, 2.0, 10.0, 1000.0] {
            let edge = shadow(distance);
            assert!(swept(distance, 1.001 * edge).is_some(), "{distance}");
            assert_eq!(swept(distance, 0.999 * edge), None, "{distance}");
        }
    }

    #[test]
    fn far_away_stars_have_two_images() {
        let mut hole = HoleUniform::default();
        hole.bend(1e6);
        // Where bending is weak, the logarithms are the places themselves.
        for (index, image) in hole.images.iter().enumerate() {
            let place = hole.last_image * (2.0 * index as f32 / (IMAGES - 1) as f32 - 1.0);
            if place > -3.0 {
                assert!((image - place).abs() < 0.01, "{place} {image}");
            }
        }
        // And from close by, each line of sight leads to where its star is.
        let distance = 20.0;
        hole.bend(distance);
        for index in 1..IMAGES {
            let place = hole.last_image * (2.0 * index as f32 / (IMAGES - 1) as f32 - 1.0);
            let angle = f64::from(hole.ring * hole.images[index].exp()).min(PI - 1e-4);
            let star = f64::from(2.0 * hole.ring * place.sinh());
            let seen = PI - swept(distance, angle).unwrap_or(f64::NAN);
            assert!((seen - star).abs() < 0.02, "{place}: {seen} {star}");
        }
    }
}
