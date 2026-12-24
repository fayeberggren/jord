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
    B[Placing ground] --> L[Listing ground] --> R[Rays] --> G[Gas] --> D[Dots] --> S[Shading] --> F[Finding edges] --> M[Smoothing edges] --> T[Tracing edges] --> C[Copy to the window]
```

| Step | Shader | What it does |
| --- | --- | --- |
| Places of gas | [place_gas.comp](../shaders/place_gas.comp), [link_gas.comp](../shaders/link_gas.comp) | Finds out where the voxels of [gas](galaxies.md#voxels-of-gas) are from the camera |
| Openness | [openness.comp](../shaders/openness.comp) | Measures how much of the space around the camera is solid, only where that has changed |
| Placing ground | [place_ground.comp](../shaders/place_ground.comp) | Works out where each piece of ground in view is from the camera |
| Listing ground | [list_ground.comp](../shaders/list_ground.comp) | Lists the pieces behind each area of 32×32 pixels, closest first |
| Rays | [trace.comp](../shaders/trace.comp) | Finds the voxel face behind each pixel |
| Gas | [list_gas.comp](../shaders/list_gas.comp), [gather_gas.comp](../shaders/gather_gas.comp), [draw_gas.comp](../shaders/draw_gas.comp) | Adds up the [light of galaxies](galaxies.md#the-light-of-a-galaxy) and their dust for the pixels without a face |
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

The ground consists of *pieces*. A piece is a chunk of 64×64×64 voxels with a surface, or a part of
one, of whichever [level](loading.md#levels) its place shows. There are about 150.000 of them around
you, and about 50.000 in view when you stand on the ground. Most pixels need one to four.

So the graphics card first finds out which pieces lie behind which pixels, and only then follows rays:

1. The processor lists the columns that are in view, closest first.
2. *Placing ground* turns each of their pieces into the view of the camera. After that, the way of any
   ray through a piece is a start and two additions.
3. *Listing ground* compares every column with each area of 32×32 pixels, and then the pieces of
   those that are behind it. A piece only counts if a ray could get down to its surface: the sky above a
   hill is in no list.
4. *Rays* does the same for each tile of 8×8 pixels with the list of its area, and sorts what is left.
   Then each pixel follows its own ray through these pieces, until it has met something closer than all
   that follow.

The lists only leave out pieces that no ray of the area can meet. They never change what a pixel
shows, and a list has no greatest length: blocks of 64 pieces are chained, and if there is no
block left, the rays go through all pieces in view.

All 64 pixels of a tile look into the same piece at the same time. The graphics card therefore reads
it once for all of them.

### Rays through pieces

Within a piece, the ray is a straight line through a tree. `find_solid` in
[search.glsl](../shaders/search.glsl) follows it:

- Where a part of the tree is empty, the ray crosses it in one step: 16, 4, or a single voxel wide,
  or 2 or 4 of these at once if all of them are empty.
- Where a part is not empty, it looks at the smaller ones inside.
- The first solid voxel is what the pixel shows.

No step has a length of its own. The ray always goes exactly to where the next part begins, so it
misses nothing, however thin.

**Slabs.** Every node of the tree stores two parallel planes that enclose its part of the ground.
The ray jumps straight to where it passes between them. If it never does, it skips the node. The idea
comes from the contours in [Efficient Sparse Voxel
Octrees](https://research.nvidia.com/publication/2010-02_efficient-sparse-voxel-octrees) by Laine
and Karras.

**Bent pieces.** The planet's [grid](world.md#the-grid) is bent, but a piece of 64 voxels is so small
that a straight grid hardly differs from it. On level 0, pieces that would be off by more than 1/500 of
a voxel also store their bend. The ray then goes straight from where it really enters the piece to where
it really leaves it. Pieces are cut smaller until its way in between is off by at most 1/8 of a
voxel, or 1/4 on coarser levels, whose voxels are smaller than a pixel. That happens near the corners of the
grid, on small moons, and with voxels that are hundreds of metres wide.

**Borders.** Two pieces next to each other may disagree by a tiny part of a voxel about where they
meet. So that no ray slips through between them, each one reaches 0,02 voxels further than it is,
and 0,15 voxels on coarser levels.

The cost of a ray is O(pieces behind its tile + parts of any size crossed). How far you see, how much
is loaded, and how large the planet is do not matter to it.

## Inside the ground

While the camera is inside solid ground, a ray ignores solid voxels until it has reached
air, at least a whole leaf of 4×4×4 voxels. You therefore see out of the ground, and passing a
surface never fills the screen. A ray that goes down and is still in the ground at its lowest
point shows nothing. It would come out only on another side of the planet.

Each piece can tell by itself where a ray in it comes out of the ground: it jumps to the lower
plane of its slab, below which all is solid, and goes on through the masks of its tree from there. Pieces
of ground without any surface are not stored at all, so kilometres of rock cost nothing.

A ray that meets a single voxel from behind asks its leaf's plane, and goes on through the ground if
that faces away.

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
more rays. They begin a little before what the pixels around have met, and only look into the
pieces that their tile has listed. The five rays divide the pixel's width and its height evenly, so an
upright or level edge gets four shades between the colours on its two sides. A ray gives up after 64 steps,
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
