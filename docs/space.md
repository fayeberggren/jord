# Space

The game has a galaxy of 30 thousand million stars, and solid bodies around each of them. All
of them are real places at real distances: you can fly from the ground of one body to that of any
other without a loading screen, and each is made of [voxels](world.md#the-planet) all the way
around.

## The solar system

You start on Earth. The sun, the planets, and their moons have their real sizes, and stand at their
real mean distances. `System::home` in [universe.rs](../src/universe.rs) lists them, with numbers
from the [Jet Propulsion Laboratory](https://ssd.jpl.nasa.gov). An astronomical unit is the distance
from Earth to the sun, 149,6 million km.

| Body | Radius in km | Distance from the sun | Moons: radius, distance from the planet's middle |
| --- | --- | --- | --- |
| Sun | 695.700 | | |
| Mercury | 2.439 | 0,387 units | |
| Venus | 6.052 | 0,723 | |
| Earth | 6.371 | 1 | The moon: 1.737 km, 384.400 km |
| Bennu, an asteroid | 0,242 | 1,13 | |
| Mars | 3.390 | 1,524 | Deimos: 6 km, 23.457 km |
| Vesta, an asteroid | 261 | 2,36 | |
| Ceres, a dwarf planet | 470 | 2,77 | |
| Jupiter | 69.911 | 5,203 | Io: 1.822 km, 421.800 km |
| | | | Europa: 1.561 km, 671.100 km |
| | | | Ganymede: 2.631 km, 1.070.400 km |
| | | | Callisto: 2.410 km, 1.882.700 km |
| Saturn | 58.232 | 9,537 | Enceladus: 252 km, 238.400 km |
| | | | Titan: 2.575 km, 1.221.900 km |
| Uranus | 25.362 | 19,19 | Titania: 789 km, 436.300 km |
| Neptune | 24.622 | 30,07 | Triton: 1.353 km, 354.800 km |
| Pluto, a dwarf planet | 1.188 | 39,48 | |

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
moon, and giants up to three. Like [terrain](world.md#terrain), all stars and bodies
follow from fixed numbers, so the same ones are there whenever you come back.

[population.rs](../src/population.rs) spreads the stars. The galaxy is a flat disc with two spiral
arms and a bulge in its middle, about as large as ours, and the sun stands 8.200 parsecs from its
middle, as the real one does. One parsec is 3,26 light-years. How many stars there are of each
brightness follows from counts of the stars around the sun, so the sky of Earth holds about as many
bright ones as the real one, but not in the same places.

Stars of similar brightness form one of 14 classes. Each class doubles the distance from which the
one before can be seen. It has its own lattice of cubic cells, and each cell holds stars by a
random number that follows from its place. The brighter the class, the fewer its stars and the
larger its cells, up to 4.800 parsecs wide. So all stars that can be seen are found in O(stars that
can be seen), and none of the other 30 thousand million is ever looked at.

[stars.rs](../src/stars.rs) keeps one list for each class. It reaches a quarter further than its
stars can be seen, and a thread of its own makes a new one before you get to the end of that. The
lists around the sun hold 324.000 stars, which take 5,2 megabytes. Classes whose stars you would
pass in less than a quarter of a second fade out, and have no list while you are that fast.

A star's planets appear once you are closer to it than 4.000 times the distance between Earth and
the sun, and it is the closest one. From there, they are far too faint to be seen.

### How stars look

[draw_stars.comp](../shaders/draw_stars.comp) adds the light of each star in the lists to the
pixels at its place. Faint stars are dots as large as one pixel, and the brightest ones grow to
three. A dot that lies on two pixels shares its light between them, so it is equally bright
wherever it stands, and moves without steps.

A star's brightness follows from how much light it gives and from how far away it is. The eye sees
stars that differ by a factor of thousands at once, and so does the image: the brightest ones are
nearly white, and the faintest ones that are shown are black, so no star ever appears or vanishes
all at once.

How faint the faintest ones are depends on where you are, as eyes get used to the dark: about
150.000 stars are brighter than them everywhere, unless that takes more than magnitude 11. Around
the sun, they have magnitude 8,7. Where the limit is higher, all stars and the glow of the galaxy
are brighter.

While you fly past stars, each one shows the line that it has drawn since the last image, with the
light of one dot spread over it. So a fast flight shows lines and not single dots that jump.

### The glow of the galaxy

Stars that are too faint to be seen one by one still add up to a glow: the band of the Milky Way in
the sky of a planet, and a spiral from outside. [draw_glow.comp](../shaders/draw_glow.comp) adds up
the light along the line of sight through each pixel. It uses the same density by which
[population.rs](../src/population.rs) spreads the stars, so the glow is where they are, and as
bright as all of them together. Light from as close as stars are drawn one by one counts only as far
as it comes from fainter ones.

Dust in the galaxy's disc hides part of what is behind it. It lies in a thin layer around the middle
of the disc, and leaves the dark line that splits the band. It dims the glow only, not the stars
that are drawn.

The light along a line has no simple formula, so the shader takes 28 steps, short ones where the
line comes close to the middle of the galaxy. The dust in each step follows from a formula. Compared
with 512 steps, no part of an image is off by more than 1,5 of 255 steps of brightness. The glow is
smooth, so nine lines are enough for a tile of 8×8 pixels, unless they differ by more than their
neighbours explain. Then every pixel of the tile has its own line. That costs O(28 steps) for each
line, wherever you are.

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

[sky.glsl](../shaders/sky.glsl) draws all bodies as balls, those further away first, each lit by the
star from its true side. They therefore show phases like the moon, and hide what is behind them. The
body with voxels is one of them. Its ball lies behind the voxels, just below the lowest ground, and
is black near the ground, so nothing in space shines through ground that has not loaded yet. Behind
all balls are the other stars.

A ball with a radius of less than one pixel becomes a dot, and up to three pixels one turns into the
other. A dot is never smaller than one pixel wide, so it neither flickers nor disappears while the
view moves. It hides no more of what is behind it than the ball would. It is as bright as the side
of the ball that you see is on average, but fades like a [star](#how-stars-look) that gives as much
light. That light follows from its size, its distance, and how far away the star is. The star's own
disc is white.

Drawing the sky costs O(bodies) for each pixel that shows it, O(1) for each listed star, and O(28
steps) for each line through the glow.
