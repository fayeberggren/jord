// Finds the first voxel along a view ray.
//
// The ray's curve is followed as straight lines short enough to stay within an eighth of a
// voxel of it. Each level is searched from where the ray leaves the next finer one.
#ifndef TRACE_GLSL
#define TRACE_GLSL
#include "hit.glsl"
#include "rays.glsl"
#include "search.glsl"
#include "world.glsl"

// No ray needs more lines than this to cross a level.
const int line_limit = 128;
// How far a line may lead from a ray that the grid bends.
const float ray_pixels = 1.0 / 7.0;

// The part of a view ray through a level, from some place on, that is as good as straight.
struct Stretch {
    Line line;
    float end;               // Metres along it. Not positive outside the level's box.
    bool is_last;            // It ends where the ray leaves the box.
    Reached next;            // Where it would end without the box.
};
// `pixels` is how far it may lead from the ray where only the grid bends that.
Stretch stretch_at(Level level, vec3 direction, Reached from, float pixels)
{
    Stretch stretch;
    float length = chord_from(level, direction, from, true, pixels);
    stretch.next = reached_after(direction, from.t + length);
    vec3 way = stretch.next.position - from.position;
    stretch.line = make_line(level, from.position, way / (length * level.voxel));
    float leave = box_crossing(stretch.line, level.minimum, level.maximum).y;
    stretch.end = min(leave, length);
    stretch.is_last = leave <= length;
    return stretch;
}
// Where the ray has got to some metres along a stretch.
Reached along_stretch(vec3 direction, Level level, Reached from, Stretch stretch, float way)
{
    vec3 position = from.position + stretch.line.velocity * level.voxel * way;
    return corrected(direction, from.t + way, position);
}
Reached end_of(vec3 direction, Level level, Reached from, Stretch stretch)
{
    return stretch.is_last ? along_stretch(direction, level, from, stretch, stretch.end)
        : stretch.next;
}

// Finds the first voxel that is visible along a view ray between two distances from the
// camera, in metres. None lies closer than `start`. While the camera is in solid ground,
// voxels stay invisible until the ray has reached air. Finds nothing if that takes more steps
// than are left, of which it keeps count. O(children of any size crossed).
Hit trace(vec3 direction, float start, float limit, inout uint steps_left)
{
    start = max(start, way_through_space(direction, 0.0));
    limit = min(limit, frame.range);
    bool starts_inside = results.is_camera_inside != 0u;
    if (start >= limit) {
        return no_hit(starts_inside);
    }
    Walk walk;
    Reached place = reached_after(direction, start);
    walk.is_inside = starts_inside && (start == 0.0 || is_solid_at(place.position));
    walk.steps_left = steps_left;
    float lowest_point = -direction.y * frame.distance;
    // How deep the ray is when it leaves the largest box.
    float last_height = walk.is_inside ? ray_path(direction, frame.range).y : 0.0;
    for (int index = int(frame.first_level); index < int(frame.end_level); ++index) {
        if (frame.levels[index].loaded == 0u) {
            continue;
        }
        Level level = frame.levels[index];
        [[dont_unroll]] for (int i = 0; i < line_limit; ++i) {
            if (place.t >= limit || walk.steps_left == 0u) {
                return no_hit(walk.is_inside);
            }
            Stretch stretch = stretch_at(level, direction, place, ray_pixels);
            // Rays only ever bend upwards. Beyond its lowest point, a ray would only come out
            // of the ground where the planet curves away from it, up to hundreds of kilometres
            // away.
            float height = place.position.y;
            bool is_over = walk.is_inside
                ? max(height, last_height) < level.bedrock || direction.y < 0.0 && place.t > lowest_point
                : height > level.summit && stretch.line.velocity.y >= 0.0;
            if (is_over) {
                return no_hit(walk.is_inside);
            }
            if (stretch.end <= 0.0) {
                break;
            }
            Find find;
            bool is_found = search(false, single_ray, index, level, stretch.line, 0.0,
                stretch.end, starts_inside, walk, find);
            steps_left = walk.steps_left;
            if (is_found) {
                float t = along_stretch(direction, level, place, stretch, find.entry).t;
                bool is_upper = stretch.line.velocity[find.axis] < 0.0;
                return make_hit(index, find.cell, find.axis, is_upper, t, find.plane, direction);
            }
            place = end_of(direction, level, place, stretch);
            if (stretch.is_last) {
                break;
            }
        }
    }
    return no_hit(walk.is_inside);
}

#endif
