# Light

Every full-size voxel face has one flat brightness. This is a choice of style: light
belongs to voxels, not to pixels. The brightness of a face is the product of three parts:

```text
material × (direct light + indirect light × openness) × contact
```

## Material

The base colour is pure white. Each full-size voxel is up to 15 % darker, by an amount that is
random but always the same for the same voxel. This is its *grain*.
[material.glsl](../shaders/material.glsl) holds both.

## Direct and indirect light

Direct light comes from the [star](space.md#stars-and-their-planets), the sun of all bodies around
it. It is white, whatever colour the star itself has. The star stands still, in the same direction
from everywhere on a planet, and is equally strong on all of them. The planet therefore has a day
side and a night side, and around it you pass from one to the other. A face gets 0,71 times the
cosine of the angle between the way it looks and the way to the sun, and nothing if it looks away
from it. This never depends on what stands around the face: nothing casts a shadow except the
planet, whose horizon takes the light away while the sun sinks from 1,7° above it to 0,6° below.

Indirect light comes from all around, by day and by night. It is weaker where the surroundings
block it, so caves and hollows are darker while a sunlit wall next to them keeps its full
brightness. A face that looks up gets 0,35 and one that looks down 0,14. Sides get between 0,26,
where the sun is at a right angle to them, and 0,14, where they look straight at it or away from it.

An example is a sun that stands 45° above the horizon, straight in the south:

| Face looks to | Direct | Indirect |
| --- | --- | --- |
| up | 0,50 | 0,35 |
| down | 0 | 0,14 |
| the north | 0 | 0,20 |
| the south | 0,50 | 0,20 |
| the east or the west | 0 | 0,26 |

A face that looks up from open, flat ground there gets up to 0,85, where 1 is the brightest white,
and one by night 0,35. The numbers are in [lighting.glsl](../shaders/lighting.glsl).

## Openness

Openness is the share of the indirect light that reaches a place. It is 1 on flat ground,
less in a hollow, and slightly more on a ridge.

Around any point on a flat surface, exactly half of the space is solid, whichever way the
surface leans. More than half means a hollow, and less means a ridge. The game keeps
fourteen nested cubes around the camera, each with 128³ measurements of how much of a small
space is solid. The finest measures every quarter of a metre over a width of 32 metres, and
the coarsest every 2 kilometres over a width of 262. A pixel looks up one value in each cube
that reaches it and combines them:

```text
openness = e^(-0,45 × sum over the cubes of (2 × solid share - 1)), kept between 0,25 and 1,3
```

A cube whose surroundings are exactly half solid adds nothing to the sum. The lower bound keeps
deep caves from turning black. All light on a full-size face uses the openness of a single point
in its middle, so a face never shows a gradient.

A measurement counts the solid voxels of the leaves in its small cube. Next to generated ground it
takes the share below the leaf's [plane](loading.md#how-a-sector-is-stored) instead, which has no
steps. It is then blurred with its 26 neighbours. Cubes for wide surroundings count the voxels of
coarser levels, so each measurement adds up at most 64 leaves.

This fits a voxel world better than the usual methods:

- **It reads the voxels themselves.** A dug cave is dark, and a built wall darkens its
  foot. Nothing depends on the ground being a landscape.
- **It ignores what is on the screen.** Darkness does not change when you turn around, as it
  does with screen-space ambient occlusion.
- **It costs little.** Only what the camera's movement or an edit has changed is measured
  again, in blocks of 8³ and at most 256 blocks per frame. Blocks that no pixel needs yet take at
  most 32 of these places, so moving never makes one frame much longer than the others. When you
  stand still it costs only the lookups.
- **It shows no borders.** On average each cube adds nothing, and each fades out over the outer
  30 % of its reach, so no ring is visible where one ends.

A lookup costs O(openness cubes), which are 14. Measuring costs O(blocks that changed · 8³ · 64
leaves). [openness.rs](../src/openness.rs) decides which blocks to measure: blocks that hold
nothing yet before those with an edit, the finest cube first, and in each cube the nearest first.

## Contact

Eight voxels surround the space in front of a face. Each solid one darkens the whole face by
5 %, so contact lies between 1 and 0,6. This separates single voxels from each other where they
form steps and corners.

## Voxels smaller than a pixel

Far away, one pixel covers many faces. Picking one of them would make the image flicker, and
regular steps would turn into stripes. The pixel therefore gets the average light of the
faces it covers.

The voxels themselves are always stored one by one. In addition, each leaf stores the plane
that its voxels round off. That is enough to work out how full-size voxels would form steps
along it, which sides of them you see, and how much of the pixel each side fills.
[shading.glsl](../shaders/shading.glsl) does it in four ways:

| Voxel width on screen | Function | Method |
| --- | --- | --- |
| over 3,5 pixels | `face_light` | The face itself |
| 1,1 to 2,5 pixels | `stepped_light` | Eight short rays through the steps along the plane |
| under 0,8 pixels | `plane_light` | A formula for the average of all steps |
| under 0,8 pixels, on [rough](#ground-rougher-than-its-voxels-show) planes | `rough_light` | The average of 16 slopes |

Between these widths, two methods are mixed. On ground seen at a very flat angle, the formula
also takes the place of the short rays. The width is always that of a full-size voxel. Voxels of
128 metres are therefore lit as the full-size voxels they stand for.

The grain is averaged over the pixel as well. Four voxels stand for all that the pixel covers, and
their difference from the mean shrinks as more voxels share the pixel. Beyond 256 voxels only the
mean remains.

| Method | Cost for one pixel |
| --- | --- |
| `face_light` | O(1), with at most 4 leaves to read |
| `stepped_light` | O(8 rays · voxels between the highest and the lowest step), at most 32 |
| `plane_light` | O(steps under the pixel), at most 6 |
| `rough_light` | O(slopes), which are 16 |

The edge of a hill is thinner than any pixel far away, but the coarse voxels there are not. A
ray that meets such a voxel on the slope behind the edge gets the light of a slope that rises
towards you just as steeply. Without this, distant ridges would be lined with bright dots.

## Ground rougher than its voxels show

Where voxels are many metres wide, the ground has hills that they cannot show. On steeper ground
more of what you see are the sides of full-size voxels, which get other light than their tops. The
average light of hills is therefore not that of the plane through them, and without its hills the
ground would change its brightness wherever one level ends and the next begins.

The plane of a leaf therefore also stores how *rough* the ground is: how far its slopes are spread
around those that it does show. The [terrain](world.md#terrain) knows this from which layers a level leaves out.
`relief_light` in [relief.glsl](../shaders/relief.glsl) averages the light of 16 slopes that are
spread as far, four along x times four along z. Each counts as much as you see of it, so slopes that
face you count more, and those hidden behind a hill count nothing. The 16 have the same mean, the
same mean size, and the same mean square as all slopes of such ground. Their average is mostly
within 0,5 % of that of all where you look down by 45° or more, and within 1 % at 20°.

Planes on levels 0 to 5 have no roughness. The smooth ball beyond the last level has that of the
whole planet, so it is as bright as the voxels next to it. Its slopes lie along the grid as well,
which `grid_way` in [sky.glsl](../shaders/sky.glsl) finds for each place.

A pixel far away may also cover several hills that its voxels do show, while its ray meets only one
of them. `rough_light` moves the slope towards the mean of all hills by the share of them that the
pixel covers, and adds what the slope loses to the roughness. This keeps the image calm without
changing its mean.

On these levels a leaf also stores the slopes of its four quarters of 2×2 columns. Next to finer
voxels a pixel shows the slope of its quarter, and towards the distance where coarser ones begin more
and more that of the whole leaf. The finer level has a leaf where the coarser one has a quarter, and both take
the slope from the same heights, so they nearly agree on either side of a border. What is left can
still be measured where a square changes its level.

[Openness](#openness) sees only hills that the voxels show. Its cubes end 131 kilometres away, and
far away only the wide ones reach the ground. They measure over kilometres, where hills that a
level leaves out are too small to matter, so nothing counts twice.
