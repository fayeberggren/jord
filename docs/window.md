# Window

Jord runs under a Wayland *compositor*, the program that draws the desktop and gives each
window its place. Jord speaks to it directly over a local socket, without a library in between:
[wayland.rs](../src/wayland.rs) reads and writes the messages,
[protocol.rs](../src/protocol.rs) tells which of the compositor's objects they are about, and
[window.rs](../src/window.rs) gives them their meaning.

## What the window does

- It has the title "Jord", the app id `jord`, and no borders of its own.
- It takes any size that the compositor gives it. Where the compositor leaves the choice to
  Jord, the window measures 1280×720 units.
- On a scaled desktop it still draws one pixel for each pixel of the display.
- While nobody can see it, such as on another workspace, it draws nothing. The compositor has to
  tell Jord, which needs version 6 of `xdg_wm_base`.
- It closes when the compositor asks it to. No key ends the game.

## When a frame starts

Drawing as fast as possible would only build up a queue of finished images, and what you see
would lag behind your hands. Jord therefore waits before it looks at your input, not after:

```mermaid
flowchart TD
    A[Wait until at most one earlier frame is still being drawn] --> B
    B[Wait until the frame before the last is on the display] --> C
    C[Take in keys and mouse, move the camera] --> D
    D{Would the image change?}
    D -- no --> E[Sleep until input, a finished sector, or the compositor calls]
    E --> A
    D -- yes --> F[Pick a free image]
    F --> G[Take in the mouse once more, start drawing, hand the image over]
    G --> A
```

Every refresh of the display shows one new image, as long as the graphics card keeps up. No wait
for the compositor lasts longer than 100 milliseconds, so a window that the compositor has
stopped showing still closes promptly.

## Sharing images with the compositor

The last step of a frame copies the image into one that Jord shares with the compositor.
[presentation.rs](../src/presentation.rs) makes up to four of these: one on the display, one
waiting behind it, and two being drawn. Jord and the compositor each say which arrangements of
pixels in memory they can use, and the driver picks the best that both know. A full-screen image
can then go to the display without another copy.

Jord and the compositor take turns with each image through *fences* from the kernel, which tell
when a graphics card has finished. The compositor waits for Jord's fence before it reads an
image, and Jord's next frame waits for the compositor's fence before it writes to that image
again. These waits happen on the graphics card. The processor waits only while the compositor
holds all four images.

The window hands the fences over in one of two ways, for which
[fences.rs](../src/fences.rs) holds what the kernel offers:

- With the protocol `linux-drm-syncobj-v1`, each frame names two points on a timeline of its
  image: one for Jord's fence and one for the compositor's.
- Without it, the kernel keeps the fences with the image's memory. The driver may tell the kernel
  not to act on them by itself, as the one for AMD cards does, so the compositor has to look for
  them. A compositor that does not, such as Cage, may show an unfinished frame.

Picking an image costs O(images · images that the compositor holds), at most 4 · 4.

## Which graphics card draws

If the computer has several cards, Jord takes the one that the compositor draws with. If that one
[cannot run Jord](building.md#what-you-need), Jord takes the fastest kind among the others: a
separate card before one inside the processor. The two cards then share images as plain rows of
pixels, the one arrangement that means the same to every card.

## Protocols

Jord needs three interfaces of the compositor: `xdg_wm_base`, and version 4 of both
`wl_compositor` and `zwp_linux_dmabuf_v1`. It uses these others where the compositor has them:

| Protocol | Without it |
| --- | --- |
| `wl_seat`, from version 5 on | No keyboard and no mouse |
| `wp_fractional_scale_manager_v1`, `wp_viewporter` | One pixel for each unit of the window's size |
| `wp_fifo_manager_v1` | Each frame waits until the compositor asks for it |
| `wp_linux_drm_syncobj_manager_v1` | An unfinished frame may show if the compositor does not wait for the fences of an image's memory |
| `wp_presentation` | Finished frames may queue up, so input shows a little later |
| `zwp_relative_pointer_manager_v1` | The mouse turns the view only as far as the cursor can move |
| `zwp_pointer_constraints_v1` | The hidden cursor can leave the window |
| `wp_cursor_shape_manager_v1` | The released cursor stays hidden above the window |
| `zxdg_decoration_manager_v1` | The compositor decides about borders |

## When Jord cannot start

Jord prints one line that begins with `Jord:` and ends. The common reasons are:

| Message | Meaning |
| --- | --- |
| `Cannot reach a Wayland compositor at …` | No compositor listens where `WAYLAND_DISPLAY` points |
| `The compositor does not support …` | One of the three needed interfaces is missing or too old |
| `The compositor has not given the window …` | Ten seconds have passed without a size or a choice of image formats |
| `No graphics card supports …` | No card has what [Jord needs](building.md#what-you-need) |
| `The compositor cannot show images from this graphics card` | The two know no common arrangement of pixels |

`Jord: graphics memory is full; distant terrain gets less detail` is no such failure. The game
[goes on](loading.md#memory).
