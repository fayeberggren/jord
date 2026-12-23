# Space

The game has a galaxy of 30 thousand million stars, and solid bodies around each of them. All
of them are real places at real distances: you can fly from the ground of one body to that of any
other without a loading screen, and each is made of [voxels](world.md#the-planet) all the way
around.

## The solar system

You start on Earth. The sun, the planets, and their moons have their real sizes, and stand at their
real mean distances. `System::home` in [universe.rs](../src/universe.rs) lists them, with numbers
from the Jet Propulsion Laboratory: the [distances](https://ssd.jpl.nasa.gov) and the
[sizes](https://naif.jpl.nasa.gov/pub/naif/generic_kernels/pck/pck00011.tpc). An astronomical unit is the distance
from Earth to the sun, 149,6 million km.

| Body | Half of its lengths in km | Distance from the sun | Moons, and their distance from its middle |
| --- | --- | --- | --- |
| Sun | 695.700 | | |
| Mercury | 2.441, poles 2.438 | 0,387 units | |
| Venus | 6.052 | 0,723 | |
| Earth | 6.378, poles 6.357 | 1 | The moon, 1.737: 384.400 km |
| Bennu, an asteroid | 0,252 × 0,246 × 0,228 | 1,13 | |
| Mars | 3.396, poles 3.376 | 1,524 | Deimos, 7,8 × 6 × 5,1: 23.457 km |
| Vesta, an asteroid | 289 × 280 × 229 | 2,36 | |
| Ceres, a dwarf planet | 487, poles 446 | 2,77 | |
| Jupiter | 71.492, poles 66.854 | 5,203 | Io, 1.829 × 1.819 × 1.816: 421.800 km |
| | | | Europa, 1.563 × 1.560 × 1.560: 671.100 km |
| | | | Ganymede, 2.631: 1.070.400 km |
| | | | Callisto, 2.410: 1.882.700 km |
| Saturn | 60.268, poles 54.364 | 9,537 | Enceladus, 257 × 251 × 248: 238.400 km |
| | | | Titan, 2.575: 1.221.900 km |
| Uranus | 25.559, poles 24.973 | 19,19 | Titania, 789: 436.300 km |
| Neptune | 24.764, poles 24.341 | 30,07 | Triton, 1.353: 354.800 km |
| Pluto, a dwarf planet | 1.188 | 39,48 | |

Planets [bulge](world.md#the-bulge) around their equators as the real ones do. Bennu, Vesta, and
Deimos are [too small to be round](world.md#small-bodies).

So the sun and the moon are as large in the sky as the real ones, half a degree each, and the other
planets are dots. When the game starts, the moon stands in front of you, to the north and a little
to the right.

Not everything is as in the real solar system:

- Everything stands still. Bodies neither turn nor move around the sun, so a place that you look at
  stays where it is. The planets stand around the sun as on 1 January 2000, in one plane. The
  directions from planets to their moons are not the real ones.
- All bodies are of the same white material, and each has hills made for the game. Jupiter, Saturn,
  Uranus, and Neptune have solid ground too. Saturn has no rings.
- Phobos and Charon are missing. They are so close to Mars and Pluto that you would see
  [two bodies in voxels](#one-body-in-voxels-at-a-time) at once. So are most small moons.

A sprint from one body to any other in sight takes little more than a minute at most, because your
[speed](movement.md#speed) grows with the distance to the closest surface.

## Other stars

Every dot of light in the sky is a star that you can fly to, with one to eight planets around it.
Their sizes and distances are like those in the solar system: solid planets of a third to 1,3 times
the radius of Earth close to the star, and mostly giants where water freezes. Planets have up to one
moon, and giants up to three. The faster a planet turns, the more it bulges. Moons with a radius of
less than 200 km are irregular, and the more so the smaller they are. Like [terrain](world.md#terrain), all stars and bodies
follow from fixed numbers, so the same ones are there whenever you come back.

[population.rs](../src/population.rs) spreads the stars. The galaxy is a flat disc with a bulge in
its middle, about as large as ours, and the sun stands 8.200 parsecs from its middle, as the real
one does. One parsec is 3,26 light-years. How many stars there are of each brightness follows from
counts of the stars around the sun, so the sky of Earth holds about as many bright ones as the real
one, but not in the same places. There is no dust, so more faint ones are seen: 41.000 instead of
24.000.

Stars of similar brightness form one of 14 classes. Each class doubles the distance from which the
one before can be seen. It has its own lattice of cubic cells, and each cell holds stars by a
random number that follows from its place. The brighter the class, the fewer its stars and the
larger its cells, up to 4.800 parsecs wide. So all stars that can be seen are found in O(stars that
can be seen), and none of the other 30 thousand million is ever looked at.

[stars.rs](../src/stars.rs) keeps one list for each class. It reaches a quarter further than its
stars can be seen, and a thread of its own makes a new one before you get to the end of that. The
lists around the sun hold 90.000 stars, which take 1,4 megabytes.

A star's planets appear once it is the closest one, and closer than 4.000 times the distance
between Earth and the sun. From there, they are far too faint to be seen.

### How stars look

[draw_stars.comp](../shaders/draw_stars.comp) adds the light of each star in the lists to the
pixels around its place. A star's brightness follows from how much light it gives and from how far
away it is. The eye sees stars that differ by a factor of thousands at once, and so does the image:
the light of a star of magnitude 0 is nearly white, and one of magnitude 5 is a dark grey. Those of
magnitude 7,5 are black, so no star ever appears or vanishes all at once.

Where more than 40.000 stars would be brighter than that, such as in the middle of the galaxy, the
limit is a lower magnitude, and dims all of them.

## Positions

Each position in space is three whole numbers of 128 bits that count steps of 2⁻³² metres, a quarter
of a nanometre. They reach 45 times as far as the universe that can be observed, and are equally
precise everywhere.

The camera's own position is relative to the middle of one body, in metres, as 64-bit
floating-point numbers. That makes it most precise where something is close. The body is the one
whose voxels come into sight first: the one that is least far away, measured by how far away its
voxels can be seen. On the way between two bodies, the position changes from one to the other in a
single step, which moves nothing in the image.

## One body in voxels at a time

A body needs voxels only from close by. Beyond that, voxels as wide as a pixel are too wide to show
its hills, and it looks exactly like a smooth ball. How far its voxels are needed follows from the
[levels](loading.md#which-levels-are-loaded):

| Radius of the body | Its voxels are never needed from |
| --- | --- |
| 10 km or more | 9.830 km above the ground on |
| 6 km | 4.915 km |
| 242 m | 154 km |

That holds for windows of any height. For one of 1.440 lines, half of these distances are enough.
Any two bodies are further apart than these two distances together. So only one of them ever needs
voxels, and only that one takes memory. When the camera's position changes over to another body, the
game drops all that it knew of the old one, which by then is nothing that can be seen. A test checks
the distances of all bodies.

## Bodies from afar

[sky.glsl](../shaders/sky.glsl) draws all bodies as balls, stretched to their
[shape](world.md#the-bulge), those further away first, each lit by the
star from its true side. They therefore show phases like the moon, and hide what is behind them. The
body with voxels is one of them. Its ball lies behind the voxels, just below the lowest ground, and
is black near the ground, so nothing in space shines through ground that has not loaded yet. Behind
all balls are the other stars.

A ball with a radius of less than one pixel becomes a dot, and up to three pixels one turns into the
other. A dot is never smaller than 1,6 pixels wide, so it neither flickers nor disappears while the
view moves. It hides no more of what is behind it than the ball would. It is as bright as the side
of the ball that you see is on average, but fades like a [star](#how-stars-look) that gives as much
light. That light follows from its size, its distance, and how far away the star is. The star's own
disc is white.

Drawing the sky costs O(bodies) for each pixel that shows it, and O(1) for each listed star.
