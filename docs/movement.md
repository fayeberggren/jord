# Movement

## Controls

| Input | Action |
| --- | --- |
| Mouse | Look |
| `W` `A` `S` `D` | Move |
| `Space`, `Shift` | Rise, sink |
| `R` | Sprint |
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

You fly. There is no gravity, and nothing stops you at a surface: you can pass through the
ground and look out from inside it. Only the planet's [core](limits.md#how-far-things-reach) stops
you. While you are inside solid ground, a line of sight shows
nothing until it reaches air, so the way through a surface is clear.

| Movement | Speed | Vertical field of view |
| --- | --- | --- |
| Normal | 2,5 m/s | 85° |
| Sprint | 6 m/s | 90° |

Moving in several directions at once is not faster. `W` moves you level, whichever way you look
up or down, and `Space` moves you away from the planet's centre. Level means along the planet's
surface: you keep your height and your direction, stay upright, and come back to the same place
from behind after a whole turn. Speed changes at once, and the field of view follows within half a second. You can
look up to 89° up or down.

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
