# Light

Every full-size voxel face has one flat brightness. This is a choice of style: light
belongs to voxels, not to pixels. The brightness of a face is the product of three parts:

```text
material × (direct light + indirect light × openness) × contact
```

## Material

The base colour is pure white. Each voxel is up to 15 % darker, by an amount that is random
but fixed for its place in the world. [material.glsl](../shaders/material.glsl) holds both.

## Direct and indirect light

Direct light comes from a fixed direction. It depends only on the side a face looks to,
never on what stands around it.

Indirect light comes from all around. It is weaker where the surroundings block it, so
caves and hollows are darker while a sunlit wall next to them keeps its full brightness.

| Face looks to | Direct | Indirect |
| --- | --- | --- |
| up | 0,30 | 0,35 |
| down | 0 | 0,14 |
| +x | 0 | 0,24 |
| -x | 0,28 | 0,24 |
| +z | 0 | 0,18 |
| -z | 0,58 | 0,18 |

Nothing casts a shadow yet.

## Openness

Openness is the share of the indirect light that reaches a place. It is 1 on flat ground,
less in a hollow, and slightly more on a ridge.

Around any point on a flat surface, exactly half of the space is solid, whichever way the
surface leans. More than half means a hollow, and less means a ridge. The game keeps
fourteen nested cubes around the camera, each with 128³ measurements of how much of a small
space is solid. The finest measures every quarter of a metre over a width of 32 metres, and
the coarsest every 2 kilometres over a width of 262. A pixel looks up one value in each cube
that reaches it and combines them.

This fits a voxel world better than the usual methods:

- **It reads the voxels themselves.** A cave you dig is dark, and a wall you build darkens
  its foot. Nothing depends on the ground being a landscape.
- **It ignores what is on the screen.** Darkness does not change when you turn around, as it
  does with screen-space ambient occlusion.
- **It costs little.** Only what the camera's movement or an edit has changed is measured
  again, in blocks of 8³ and at most 256 blocks per frame. When you stand still it costs
  only the lookups.
- **It shows no borders.** On average each cube adds nothing, so no ring is visible where
  one ends.

Openness never falls below 0,25, so deep caves do not turn black.

## Contact

Eight voxels surround the space in front of a face. Each solid one darkens the whole face by
5 %. This separates single voxels from each other where they form steps and corners.

## Voxels smaller than a pixel

Far away, one pixel covers many faces. Picking one of them would make the image flicker, and
regular steps would turn into stripes. The pixel therefore gets the average light of the
faces it covers.

The voxels themselves are always stored one by one. In addition, each leaf stores the plane
that its voxels round off. That is enough to work out how full-size
voxels would form steps along it, which sides of them you see, and how much of the pixel each
side fills. [shading.glsl](../shaders/shading.glsl) does it in three ways:

| Voxel width on screen | Function | Method |
| --- | --- | --- |
| over 3,5 pixels | `face_light` | The face itself |
| 1,1 to 2,5 pixels | `stepped_light` | Eight short rays through the steps along the plane |
| under 0,8 pixels | `plane_light` | A formula for the average of all steps |

The grain of the voxels is averaged over the pixel in the same way, and it evens out as more
voxels share a pixel.

Between these widths, two methods are mixed. On ground seen at a very flat angle, the formula
also takes the place of the short rays. The width is always that of a full-size voxel, and no
method but the first knows which level a ray ended in. Voxels of 128 metres are therefore lit as
the full-size voxels they stand for.

The edge of a hill is thinner than any pixel far away, but the coarse voxels there are not. A
ray that meets such a voxel on the slope behind the edge gets the light of a slope that rises
towards you just as steeply. Without this, distant ridges would be lined with bright dots.
