// What a pixel shows of the voxels its ray hit.

struct Sample {
    vec3 colour;
    float depth;             // As in `depths`.
};
Sample sample_of(Hit hit, vec3 direction)
{
    if (!hit.found) {
        return Sample(vec3(0.0), sky_depth);
    }
    bool is_sharp;
    vec3 colour = surface_colour(hit, direction, is_sharp);
    return Sample(colour, is_sharp ? -hit.t : hit.t);
}
