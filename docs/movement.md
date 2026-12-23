# Movement

## Controls

| Input | Action |
| --- | --- |
| Mouse | Look |
| `W` `A` `S` `D` | Move |
| `Space`, `Shift` | Rise, sink |
| `Q`, `E` | Lean to the left, to the right, in space |
| `R` | Sprint |
| Mouse wheel | Fly faster, slower |
| `Escape` | Release or capture the mouse |

Keys count by their place on the keyboard and are named after the US layout. On other layouts,
other letters may stand there. `W` still moves forward in the same place, `A` in the one below
and to its left. Both `Shift` keys sink. When the window loses the keyboard, all keys count as
released.

The mouse is captured from the start: its cursor is hidden and stays in place, and moving the
mouse turns the view. The compositor may release the mouse as well, such as when you switch to
another window. The cursor then shows. Some compositors capture the mouse again only when you
click in the window.

Each count of the mouse turns the view by 0,061°, without acceleration. That is as much as in
Minecraft at a sensitivity of 57 %.

## Physics

You fly. There is no gravity, and nothing stops you at a surface: you can pass through the ground
and look out from inside it. Only the [core](limits.md#how-far-things-reach) of a planet and the
stars stop you, and there is an end to space 10²⁷ metres from the first star. While you are inside
solid ground, a line of sight shows nothing until it reaches air, so the way through a surface is
clear.

### Speed

You get faster with the distance to the closest surface, so that a way through space takes seconds,
and you slow down by yourself on arrival. In one second you cover this much:

| Movement | At least | Share of the way to the closest surface | Vertical field of view |
| --- | --- | --- | --- |
| Normal | 2,5 m | 1/4 | 85° |
| Sprint | 6 m | All of it | 90° |

Close to the ground, the least speed counts: up to 10 m above it for normal movement, and up to 6 m
for a sprint. It counts below the ground as well, so you do not get deep into it by accident. A
sprint from the ground to a height of 6.000 km takes about 15 seconds. Moving in
several directions at once is not faster. Speed changes at once, and the field of view follows
within half a second.

The surface below you is the ground right there, but its height counts as a mean over about the last
second. Hills that you fly over would shake your speed otherwise.

The mouse wheel changes both of these speeds. Two notches up double them, and two notches down halve
them, from a sixteenth to 64 times as fast. Each start begins with the usual speed. You still slow
down in front of a surface, but the least speed grows as well, so a fast landing ends in the ground.

### Between stars

A flight to another star takes about half a minute, and about two minutes to the furthest ones that
you can see. The rule is the same, but asks what lies ahead instead of what is close: you may pass
beside a star much faster than fly to it. Your speed grows by the factor e, 2,7, in half a second of
a sprint, or in 2 seconds without. In detail, the furthest that you can get in one second of a
sprint is the least of these:

- The way to each body and star, times (b/r)⁴ where the way ahead passes it by a distance b larger
  than r. For a body, r is 1.000 times the distance between Earth and the sun, and 1,75 % of the way
  to it. For a star, the 1,75 % count up to ten times as much the brighter it is.
- 300 parsecs, and as much more as you are away from the galaxy's disc.

So if you look at a star and hold `W` and `R`, you arrive there, and slow down on the way as you do
near the ground. `Stars::ahead` in [stars.rs](../src/stars.rs) looks at all listed stars for this in
every frame, which costs O(listed stars). Within 1.000 times the distance between Earth and the sun
from any body, only the closest surface counts, which costs O(bodies).

### Up and ahead

Close to a planet, you stand upright on it: up is away from its centre, wherever you are. In open
space, no direction is up, and you turn freely. Between the two, one turns into the other step by
step:

- `W`, `A`, `S`, and `D` move you level up to 8 m above the ground: you keep your height, whichever
  way you look up or down.
- Higher up, `W` leads around the planet as well if you look to the horizon, or level, or up to 5°
  beside these. If you look 15° or more above or below, it moves you where you look, in a straight
  line: away from the planet, or to the ground. `A` and `D` always lead around it.
- The view stays upright, and at most 89° up or down, up to a fifth of the planet's radius above sea
  level, which is 1.270 km for Earth. From half of the radius on, it turns and leans every way, and
  all ways are straight.
- `Space` moves you away from the planet's centre as long as the view stays upright. From where it
  turns every way, `Space` moves you to what is up in the image.

Level movement follows the planet's surface. If you go straight on, you come back to the same place
from behind after a whole turn. If you arrive from space leaning to one side, or straight down, the
planet turns the view upright on the way, by at most 60° per second. `Q` and `E` turn it as fast.

To land, fly at the ground with `W`. You slow down and level out about 10 m above it, and `Shift`
takes you the rest of the way. A slope that rises in front of you does not stop you.

### The start

You start 20° north of the planet's equator, 2 metres above the ground. You look north and 15° down,
with the sun behind you.

## Smooth motion

The display shows frames at even intervals, but the moments at which the game starts to draw
them are uneven. Moving the camera by the time between two such moments would make steady
flight stutter.

`FrameClock` in [clock.rs](../src/clock.rs) fits a straight line to the start times of about the
last 40 frames and moves the camera along that line:

- A frame that starts a little early or late barely disturbs the line.
- A frame that is off by more than three quarters of the usual interval is a hitch. The camera
  moves by the time that has really passed, and the line goes on from there at its old pace.
- If the next frame is off as well, the pace has changed, and the clock starts a new line.

No frame moves the camera by more than a tenth of a second, so after a long stop you do not jump.
Each frame costs the clock O(1).

Frames follow the display's refresh rate. When you stand still and nothing new has loaded, the
game draws nothing at all and uses almost no power. The mouse is read twice for each frame: when
the camera moves, and once more just before the graphics card gets its work.
[Window](window.md#when-a-frame-starts) describes when a frame starts.
