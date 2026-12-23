# Space

The game has a galaxy of 30 thousand million stars, and solid bodies around each of them. All
of them are real places at real distances: you can fly from the ground of one body to that of any
other without a loading screen, and each is made of [voxels](world.md#the-planet) all the way
around.

## The first star

You start near a star like the sun, with ten bodies around it. `System::home` in
[universe.rs](../src/universe.rs) lists them. Distances count from middle to middle:

| Body | Radius | Place |
| --- | --- | --- |
| Star | 695.700 km | 150 million km from the first planet |
| First planet, where you start | 6.371 km | |
| Its moon | 1.737 km | 120.000 km from the planet |
| Two small bodies near the planet | 2 km and 300 m | 24.000 km and 20.000 km from it |
| Second planet | 3.390 km | 111 million km from the first |
| Its moon, a rock | 11 km | 26.000 km from the second planet |
| Four further planets | 6.050 km | 152 million km from the first |
| | 2.440 km | 192 million km |
| | 5.000 km | 670 million km |
| | 1.190 km | 4.644 million km |

When the game starts, the moon stands in front of you, to the north and a little to the right.

Everything stands still. Bodies neither turn nor move around the star, so a place that you look at
stays where it is. They are all of the same white material, and each has hills of its own.

A sprint from one body to any other in sight takes less than a minute, because your
[speed](movement.md#speed) grows with the distance to the closest surface.

## Other stars

Every dot of light in the sky is a star that you can fly to, with one to eight planets around it.
Some of the planets have up to three moons. Like [terrain](world.md#terrain), all stars and bodies
follow from fixed numbers, so the same ones are there whenever you come back.

[population.rs](../src/population.rs) spreads the stars. The galaxy is a flat disc with a bulge in
its middle, about as large as ours, and the first star stands 8.200 parsecs from its middle, as the
sun does. One parsec is 3,26 light-years. How many stars there are of each brightness follows from
counts of the stars around the sun, so the first sky holds about as many bright ones as the real
one. There is no dust, so more faint ones are seen: 41.000 instead of 24.000.

Stars of similar brightness form one of 14 classes. Each class doubles the distance from which the
one before can be seen. It has its own lattice of cubic cells, and each cell holds stars by a
random number that follows from its place. The brighter the class, the fewer its stars and the
larger its cells, up to 4.800 parsecs wide. So all stars that can be seen are found in O(stars that
can be seen), and none of the other 30 thousand million is ever looked at.

[stars.rs](../src/stars.rs) keeps one list for each class. It reaches a quarter further than its
stars can be seen, and a thread of its own makes a new one before you get to the end of that. The
lists around the first star hold 90.000 stars, which take 1,4 megabytes.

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
| 2 km | 1.229 km |
| 300 m | 154 km |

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
other. A dot is never smaller than 1,6 pixels wide, so it neither flickers nor disappears while the
view moves. It hides no more of what is behind it than the ball would. It is as bright as the side
of the ball that you see is on average, but fades like a [star](#how-stars-look) that gives as much
light. That light follows from its size, its distance, and how far away the star is. The star's own
disc is white.

Drawing the sky costs O(bodies) for each pixel that shows it, and O(1) for each listed star.
