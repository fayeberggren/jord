//! Vectors in space, and complex numbers for places and turns in a plane.

use std::array;

pub type Vector = [f64; 3];
/// The real part, then the imaginary one.
pub type Complex = [f64; 2];

pub fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn length(a: Vector) -> f64 {
    dot(a, a).sqrt()
}
pub fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
/// The vector of length one with the same direction. `a` must not be zero.
pub fn unit(a: Vector) -> Vector {
    let length = length(a);
    a.map(|axis| axis / length)
}
/// The sum of vectors, each times a number.
pub fn sum<const N: usize>(parts: [(f64, Vector); N]) -> Vector {
    array::from_fn(|axis| parts.iter().map(|(share, a)| share * a[axis]).sum())
}
/// Turns `a` the shortest way that takes one direction to another, which must not be its
/// opposite. Both have length one.
pub fn turned(a: Vector, from: Vector, to: Vector) -> Vector {
    let share = 1.0 / (1.0 + dot(from, to));
    let along = dot(a, from) + dot(a, to);
    sum([
        (1.0, a),
        (2.0 * dot(a, from) - along * share, to),
        (-along * share, from),
    ])
}
/// Turns `a` about an `axis` of length one. About a way up, that is to the right.
pub fn about(a: Vector, axis: Vector, angle: f64) -> Vector {
    let (sine, cosine) = angle.sin_cos();
    sum([
        (cosine, a),
        (sine, cross(axis, a)),
        (dot(axis, a) * (1.0 - cosine), axis),
    ])
}

pub fn multiply(a: Complex, b: Complex) -> Complex {
    [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]]
}
pub fn scaled(a: Complex, share: f64) -> Complex {
    a.map(|axis| axis * share)
}
pub fn conjugate(a: Complex) -> Complex {
    [a[0], -a[1]]
}
pub fn square_length(a: Complex) -> f64 {
    a[0] * a[0] + a[1] * a[1]
}
pub fn divide(a: Complex, b: Complex) -> Complex {
    let share = 1.0 / square_length(b);
    scaled(multiply(a, conjugate(b)), share)
}
/// The power that is positive for positive `a`, and jumps where `a` crosses the negative
/// numbers.
pub fn power(a: Complex, exponent: f64) -> Complex {
    let length = square_length(a).powf(exponent * 0.5);
    let (sine, cosine) = (a[1].atan2(a[0]) * exponent).sin_cos();
    [length * cosine, length * sine]
}
/// The sum of `terms[n] * a^n`. O(terms).
pub fn series(terms: &[f64], a: Complex) -> Complex {
    (terms.iter().rev()).fold([0.0; 2], |sum, term| {
        let [real, imaginary] = multiply(sum, a);
        [real + term, imaginary]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_takes_one_direction_to_the_other_and_keeps_angles() {
        let (from, to) = (unit([1.0, 2.0, -0.5]), unit([-0.3, 0.4, 2.0]));
        let (a, b) = ([0.3, -4.0, 1.0], [2.0, 0.1, 0.7]);
        let [near, a2, b2] = [from, a, b].map(|vector| turned(vector, from, to));
        assert!((0..3).all(|i| (near[i] - to[i]).abs() < 1e-15));
        assert!((dot(a2, b2) - dot(a, b)).abs() < 1e-14);
        assert!((length(a2) - length(a)).abs() < 1e-14);
        // What is at right angles to both stays.
        let still = cross(from, to);
        let after = turned(still, from, to);
        assert!((0..3).all(|i| (after[i] - still[i]).abs() < 1e-15));
    }
}
