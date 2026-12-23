# Space

You can fly from the ground of one planet to that of any other, to any star, and into any galaxy,
without a loading screen. All of them are real places at real distances. Planets, moons, and
asteroids are solid, and made of [voxels](world.md#the-planet) all the way around.

Nothing in space is placed by hand. Like [terrain](world.md#terrain), everything follows from fixed
numbers by the same rules, so there is one universe, and the same things are there whenever you come
back. [Galaxies](galaxies.md) describes its largest parts, and this page what is inside them.

## Where a game starts

Each game starts on another planet, somewhere in the universe. [start.rs](../src/start.rs) chooses
it by chance:

1. A galaxy. The more stars one has, the better are its chances.
2. A star in it that gives a twentieth of the sun's light to eight times as much, and is neither a
   giant nor the ember of one.
3. A planet or a moon of that star with a radius between 3.300 and 8.000 km. Mars has 3.390 km, and
   Earth 6.371 km. If there is none, the search goes on with another star.
4. A place on it where the star stands 30° to 55° above the ground, behind you and to one side.

`is_good` in that file says which bodies are good enough to start on.

## Stars and their planets

Every star has one to eight planets. [universe.rs](../src/universe.rs) derives them from the star's
place. Their sizes and distances are like those of the solar system:

| | Radius | Moons |
| --- | --- | --- |
| Solid planets, close to the star | 2.000 to 8.000 km | Up to one, with up to 0,27 times the planet's radius |
| Giants, mostly where water freezes | 24.000 to 72.000 km | Up to three, with up to 0,04 times the planet's radius |

The first planet gets about as much light as Mercury or Venus do from the sun, so it is further away
from a brighter star. Each further one is 1,4 to 2,2 times as far away as the one before.

Not everything is as around real stars:

- Everything stands still. Bodies neither turn nor move around their star.
- The planets of a star stand in one plane, and moons anywhere around their planet.
- All bodies are of the same white material, and have the same kind of hills. Giants have solid
  ground too, and there are no rings.
- Stars are smooth, evenly bright balls in their true size and colour.

Your [speed](movement.md#speed) is the same here as everywhere, so turn the mouse wheel up for the
way, and down before you arrive.

A star's planets appear once you are closer to it than 4.000 times the distance between Earth and
the sun, and it is the closest one. From there, they are far too faint to be seen.

## Which stars there are

How many stars there are of each brightness follows from counts of the real ones around the sun, and
where they are follows from the [galaxy](galaxies.md#its-stars) that they belong to.
[stellar.rs](../src/stellar.rs), which names the sources, gives each star a temperature that real
ones of its brightness have. Its size and colour follow from both. There are small red stars, stars
like the sun, hot blue ones, giants, supergiants, and white dwarfs.

Stars of similar brightness form one of 14 classes. Each class doubles the distance from which the
one before can be seen. [stars.rs](../src/stars.rs) keeps one list for each class. It reaches a
quarter further than its stars can be seen, and a thread of its own makes a new one before you get
to the end of that. The lists around a planet in a disc hold about 400.000 stars, and those above
the middle of a galaxy up to 2 million, with 16 bytes for each. Classes whose stars you would pass
in less than a quarter of a second fade out, and have no list while you are that fast.

### How stars look

[draw_dots.comp](../shaders/draw_dots.comp) adds the light of each star in the lists to the pixels
at its place, and does the same with each galaxy that is too small to show more. Faint stars are
dots as large as one pixel, and the brightest ones grow to three. No light surrounds a dot, so stars
stay sharp. A dot that lies on two pixels shares its light between them, so it is equally bright
wherever it stands, and moves without steps.

A star's brightness follows from how much light it gives, from how far away it is, and from the
galaxy's dust on the way, which also makes it redder. The eye sees stars that differ by a factor of
thousands at once, and so does the image: the brightest ones are nearly as bright as a pixel can be,
and the faintest ones that are shown are black, so no star ever appears or vanishes all at once.

How faint the faintest ones are depends on where you are, as eyes get used to the dark: about
150.000 stars are brighter than them everywhere, unless that takes more than magnitude 15. People
see stars down to magnitude 6 or so without a telescope.

While you fly past stars, each one shows the line that it has drawn since the last image, with the
light of one dot spread over it. So a fast flight shows lines and not single dots that jump.

## Positions

Each position in space is three whole numbers of 128 bits that count steps of 2⁻³² metres, a quarter
of a nanometre. That is equally precise everywhere, and reaches once around
[the universe](galaxies.md#how-far-you-can-see): the number after the highest one is the lowest one,
so there is no place where space ends.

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
all balls are the other stars and the galaxies.

A ball with a radius of less than one pixel becomes a dot, and up to three pixels one turns into the
other. A dot is never smaller than one pixel wide, so it neither flickers nor disappears while the
view moves. It hides no more of what is behind it than the ball would. It is as bright as the side
of the ball that you see is on average, but fades like a [star](#how-stars-look) that gives as much
light. That light follows from its size, its distance, and how far away the star is. The star itself
is a ball of one colour, the one that follows from its temperature.

Drawing the sky costs O(bodies) for each pixel that shows it, and O(stretches of the way through the
dust) for each listed dot, which are at most 8. The [glow of
galaxies](galaxies.md#the-light-of-a-galaxy) comes on top of that.
