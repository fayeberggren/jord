# Space

The game has one star with ten solid bodies around it, all at real distances from each other.

## Bodies

`System::home` in [universe.rs](../src/universe.rs) lists them. Distances count from middle to
middle:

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

## Positions

Each position in space is three whole numbers of 128 bits that count steps of 2⁻³² metres, a quarter
of a nanometre. They reach 45 times as far as the universe that can be observed, and are equally
precise everywhere.

The camera's own position is relative to the middle of one body, in metres, as 64-bit floating-point
numbers. That makes it most precise where something is close. That is always the first planet: the
voxels of other bodies do not load yet.

## Bodies from afar

[sky.glsl](../shaders/sky.glsl) draws all bodies as balls, those further away first, each lit by the
star from its true side. They therefore show phases like the moon, and hide what is behind them. The
body with voxels is one of them. Its ball lies behind the voxels, just below the lowest ground, and
is black near the ground, so nothing in space shines through ground that has not loaded yet.

A ball with a radius of less than one pixel becomes a dot, and up to three pixels one turns into the
other. A dot is never smaller than 1,6 pixels wide, so it neither flickers nor disappears while the
view moves. It hides no more of what is behind it than the ball would. It is as bright as the side
of the ball that you see is on average. Once the light of its whole lit side becomes weaker than
that of a star of magnitude 0, it fades. That light follows from its size, its distance, and how far
away the star is. The star's own disc is white.

Drawing the sky costs O(bodies) for each pixel that shows it.
