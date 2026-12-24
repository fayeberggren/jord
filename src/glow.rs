//! What the shaders need to know about the galaxies that are more than dots.
//!
//! The layout matches `shaders/world.glsl`.

use crate::{
    anatomy::PROFILE,
    camera::Camera,
    galaxies::{FAINTEST, SMALLEST, Seen},
    galaxy::Build,
    gas::{ROOTS, Root, Roots, grids_towards},
    order,
    population::{PARSEC, visibility},
    stellar::{Population, brighter, brightness, middle_magnitude},
    universe::Sky,
    vector::{dot, length},
    web::PALETTE,
    wisps::{self, SIZES},
};
use std::sync::LazyLock;

/// The most galaxies that an image shows as more than dots.
pub const MOST_GALAXIES: usize = 128;

/// Lengths are in parsecs, along the galaxy's axes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GalaxyUniform {
    axes: [[f32; 3]; 3],
    /// Nothing that can be seen of it is further from its middle.
    bounds: f32,
    /// Where the camera is.
    camera: [f32; 3],
    /// How much of its light it gives here, and not as a dot.
    share: f32,
    /// How much light a pixel shows for each parsec that is as full of old stars, of young ones, and of
    /// shining hydrogen as the space around the sun: red, green, and blue.
    light: [[f32; 3]; 3],
    /// From how many parsecs away half of the light of old and of young stars comes from those that are
    /// drawn as dots.
    resolved: [f32; 2],
    /// That of its map, or zero without a disc.
    reach: f32,
    disc_length: f32,
    thickness: f32,
    /// The height of its warp, where that begins and how many parsecs there are from there to where it
    /// is so high, and the turn at which it is flat.
    warp: [f32; 4],
    bulge_density: f32,
    bulge_size: [f32; 3],
    bulge_cusp: f32,
    bulge_bend: f32,
    bulge_power: f32,
    bar_density: f32,
    bar_size: [f32; 3],
    bar_end: [f32; 2],
    /// The cosine and the sine of its turn.
    bar_turn: [f32; 2],
    halo_density: f32,
    halo_size: f32,
    /// The layers of its two maps, and one if all of them is there, and otherwise zero.
    small_map: [f32; 2],
    large_map: [f32; 2],
    /// Two numbers of 16 bits each.
    profile: [[u32; 2]; PROFILE],
}
/// The layers that hold the maps of a galaxy, as far as all of them is there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    pub small: Option<u32>,
    pub large: Option<u32>,
}
impl Shown {
    /// Another number for each look that these maps give a galaxy.
    fn version(self) -> u32 {
        1 + u32::from(self.small.is_some()) + 2 * u32::from(self.large.is_some())
    }
}

/// All galaxies that are more than dots in an image or beside it, the closest one first.
#[derive(Clone, Debug)]
pub struct Glow {
    pub galaxies: Box<[GalaxyUniform; MOST_GALAXIES]>,
    pub roots: [Root; ROOTS],
    pub count: u32,
    /// Which of them has the stars that are drawn, or one that does not exist.
    pub host: u32,
    /// Where the camera is among the wisps of the host.
    pub wisps: [[f32; 3]; SIZES],
    /// Those that look no larger than so many radians are dots.
    pub smallest: f32,
}
/// Galaxies are dots if half of their light is within so many pixels.
const DOT: f64 = 1.3;
/// How bright a pixel is that gets so much light from each square radian, relative to a star of
/// magnitude zero: as a long exposure shows it, and the less the brighter the whole sky is there.
const DARK: f64 = 5e-3;
fn exposure(glow: f64) -> f64 {
    /// The mean light of a sky at which the exposure is half as long.
    const HALF: f64 = 10.0;
    DARK / (1.0 + glow / HALF)
}
/// The light of the faintest galaxies that are shown as dots, relative to a star of magnitude zero:
/// where nothing else shines, that of the faintest ones that are known.
pub fn least_light(glow: f64) -> f64 {
    brighter(FAINTEST, 0.0) * exposure(0.0) / exposure(glow)
}
/// The red, green, and blue light of hydrogen, relative to how bright young stars are. The two solar
/// masses that become stars in our galaxy each year make hydrogen give about a quarter as much red
/// light as all young stars, by table 1 of Kennicutt and Evans, "Star Formation in the Milky Way and
/// Nearby Galaxies", 2012. Its layer is only a third as thick. What it gives of other colours is mostly
/// from hydrogen and oxygen between green and blue.
const HYDROGEN: [f64; 3] = [0.36, 0.075, 0.115];
fn single<const N: usize>(numbers: [f64; N]) -> [f32; N] {
    numbers.map(|number| number as f32)
}

impl Glow {
    /// For an image of that many pixels. `maps` tells which layers have the maps of the galaxy with some
    /// seed. O(galaxies * (log galaxies + grids)).
    pub fn new(
        camera: &Camera,
        sky: &Sky,
        image: [u32; 2],
        maps: impl Fn(u64) -> Shown,
        places: &mut Roots,
    ) -> Self {
        let [width, height] = image.map(f64::from);
        let half_height = f64::from(camera.half_height());
        // All of the image lies within this angle around its middle.
        let reach = (half_height * width.hypot(height) / height).atan() + 0.01;
        let is_in_view = |seen: &Seen| {
            let way = seen.neighbour.galaxy.middle.from(sky.place);
            let bounds = seen.neighbour.build.bounds() * PARSEC;
            let distance = length(way);
            if distance <= bounds {
                return true;
            }
            let aside = (dot(way, camera.ahead) / distance).clamp(-1.0, 1.0).acos();
            aside - (bounds / distance).asin() < reach
        };
        // The largest one comes first. Where there is room, those beside the image follow, so that they have
        // voxels already when the camera turns.
        let (mut seen, beside): (Vec<_>, Vec<_>) =
            (sky.galaxies.seen.iter()).partition(|seen| is_in_view(seen));
        let more = seen.get(MOST_GALAXIES).map_or(0.0, |seen| seen.size());
        seen.truncate(MOST_GALAXIES);
        let room = MOST_GALAXIES - seen.len();
        seen.extend(beside.into_iter().take(room));
        let pixel = 2.0 * half_height / height;
        let smallest = SMALLEST.max(DOT * pixel).max(more);
        seen.retain(|seen| seen.size() > smallest);
        let exposure = exposure(sky.stars.night.glow);
        let host = sky.stars.host.map(|(host, _)| host);
        let is_host = |seen: &&Seen| Some(seen.neighbour.galaxy.seed) == host;
        // The camera is in the host, even where the middle of a small one is closer.
        let distance = |seen: &&Seen| if is_host(seen) { 0.0 } else { seen.distance };
        order::sort_by_key(&mut seen, |seen| order::rank(distance(seen)));
        let mut galaxies = Box::new([GalaxyUniform::default(); MOST_GALAXIES]);
        let mut roots = [Root::default(); ROOTS];
        let grids: Vec<(u64, u32)> = (seen.iter())
            .flat_map(|seen| {
                let way = (seen.neighbour.galaxy.middle.from(sky.place)).map(|part| part / PARSEC);
                let grids = grids_towards(way, seen.neighbour.build.bounds(), pixel);
                grids.map(|grid| (seen.neighbour.galaxy.seed, grid))
            })
            .collect();
        let mut given = grids.iter().zip(places.follow(&grids)).peekable();
        for (index, (uniform, seen)) in galaxies.iter_mut().zip(&seen).enumerate() {
            let galaxy = &seen.neighbour.galaxy;
            let build = &seen.neighbour.build;
            let maps = maps(galaxy.seed);
            while let Some((&(_, grid), (place, life))) =
                given.next_if(|((seed, _), _)| *seed == galaxy.seed)
            {
                roots[place] = Root {
                    galaxy: index as u32,
                    life,
                    version: maps.version(),
                    brightness: brightness_of(build.warmth),
                    exposure: exposure as f32,
                    ..Root::new(grid, sky.place, galaxy.middle, build.bounds())
                };
            }
            let size = seen.size() / smallest - 1.0;
            let share = size.clamp(0.0, 1.0);
            *uniform = GalaxyUniform {
                share: (share * share * (3.0 - 2.0 * share)) as f32,
                ..GalaxyUniform::new(seen, sky, exposure, maps)
            };
        }
        let host = seen.iter().position(is_host);
        let place = host.map_or([0.0; 3], |host| seen[host].neighbour.place(sky.place));
        Self {
            galaxies,
            roots,
            count: seen.len() as u32,
            host: host.map_or(u32::MAX, |host| host as u32),
            wisps: wisps::places(place),
            smallest: smallest as f32,
        }
    }
}
/// How bright a parsec is that is as full of old stars, of young ones, and of shining hydrogen as around the
/// sun. Stars are `warmth` times as hot as usual. O(1).
fn brightness_of(warmth: f64) -> [f32; 3] {
    lights(warmth).map(|light| brightness(light) as f32)
}
/// The red, green, and blue light of the same three. O(1).
fn lights(warmth: f64) -> [[f64; 3]; 3] {
    let [old, young] = PALETTE.light(warmth);
    [old, young, HYDROGEN.map(|part| part * brightness(young))]
}

impl GalaxyUniform {
    /// O(1).
    fn new(seen: &Seen, sky: &Sky, exposure: f64, maps: Shown) -> Self {
        /// The magnitudes of the stars in the middle of the light of each population.
        static MIDDLE: LazyLock<[f64; 2]> = LazyLock::new(|| Population::ALL.map(middle_magnitude));
        let neighbour = &*seen.neighbour;
        let build = &neighbour.build;
        let light = lights(build.warmth).map(|light| single(light.map(|part| part * exposure)));
        let resolved = match sky.stars.host {
            Some((host, share)) if host == neighbour.galaxy.seed => {
                MIDDLE.map(|magnitude| share * visibility(magnitude, sky.stars.night.faintest))
            }
            _ => [0.0; 2],
        };
        let Build {
            disc,
            bulge,
            bar,
            bar_turn,
            halo,
            warp,
            ..
        } = build;
        let has_disc = build.has_disc();
        Self {
            axes: neighbour.axes.map(single),
            bounds: neighbour.build.bounds() as f32,
            camera: single(neighbour.place(sky.place)),
            share: 1.0,
            light,
            resolved: single(resolved),
            reach: if has_disc { build.reach() as f32 } else { 0.0 },
            disc_length: disc.length as f32,
            thickness: disc.thickness as f32,
            warp: single([warp.height, warp.from, warp.at - warp.from, warp.node]),
            bulge_density: bulge.density as f32,
            bulge_size: single(bulge.size),
            bulge_cusp: bulge.cusp as f32,
            bulge_bend: bulge.bend as f32,
            bulge_power: bulge.power as f32,
            bar_density: bar.density as f32,
            bar_size: single(bar.size),
            bar_end: single(bar.end),
            bar_turn: single([bar_turn.cos(), bar_turn.sin()]),
            halo_density: halo.density as f32,
            halo_size: halo.size as f32,
            small_map: maps.small.map_or([0.0; 2], |layer| [layer as f32, 1.0]),
            large_map: maps.large.map_or([0.0; 2], |layer| [layer as f32, 1.0]),
            profile: (neighbour.profile).map(|[old, young, dust, hydrogen]| {
                [[old, young], [dust, hydrogen]]
                    .map(|[low, high]| u32::from(low) | u32::from(high) << 16)
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::{self, fields};

    #[test]
    fn the_uniform_matches_the_shaders() {
        let galaxy = fields!(
            GalaxyUniform: axes, bounds, camera, share, light, resolved, reach, disc_length,
            thickness, warp, bulge_density, bulge_size, bulge_cusp, bulge_bend, bulge_power,
            bar_density, bar_size, bar_end, bar_turn, halo_density, halo_size, small_map, large_map,
            profile
        );
        assert_eq!(glsl::layout("Galaxy"), (galaxy, size_of::<GalaxyUniform>()));
        glsl::assert_constants(&[
            ("most_galaxies", MOST_GALAXIES as f64),
            ("profile_steps", PROFILE as f64),
        ]);
    }

    #[test]
    fn the_brighter_the_sky_the_shorter_the_exposure() {
        assert!(exposure(0.0) > exposure(10.0) && exposure(10.0) > exposure(1e4));
        assert!(least_light(0.0) < least_light(1e4));
    }
}
