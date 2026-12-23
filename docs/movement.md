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

You fly. There is no gravity, and nothing slows you down or stops you: you can pass through the
ground and look out from inside it, and through whole planets and stars. Space has no end: the
universe [closes on itself](galaxies.md#how-far-you-can-see). While you are inside solid ground, a
line of sight shows nothing until it reaches air, so the way through a surface is clear.

### Speed

Your speed is constant, and the same everywhere: close to the ground, between planets, and between
stars. Only the mouse wheel changes it. You start with 10 metres per second.

| Input | Effect |
| --- | --- |
| One notch up or down | 1,5 times as fast or as slow |
| Turning the wheel quickly | Each notch counts more, up to three times |
| `R` | Twice as fast while you hold it |

The range goes from 0,5 metres per second to 10 billion parsecs per second, which takes you around
the universe in about four minutes. A parsec is 3,26 light-years. These speeds suit different
places:

| Speed | Notches from the start, one by one | Good for |
| --- | --- | --- |
| 10 m/s | 0 | Looking at the ground |
| 1 km/s | 11 | Flying over hills |
| 100 km/s | 23 | Getting around a planet |
| 0,1 times the way from Earth to the sun, per second | 52 | Flying between planets |
| 1 parsec per second | 88 | Flying between stars |
| 1.000 parsecs per second | 105 | Flying through a galaxy |
| 1 million parsecs per second | 122 | Flying between galaxies |

If you turn the wheel quickly, little more than a third of the notches does it.

You move at full speed as soon as you press a key, and stand still as soon as you release it.
Moving in several directions at once is not faster. During a sprint, the vertical field of view
grows from 85° to 90° within half a second.

`Pace` in [pace.rs](../src/pace.rs) holds the speed.

### Between stars and galaxies

Nothing guides you: you fly where you look. A star's planets are there once you are closer to it
than [4.000 times the distance between Earth and the sun](space.md#stars-and-their-planets), and a
galaxy's stars once you are [in it or close to it](galaxies.md#its-stars).

`Stars::nearest` in [stars.rs](../src/stars.rs) finds out when that is. It looks at all listed
stars, which costs O(listed stars), and then not again before you have flown far enough to have come
close to another one.

### Up and ahead

Close to a planet, you stand upright on it: up is away from its centre, wherever you are. In open
space, no direction is up, and you turn freely. Between the two, one turns into the other step by
step:

- Up to 8 m above the ground, and slower than 25 m/s, `W` moves you level if you look ahead or down,
  so you do not end up in the ground by accident. If you look up by 10° or more, or fly faster than
  50 m/s, it moves you where you look.
- Higher up, up to about a thirtieth of the planet's radius, 200 km for one as large as Earth, `W`
  leads around the planet if you look to the horizon, or level, or up to 5° beside these. If you
  look 15° or more above or below, it moves you where you look, in a straight line: away from the
  planet, or to the ground.
- From a tenth of the radius on, `W` always leads exactly where you look. `A` and `D` lead around
  the planet for as long as the view stays upright.
- The view stays upright, and at most 89° up or down, up to a fifth of the planet's radius above sea
  level, which is 1.270 km for one as large as Earth. From half of the radius on, it turns and leans
  every way, and all ways are straight.
- `Space` moves you away from the planet's centre as long as the view stays upright. From where it
  turns every way, `Space` moves you to what is up in the image.

Level movement follows the planet's surface. If you go straight on, you come back to the same place
from behind after a whole turn. If you arrive from space leaning to one side, the planet turns the
view upright little by little on the way, a part of it with every metre from one and a half radii
above it on. What you look at stays in the middle. `Q` and `E` turn the view by 60° per second.

To land, slow down and fly at the ground with `W`. Slower than 25 m/s, `W` levels out between 32 m
and 8 m above it, and `Shift` takes you the rest of the way.

### The start

You start 2 metres above the ground of [another planet each time](space.md#where-a-game-starts), and
look 10° down. Its sun stands behind you and to one side.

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
