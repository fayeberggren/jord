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
stars stop you, and there is an end to space 10²⁷ metres from the sun. While you are inside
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
several directions at once is not faster. Starting, stopping, and changing direction or speed take
about a quarter of a second, so nothing jerks. The field of view follows within half a second.

The surface below you is the ground right there, but its height counts as a mean over about the last
second. Hills that you fly over would shake your speed otherwise.

The mouse wheel changes both of these speeds. Two notches up double them, and two notches down halve
them, from a sixteenth to 64 times as fast. Each start begins with the usual speed. You still slow
down in front of a surface, but the least speed grows as well, so a fast landing ends in the ground.

### Between stars

A sprint to another star takes about a minute, however far away it is, because you get faster all
the way through empty space. Most of the time goes into leaving one place and arriving at the other.

From 4.000 times the distance between Earth and the sun on, the closest surface no longer sets your
speed. It grows by the factor e, 2,7, in half a second of a sprint, or in 2 seconds without. Its
limit is 300 parsecs for each second of a sprint, and as much more as you are away from the galaxy's
disc. Stars that you pass do not change your speed, so a flight through a field of stars is even.

`W` leads to a star if you look at one when you press it, or when you leave the last one with `W`
held down. Bright stars count within 3° from the middle of the view, and the faintest ones only
within 0,05°. You then fly exactly at that star, even if your view was a little off, and slow down
until you stand right in front of it. If you look at none, or turn away from it, `W` leads
where you look, and goes on for as long as you hold it. To pick another star, press `W` again.

`Stars::aim` in [stars.rs](../src/stars.rs) looks at all listed stars to find the one you mean, once
for each flight. While you are slow and no star has been picked, `Stars::nearest` also looks for one
that you come close to. Both cost O(listed stars).

### Up and ahead

Close to a planet, you stand upright on it: up is away from its centre, wherever you are. In open
space, no direction is up, and you turn freely. Between the two, one turns into the other step by
step:

- Up to 8 m above the ground, `W`, `A`, `S`, and `D` move you level: you keep your height if you look
  down, ahead, or up to 10° above that. To take off, look up by 25° or more, and press `W`.
- Higher up, up to about a thirtieth of the planet's radius, 200 km for Earth, `W` leads around the
  planet if you look to the horizon, or level, or up to 5° beside these. If you look 15° or more
  above or below, it moves you where you look, in a straight line: away from the planet, or to the
  ground.
- From a tenth of the radius on, `W` always leads exactly where you look. `A` and `D` lead around the
  planet for as long as the view stays upright.
- The view stays upright, and at most 89° up or down, up to a fifth of the planet's radius above sea
  level, which is 1.270 km for Earth. From half of the radius on, it turns and leans every way, and
  all ways are straight.
- `Space` moves you away from the planet's centre as long as the view stays upright. From where it
  turns every way, `Space` moves you to what is up in the image.

Level movement follows the planet's surface. If you go straight on, you come back to the same place
from behind after a whole turn. If you arrive from space leaning to one side, the planet turns the
view upright little by little on the way, a part of it with every metre from one and a half radii
above it on. What you look at stays in the middle. `Q` and `E` turn the view by 60° per second.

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
