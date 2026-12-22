# Movement

## Controls

| Input | Action |
| --- | --- |
| Mouse | Look |
| `W` `A` `S` `D` | Move |
| `Space`, `Shift` | Rise, sink |
| `R` | Sprint |
| `Escape` | Release or capture the mouse |

## Physics

You fly. There is no gravity, and nothing stops you at a surface: you can pass through the
ground and look out from inside it. While you are inside solid ground, a line of sight shows
nothing until it reaches air, so the way through a surface is clear.

| Movement | Speed | Vertical field of view |
| --- | --- | --- |
| Normal | 2,5 m/s | 85° |
| Sprint | 6 m/s | 90° |

Moving in several directions at once is not faster. `W` moves you along the ground's plane,
whichever way you look up or down. Speed changes at once, and the field of view follows
within half a second. You can look up to 89° up or down.

## Smooth motion

The display shows frames at even intervals, but the moments at which the game starts to draw
them are uneven. Moving the camera by the time between two such moments would make steady
flight stutter.

`FrameClock` in [app.rs](../src/app.rs) fits a straight line to the start times of the last 40
frames and moves the camera along that line. One late frame barely disturbs it. Two in a row
mean that the pace has changed, and the clock starts a new line.

Frames follow the display's refresh rate. When you stand still and nothing new has loaded, the
game draws nothing at all and uses almost no power.
