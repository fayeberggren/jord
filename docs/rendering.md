# Rendering

Jord draws no triangles. For each pixel it follows a line of sight, called a ray, through
the voxels until it meets one. The graphics card does all of it in compute shaders.

## The steps of a frame

| Step | Shader | What it does |
| --- | --- | --- |
| Openness | [openness.comp](../shaders/openness.comp) | Measures how much of the space around the camera is solid, only where that has changed |
| Beams | [trace_beams.comp](../shaders/trace_beams.comp) | Finds the stretch of each ray on which it could meet anything |
| Rays | [trace.comp](../shaders/trace.comp) | Finds the voxel face behind each pixel |
| Shading | [shade.comp](../shaders/shade.comp) | Turns that face into a colour |
| Finding edges | [find_edges.comp](../shaders/find_edges.comp) | Lists the pixels that an edge crosses |
| Smoothing edges | [smooth_edges.comp](../shaders/smooth_edges.comp) | Works out from the faces around such a pixel how much of it each one fills |
| Tracing edges | [trace_edges.comp](../shaders/trace_edges.comp) | Follows four more rays for each pixel that the faces do not explain |

The steps only meet in the images and lists they hand on. The rays leave behind which voxel face each
pixel shows, and nothing in that step knows about light. Shadows, reflections, or materials
can become steps of their own.

## Following a ray

`trace` in [trace.glsl](../shaders/trace.glsl) walks a ray through the trees of the
loaded sectors. Where a part of the tree is empty, the ray crosses it in one step, so open
air costs little. Three things shorten the way further.

**Slabs.** Every node of the tree stores two parallel planes that enclose its part of the
ground. The ray jumps straight to where it passes between them. If it never does, it skips
the node. This more than halves the number of steps. The table that says where each sector's
tree is also holds the planes around the whole sector, so a ray skips a sector without
reading its tree. The idea comes from the contours in
[Efficient Sparse Voxel Octrees](https://research.nvidia.com/publication/2010-02_efficient-sparse-voxel-octrees)
by Laine and Karras.

**Beams.** Neighbouring rays take almost the same way. One beam for each corner of every
8×8-pixel tile looks for the first place where any ray around it could meet something, and
for the last one. The rays of the tile search only between the two. A tile with nothing
in between is sky.

**Summit and bedrock.** The game knows the highest solid voxel that is loaded, and the depth
below which nothing loaded holds air. A ray that is above the first and does not descend is sky.
A ray that is [inside the ground](#inside-the-ground) and stays below the second shows nothing.
Both end at once.

## Curved rays

Voxels lie in a flat grid, and the planet's curve is in the rays. `ray_path` in
[rays.glsl](../shaders/rays.glsl) returns where a ray is after a given distance.
The search covers the curve with short straight lines that never stray from it by more
than an eighth of a voxel of the level they cross.

## Inside the ground

While the camera is inside solid ground, a ray ignores solid voxels until it has reached
air. You therefore see out of the ground, and passing a surface never fills the screen. A ray
that goes down and is still in the ground at its lowest point shows nothing. It would come
out only because the planet is round, hundreds of kilometres away.

Such a ray meets many surfaces from behind before it meets one from the front. Each node
also stores how far the directions of its surfaces differ. If all of them face away from a
beam, the beam passes the node without looking inside.

## Edges

One ray through a pixel's middle sees one voxel, although an edge may cross the pixel. The
steps along such an edge are what makes an image look jagged. Three steps smooth them.

[find_edges.comp](../shaders/find_edges.comp) lists the pixels on an edge. An edge is a
visible step in colour next to a single voxel face or to ground seen from its side, or
together with a step in distance. It can also be a wall between two steps that is thinner than a
pixel, so that no ray has met it. Smooth ground therefore costs nothing extra.

[smooth_edges.comp](../shaders/smooth_edges.comp) works out most edges near you without looking
at the world again. Voxels are cubes in a grid, so the faces behind two neighbouring pixels
already tell where one ends and the other begins:

- Two faces that meet do so along the line where their planes cross.
- A face in front of something else ends at the side of its own voxel.
- Between two steps of a staircase stands a wall that is one voxel high, also where no ray
  has met it.

`border_between` in [borders.glsl](../shaders/borders.glsl) turns each case into a straight line
through the pixel. Sixteen places in the pixel, no two in the same row or column, are then
compared with the lines to all four neighbours. Each place takes the colour of the face it lies
on, and the pixel becomes their average.

[trace_edges.comp](../shaders/trace_edges.comp) takes the pixels that this leaves: small far
voxels, the sky line, and places where something else lies between the two faces. Each gets four
more rays. The five rays divide the pixel's width and its height evenly, so an upright or level
edge gets four shades between the colours on its two sides. A ray gives up after 48 steps and
takes the colour of the furthest thing around the pixel, because a few long rays would hold up
the whole image.

Where something near ends in front of something far, the average counts in full. On a connected
surface, it counts only as far as the pixel shows single voxels or ground seen from its side.
Other [small voxels](light.md#voxels-smaller-than-a-pixel) are averaged already, and averaging
them twice would blur them in a visible ring around you.

This is all the anti-aliasing there is. Each frame stands alone: nothing is taken from earlier
frames, so nothing smears or leaves a trail.

Filters such as SMAA, FXAA, or CMAA2 look at the finished image and guess where an edge ran. Jord
finds out from the voxels, so such a filter would only bend edges that are right already.

## On the display

The last step copies the image into one that Jord shares with the compositor, the program
that draws the desktop. [presentation.rs](../src/presentation.rs) makes up to four of these: one
on the display, one waiting behind it, and two being drawn. Jord and the compositor each say
which arrangements of pixels in memory they can use, and the driver picks the best that both
know. A full-screen image can then go to the display without another copy.

Jord and the compositor take turns with each image through fences from the kernel, which tell
when a graphics card has finished. The compositor waits for Jord's fence before it reads an
image, and Jord's next frame waits for the compositor's fence before it writes to that image
again. The processor waits for neither.

[fences.rs](../src/fences.rs) hands the fences over in one of two ways:

- With the protocol `linux-drm-syncobj-v1`, each frame names two points on a timeline of its
  image: one for Jord's fence and one for the compositor's.
- Without it, the kernel keeps the fences with the image's memory. The driver may tell the kernel
  not to act on them by itself, as the one for AMD cards does, so the compositor has to look for
  them. A compositor that does not, such as Cage, may show an unfinished frame.

Every refresh of the display shows one new image. Jord starts a frame only when the one before
the last has reached the display, so finished images do not pile up and your input shows soon.

## Colours

Light is added up in linear units, which is how light behaves. Each step stores its colours as
sRGB, the display's own scale, with 8 bits for each of red, green, and blue. Smoothing turns them
back into linear units before it averages them. There is no fog, and distance changes no colour.
The sky is black.
