// What a pixel shows of the voxels its ray hit.

struct Sample {
    vec3 colour;
    float sharpness;         // As in `colours`.
    float depth;             // As in `depths`.
};
Sample sample_of(Hit hit, vec3 direction)
{
    Sample pixel = Sample(vec3(0.0), 0.0, sky_depth);
    if (hit.found) {
        pixel.depth = hit.t;
        pixel.colour = surface_colour(hit, direction, pixel.sharpness);
    }
    return pixel;
}
