//! How a body that turns bulges.
//!
//! The grid of voxels, the terrain, and the ways of rays through them are always those of a ball.
//! They are worked out in the body's round space. Real space is the same, but stretched along the
//! three axes of the grid. That keeps rays straight and level ground level.

use crate::vector::{Vector, length, unit};

/// What a ball looks like in real space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// Half as long as the body is along each axis, where the ball has a radius of one.
    axes: Vector,
}
impl Shape {
    pub const ROUND: Self = Self { axes: [1.0; 3] };

    /// Of a body with half of its lengths along the three axes, and the radius of a ball that is
    /// as large.
    pub fn of(lengths: Vector) -> (Self, f64) {
        let radius = lengths.iter().product::<f64>().cbrt();
        let axes = lengths.map(|length| length / radius);
        (Self { axes }, radius)
    }
    /// Of a body that turns about the second axis, and whose poles are closer to its middle than
    /// its equator by a share `flattening`.
    pub fn flattened(flattening: f64) -> Self {
        Self::of([1.0, 1.0 - flattening, 1.0]).0
    }
    /// Takes a place or a way from real space to round space.
    pub fn round(self, way: Vector) -> Vector {
        std::array::from_fn(|i| way[i] / self.axes[i])
    }
    /// Takes a place or a way from round space to real space.
    pub fn real(self, way: Vector) -> Vector {
        std::array::from_fn(|i| way[i] * self.axes[i])
    }
    /// The real direction at right angles to level ground at a place in round space. It has length
    /// one.
    pub fn up(self, place: Vector) -> Vector {
        unit(self.round(place))
    }
    /// How far its surface is from its middle in a direction, compared with the ball's radius.
    pub fn reach(self, direction: Vector) -> f64 {
        length(direction) / length(self.round(direction))
    }
    /// How many times as long the longest and the shortest ways can be in real space.
    pub fn longest(self) -> f64 {
        self.axes.into_iter().fold(0.0, f64::max)
    }
    pub fn shortest(self) -> f64 {
        self.axes.into_iter().fold(f64::INFINITY, f64::min)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::{dot, sum};

    #[test]
    fn earth_is_wider_than_high() {
        let (shape, radius) = Shape::of([6378.137, 6356.752, 6378.137]);
        assert!((radius - 6371.0).abs() < 0.01);
        let [pole, equator] =
            [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|way| length(shape.real(way)) * radius);
        assert!((equator - pole - 21.385).abs() < 1e-3);
        let flattened = Shape::flattened(1.0 / 298.257);
        assert!((flattened.longest() / shape.longest() - 1.0).abs() < 1e-8);
        assert!((flattened.shortest() / shape.shortest() - 1.0).abs() < 1e-8);
    }

    #[test]
    fn up_is_at_right_angles_to_level_ground() {
        let (shape, _) = Shape::of([1.3, 0.7, 1.1]);
        let place = unit([0.3, 0.8, -0.4]);
        // Ways that stay on the ball in round space.
        for beside in [[0.8, -0.3, 0.0], [0.0, 0.4, 0.8]] {
            assert!(dot(place, beside).abs() < 1e-12);
            assert!(dot(shape.up(place), shape.real(beside)).abs() < 1e-12);
        }
        assert!(length(sum([(1.0, shape.round(shape.real(place))), (-1.0, place)])) < 1e-12);
        assert_eq!(Shape::ROUND.up(place), unit(place));
    }

    #[test]
    fn its_surface_is_that_of_the_ball_in_real_space() {
        let (shape, _) = Shape::of([1.3, 0.7, 1.1]);
        let place = shape.real(unit([0.3, 0.8, -0.4]));
        assert!((shape.reach(place) - length(place)).abs() < 1e-12);
        assert!((shape.reach([0.0, 2.0, 0.0]) - shape.shortest()).abs() < 1e-12);
    }
}
