// What a pixel shows of the voxels its ray hit.

struct Sample {
    vec3 colour;
    float sharpness;         // As in `colours`.
};
Sample sample_of(Hit hit, vec3 direction)
{
    Sample pixel = Sample(vec3(0.0), 0.0);
    if (hit.found) {
        pixel.colour = surface_colour(hit, direction, pixel.sharpness);
    }
    return pixel;
}
