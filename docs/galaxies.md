# Galaxies

There is one universe, the same for everyone and in every game. It holds about two trillion galaxies
within the distance from which light can reach you, and each has its own stars, which you can fly
to. None of them is made by hand. All follow from fixed numbers by the same rules, and so does the
galaxy that a [game starts in](space.md#where-a-game-starts).

## Which galaxies exist

[web.rs](../src/web.rs) spreads the galaxies. Those of similar mass form one of 10 classes, from 12
million to 1,2 trillion times the mass of the sun. Each class has its own lattice of cubic cells
with one or two galaxies in each, which follow from random numbers that belong to the cell. How many
galaxies there are of each kind and mass comes from
[counts of real ones](https://arxiv.org/abs/1512.02342).

**Streams and voids.** Galaxies do not stay where the lattice has them. When the real universe was
young, some places held a little more matter than others. Galaxies have flowed towards these ever
since, out of growing voids, and into walls, streams, and knots between them. A sum of 192 waves
says how far each galaxy has come. The waves are 9 to 700 megaparsecs long, and as strong as
measurements of the real universe have them. One megaparsec is 3,26 million light-years.

Most of that way comes from waves that are longer than 300 million light-years, so what pulls a
galaxy along is mostly far away. Our real neighbourhood is on its way to such a place, which is
called the Great Attractor. Here, there are places like it everywhere.

**Companions.** Around each of these galaxies, smaller ones gather. The more matter a galaxy has,
the more companions belong to it: a handful for one like ours, and hundreds for the heaviest ones,
which makes clusters. The more matter there is around a galaxy, the more likely it has lost its gas,
as [surveys of groups and clusters](https://arxiv.org/abs/1107.5311) have found. [Small
companions](https://arxiv.org/abs/2404.14499) lose theirs most easily.

All galaxies of a class around a place are found in O(cells · waves + companions), and no others are
looked at.

## How far you can see

**The universe has no edge.** It is 8,4 trillion light-years wide, and closes on itself: if you flew
that far along one axis, you would be back where you began. Nobody knows how large the real one is,
or whether it ends at all. Measurements only say that it is [at least about 250
times](https://arxiv.org/abs/1101.5476) as large as the part from which light has reached us. Here,
it is more than a million times as large as that part.

**Around you is the part you can see.** Light has had 13,8 billion years to travel, and space has
grown on its way. What you see therefore ends 46 billion light-years away from you, wherever you
are. If you fly somewhere else, the ball around you comes along, and other galaxies come into view.

**Far away is long ago.** The light of a distant galaxy shows how it was when that light left.
[cosmos.rs](../src/cosmos.rs) works out how long ago that was, and by how much the light's waves
have grown longer since, with the [numbers of the real universe](https://arxiv.org/abs/1807.06209).
So galaxies far away:

- are redder, since longer waves are redder
- are darker than their distance alone makes them
- have fewer stars than today, but [form more new ones](https://arxiv.org/abs/1403.0007)

Time stands still in the game, so nothing of this changes while you watch.

## What a galaxy is made of

| Kind | What it has |
| --- | --- |
| Elliptical | A ball of old stars, more or less flat, with next to no gas |
| Lenticular | A disc and a bulge of old stars, with little gas and no arms |
| Spiral | A disc with arms, mostly with a bulge, and often with a bar |
| Irregular | A disc full of gas without any order |
| Compact | A small and dense disc in which most stars are just being born |

Of the galaxies with more than six billion solar masses of stars, 8 % are elliptical, 22 % are
lenticular, and 70 % are of the other kinds, as [among those close to
us](https://arxiv.org/abs/1012.1551). Most small ones are irregular, but those around a larger
galaxy are often small ellipticals.

[galaxy.rs](../src/galaxy.rs) turns the kind, the mass of the stars, and a few random numbers into
all sizes and amounts of a galaxy. It uses relations that surveys have measured on many real
galaxies, and the same spread around them, so no two are alike. The code names the source next to
each number. The main ones are:

| What | From |
| --- | --- |
| [Size](https://arxiv.org/abs/1411.6355) | Kind and mass |
| [Bulge](https://arxiv.org/abs/0805.3565) | How tight the arms are |
| Whether there is a [bar](https://arxiv.org/abs/1711.04867), and its length | Mass |
| Where the disc [gets thinner faster](https://arxiv.org/abs/astro-ph/0603682), or slower | Size |
| [Gas](https://arxiv.org/abs/2408.03996), and how far [it reaches](https://arxiv.org/abs/1605.01489) | Mass |
| [New stars](https://arxiv.org/abs/1607.05289) in each year | Mass and kind |
| How fast [it turns](https://arxiv.org/abs/1512.04543) | Mass of stars and gas |
| How steep [the arms](https://arxiv.org/abs/1908.04246) are, and how many there are | Kind of spiral |
| How many [more old stars](https://arxiv.org/abs/1106.4840) are in arms | Number of arms |
| How much more there is [on one side](https://arxiv.org/abs/1305.2940) | Kind of spiral |
| Shape of an [elliptical one](https://arxiv.org/abs/0802.0877) | Mass |

No galaxy has a border. Everything gets thinner outwards until there is nothing left to see.

### Clouds and arms

Gas and young stars have no simple shape, so [groups.rs](../src/groups.rs) follows how they come
about:

1. Gas goes around the middle at another speed than the arms do. Where it runs into an arm, it
   gathers into clouds.
2. A small part of each cloud becomes a group of stars.
3. The turning galaxy carries clouds and stars on, out of the arm. What is closer to the middle
   overtakes what is further out, and so draws every group out into a streak.
4. Clouds dissolve, and the brightest stars burn out.

A galaxy like ours gets some hundred thousand such groups, each put at once to where it is now. They
leave dust along the inner edge of an arm, pink spots behind that, and then blue stars that fade
towards the next arm. In galaxies without arms, groups begin anywhere.

The result is a map of the disc as seen from above. For every place, it says how many old and young
stars are above and below it, how much dust, and how much hydrogen shines.
[anatomy.rs](../src/anatomy.rs) makes it. The map alone would make each cloud an upright column. So
everything in a disc is also moved a little along swirls that differ with the height, which gives
clouds ragged edges and other shapes from each side. [swirls.rs](../src/swirls.rs) makes these once,
for all galaxies.

## Its stars

A galaxy has up to a trillion stars, and none of them is stored. [spread.rs](../src/spread.rs) cuts
each part of a galaxy into two pieces, each of these into two again, and so on. How many stars a
piece has is known without looking at any of them, and so is how close it comes to you. A search
goes on only with pieces that come close enough, until they have about 20 stars. Random numbers that
belong to the piece then draw these, with more of them where the galaxy is denser. So the stars
around you are found in O(stars that are found), and are the same ones whenever you come back.

There are single stars in one galaxy at a time: the one that you are in, or close to. The rest of
[Space](space.md#how-stars-look) says how they look. Stars of other galaxies are too far away to be
told apart.

## The light of a galaxy

Nothing shines without something there that gives the light:

| Light | What has to be there |
| --- | --- |
| Dots | One star for each |
| White, yellow, and blue glow | Stars, too faint to be seen one by one |
| Pink glow | Hot young stars, and hydrogen close to them. Without either, there is none |
| Dark lanes | Dust, which hides part of what is behind it |

The glow is not mist around the stars. It is what billions of them add up to that are each too faint
for a dot of their own. The game adds these up for each stretch of space instead of placing them one
by one. As you get closer, more and more of them become dots, and their light leaves the glow. Young
stars are hot and blue, and old ones cooler and yellow. Dust takes away more blue light than red, so
what shines through it is redder.

`add_galaxy` in [glow.glsl](../shaders/glow.glsl) adds up the light along the line of sight through
a pixel, in steps that are short where a line passes close to the disc, to the middle, or to you.
The dust in each step follows from a formula. A line takes at most 80 steps, and mostly about 40.

In a galaxy with a disc, the steps lead from one slice of it to the next. The slices have fixed
places in the galaxy, so clouds keep their shapes while you fly past them. They are a power of two
apart. Where they get too close to each other for how far away they are, every second one becomes
thinner until it is gone. Six sets of slices cross each other, and a line takes the one that it
meets most squarely.

This is the light without the finest detail of its clouds, which is mostly smooth. So few pixels
need a line of their own:

1. [draw_glow.comp](../shaders/draw_glow.comp) follows one line for each square of 4×4 pixels.
2. [spread_glow.comp](../shaders/spread_glow.comp) fills in squares of 2×2 pixels between these, and
   lists where the glow bends by more than one step of brightness in a hundred.
3. [refine_glow.comp](../shaders/refine_glow.comp) follows new lines for the listed squares only.
4. The last two run once more, from squares of 2×2 pixels to single ones.

So the cost is O(steps · squares of 4×4 pixels + steps · pixels where the glow has details).

### Detail down to a pixel

The map and the swirls know no cloud smaller than some dozen light-years. Real clouds consist of
smaller ones, which consist of even smaller ones, and
[measurements](https://arxiv.org/abs/1605.08360) find the same rule for that from 160 light-years
down to the thirtieth part of one. The game splits clouds by this rule, down to the size of a pixel
wherever you are:

1. While `draw_glow.comp` follows a line, it also notes what is in each of eight stretches of the
   way: old stars, young stars, shining hydrogen, dust, and how far away most of the clouds are.
2. For each pixel, `light_with_wisps` in [wisps.glsl](../shaders/wisps.glsl) looks up at these
   distances how much more or less gas there is than on average.
3. It adds up the stretches again with these amounts, and changes the light of the pixel to match.

More gas means more dust, and more young stars. Hydrogen shines most on the skin of a cloud, because
the light of hot stars does not get far into it.

The amounts come from a cube of 128³ numbers, which [wisps.rs](../src/wisps.rs) makes once. It has
clouds of five sizes, each half as large as the one before. The same cube, 32 times smaller, says
how the smallest of these split further, and so on for six cubes. Each one is bent by the larger one
before it, so no pattern repeats. On average there is about as much gas as without them. All of
them have fixed places in the galaxy, on slices like those above, so you can fly up to any detail
that you see.

This costs O(stretches · sizes · slices) for each pixel that shows clouds, which is at most 8 · 6 ·
3 for nearly all pixels, and mostly far less. Where clouds are too thin to make a visible
difference, a pixel takes one look. Only the galaxy that you are in, or close to, has such fine
clouds. All others show what is on their maps.

### Brightness

Light keeps the ratios between its colours, however bright it is. The brightest places approach
white and never reach it. Where the whole sky is bright, as in the middle of a galaxy, the image
takes in less light, as an eye does.

## From a dot to a galaxy around you

What you see of a galaxy depends on how large it looks:

| It looks | What there is of it |
| --- | --- |
| no wider than about a pixel | A dot with the right colour and brightness |
| larger | Its glow, in which the disc has rings with the right amount of everything |
| wider than 0,7° | The same with arms and clouds, from a map of 512×512 places |
| wider than 4° | The same from a map of 2.048×2.048 places |
| the largest of all | The same, and its stars as dots |

*Wide* means the part that has half of the light. Each step fades into the next. A galaxy has the
same shape and the same amount of everything in all of them, so it changes only by getting sharper.

[galaxies.rs](../src/galaxies.rs) keeps one list of dots for each class of mass, down to magnitude
14 where the sky is darkest: about 20.000 galaxies in all. It reaches a tenth further than its
galaxies can be seen. A thread of its own makes new lists and maps while you fly. There are up to 24
small maps and 3 large ones at once, for the galaxies that look largest. One large map takes about a
second to make, so a fast flight leads through a galaxy before its arms are there. Up to 128
galaxies in an image can be more than dots.
