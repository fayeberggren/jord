//! The stars that can be seen from the camera.
//!
//! For every class of brightness, a list holds all of its stars that can be seen from the camera or
//! from somewhat beside it. When the camera leaves that space, a thread makes a new list, long
//! before the old one lacks a star that can be seen. Classes that can only be seen from close by have
//! none while the camera passes their stars too quickly for the eye.

use crate::{
    population::{
        CLASSES, Class, FAINTEST, Galaxy, PARSEC, SUN_MAGNITUDE, brighter, light_around_home,
    },
    universe::{ASTRONOMICAL_UNIT, Location, SUNLIGHT, Star},
    vector::{Vector, length},
    vectorised::vectorised,
};
use std::{
    io,
    sync::{Arc, Condvar, Mutex},
    thread::JoinHandle,
    time::Duration,
};

/// One star of a [`StarList`], as the shaders read it.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ListedStar {
    /// In units of the list from its origin.
    pub place: [i32; 3],
    /// Its light one unit away, relative to that of a star of magnitude zero.
    pub light: f32,
}

/// Stars of one class around some place.
#[derive(Debug)]
pub struct StarList {
    /// Binary logarithm of steps in a unit.
    unit: u32,
    origin: Location,
    /// Within so many parsecs from there, it has every star that can be seen from the origin, or
    /// from as much closer to it as the way between the two is long.
    reach: f64,
    pub stars: Vec<ListedStar>,
}
/// How much wider the space is for which a list is made than that around the camera alone.
const SPARE_REACH: f64 = 1.25;
/// The part of the spare space that is left when a new list is made.
const RENEWAL: f64 = 0.5;
impl StarList {
    /// Without any star, and good for no place.
    fn empty() -> Self {
        Self {
            unit: 0,
            origin: Location::default(),
            reach: 0.0,
            stars: Vec::new(),
        }
    }
    /// For places around one where the faintest stars have some magnitude. O(stars).
    fn new(galaxy: &Galaxy, home: &Star, class: &Class, around: Location, faintest: f64) -> Self {
        let furthest = class.visibility(faintest);
        let reach = SPARE_REACH * furthest;
        let unit = class.unit();
        let origin = Location::of_cell(unit, around.cell(unit));
        let mut stars = Vec::new();
        let mut add = |location: Location, power: f64| {
            let star = Star::new(location, power);
            // Which of the stars can be seen from as far beside the origin as is spare?
            let seen = star.visibility(brighter(faintest, 0.0)) / PARSEC;
            let way = location.from(origin);
            if length(way) / PARSEC > seen + reach - furthest {
                return;
            }
            stars.push(ListedStar {
                place: location.units_from(origin, unit),
                light: star.light(metres(unit)) as f32,
            });
        };
        galaxy.stars(class, origin, reach, &mut |location, magnitude| {
            add(location, brighter(magnitude, SUN_MAGNITUDE));
        });
        if class.has(SUN_MAGNITUDE - 2.5 * home.power.log10()) {
            add(home.location, home.power);
        }
        Self {
            unit,
            origin,
            reach,
            stars,
        }
    }
    /// Whether it is time to make another one for a place.
    fn is_outdated(&self, class: &Class, place: Location, faintest: f64) -> bool {
        let furthest = class.visibility(faintest);
        let spare = self.reach - length(place.from(self.origin)) / PARSEC - furthest;
        let new = (SPARE_REACH - 1.0) * furthest;
        !(RENEWAL * new..2.0 * new).contains(&spare)
    }
    /// A place in units from the origin: whole ones, and the rest.
    pub fn place(&self, location: Location) -> ([i32; 3], [f32; 3]) {
        let whole = location.units_from(self.origin, self.unit);
        let origin = self.origin.further(self.unit, whole.map(i64::from));
        let rest = location.from(origin);
        (whole, rest.map(|axis| (axis / metres(self.unit)) as f32))
    }
    /// Whether a place is close enough for the whole numbers of ways to its stars.
    pub fn is_usable(&self, place: Location) -> bool {
        const MOST: u32 = 1 << 29;
        let whole = place.units_from(self.origin, self.unit);
        whole.iter().all(|axis| axis.unsigned_abs() <= MOST)
    }
    /// Metres of a unit.
    pub fn unit(&self) -> f64 {
        metres(self.unit)
    }
    /// One of its stars.
    fn star(&self, index: usize) -> Star {
        let ListedStar { place, light } = self.stars[index];
        let share = self.unit() / ASTRONOMICAL_UNIT;
        Star::new(
            self.origin.further(self.unit, place.map(i64::from)),
            f64::from(light) / SUNLIGHT * share * share,
        )
    }
    /// Where a star at some location is in the list. O(stars).
    pub fn find(&self, location: Location) -> Option<usize> {
        let place = location.units_from(self.origin, self.unit);
        let found = self.stars.iter().position(|star| star.place == place)?;
        (self.star(found).location == location).then_some(found)
    }
}
/// Metres of 2^`unit` steps.
fn metres(unit: u32) -> f64 {
    2f64.powi(unit as i32 - 32)
}

/// The lists around the camera, and the thread that makes them.
pub struct Stars {
    galaxy: Galaxy,
    classes: [Class; CLASSES],
    lists: [Arc<StarList>; CLASSES],
    /// Where the faintest stars to be shown have been worked out last, and their magnitude.
    faintest: Option<(Location, f64)>,
    /// How fast the camera is, in metres per second.
    speed: f64,
    desk: Arc<Desk>,
    thread: Option<JoinHandle<()>>,
}
/// Everything about stars that an image needs.
#[derive(Clone, Debug)]
pub struct StarsInView {
    pub lists: [Arc<StarList>; CLASSES],
    /// How much of its light each of them shows, from 0 to 1.
    pub shares: [f32; CLASSES],
    /// That of the camera.
    pub place: Location,
    /// Its way since the last image, in metres.
    pub motion: Vector,
    /// That of the star of the bodies around it, which is not drawn as one of the lists.
    pub star: Location,
    /// The light of the faintest stars to be shown, relative to a star of magnitude zero. They are
    /// black, and brighter ones show how much more light they have.
    pub least_light: f64,
    pub glow: Glow,
}
/// The light of all the stars that are too faint to be drawn one by one.
#[derive(Clone, Copy, Debug, Default)]
pub struct Glow {
    /// Of the galaxy, as in [`Galaxy::axes`].
    pub axes: [Vector; 3],
    /// The camera's, as from [`Galaxy::place`].
    pub place: Vector,
    /// How much light a pixel gets from each parsec of its way that is as full of stars as the
    /// space around the sun, relative to that of the faintest stars to be shown.
    pub strength: f64,
    /// From how many parsecs away half of all light comes from stars that are drawn.
    pub resolved: f64,
}
impl Glow {
    fn new(galaxy: &Galaxy, place: Location, faintest: f64) -> Self {
        /// Square radians of a pixel in the middle of an image with 1.440 lines, at 85 degrees. The
        /// glow is as bright in any other image.
        const PIXEL: f64 = 1.62e-6;
        /// That distance where the faintest stars are those of [`FAINTEST`].
        const RESOLVED: f64 = 118.0;
        Self {
            axes: galaxy.axes,
            place: galaxy.place(place),
            strength: PIXEL * light_around_home() / brighter(faintest, 0.0),
            resolved: RESOLVED * 10f64.powf(0.2 * (faintest - FAINTEST)),
        }
    }
}
#[cfg(test)]
impl Stars {
    /// All that can be seen from a place, in the order of their locations. O(stars * log stars).
    pub fn seen_from(&self, place: Location) -> Vec<Star> {
        let least = self.least_light();
        let mut seen: Vec<_> = (self.lists.iter())
            .flat_map(|list| (0..list.stars.len()).map(|index| list.star(index)))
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
            lists: std::array::from_fn(|_| Arc::new(StarList::empty())),
            shares: [1.0; CLASSES],
            place: Location::default(),
            motion: Vector::default(),
            star: Location::default(),
            least_light: brighter(FAINTEST, 0.0),
            glow: Glow::default(),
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
#[derive(Clone, Copy, PartialEq)]
struct Wanted {
    /// The camera's.
    place: Location,
    /// The magnitude of the faintest stars to be shown there.
    faintest: f64,
    /// The camera's, in metres per second.
    speed: f64,
}
impl Wanted {
    /// In how many seconds the camera passes stars of a class that have just come into sight.
    fn passing(&self, class: &Class) -> f64 {
        class.visibility(self.faintest) * PARSEC / self.speed
    }
    /// Whether it is time to make another list.
    fn is_outdated(&self, class: &Class, list: &StarList) -> bool {
        self.passing(class) > 0.7 * PASSING[0] && list.is_outdated(class, self.place, self.faintest)
    }
    /// How much of their light the stars of a class show.
    fn share(&self, class: &Class) -> f64 {
        ((self.passing(class) - PASSING[0]) / (PASSING[1] - PASSING[0])).clamp(0.0, 1.0)
    }
}
/// Stars that the camera passes in no more seconds than the first number are not shown, and those
/// that take longer than the second one give all of their light.
const PASSING: [f64; 2] = [0.25, 0.5];
#[derive(Default)]
struct DeskState {
    /// Set once a list is outdated.
    wanted: Option<Wanted>,
    finished: Vec<(usize, Arc<StarList>)>,
    is_closed: bool,
}
impl Stars {
    /// Without any list. `home` is the one star that does not follow from the galaxy, and `notify`
    /// runs on another thread whenever a list is finished.
    pub fn new(home: Star, notify: impl Fn() + Send + 'static) -> io::Result<Self> {
        let (galaxy, classes) = (Galaxy::home(), Class::all());
        let desk = Arc::<Desk>::default();
        let thread = {
            let desk = desk.clone();
            let work = move || make_lists(&desk, &galaxy, &classes, &home, notify);
            std::thread::Builder::new()
                .name("jord-stars".to_owned())
                .spawn(work)?
        };
        Ok(Self {
            galaxy,
            classes,
            lists: std::array::from_fn(|_| Arc::new(StarList::empty())),
            faintest: None,
            speed: 0.0,
            desk,
            thread: Some(thread),
        })
    }
    /// Takes over finished lists, and has outdated ones made again, for a camera with a `speed` in
    /// metres per second. Returns whether any has changed. O(1).
    pub fn follow(&mut self, place: Location, speed: f64) -> bool {
        /// Metres within which the faintest stars stay the same: too few to be seen.
        const STILL: f64 = 0.003 * PARSEC;
        let faintest = match self.faintest {
            Some((earlier, faintest)) if length(place.from(earlier)) < STILL => faintest,
            _ => {
                let faintest = self.galaxy.faintest(&self.classes, place);
                self.faintest = Some((place, faintest));
                faintest
            }
        };
        self.speed = speed;
        let wanted = Wanted {
            place,
            faintest,
            speed,
        };
        let mut state = self.desk.state.lock().unwrap();
        let is_changed = !state.finished.is_empty();
        for (class, list) in state.finished.drain(..) {
            self.lists[class] = list;
        }
        let mut lists = self.classes.iter().zip(&self.lists);
        if lists.any(|(class, list)| wanted.is_outdated(class, list)) {
            state.wanted = Some(wanted);
            self.desk.changed.notify_one();
        }
        is_changed
    }
    /// Waits until all lists are right for a place. O(stars).
    pub fn complete(&mut self, place: Location) {
        while self.follow(place, 0.0) || self.is_waiting() {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    /// Whether some list is still to be made.
    fn is_waiting(&self) -> bool {
        self.desk.state.lock().unwrap().wanted.is_some()
    }
    /// The star nearest to a place. O(stars).
    pub fn nearest(&self, place: Location) -> Option<Star> {
        let square = |least: f32, unit: f64| f64::from(least) * unit * unit;
        self.least(place, [0.0; 3], |[nearest, _], unit| {
            (square(nearest.0, unit), nearest.1)
        })
    }
    /// The star that a camera means that looks in a direction of length one, if there is one close to
    /// the middle of the view. A bright one may be further from that than a faint one. O(stars).
    pub fn aim(&self, place: Location, ahead: Vector) -> Option<Star> {
        self.least(place, ahead, |[_, meant], _| (f64::from(meant.0), meant.1))
    }
    /// The star with the least value of those that `value` takes from what [`look_at`] finds in a
    /// list with some unit. O(stars).
    fn least(
        &self,
        place: Location,
        ahead: Vector,
        value: impl Fn([Least; 2], f64) -> (f64, usize),
    ) -> Option<Star> {
        let lists = self.lists.iter().filter(|list| list.is_usable(place));
        let found = lists.map(|list| {
            let unit = list.unit();
            let sight = Sight {
                camera: list.place(place),
                ahead: ahead.map(|axis| axis as f32),
                least_light: self.least_light() as f32,
            };
            let (least, index) = value(look_at(&sight, &list.stars), unit);
            (least, list, index)
        });
        let (least, list, index) = found.min_by(|a, b| a.0.total_cmp(&b.0))?;
        least.is_finite().then(|| list.star(index))
    }
    /// How far a fast way may lead at once between the stars, in metres.
    pub fn reach(&self, place: Location) -> f64 {
        self.galaxy.reach(place)
    }
    /// What a camera that stands at some place sees, with the bodies of the star at another one
    /// around it.
    pub fn in_view(&self, place: Location, star: Location) -> StarsInView {
        let faintest = self.faintest.map_or(FAINTEST, |(_, faintest)| faintest);
        let wanted = Wanted {
            place,
            faintest,
            speed: self.speed,
        };
        StarsInView {
            lists: self.lists.clone(),
            shares: std::array::from_fn(|class| wanted.share(&self.classes[class]) as f32),
            place,
            motion: Vector::default(),
            star,
            least_light: brighter(faintest, 0.0),
            glow: Glow::new(&self.galaxy, place, faintest),
        }
    }
    /// That of the faintest stars to be shown, relative to a star of magnitude zero.
    fn least_light(&self) -> f64 {
        brighter(
            self.faintest.map_or(FAINTEST, |(_, faintest)| faintest),
            0.0,
        )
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

/// What a camera looks at, in the units of a list.
struct Sight {
    camera: ([i32; 3], [f32; 3]),
    /// Of length one.
    ahead: [f32; 3],
    least_light: f32,
}
/// Some value of the star for which it is least, and where that is in its list.
type Least = (f32, usize);
/// How far from the middle of the view a star may be to be the one that is meant, as a tangent, if
/// it is at least that many times as bright as the faintest ones. For others, it is less, down to
/// a share of it: there are so many of them that some are always close to the middle.
const AIM: f32 = 0.0524;
const BRIGHT: f32 = 300.0;
const LEAST_AIM: f32 = 1.0 / 60.0;
vectorised! {
/// The star of a list with the shortest way to the camera, by the square of that in the units of
/// the list, and the one that the camera means, by how far it is from the middle of the view.
/// O(stars).
fn look_at(sight: &Sight, stars: &[ListedStar]) -> [Least; 2] {
    const LANES: usize = 16;
    let (whole, rest) = sight.camera;
    let mut least = [[f32::INFINITY; LANES]; 2];
    let mut found = [[0u32; LANES]; 2];
    for (index, chunk) in (0u32..).zip(stars.chunks(LANES)) {
        // What is missing gives no light.
        let mut lanes = [ListedStar::default(); LANES];
        lanes[..chunk.len()].copy_from_slice(chunk);
        for i in 0..LANES {
            let ListedStar { place, light } = lanes[i];
            let way: [f32; 3] = std::array::from_fn(|axis| {
                place[axis].wrapping_sub(whole[axis]) as f32 - rest[axis]
            });
            let mut square = 0.0;
            let mut along = 0.0;
            for axis in 0..3 {
                square += way[axis] * way[axis];
                along += way[axis] * sight.ahead[axis];
            }
            // The difference of the two squares would be too coarse next to the middle.
            let mut beside = 0.0;
            for axis in 0..3 {
                let part = way[axis] - along * sight.ahead[axis];
                beside += part * part;
            }
            let distance = if light > 0.0 { square } else { f32::INFINITY };
            // The square of how far it is from the middle of the view, relative to how far it may be.
            let brightness = light / (square * sight.least_light);
            let most = AIM * (brightness / BRIGHT).clamp(LEAST_AIM, 1.0);
            let aside = beside / (along * along * most * most);
            let is_meant = along > 0.0 && aside < 1.0 && brightness > 1.0;
            let meant = if is_meant { aside } else { f32::INFINITY };
            for (which, value) in [distance, meant].into_iter().enumerate() {
                let is_less = value < least[which][i];
                least[which][i] = if is_less { value } else { least[which][i] };
                found[which][i] = if is_less { index } else { found[which][i] };
            }
        }
    }
    [0, 1].map(|which| {
        let mut best = (f32::INFINITY, 0);
        for i in 0..LANES {
            if least[which][i] < best.0 {
                best = (least[which][i], found[which][i] as usize * LANES + i);
            }
        }
        best
    })
}
}

/// Makes outdated lists until the desk is closed.
fn make_lists(
    desk: &Desk,
    galaxy: &Galaxy,
    classes: &[Class; CLASSES],
    home: &Star,
    notify: impl Fn(),
) {
    let mut lists: [_; CLASSES] = std::array::from_fn(|_| Arc::new(StarList::empty()));
    // For how many classes in a row the list is right for the same place.
    let (mut last, mut right) = (None, 0);
    loop {
        for (index, class) in classes.iter().enumerate() {
            // The camera may have moved on since the last list.
            let state = desk.state.lock().unwrap();
            let state = (desk.changed)
                .wait_while(state, |state| state.wanted.is_none() && !state.is_closed)
                .unwrap();
            let Some(wanted) = state.wanted.filter(|_| !state.is_closed) else {
                return;
            };
            drop(state);
            if last.replace(wanted) != last {
                right = 0;
            }
            if wanted.is_outdated(class, &lists[index]) {
                let Wanted {
                    place, faintest, ..
                } = wanted;
                lists[index] = Arc::new(StarList::new(galaxy, home, class, place, faintest));
                let finished = (index, lists[index].clone());
                desk.state.lock().unwrap().finished.push(finished);
                notify();
            }
            right += 1;
            let mut state = desk.state.lock().unwrap();
            if right >= CLASSES && state.wanted == last {
                state.wanted = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        universe::System,
        vector::{sum, unit},
    };

    fn stars_at(place: Location) -> Stars {
        let mut stars = Stars::new(System::home().star, || {}).unwrap();
        stars.complete(place);
        stars
    }

    #[test]
    fn about_as_many_stars_are_seen_from_home_as_on_earth() {
        let home = Location::default().beside([ASTRONOMICAL_UNIT, 0.0, 0.0]);
        let stars = stars_at(home);
        let seen = stars.seen_from(home);
        assert!((120_000..180_000).contains(&seen.len()), "{}", seen.len());
        let to_magnitude = |magnitude: f64| {
            let light = brighter(magnitude, 0.0);
            let is_bright = |star: &&Star| star.light(length(star.location.from(home))) > light;
            seen.iter().filter(is_bright).count()
        };
        // Those of magnitude 3, 5, and 7,5: 171, 1.602, and 24.000 in truth, besides the sun.
        // Without dust between them, there are more faint ones.
        assert!(
            (90..260).contains(&to_magnitude(3.0)),
            "{}",
            to_magnitude(3.0)
        );
        assert!(
            (1300..2400).contains(&to_magnitude(5.0)),
            "{}",
            to_magnitude(5.0)
        );
        assert!(
            (24_000..45_000).contains(&to_magnitude(7.5)),
            "{}",
            to_magnitude(7.5)
        );
        assert_eq!(
            seen.iter()
                .filter(|star| star.location == Location::default())
                .count(),
            1
        );
    }

    #[test]
    fn the_same_stars_are_there_wherever_a_list_begins() {
        let home = System::home().star.location;
        for (from, step) in [(0.0, 0.7), (0.0, 30.0), (-1300.0, 15.0), (8200.0, 1.0)] {
            // Towards the middle of the galaxy, where there are more and more.
            let ahead = unit(Galaxy::home().middle.from(home));
            let at = |distance: f64| home.beside(ahead.map(|axis| axis * distance * PARSEC));
            let place = at(from + step);
            let mut moved = stars_at(at(from));
            let new = stars_at(place).seen_from(place);
            // The old lists, which are not outdated or are made again.
            moved.complete(place);
            assert_eq!(moved.seen_from(place), new, "{from} {step}");
            assert!(!new.is_empty());
        }
    }

    #[test]
    fn a_list_is_of_no_use_too_far_away_on_either_side() {
        let list = StarList::empty();
        for (metres, is_usable) in [(0.1, true), (1.0, false), (1e20, false)] {
            for metres in [metres, -metres] {
                let place = Location::default().beside([0.0, metres, 0.0]);
                assert_eq!(list.is_usable(place), is_usable, "{metres}");
            }
        }
    }

    #[test]
    fn a_camera_means_what_is_close_to_the_middle_of_its_view() {
        let home = System::home().star.location;
        let place = home.beside([0.5 * PARSEC, 0.0, 0.0]);
        let stars = stars_at(place);
        assert_eq!(stars.nearest(place).unwrap().location, home);
        // The sun is far brighter than anything around it.
        for aside in [0.0, 0.02, -0.04] {
            let star = stars.aim(place, unit([-1.0, aside, 0.0])).unwrap();
            assert_eq!(star.location, home, "{aside}");
        }
        for star in stars.seen_from(place).iter().step_by(997) {
            let ahead = unit(star.location.from(place));
            assert_eq!(stars.aim(place, ahead).unwrap().location, star.location);
        }
    }

    #[test]
    fn nowhere_are_too_many_stars_seen() {
        let galaxy = Galaxy::home();
        let beside = unit([1.0, -0.4, -0.5]);
        for (out, up) in [
            (0.0, 0.0),
            (60.0, 5.0),
            (1000.0, 0.0),
            (4000.0, 100.0),
            (0.0, 2000.0),
        ] {
            let way = sum([(out * PARSEC, beside), (up * PARSEC, galaxy.axes[2])]);
            let place = galaxy.middle.beside(way);
            let stars = stars_at(place);
            let seen = stars.seen_from(place).len();
            assert!((60_000..180_000).contains(&seen), "{out} {up}: {seen}");
        }
    }
}
