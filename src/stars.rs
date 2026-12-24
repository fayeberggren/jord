//! The stars that can be seen from the camera.
//!
//! For every class of brightness, a list holds all of its stars that can be seen from the camera or
//! from somewhat beside it. When the camera leaves that space, a thread makes a new list, long
//! before the old one lacks a star that can be seen. Classes that can only be seen from close by have
//! none while the camera passes their stars too quickly for the eye. All of them belong to one galaxy:
//! single stars of any other are too far away to be seen.

use crate::{
    dots::{Dot, Dots, Passing},
    population::{CLASSES, Class, Host, Night, PARSEC},
    stellar::{SUN_MAGNITUDE, brighter, screen_colour},
    universe::{ASTRONOMICAL_UNIT, Location, Star},
    vector::length,
    vectorised::vectorised,
};
use std::{
    array, io,
    ops::ControlFlow,
    sync::{Arc, Condvar, Mutex},
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// Stars of one class around some place.
#[derive(Debug, Default)]
pub struct StarList {
    /// The seed of the galaxy that they belong to.
    host: Option<u64>,
    pub dots: Arc<Dots>,
    /// The absolute magnitude of each, and its temperature in kelvins.
    kinds: Vec<[f32; 2]>,
    /// How much wider the space is for which it is made than that around the camera alone.
    spare: f64,
}
/// The usual spare space of a list, as a share of the space around the camera alone.
const SPARE: f64 = 0.25;
/// Stars in a list at most. The middle of a galaxy can have more just beyond what can be seen from the
/// camera, so there is less spare space close to it.
const MOST_STARS: usize = 1 << 19;
impl StarList {
    /// For places around one where the faintest stars have some magnitude. O(stars).
    fn new(host: &Host, class: &Class, around: Location, faintest: f64) -> Self {
        /// By how much less spare space there is after so many attempts that found too many stars.
        const LESS: [f64; 5] = [1.0, 0.25, 0.06, 0.015, 0.004];
        let list = |spare| Self::with_spare(host, class, around, faintest, spare);
        let lists = || LESS.into_iter().map(|less| list(1.0 + SPARE * less));
        // Without any spare space, there are never too many, so the last one lacks hardly any star.
        (lists().find(|list| list.kinds.len() < MOST_STARS))
            .unwrap_or_else(|| list(1.0 + SPARE * LESS[LESS.len() - 1]))
    }
    /// The same with some spare space, and with no more than [`MOST_STARS`].
    fn with_spare(host: &Host, class: &Class, around: Location, faintest: f64, spare: f64) -> Self {
        let furthest = class.visibility(faintest);
        let reach = spare * furthest;
        let mut dots = Dots::around(around, class.unit(), reach * PARSEC);
        let mut kinds = Vec::new();
        let origin = dots.origin();
        host.stars(class, origin, faintest, reach - furthest, &mut |star| {
            let (place, light) = (dots.units_to(star.location), star.light(dots.unit()));
            dots.list
                .push(Dot::star(place, light, screen_colour(star.temperature)));
            let magnitude = SUN_MAGNITUDE - 2.5 * star.power.log10();
            kinds.push([magnitude, star.temperature].map(|part| part as f32));
            if kinds.len() < MOST_STARS {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        });
        Self {
            host: Some(host.galaxy.seed),
            dots: Arc::new(dots),
            kinds,
            spare,
        }
    }
    /// One of its stars.
    fn star(&self, index: usize) -> Star {
        let [magnitude, temperature] = self.kinds[index].map(f64::from);
        Star::new(self.dots.location_of(index), magnitude, temperature)
    }
}

/// The lists around the camera, and the thread that makes them.
pub struct Stars {
    classes: [Class; CLASSES],
    lists: [Arc<StarList>; CLASSES],
    /// What they are for.
    wanted: Option<Wanted>,
    /// Since when all lists have stars of that galaxy.
    whole: Option<Instant>,
    desk: Arc<Desk>,
    thread: Option<JoinHandle<()>>,
}
/// Everything about stars that an image needs.
#[derive(Clone, Debug)]
pub struct StarsInView {
    pub lists: [Arc<StarList>; CLASSES],
    /// How much of its light each of them shows, from 0 to 1.
    pub shares: [f32; CLASSES],
    /// The seed of the galaxy that they belong to, and how much of what they show is not part of its
    /// glow any more, from 0 to 1.
    pub host: Option<(u64, f64)>,
    pub night: Night,
}
impl StarsInView {
    /// The light of the faintest stars to be shown, relative to a star of magnitude zero. They are
    /// black, and brighter ones show how much more light they have.
    pub fn least_light(&self) -> f64 {
        brighter(self.night.faintest, 0.0)
    }
}
#[cfg(test)]
impl Stars {
    /// All that can be seen from a place, in the order of their locations. O(stars * log stars).
    pub fn seen_from(&self, place: Location) -> Vec<Star> {
        let faintest = (self.wanted.as_ref()).map_or(Night::DARKEST, |wanted| wanted.night);
        let least = brighter(faintest.faintest, 0.0);
        let mut seen: Vec<_> = (self.lists.iter())
            .flat_map(|list| (0..list.kinds.len()).map(|index| list.star(index)))
            .filter(|star| star.light(length(star.location.from(place))) > least)
            .collect();
        seen.sort_by_key(|star| star.location);
        seen
    }
}
#[cfg(test)]
impl StarsInView {
    /// Without any star.
    pub fn none() -> Self {
        Self {
            lists: Default::default(),
            shares: [1.0; CLASSES],
            host: None,
            night: Night::DARKEST,
        }
    }
}
/// Where the camera's thread and the one that makes lists leave things for each other.
#[derive(Default)]
struct Desk {
    state: Mutex<DeskState>,
    changed: Condvar,
}
/// What lists are for.
#[derive(Clone)]
struct Wanted {
    /// The galaxy that the camera is in, or close to.
    host: Option<Arc<Host>>,
    /// The camera's.
    place: Location,
    /// How bright it is there.
    night: Night,
    passing: Passing,
}
impl Wanted {
    fn seed(&self) -> Option<u64> {
        self.host.as_ref().map(|host| host.galaxy.seed)
    }
    /// From how many metres the camera can see the stars of a class.
    fn furthest(&self, class: &Class) -> f64 {
        class.visibility(self.night.faintest) * PARSEC
    }
    /// Whether it is time to make another list.
    fn is_outdated(&self, class: &Class, list: &StarList) -> bool {
        let furthest = self.furthest(class);
        self.seed() != list.host
            || self.host.is_some()
                && self.passing.is_slow(furthest)
                && (list.dots).is_outdated(self.place, furthest, list.spare)
    }
}
#[derive(Default)]
struct DeskState {
    /// Set once a list is outdated.
    wanted: Option<Wanted>,
    finished: Vec<(usize, Arc<StarList>)>,
    is_closed: bool,
}
impl Stars {
    /// Without any list. `notify` runs on another thread whenever a list is finished.
    pub fn new(notify: impl Fn() + Send + 'static) -> io::Result<Self> {
        let classes = Class::all();
        let desk = Arc::<Desk>::default();
        let thread = {
            let desk = desk.clone();
            std::thread::Builder::new()
                .name("jord-stars".to_owned())
                .spawn(move || make_lists(&desk, &classes, notify))?
        };
        Ok(Self {
            classes,
            lists: Default::default(),
            wanted: None,
            whole: None,
            desk,
            thread: Some(thread),
        })
    }
    /// Takes over finished lists, and has outdated ones made again, for a camera in or near a galaxy.
    /// Returns whether any has changed. O(1).
    pub fn follow(&mut self, host: Option<&Arc<Host>>, place: Location, speed: f64) -> bool {
        /// Metres within which the faintest stars stay the same: too few to be seen.
        const STILL: f64 = 0.003 * PARSEC;
        let seed = host.map(|host| host.galaxy.seed);
        let known = (self.wanted.take())
            .filter(|old| old.seed() == seed && length(place.from(old.place)) < STILL);
        let wanted = Wanted {
            host: host.cloned(),
            // Little by little, the camera may still have gone further than that.
            place: known.as_ref().map_or(place, |old| old.place),
            night: known.map_or_else(
                || host.map_or(Night::DARKEST, |host| host.night(place)),
                |old| old.night,
            ),
            passing: Passing { speed },
        };
        let mut state = self.desk.state.lock().unwrap();
        let is_changed = !state.finished.is_empty();
        for (class, list) in state.finished.drain(..) {
            self.lists[class] = list;
        }
        let mut lists = self.classes.iter().zip(&self.lists);
        if lists.any(|(class, list)| wanted.is_outdated(class, list)) {
            state.wanted = Some(wanted.clone());
            self.desk.changed.notify_one();
        }
        drop(state);
        let is_whole = seed.is_some() && self.lists.iter().all(|list| list.host == seed);
        self.whole = is_whole.then(|| self.whole.unwrap_or_else(Instant::now));
        self.wanted = Some(wanted);
        is_changed
    }
    /// How much of what the lists show is not part of the galaxy's glow any more. That changes slowly
    /// enough not to be seen.
    fn whole_share(&self) -> f64 {
        /// In seconds.
        const FADE: f64 = 0.7;
        self.whole
            .map_or(0.0, |since| (since.elapsed().as_secs_f64() / FADE).min(1.0))
    }
    /// Whether the next image would look different even if the camera stood still.
    pub fn is_fading(&self) -> bool {
        self.whole.is_some() && self.whole_share() < 1.0
    }
    /// Waits until all lists are right for a place. O(stars).
    pub fn complete(&mut self, host: Option<&Arc<Host>>, place: Location) {
        while self.follow(host, place, 0.0)
            || self.desk.state.lock().unwrap().wanted.is_some()
            || self.is_fading()
        {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    /// The star nearest to a place. O(stars).
    pub fn nearest(&self, place: Location) -> Option<Star> {
        let lists = (self.lists.iter()).filter(|list| list.dots.is_usable(place));
        let found = lists.map(|list| {
            let (square, index) = nearest(list.dots.place(place), &list.dots.list);
            let unit = list.dots.unit();
            (f64::from(square) * unit * unit, list, index)
        });
        let (square, list, index) = found.min_by(|a, b| a.0.total_cmp(&b.0))?;
        square.is_finite().then(|| list.star(index))
    }
    /// What a camera sees where the lists were last asked to be right.
    pub fn in_view(&self) -> StarsInView {
        let (share, wanted) = (self.whole_share(), self.wanted.as_ref());
        let shown = |class: usize| {
            wanted.map_or(0.0, |wanted| {
                let furthest = wanted.furthest(&self.classes[class]);
                (share * wanted.passing.share(furthest)) as f32
            })
        };
        StarsInView {
            lists: self.lists.clone(),
            shares: array::from_fn(shown),
            host: wanted.and_then(|wanted| Some((wanted.seed()?, share))),
            night: wanted.map_or(Night::DARKEST, |wanted| wanted.night),
        }
    }
}
impl Drop for Stars {
    fn drop(&mut self) {
        self.desk.state.lock().unwrap().is_closed = true;
        self.desk.changed.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The bodies of a star are there for a camera that is no more than so many metres away from it.
pub const NEAR: f64 = 4000.0 * ASTRONOMICAL_UNIT;

vectorised! {
/// The star of a list with the shortest way to a camera, by the square of that in the units of the
/// list, and where it is there. O(stars).
fn nearest(camera: ([i32; 3], [f32; 3]), dots: &[Dot]) -> (f32, usize) {
    const LANES: usize = 16;
    let (whole, rest) = camera;
    let (mut least, mut found) = ([f32::INFINITY; LANES], [0u32; LANES]);
    for (index, chunk) in (0u32..).zip(dots.chunks(LANES)) {
        // What is missing gives no light.
        let mut lanes = [Dot::default(); LANES];
        lanes[..chunk.len()].copy_from_slice(chunk);
        for i in 0..LANES {
            let Dot { place, light } = lanes[i];
            let mut square = 0.0;
            for axis in 0..3 {
                let way = place[axis].wrapping_sub(whole[axis]) as f32 - rest[axis];
                square += way * way;
            }
            let is_less = light > 0 && square < least[i];
            least[i] = if is_less { square } else { least[i] };
            found[i] = if is_less { index } else { found[i] };
        }
    }
    let mut best = (f32::INFINITY, 0);
    for i in 0..LANES {
        if least[i] < best.0 {
            best = (least[i], found[i] as usize * LANES + i);
        }
    }
    best
}
}

/// Makes outdated lists until the desk is closed.
fn make_lists(desk: &Desk, classes: &[Class; CLASSES], notify: impl Fn()) {
    let mut lists: [Arc<StarList>; CLASSES] = Default::default();
    loop {
        let state = desk.state.lock().unwrap();
        let state = (desk.changed)
            .wait_while(state, |state| state.wanted.is_none() && !state.is_closed)
            .unwrap();
        if state.is_closed {
            return;
        }
        drop(state);
        for (index, class) in classes.iter().enumerate() {
            // The camera may have moved on since the last list.
            let wanted = desk.state.lock().unwrap().wanted.clone();
            let Some(wanted) = wanted.filter(|wanted| wanted.is_outdated(class, &lists[index]))
            else {
                continue;
            };
            let list = wanted.host.as_ref().map_or_else(StarList::default, |host| {
                StarList::new(host, class, wanted.place, wanted.night.faintest)
            });
            lists[index] = Arc::new(list);
            let finished = (index, lists[index].clone());
            desk.state.lock().unwrap().finished.push(finished);
            notify();
        }
        let mut state = desk.state.lock().unwrap();
        let is_outdated = |wanted: &Wanted| {
            (classes.iter().zip(&lists)).any(|(class, list)| wanted.is_outdated(class, list))
        };
        if !state.wanted.as_ref().is_some_and(is_outdated) {
            state.wanted = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        galaxy::Kind,
        universe::System,
        vector::{sum, unit},
        web::Galaxy,
    };

    fn stars_at(host: &Arc<Host>, place: Location) -> Stars {
        let mut stars = Stars::new(|| {}).unwrap();
        stars.complete(Some(host), place);
        stars
    }

    #[test]
    fn about_as_many_stars_are_seen_from_a_disc_as_on_earth() {
        let host = Host::some();
        let place = Location::default();
        let stars = stars_at(&host, place);
        let seen = stars.seen_from(place);
        assert!((60_000..200_000).contains(&seen.len()), "{}", seen.len());
        let to_magnitude = |magnitude: f64| {
            let light = brighter(magnitude, 0.0);
            let is_bright = |star: &&Star| star.light(length(star.location.from(place))) > light;
            seen.iter().filter(is_bright).count() as f64
        };
        // From magnitude 5 to 7,5, there are 15 times as many: from 1.602 to 24.000.
        let more = to_magnitude(7.5) / to_magnitude(5.0);
        assert!((8.0..30.0).contains(&more), "{more}");
    }

    #[test]
    fn the_same_stars_are_there_wherever_a_list_begins() {
        let host = Host::some();
        let home = Location::default();
        for (from, step) in [(0.0, 0.7), (0.0, 30.0), (-1300.0, 15.0), (6200.0, 1.0)] {
            // Towards the middle of the galaxy, where there are more and more.
            let ahead = unit(host.galaxy.middle.from(home));
            let at = |distance: f64| home.beside(ahead.map(|axis| axis * distance * PARSEC));
            let place = at(from + step);
            let mut moved = stars_at(&host, at(from));
            let new = stars_at(&host, place).seen_from(place);
            // The old lists, which are not outdated or are made again.
            moved.complete(Some(&host), place);
            assert_eq!(moved.seen_from(place), new, "{from} {step}");
            assert!(!new.is_empty());
        }
    }

    #[test]
    fn without_a_galaxy_there_are_no_stars() {
        let host = Host::some();
        let mut stars = stars_at(&host, Location::default());
        assert!(stars.nearest(Location::default()).is_some());
        stars.complete(None, Location::default());
        assert!(stars.nearest(Location::default()).is_none());
        assert!(stars.in_view().host.is_none());
    }

    #[test]
    fn the_nearest_star_is_found_everywhere() {
        let host = Host::some();
        let place = System::some().star.location;
        let stars = stars_at(&host, place);
        for star in stars.seen_from(place).iter().step_by(997) {
            let place = star.location.beside([1e13, 0.0, 0.0]);
            assert_eq!(stars.nearest(place).unwrap().location, star.location);
        }
    }

    #[test]
    fn lists_have_all_visible_stars_close_to_dense_middles_too() {
        for (kind, stars, outs) in [
            (Kind::Elliptical, 2e11, [1.0, 50.0]),
            (Kind::Compact, 1e8, [1.0, 3000.0]),
        ] {
            let some = Host::some().galaxy;
            let galaxy = Galaxy {
                kind,
                stars,
                ..some
            };
            let host = Host::new(galaxy, galaxy.build());
            for out in outs {
                let place = host.location([0.0, 0.0, out]);
                let faintest = host.night(place).faintest;
                for class in &Class::all() {
                    // Any that is cut off lacks some.
                    let list = StarList::new(&host, class, place, faintest);
                    assert!(list.kinds.len() < MOST_STARS, "{kind:?} {out}");
                }
            }
        }
    }

    #[test]
    fn nowhere_are_too_many_stars_seen() {
        let host = Host::some();
        let beside = unit([1.0, -0.4, 0.0]);
        for (out, up) in [
            (0.0, 0.0),
            (60.0, 5.0),
            (1000.0, 0.0),
            (4000.0, 100.0),
            (0.0, 2000.0),
        ] {
            let way = sum([(out, beside), (up, [0.0, 0.0, 1.0])]);
            let place = host.location(way);
            let stars = stars_at(&host, place);
            let seen = stars.seen_from(place).len();
            // In the very middle, the estimate is too low.
            assert!((40_000..300_000).contains(&seen), "{out} {up}: {seen}");
        }
    }
}
