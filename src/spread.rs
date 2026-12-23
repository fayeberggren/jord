//! How the stars of a galaxy are spread, so that those around any place can be looked up.
//!
//! A galaxy has a few components: discs of old and of young stars, a bulge, a bar, and a halo. Each can
//! be cut into two pieces, each of these into two again, and so on. How many stars a piece has is known
//! without looking at any of them, and so is how close it comes to a place. A search goes on with those
//! that come close enough, until they are so small that they have just a few stars. A place in a piece
//! can be drawn at once, with as many of them everywhere as the galaxy has stars there.
//!
//! All lengths are in parsecs, along the galaxy's axes from its middle. Numbers of stars are relative to
//! a cubic parsec around the sun.

use crate::{
    anatomy::{Anatomy, DISCS, Texel, YOUNG_HEIGHT, coarser, half, whole},
    galaxy::{Build, Halo},
    groups::{from_map, on_map, texel_middle},
    random::Random,
    stellar::Population,
    swirls::SWIRLS,
    vector::{Vector, length},
};
use std::f64::consts::{PI, TAU};

/// One of 2^`level` equal shares of something that goes from 0 to 1.
#[derive(Clone, Copy, Debug, Default)]
struct Span {
    level: u32,
    index: u64,
}
impl Span {
    fn width(self) -> f64 {
        0.5f64.powi(self.level as i32)
    }
    /// From 0 at its first end to 1 at the other.
    fn at(self, share: f64) -> f64 {
        (self.index as f64 + share) * self.width()
    }
    fn half(self, second: u64) -> Self {
        Self {
            level: self.level + 1,
            index: 2 * self.index + second,
        }
    }
}
/// A piece of a component: a share of it along each of three ways through it.
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    /// No two pieces of a component have the same one.
    pub path: u64,
    spans: [Span; 3],
}
impl Piece {
    pub const WHOLE: Self = Self {
        path: 1,
        spans: [Span { level: 0, index: 0 }; 3],
    };
    fn ends(&self) -> [[f64; 2]; 3] {
        self.spans.map(|span| [span.at(0.0), span.at(1.0)])
    }
}

/// How something gets less with the distance from a middle.
#[derive(Clone, Debug)]
enum Fall {
    /// By e with each such length, up to [`Self::LENGTHS`] of them.
    Exponential(f64),
    /// Shares, and the distances within which so much of it is.
    Table(Vec<[f64; 2]>),
}
impl Fall {
    /// Next to nothing is further away.
    const LENGTHS: f64 = 24.0;

    /// From distances in rising order and the density between them. The second result is the sum of all.
    /// O(distances).
    fn new(ends: &[f64], density: impl Fn(f64) -> f64) -> (Self, f64) {
        let mut all = 0.0;
        let mut table = vec![[0.0, ends[0]]];
        for ends in ends.windows(2) {
            all += (ends[1] - ends[0]) * density(0.5 * (ends[0] + ends[1]));
            table.push([all, ends[1]]);
        }
        for [share, _] in &mut table {
            *share /= all;
        }
        (Self::Table(table), all)
    }
    /// The distance within which some share of it is. O(log distances).
    fn within(&self, share: f64) -> f64 {
        match self {
            Self::Exponential(length) => {
                -length * (-share * (1.0 - (-Self::LENGTHS).exp())).ln_1p()
            }
            Self::Table(table) => {
                let next = table.partition_point(|entry| entry[0] <= share);
                let [from, to] =
                    [next.max(1) - 1, next.min(table.len() - 1)].map(|entry| table[entry]);
                let width = (to[0] - from[0]).max(1e-300);
                from[1] + (to[1] - from[1]) * ((share - from[0]) / width).min(1.0)
            }
        }
    }
    /// The same for what is on both sides of the middle, from the furthest on one to that on the other.
    fn beside(&self, share: f64) -> f64 {
        let way = 2.0 * share - 1.0;
        self.within(way.abs()).copysign(way)
    }
}
/// How far apart places in a span are, without those furthest away.
fn extent(span: Span, at: impl Fn(f64) -> f64) -> f64 {
    at(span.at(0.9)) - at(span.at(0.1))
}

#[derive(Clone, Debug)]
enum Shape {
    /// Along both axes of the map, and through the disc.
    Disc(Fall),
    /// Along the bar, across it, and upwards.
    Bar([Fall; 3]),
    /// From the middle outwards, from the lowest place to the highest, and around. The first is that of
    /// the third power of the distance.
    Ball { size: Vector, outwards: Fall },
}
/// Stars of one population that are spread in one way.
#[derive(Clone, Debug)]
pub struct Component {
    pub population: Population,
    /// How many there are. Of a disc, in a square parsec that has as many as around the sun.
    stars: f64,
    shape: Shape,
}
/// All stars of a galaxy.
#[derive(Debug)]
pub struct Spread {
    pub components: Vec<Component>,
    build: Build,
    /// How many old and young stars there are above texels of the map, relative to texels in its middle
    /// that are as around the sun, and the means of four of these each time.
    maps: Vec<Vec<[u16; 2]>>,
}
impl Spread {
    /// O(texels).
    pub fn new(anatomy: &Anatomy) -> Self {
        let build = anatomy.build.clone();
        // A few stars are still where there is no glow any more.
        let bounds = 8.0 * build.bounds();
        let mut components = Vec::new();
        let mut maps = Vec::new();
        if build.has_disc() {
            let old = DISCS.map(|[share, height]| (Population::Old, share, height));
            for (population, share, height) in
                (old.into_iter()).chain([(Population::Young, 1.0, YOUNG_HEIGHT)])
            {
                components.push(Component {
                    population,
                    stars: share * 2.0 * height,
                    shape: Shape::Disc(Fall::Exponential(height)),
                });
            }
            maps = coarser(stars_above(&anatomy.map[0], build.reach()), |texels| {
                [0, 1].map(|part| {
                    half(0.25 * texels.iter().map(|texel| whole(texel[part])).sum::<f32>())
                })
            });
        }
        let bulge = build.bulge;
        if bulge.density > 0.0 {
            components.push(ball(bulge.size, bounds, |distance| bulge.at(distance)));
        }
        let halo = build.halo;
        if halo.density > 0.0 {
            let size = [halo.size, halo.size, halo.size * Halo::FLATNESS];
            components.push(ball(size, bounds, |distance| {
                halo.at([distance * halo.size, 0.0])
            }));
        }
        if build.bar.density > 0.0 {
            components.push(bar(&build));
        }
        Self {
            components,
            build,
            maps,
        }
    }

    /// How many stars of a component there are in a piece of it. O(1).
    pub fn stars(&self, component: &Component, piece: &Piece) -> f64 {
        let [x, y, through] = piece.spans;
        let shares = x.width() * y.width() * through.width();
        let above = match &component.shape {
            Shape::Disc(_) => {
                self.above(component.population, x, y) * (2.0 * self.build.reach()).powi(2)
            }
            Shape::Bar(_) | Shape::Ball { .. } => 1.0,
        };
        component.stars * shares * above
    }
    /// The mean of the map over a square, or over two on top of each other. O(1).
    fn above(&self, population: Population, x: Span, y: Span) -> f64 {
        let level = x.level.max(y.level);
        let map = &self.maps[self.maps.len() - 1 - level as usize];
        let value = |row: u64| {
            let texel = map[((row << level) + x.index) as usize];
            f64::from(whole(texel[population as usize]))
        };
        if y.level == level {
            value(y.index)
        } else {
            0.5 * (value(2 * y.index) + value(2 * y.index + 1))
        }
    }

    /// Cuts a piece in two across its longest side, or nothing if it is too small for that. O(1).
    pub fn halves(&self, component: &Component, piece: &Piece) -> Option<[Piece; 2]> {
        if piece.path >> 62 != 0 {
            return None;
        }
        let [first, second, third] = piece.spans;
        let cut = match &component.shape {
            Shape::Disc(through) => {
                let reach = self.build.reach();
                let middle = [first, second].map(|span| (2.0 * span.at(0.5) - 1.0) * reach);
                let place = from_map(middle, reach);
                let stretched =
                    length([place[0], place[1], 1.0]) / length([middle[0], middle[1], 1.0]);
                let wide = 2.0 * reach * second.width() * stretched;
                let radius = place[0].hypot(place[1]);
                let tall =
                    self.build.thickness(radius) * extent(third, |share| through.beside(share));
                if wide < tall || second.level as usize == self.maps.len() - 1 {
                    2
                } else {
                    usize::from(first.level > second.level)
                }
            }
            Shape::Bar(falls) => longest(
                [0, 1, 2].map(|way| extent(piece.spans[way], |share| falls[way].beside(share))),
            ),
            Shape::Ball { outwards, .. } => {
                let distance = |share: f64| (3.0 * outwards.within(share)).cbrt();
                let away = distance(first.at(0.5));
                let height = 2.0 * second.at(0.5) - 1.0;
                let side = (1.0 - height * height).sqrt();
                longest([
                    extent(first, distance),
                    away * (2.0 * second.width() / side).min(PI),
                    away * TAU * third.width() * side,
                ])
            }
        };
        Some([0, 1].map(|half| {
            let mut spans = piece.spans;
            spans[cut] = spans[cut].half(half);
            Piece {
                path: 2 * piece.path + half,
                spans,
            }
        }))
    }

    /// No star of a piece is closer to a place. O(1).
    pub fn nearest(&self, component: &Component, piece: &Piece, place: Vector) -> f64 {
        match &component.shape {
            Shape::Disc(through) => {
                self.nearest_in_disc(component.population, through, piece, place)
            }
            Shape::Bar(falls) => {
                let place = self.build.beside_bar(place);
                let ends = piece.ends();
                length(
                    [0, 1, 2].map(|way| {
                        outside(ends[way].map(|end| falls[way].beside(end)), place[way])
                    }),
                )
            }
            Shape::Ball { size, outwards } => {
                let [radii, heights, _] = piece.ends();
                let radii = radii.map(|end| (3.0 * outwards.within(end)).cbrt());
                let heights = heights.map(|end| 2.0 * end - 1.0);
                let middle = 0.5 * (radii[0] + radii[1]);
                let angles = heights.map(f64::acos);
                // Any place in it can be reached from its middle by a way straight outwards, one along
                // a meridian, and one along a circle that is no wider than its widest one.
                let widest = if heights[0] * heights[1] < 0.0 {
                    1.0
                } else {
                    angles[0].sin().max(angles[1].sin())
                };
                let turned =
                    0.5 * (angles[0] - angles[1]) + 0.5 * TAU * piece.spans[2].width() * widest;
                let around = 0.5 * (radii[1] - radii[0]) + middle * turned.min(2.0);
                let centre = on_ball(*size, middle, [1, 2].map(|way| piece.spans[way].at(0.5)));
                let place = self.build.beside_bar(place);
                let way = [0, 1, 2].map(|axis| centre[axis] - place[axis]);
                let largest = size.iter().copied().fold(0.0, f64::max);
                (length(way) - largest * around).max(0.0)
            }
        }
    }
    fn nearest_in_disc(
        &self,
        population: Population,
        through: &Fall,
        piece: &Piece,
        mut place: Vector,
    ) -> f64 {
        let reach = self.build.reach();
        let [x, y, heights] = piece.ends();
        let flat = [x, y].map(|ends| ends.map(|end| (2.0 * end - 1.0) * reach));
        let middle = flat.map(|ends| 0.5 * (ends[0] + ends[1]));
        // Stars are up to a texel away from the middle of theirs.
        let texel = reach / (1u64 << (self.maps.len() - 1)) as f64;
        let halves = flat.map(|ends| 0.5 * (ends[1] - ends[0]) + texel);
        let (away, diagonal) = (middle[0].hypot(middle[1]), halves[0].hypot(halves[1]));
        // Far out, what is on the map takes up more space in truth.
        let stretched = |on_map: f64| (1.0 - (on_map / reach).min(0.9995).powi(2)).sqrt().recip();
        let radii = [(away - diagonal).max(0.0), away + diagonal].map(|way| way * stretched(way));
        let half_width = diagonal * stretched(away + diagonal).powi(3);
        let thickness = radii.map(|radius| self.build.thickness(radius));

        let [along, across] = from_map(middle, reach);
        let warp = self.build.warp;
        let height = warp.height(along.hypot(across), (-across).atan2(along));
        let bent = (warp.steepest() * half_width).min(2.0 * warp.height.abs());
        let levels = heights.map(|end| through.beside(end));
        let low = (levels[0] * thickness[0]).min(levels[0] * thickness[1]) + height - bent;
        let high = (levels[1] * thickness[0]).max(levels[1] * thickness[1]) + height + bent;

        let mut moved = 0.0;
        if population == Population::Young {
            // They are not where the map has them. In a small piece, all are moved nearly alike.
            let swirled = self.build.disc.thickness;
            let apart = SWIRLS.steepest * (half_width + bent).hypot(high - low);
            moved = apart.min(SWIRLS.furthest * swirled);
            if apart == moved {
                let level = through.beside(piece.spans[2].at(0.5));
                let from = [along, across, height + thickness[0] * level];
                let to = SWIRLS.moved(from, swirled);
                place = [0, 1, 2].map(|axis| place[axis] + to[axis] - from[axis]);
            }
        }
        let beside = on_map([place[0], place[1]], reach);
        let way = [
            outside([middle[0] - halves[0], middle[0] + halves[0]], beside[0]),
            outside([middle[1] - halves[1], middle[1] + halves[1]], beside[1]),
            outside([low, high], place[2]),
        ];
        (length(way) - moved).max(0.0)
    }

    /// Where a star of a piece is. O(log texels).
    pub fn place(&self, component: &Component, piece: &Piece, random: &mut Random) -> Vector {
        let mut shares = || piece.spans.map(|span| span.at(random.share()));
        match &component.shape {
            Shape::Disc(through) => {
                let level = through.beside(piece.spans[2].at(random.share()));
                let on_map = self.on_map(component.population, piece, random);
                let [x, y] = from_map(on_map, self.build.reach());
                let radius = x.hypot(y);
                let height = self.build.warp.height(radius, (-y).atan2(x));
                let place = [x, y, height + self.build.thickness(radius) * level];
                if component.population == Population::Old {
                    return place;
                }
                let moved = SWIRLS.moved(place, self.build.disc.thickness);
                [0, 1, 2].map(|axis| 2.0 * place[axis] - moved[axis])
            }
            Shape::Bar(falls) => {
                let shares = shares();
                self.build
                    .away_from_bar([0, 1, 2].map(|way| falls[way].beside(shares[way])))
            }
            Shape::Ball { size, outwards } => {
                let [first, second, third] = shares();
                let distance = (3.0 * outwards.within(first)).cbrt();
                self.build
                    .away_from_bar(on_ball(*size, distance, [second, third]))
            }
        }
    }
    /// Some place on the map in a piece of a disc. O(log texels).
    fn on_map(&self, population: Population, piece: &Piece, random: &mut Random) -> [f64; 2] {
        let [mut x, mut y, _] = piece.spans;
        let finest = self.maps.len() as u32 - 1;
        let mut lot = random.share();
        while y.level < finest {
            let is_across = x.level == y.level;
            let halves = [0, 1].map(|half| {
                if is_across {
                    (x.half(half), y)
                } else {
                    (x, y.half(half))
                }
            });
            let [first, second] = halves.map(|(x, y)| self.above(population, x, y));
            let share = first / (first + second).max(1e-30);
            // What is left of the lot is as even as it was.
            let is_second = lot >= share;
            lot = if is_second {
                (lot - share) / (1.0 - share)
            } else {
                lot / share
            };
            (x, y) = halves[usize::from(is_second)];
        }
        // As the density is between the middles of texels.
        [x, y].map(|span| {
            let texel = span.at(random.share() + random.share() - 0.5);
            (2.0 * texel - 1.0) * self.build.reach()
        })
    }
    /// Any place, with more of them where there are more stars. O(log texels).
    pub fn any_place(&self, random: &mut Random) -> Vector {
        let stars = |component: &Component| self.stars(component, &Piece::WHOLE);
        let mut lot = random.share() * self.components.iter().map(stars).sum::<f64>();
        let found = self.components.iter().find(|component| {
            lot -= stars(component);
            lot < 0.0
        });
        found.map_or([0.0; 3], |component| {
            self.place(component, &Piece::WHOLE, random)
        })
    }
}

/// How many stars are above each texel of a map, relative to one in its middle that has as many as
/// around the sun: those further out show more space. O(texels).
fn stars_above(map: &[Texel], reach: f64) -> Vec<[u16; 2]> {
    let edge = map.len().isqrt();
    let stars = |(index, texel): (usize, &Texel)| {
        let [x, y] = from_map(texel_middle(index, edge, reach), reach);
        let space = (1.0 + (x * x + y * y) / (reach * reach)).powi(2);
        [texel[0], texel[1]].map(|stars| half(whole(stars) * space as f32))
    };
    map.iter().enumerate().map(stars).collect()
}
fn ball(size: Vector, bounds: f64, density: impl Fn(f64) -> f64) -> Component {
    const NEAREST: f64 = 1e-3;
    const STEP: f64 = 0.03;
    let cube = |distance: f64| distance.powi(3) / 3.0;
    let furthest = bounds / size.iter().copied().fold(0.0, f64::max);
    let steps = ((furthest / NEAREST).ln() / STEP) as i32;
    let ends: Vec<_> = std::iter::once(0.0)
        .chain((0..=steps).map(|step| cube(NEAREST * (STEP * f64::from(step)).exp())))
        .collect();
    let (outwards, stars) = Fall::new(&ends, |cube| density((3.0 * cube).cbrt()));
    Component {
        population: Population::Old,
        stars: 4.0 * PI * stars * size.iter().product::<f64>(),
        shape: Shape::Ball { size, outwards },
    }
}
fn bar(build: &Build) -> Component {
    const STEPS: usize = 256;
    let bar = build.bar;
    let across = 4.0 * bar.size[1];
    let ends = |furthest: f64| {
        [(); STEPS + 1]
            .iter()
            .enumerate()
            .map(|(step, ())| furthest * step as f64 / STEPS as f64)
            .collect::<Vec<_>>()
    };
    let middle = bar.at([0.0; 3]);
    let (along, first) = Fall::new(&ends(bar.end[1]), |way| bar.at([way, 0.0, 0.0]) / middle);
    let (across, second) = Fall::new(&ends(across), |way| bar.at([0.0, way, 0.0]) / middle);
    Component {
        population: Population::Old,
        stars: 8.0 * middle * first * second * bar.size[2],
        shape: Shape::Bar([along, across, Fall::Exponential(bar.size[2])]),
    }
}
/// A place on a ball that is so many times as large as `size`, by the shares of it that are below and
/// before it.
fn on_ball(size: Vector, distance: f64, [below, before]: [f64; 2]) -> Vector {
    let height = 2.0 * below - 1.0;
    let side = (1.0 - height * height).sqrt();
    let (sine, cosine) = (TAU * before).sin_cos();
    let way = [side * cosine, side * sine, height];
    [0, 1, 2].map(|axis| distance * size[axis] * way[axis])
}
/// How far a place is from what is between two others on a line.
fn outside([low, high]: [f64; 2], place: f64) -> f64 {
    (low - place).max(place - high).max(0.0)
}
fn longest(ways: Vector) -> usize {
    (0..3)
        .max_by(|a, b| ways[*a].total_cmp(&ways[*b]))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        galaxy::{COLUMN, SUN_HEIGHT},
        population::Host,
        vector::sum,
        web::Galaxy,
    };

    /// A piece that has at least some share of a component's stars.
    fn any_piece(spread: &Spread, component: &Component, random: &mut Random) -> Piece {
        let mut piece = Piece::WHOLE;
        for _ in 0..random.bits(5) {
            let halves = spread
                .halves(component, &piece)
                .expect("it is not too small");
            let stars = halves.map(|half| spread.stars(component, &half));
            piece = halves[usize::from(random.share() * (stars[0] + stars[1]) >= stars[0])];
        }
        piece
    }

    #[test]
    fn pieces_have_as_many_stars_as_their_halves() {
        let spread = &Host::some().spread;
        let mut random = Random::new(&[1]);
        for component in &spread.components {
            for _ in 0..200 {
                let piece = any_piece(spread, component, &mut random);
                let halves = spread.halves(component, &piece).unwrap();
                let sum: f64 = halves
                    .iter()
                    .map(|half| spread.stars(component, half))
                    .sum();
                let whole = spread.stars(component, &piece);
                assert!((sum / whole - 1.0).abs() < 3e-3, "{piece:?}: {sum} {whole}");
            }
        }
    }

    #[test]
    fn no_star_of_a_piece_is_closer_than_the_piece() {
        let spread = &Host::some().spread;
        let mut random = Random::new(&[2]);
        for component in &spread.components {
            for _ in 0..3000 {
                let piece = any_piece(spread, component, &mut random);
                let from = spread.place(component, &Piece::WHOLE, &mut random);
                let nearest = spread.nearest(component, &piece, from);
                for _ in 0..10 {
                    let star = spread.place(component, &piece, &mut random);
                    let distance = length(sum([(1.0, star), (-1.0, from)]));
                    assert!(
                        nearest <= distance + 1e-6,
                        "{piece:?} {from:?} {star:?}: {nearest}"
                    );
                }
            }
        }
    }

    #[test]
    fn stars_are_where_the_density_says() {
        const STARS: usize = 100_000;
        // The first one that has a bar.
        let galaxy = (0..).map(|seed| Galaxy {
            seed,
            ..Host::some().galaxy
        });
        let mut builds = galaxy.map(|galaxy| (galaxy, galaxy.build()));
        let (galaxy, build) = builds.find(|(_, build)| build.bar.density > 0.0).unwrap();
        let host = Host::new(galaxy, build);
        let (spread, build) = (&host.spread, &host.anatomy.build);
        let bar = build.away_from_bar([0.5 * build.bar.end[1], 0.0, 0.0]);
        let disc = build.disc.length;
        let balls = [
            ([0.0; 3], 300.0),
            (bar, 400.0),
            ([1.5 * disc, disc, 0.0], 1200.0),
            ([-1.5 * disc, 0.0, 400.0], 1000.0),
        ];
        for population in Population::ALL {
            let mut random = Random::new(&[3]);
            let mut found = [0.0; 4];
            for component in &spread.components {
                if component.population != population {
                    continue;
                }
                let each = spread.stars(component, &Piece::WHOLE) / STARS as f64;
                for _ in 0..STARS {
                    let star = spread.place(component, &Piece::WHOLE, &mut random);
                    for (found, (middle, radius)) in found.iter_mut().zip(balls) {
                        if length(sum([(1.0, star), (-1.0, middle)])) < radius {
                            *found += each;
                        }
                    }
                }
            }
            for (found, (middle, radius)) in found.into_iter().zip(balls) {
                let mut dense = 0.0;
                for _ in 0..STARS {
                    let way = [(); 3].map(|()| radius * (2.0 * random.share() - 1.0));
                    if length(way) < radius {
                        let place = sum([(1.0, middle), (1.0, way)]);
                        dense += host.anatomy.density(population, place);
                    }
                }
                let expected = dense * (2.0 * radius).powi(3) / STARS as f64;
                // Swirls do not move young stars back to exactly where they show them.
                let most = if population == Population::Old {
                    0.12
                } else {
                    0.25
                };
                assert!(
                    (found / expected - 1.0).abs() < most,
                    "{population:?} {middle:?}: {found} instead of {expected}"
                );
            }
        }
    }

    #[test]
    fn a_galaxy_has_the_stars_that_it_was_made_with() {
        let host = Host::some();
        let old = |component: &&Component| component.population == Population::Old;
        let stars: f64 = (host.spread.components.iter().filter(old))
            .map(|component| host.spread.stars(component, &Piece::WHOLE))
            .sum();
        let share = stars * COLUMN / SUN_HEIGHT / host.anatomy.build.stars;
        assert!((0.9..1.15).contains(&share), "{share}");
    }
}
