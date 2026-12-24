# Rendering

Jord draws no triangles. For each pixel it follows a line of sight, called a ray, through
the voxels until it meets one. The graphics card does all of it in compute shaders.

Once everything has loaded, an image depends only on the world, the camera, and the window's
size. A still camera therefore gives a still image. The voxels of gas take up to about a second to
get there.

## The steps of a frame

```mermaid
flowchart LR
    O[Openness] --> S
    P[Places of gas] --> G
    G --> N[New gas]
    B[Beams] --> R[Rays] --> G[Gas] --> D[Dots] --> S[Shading] --> F[Finding edges] --> M[Smoothing edges] --> T[Tracing edges] --> C[Copy to the window]
```

| Step | Shader | What it does |
| --- | --- | --- |
| Places of gas | [place_gas.comp](../shaders/place_gas.comp), [link_gas.comp](../shaders/link_gas.comp), [blend_gas.comp](../shaders/blend_gas.comp) | Finds out where the voxels of [gas](galaxies.md#voxels-of-gas) are from the camera, and mixes them where two sizes meet |
| Openness | [openness.comp](../shaders/openness.comp) | Measures how much of the space around the camera is solid, only where that has changed |
| Beams | [trace_beams.comp](../shaders/trace_beams.comp) | Finds the stretch of each ray on which it could meet anything |
| Rays | [trace.comp](../shaders/trace.comp) | Finds the voxel face behind each pixel |
| Gas | [list_gas.comp](../shaders/list_gas.comp), [draw_gas.comp](../shaders/draw_gas.comp) | Adds up the [light of galaxies](galaxies.md#the-light-of-a-galaxy) and their dust for the pixels without a face |
| Dots | [draw_dots.comp](../shaders/draw_dots.comp) | Adds up the light of single [stars](space.md#how-stars-look), and of galaxies too small to show more, in the same pixels |
| New gas | [update_gas.comp](../shaders/update_gas.comp), [plan_gas.comp](../shaders/plan_gas.comp), [make_gas.comp](../shaders/make_gas.comp) | Makes the voxels of gas that the next image needs |
| Shading | [shade.comp](../shaders/shade.comp) | Turns that face into a colour |
| Finding edges | [find_edges.comp](../shaders/find_edges.comp) | Lists the pixels that an edge crosses |
| Smoothing edges | [smooth_edges.comp](../shaders/smooth_edges.comp) | Works out from the faces around such a pixel how much of it each one fills |
| Tracing edges | [trace_edges.comp](../shaders/trace_edges.comp) | Follows four more rays for each pixel that the faces do not explain |

The dots come in 24 lists, one after the other: 14 of stars and 10 of galaxies. The rays note for
each tile of 8×8 pixels whether any of them has met nothing. In a tile where all have met ground,
neither gas nor dots cost more than a look at that.

The steps only meet in the images and lists they hand on. The rays leave behind which voxel
face each pixel shows, and nothing in that step knows about light. Shadows, reflections, or
materials can become steps of their own.

## Following a ray

`trace` in [trace.glsl](../shaders/trace.glsl) walks a ray through the trees of the
loaded sectors. Where a part of the tree is empty, the ray crosses it in one step, so open
air costs little. Above the trees, one step crosses up to 64 empty
[sectors](loading.md#how-a-sector-is-found). Three things shorten the way further.

The cost of a ray is O(cubes of any size crossed), from 1.024 voxels wide down to single ones.

**Slabs.** Every node of the tree stores two parallel planes that enclose its part of the ground.
The ray jumps straight to where it passes between them. If it never does, it skips the node. This
more than halves the number of steps. The table that says where each sector's tree is also holds the
planes around the whole sector, so a ray skips a sector without reading its tree. The idea comes
from the contours in [Efficient Sparse Voxel
Octrees](https://research.nvidia.com/publication/2010-02_efficient-sparse-voxel-octrees) by Laine
and Karras.

**Beams.** Neighbouring rays take almost the same way. One beam for each corner of every
8×8-pixel tile looks for the first place where any ray around it could meet something, and
for the last one. A beam stops at any cube of the tree that is not empty and appears less than
about 50 pixels wide, so it takes far fewer steps than a ray. The rays of the tile search only
between the nearest and the furthest place that the 4×4 beams around it have found. A tile with
nothing in between is sky, or black if its beams never leave solid ground.

**Summit and bedrock.** The game knows the highest solid voxel that is loaded, and the depth
below which nothing loaded holds air. A ray that is above the first and does not descend is sky.
A ray that is [inside the ground](#inside-the-ground) and stays below the second shows nothing.
Both end at once. A ray that comes down from above the first starts there.

## Curved rays

The search knows only the [map](world.md#coordinates), on which the planet's
[grid](world.md#the-grid) lies flat. A view ray, which is straight in space, is a curve there.
`ray_path` in [rays.glsl](../shaders/rays.glsl) returns where a ray is on the map after a given
distance:

- The height is the logarithm of the distance from the planet's centre, so that voxels are cubes at
  any height.
- The place along the ground is a power series with 7 terms around the camera. The processor works
  the terms out for each frame, since they depend on where the camera is.
- Beyond a quarter of the way to the nearest corner of the grid, the place comes from another series
  of 8 terms, around the corner that is closest to it. Only a camera that can see that far needs
  this: one within about 850 kilometres of a corner, or one high above the ground.

All of these start at the camera and count from it, so nothing loses digits far from the planet's
centre.

The search covers the curve with short straight lines that never stray from it by more
than an eighth of a voxel of the level they cross. They are up to 631 metres long on level 0 and
29 kilometres on level 11, so a box takes only a few of them. Near a corner they are shorter,
because the grid itself bends there. Where that alone bends a ray, a seventh of a pixel is allowed
as well.

## Inside the ground

While the camera is inside solid ground, a ray ignores solid voxels until it has reached
air, at least a whole leaf of 4×4×4 voxels. You therefore see out of the ground, and passing a
surface never fills the screen. A ray that goes down and is still in the ground at its lowest
point shows nothing. It would come out only on another side of the planet.

Such a ray meets many surfaces from behind before it meets one from the front. Each node
also stores how far the directions of its surfaces differ. If all of them face away from a
beam, the beam passes the node without looking inside. A ray that meets a single voxel asks its
leaf's plane instead, and goes on through the ground if that faces away.

## Edges

One ray through a pixel's middle sees one voxel, although an edge may cross the pixel. The
steps along such an edge are what makes an image look jagged. Three steps smooth them.

[find_edges.comp](../shaders/find_edges.comp) lists the pixels on an edge. An edge is a
visible step in colour next to a single voxel face or to ground seen from its side, or
together with a step in distance. Steps that smoothing would change too little to see do not
count. An edge can also be a wall between two steps that is thinner than a pixel, so that no
ray has met it. Smooth ground therefore costs nothing extra.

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
edge gets four shades between the colours on its two sides. A ray gives up after 64 steps,
because a few long rays would hold up the whole image. It then takes the colour of the furthest
thing around the pixel. If all four give up, the pixel remains as it was.

Where something near ends in front of something far, the average counts in full. On a connected
surface, it counts only as far as the pixel shows single voxels or ground seen from its side.
Other [small voxels](light.md#voxels-smaller-than-a-pixel) are averaged already, and averaging
them twice would blur them in a visible ring around you.

This is all the anti-aliasing there is. Each frame stands alone: nothing is taken from earlier
frames, so nothing smears or leaves a trail.

Finding edges costs O(pixels · 4 neighbours). Smoothing one pixel costs O(16 places ·
4 neighbours), and tracing one O(4 rays · steps), at most 64 for each.

Filters such as SMAA, FXAA, or CMAA2 look at the finished image and guess where an edge ran. Jord
finds out from the voxels, so such a filter would only bend edges that are right already.

## Colours

Light is added up in linear units, which is how light behaves. Each step stores its colours as
sRGB, the display's own scale, with 8 bits for each of red, green, and blue. Smoothing turns them
back into linear units before it averages them. There is no fog, and distance changes no colour.
The sky is black where nothing shines, and shows [stars](space.md#how-stars-look),
[galaxies](galaxies.md#the-light-of-a-galaxy), and the closest star's
[bodies](space.md#bodies-from-afar), all in their colours.

The finished image then goes [to the window](window.md#sharing-images-with-the-compositor).
