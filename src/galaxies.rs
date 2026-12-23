//! The galaxies that can be seen from the camera.
//!
//! For every class of mass, a list holds all galaxies that can be seen from the camera or from somewhat
//! beside it, as dots. Those that are close enough to be more than a dot are neighbours: from what is
//! known of them, the shaders work out how they look. The larger one looks, the more of it has to be
//! there: first the mean at each distance from its middle, then a small map, and then a large one, with
//! which its stars are known as well. A thread makes all of this while the camera moves.

use crate::{
    anatomy::{Anatomy, PROFILE, SMALL_MAP_EDGE, Texel, profile},
    dots::{Dot, Dots, Passing},
    galaxy::Build,
    population::{Host, PARSEC},
    stellar::{brighter, brightness},
    universe::Location,
    vector::{Vector, dot, length},
    web::{CLASSES, Galaxy, MEGAPARSEC, Universe},
};
use std::{
    array, io,
    sync::{Arc, Condvar, Mutex},
    thread::JoinHandle,
    time::Duration,
};

/// The magnitude of the faintest galaxies in the lists.
pub const FAINTEST: f64 = 14.0;
/// How much wider the space is for which a list is made than that around the camera alone.
const SPARE_REACH: f64 = 1.1;
/// Radians within which half of a galaxy's light is if it is no more than a dot.
pub const SMALLEST: f64 = 0.5e-3;
/// The same for the smallest ones that have a map, and a large one, and for the largest one that is no
/// longer kept as the closest one.
const MAPPED: f64 = 6e-3;
const LARGE: f64 = 35e-3;
const LEFT: f64 = 6e-3;
/// How many small and large maps there are at once.
pub const SMALL_MAPS: usize = 24;
pub const LARGE_MAPS: usize = 3;
/// By how much larger another galaxy has to be than the closest one to become that.
const LEAD: f64 = 1.2;

/// A galaxy that may be close enough to be more than a dot.
#[derive(Debug)]
pub struct Neighbour {
    pub galaxy: Galaxy,
    pub axes: [Vector; 3],
    pub build: Build,
    /// Within how many parsecs half of its light is.
    pub half: f64,
    pub profile: [Texel; PROFILE],
}
impl Neighbour {
    /// O(1).
    pub fn new(galaxy: Galaxy) -> Self {
        let build = galaxy.build();
        Self {
            axes: galaxy.axes(),
            half: galaxy.half(),
            profile: profile(&build),
            galaxy,
            build,
        }
    }
    /// Where a camera is in parsecs from its middle, along its axes.
    pub fn place(&self, camera: Location) -> Vector {
        let way = camera.from(self.galaxy.middle).map(|axis| axis / PARSEC);
        self.axes.map(|axis| dot(way, axis))
    }
}
/// A neighbour as seen from some place.
#[derive(Clone, Debug)]
pub struct Seen {
    pub neighbour: Arc<Neighbour>,
    /// In parsecs.
    pub distance: f64,
}
impl Seen {
    /// How many radians from its middle half of its light is. That never grows without end.
    pub fn size(&self) -> f64 {
        self.neighbour.half / (self.distance + 0.3 * self.neighbour.half)
    }
    fn seed(&self) -> u64 {
        self.neighbour.galaxy.seed
    }
}

/// Galaxies of one class around some place.
#[derive(Debug, Default)]
pub struct GalaxyList {
    pub dots: Arc<Dots>,
    neighbours: Vec<Arc<Neighbour>>,
}
impl GalaxyList {
    /// O(galaxies * waves).
    fn new(universe: &Universe, class: usize, around: Location) -> Self {
        // Smaller units than that would not lead far enough.
        const UNITS: f64 = (1u64 << 27) as f64;
        let furthest = universe.visibility(class, FAINTEST);
        let reach = SPARE_REACH * furthest;
        let spare = reach - furthest;
        let unit = (reach * MEGAPARSEC / UNITS).log2().ceil() as i32 + 32;
        let mut dots = Dots::around(around, unit as u32, reach * MEGAPARSEC);
        let mut neighbours = Vec::new();
        let origin = dots.origin();
        let least = brighter(FAINTEST, 0.0);
        universe.galaxies(class, origin, reach, &mut |galaxy| {
            let distance = length(galaxy.middle.from(origin)) / MEGAPARSEC;
            let Some(light) = galaxy.light(distance) else {
                return;
            };
            // As close as it can be to a camera for which the list is good.
            let nearest = (distance - spare).max(0.0);
            let closer = nearest / distance;
            let is_seen = |light: &[f64; 3]| brightness(*light) >= least * closer * closer;
            let mut add = |light: [f64; 3], half: f64| {
                // As it would be one unit away.
                let units = distance * MEGAPARSEC / dots.unit();
                let light = light.map(|part| part * units * units);
                let place = dots.units_to(galaxy.middle);
                dots.list.push(Dot::galaxy(place, light, half));
            };
            let of_hole = galaxy.light_of_hole(galaxy.middle.from(origin));
            if let Some(light) = of_hole.filter(is_seen) {
                add(light, 1.0);
            }
            if !is_seen(&light) {
                return;
            }
            let half = galaxy.half();
            add(light, half);
            if half > SMALLEST * 1e6 * nearest {
                neighbours.push(Arc::new(Neighbour::new(galaxy)));
            }
        });
        Self {
            dots: Arc::new(dots),
            neighbours,
        }
    }
}

/// The maps that there are.
#[derive(Clone, Debug, Default)]
pub struct Maps {
    pub small: Vec<(u64, Arc<Anatomy>)>,
    pub large: Vec<Arc<Host>>,
}
/// A map that is still to be made.
#[derive(Clone, Debug)]
struct Missing {
    neighbour: Arc<Neighbour>,
    is_large: bool,
}
enum Map {
    Small(u64, Arc<Anatomy>),
    Large(Arc<Host>),
}
impl Missing {
    /// O(texels).
    fn make(&self) -> Map {
        let Neighbour { galaxy, build, .. } = &*self.neighbour;
        if self.is_large {
            Map::Large(Arc::new(Host::new(*galaxy, build.clone())))
        } else {
            let anatomy = Anatomy::new(build.clone(), SMALL_MAP_EDGE);
            Map::Small(galaxy.seed, Arc::new(anatomy))
        }
    }
}

/// The lists and the maps around the camera, and the thread that makes them.
pub struct Galaxies {
    universe: Arc<Universe>,
    lists: [Arc<GalaxyList>; CLASSES],
    maps: Maps,
    /// The galaxy that the camera has started in, which is there before the lists are.
    start: Arc<Neighbour>,
    /// Those neighbours that are more than a dot now, the largest one first.
    seen: Vec<Seen>,
    /// The seed of the one whose stars can be told apart.
    host: Option<u64>,
    place: Location,
    passing: Passing,
    desk: Arc<Desk>,
    thread: Option<JoinHandle<()>>,
}
/// Everything about galaxies that an image needs.
#[derive(Clone, Debug)]
pub struct GalaxiesInView {
    pub lists: [Arc<GalaxyList>; CLASSES],
    /// How much of its light each of them shows, from 0 to 1.
    pub shares: [f32; CLASSES],
    pub maps: Maps,
    pub seen: Vec<Seen>,
}
#[cfg(test)]
impl GalaxiesInView {
    /// Without any galaxy.
    pub fn none() -> Self {
        Self {
            lists: Default::default(),
            shares: [0.0; CLASSES],
            maps: Maps::default(),
            seen: Vec::new(),
        }
    }
}
/// Where the camera's thread and the one that works leave things for each other.
#[derive(Default)]
struct Desk {
    state: Mutex<DeskState>,
    changed: Condvar,
}
/// What is to be made.
#[derive(Clone, Debug)]
struct Wanted {
    place: Location,
    passing: Passing,
    missing: Option<Missing>,
}
impl Wanted {
    /// Whether it is time to make another list.
    fn is_outdated(&self, universe: &Universe, class: usize, list: &GalaxyList) -> bool {
        let furthest = universe.visibility(class, FAINTEST) * MEGAPARSEC;
        self.passing.is_slow(furthest) && (list.dots).is_outdated(self.place, furthest, SPARE_REACH)
    }
}
#[derive(Default)]
struct DeskState {
    wanted: Option<Wanted>,
    lists: Vec<(usize, Arc<GalaxyList>)>,
    maps: Vec<Map>,
    is_closed: bool,
}

impl Galaxies {
    /// Without any list, but with the galaxy that the camera starts in. `notify` runs on another thread
    /// whenever something is finished.
    pub fn new(
        universe: Arc<Universe>,
        start: Arc<Host>,
        notify: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let desk = Arc::<Desk>::default();
        let thread = {
            let (desk, universe) = (desk.clone(), universe.clone());
            std::thread::Builder::new()
                .name("jord-galaxies".to_owned())
                .spawn(move || work(&desk, &universe, notify))?
        };
        Ok(Self {
            universe,
            lists: Default::default(),
            host: Some(start.galaxy.seed),
            start: Arc::new(Neighbour::new(start.galaxy)),
            maps: Maps {
                small: Vec::new(),
                large: vec![start],
            },
            seen: Vec::new(),
            place: Location::default(),
            passing: Passing { speed: 0.0 },
            desk,
            thread: Some(thread),
        })
    }
    /// Takes over what is finished, and has what is missing made, for a camera at some place with a
    /// speed in metres per second. Returns whether anything has changed. O(neighbours).
    pub fn follow(&mut self, place: Location, speed: f64) -> bool {
        let mut state = self.desk.state.lock().unwrap();
        let is_changed = !(state.lists.is_empty() && state.maps.is_empty());
        for (class, list) in state.lists.drain(..) {
            self.lists[class] = list;
        }
        let maps = std::mem::take(&mut state.maps);
        drop(state);
        if is_changed || place != self.place {
            self.place = place;
            self.look_around();
        }
        for map in maps {
            self.keep(map);
        }
        self.host = self.closest();
        self.passing = Passing { speed };
        let wanted = Wanted {
            place,
            passing: self.passing,
            missing: self.missing(speed),
        };
        let mut lists = self.lists.iter().enumerate();
        let is_due = wanted.missing.is_some()
            || lists.any(|(class, list)| wanted.is_outdated(&self.universe, class, list));
        if is_due {
            self.desk.state.lock().unwrap().wanted = Some(wanted);
            self.desk.changed.notify_one();
        }
        is_changed
    }
    /// Finds the neighbours that are more than a dot. O(neighbours * log neighbours).
    fn look_around(&mut self) {
        self.seen.clear();
        let listed = self.lists.iter().flat_map(|list| &list.neighbours);
        for neighbour in listed.chain([&self.start]) {
            let seen = Seen {
                distance: length(neighbour.galaxy.middle.from(self.place)) / PARSEC,
                neighbour: neighbour.clone(),
            };
            if seen.size() > SMALLEST {
                self.seen.push(seen);
            }
        }
        (self.seen).sort_by(|a, b| b.size().total_cmp(&a.size()));
        // The first one may be there twice.
        self.seen.dedup_by_key(|seen| seen.seed());
    }
    fn size_of(&self, seed: u64) -> f64 {
        let seen = self.seen.iter().find(|seen| seen.seed() == seed);
        seen.map_or(0.0, Seen::size)
    }
    /// Keeps a new map, if there is one that looks smaller and could be left out for it.
    fn keep(&mut self, map: Map) {
        match map {
            Map::Small(seed, anatomy) => {
                let mut all = std::mem::take(&mut self.maps.small);
                all.push((seed, anatomy));
                all.sort_by(|a, b| self.size_of(b.0).total_cmp(&self.size_of(a.0)));
                all.truncate(SMALL_MAPS);
                self.maps.small = all;
            }
            Map::Large(host) => {
                let mut all = std::mem::take(&mut self.maps.large);
                all.push(host);
                let size = |host: &Host| self.size_of(host.galaxy.seed);
                all.sort_by(|a, b| size(b).total_cmp(&size(a)));
                all.truncate(LARGE_MAPS);
                self.maps.large = all;
            }
        }
    }
    /// The galaxy whose stars can be told apart: the one that looks largest, if its map is there.
    fn closest(&self) -> Option<u64> {
        let largest = self.seen.first()?;
        let has_map = (self.maps.large.iter()).any(|host| host.galaxy.seed == largest.seed());
        let now = self.host.map_or(0.0, |host| self.size_of(host));
        if has_map && largest.size() > LEAD * now {
            return Some(largest.seed());
        }
        self.host.filter(|_| now > LEFT)
    }
    /// The first map that is missing. One that the camera would have passed by the time it is there does
    /// not count.
    fn missing(&self, speed: f64) -> Option<Missing> {
        /// Seconds that it takes to make one.
        const TIME: f64 = 1.0;
        let is_near = |seen: &&Seen| seen.distance.max(seen.neighbour.half) * PARSEC > TIME * speed;
        let close = || self.seen.iter().filter(is_near);
        let large = (close().take(LARGE_MAPS))
            .filter(|seen| seen.size() > LARGE)
            .find(|seen| (self.maps.large.iter()).all(|host| host.galaxy.seed != seen.seed()));
        let small = (close().take(SMALL_MAPS))
            .filter(|seen| seen.size() > MAPPED && seen.neighbour.build.has_disc())
            .find(|seen| self.maps.small.iter().all(|(seed, _)| *seed != seen.seed()));
        let missing = |seen: &Seen, is_large| Missing {
            neighbour: seen.neighbour.clone(),
            is_large,
        };
        (large.map(|seen| missing(seen, true))).or_else(|| Some(missing(small?, false)))
    }
    /// The galaxy that the camera is in, or close to.
    pub fn host(&self) -> Option<&Arc<Host>> {
        let host = self.host?;
        (self.maps.large.iter()).find(|large| large.galaxy.seed == host)
    }
    /// Waits until everything is right for a place. O(galaxies * waves + texels).
    pub fn complete(&mut self, place: Location) {
        while self.follow(place, 0.0) || self.desk.state.lock().unwrap().wanted.is_some() {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    /// What a camera sees where all of this was last asked to be right.
    pub fn in_view(&self) -> GalaxiesInView {
        let share = |class: usize| {
            let furthest = self.universe.visibility(class, FAINTEST) * MEGAPARSEC;
            self.passing.share(furthest) as f32
        };
        GalaxiesInView {
            lists: self.lists.clone(),
            shares: array::from_fn(share),
            maps: self.maps.clone(),
            seen: self.seen.clone(),
        }
    }
}
impl Drop for Galaxies {
    fn drop(&mut self) {
        self.desk.state.lock().unwrap().is_closed = true;
        self.desk.changed.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Makes what is wanted until the desk is closed: first a large map, then lists, and small maps last.
fn work(desk: &Desk, universe: &Universe, notify: impl Fn()) {
    let mut lists: [Arc<GalaxyList>; CLASSES] = Default::default();
    // The seed of the galaxy that the last map shows, and whether it is a large one.
    let mut last = None;
    loop {
        let state = desk.state.lock().unwrap();
        let mut state = (desk.changed)
            .wait_while(state, |state| state.wanted.is_none() && !state.is_closed)
            .unwrap();
        if state.is_closed {
            return;
        }
        let Some(wanted) = state.wanted.clone() else {
            continue;
        };
        // The lightest galaxies are the closest ones.
        let outdated = (0..CLASSES)
            .rev()
            .find(|class| wanted.is_outdated(universe, *class, &lists[*class]));
        let key = |missing: &Missing| (missing.neighbour.galaxy.seed, missing.is_large);
        let missing = (wanted.missing.as_ref())
            .filter(|missing| last != Some(key(missing)))
            .filter(|missing| missing.is_large || outdated.is_none());
        if missing.is_none() && outdated.is_none() {
            state.wanted = None;
            continue;
        }
        drop(state);
        if let Some(missing) = missing {
            last = Some(key(missing));
            let map = missing.make();
            desk.state.lock().unwrap().maps.push(map);
        } else if let Some(class) = outdated {
            lists[class] = Arc::new(GalaxyList::new(universe, class, wanted.place));
            let finished = (class, lists[class].clone());
            desk.state.lock().unwrap().lists.push(finished);
        }
        notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn galaxies_at(place: Location) -> Galaxies {
        let universe = Arc::new(Universe::default());
        let mut galaxies = Galaxies::new(universe, Host::some(), || {}).unwrap();
        galaxies.complete(place);
        galaxies
    }

    #[test]
    fn a_galaxy_that_is_reached_becomes_the_one_with_stars() {
        let mut galaxies = galaxies_at(Location::default());
        let start = Host::some().galaxy.seed;
        assert_eq!(galaxies.host().unwrap().galaxy.seed, start);
        // Between galaxies, none is close.
        galaxies.complete(Location::default().beside([5.0 * MEGAPARSEC, 0.0, 0.0]));
        assert!(galaxies.host().is_none());
        let next = galaxies.seen[0].neighbour.clone();
        galaxies.complete(next.galaxy.middle);
        assert_eq!(galaxies.host().unwrap().galaxy, next.galaxy);
        assert_eq!(galaxies.in_view().seen[0].seed(), next.galaxy.seed);
    }

    #[test]
    fn everything_that_looks_large_is_there_with_its_map() {
        let galaxies = galaxies_at(Location::default());
        let in_view = galaxies.in_view();
        assert!(in_view.shares.iter().all(|share| *share == 1.0));
        assert!(in_view.seen.is_sorted_by(|a, b| a.size() >= b.size()));
        for seen in in_view.seen.iter().take(SMALL_MAPS) {
            let has_small = |(seed, _): &(u64, _)| *seed == seen.seed();
            if seen.size() > MAPPED && seen.neighbour.build.has_disc() {
                assert!(in_view.maps.small.iter().any(has_small));
            }
        }
        // About as many as have been counted on the sky, by class.
        let count: usize = in_view.lists.iter().map(|list| list.dots.list.len()).sum();
        assert!((3000..40_000).contains(&count), "{count}");
    }
}
