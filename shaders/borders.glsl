// What lies between the voxel faces behind two neighbouring pixels, worked out from the faces
// alone.
#ifndef BORDERS_GLSL
#define BORDERS_GLSL
#include "hit.glsl"
#include "rays.glsl"
#include "world.glsl"

// A face of a full-size voxel, so close that the planet is flat between it and the camera.
struct Face {
    ivec3 cell;
    int axis;
    vec3 ray;                // Through the middle of the pixel that shows it.
    float side;              // Its place along `axis`, relative to the camera in metres.
};

// A side of a cell along an axis, relative to the camera in metres.
float cell_side(ivec3 cell, int axis, bool is_upper)
{
    Level level = frame.levels[0];
    return (float(cell[axis] + (is_upper ? 1 : 0) - level.camera_cell[axis])
        - level.camera_fraction[axis]) * voxel_edge;
}
// Whether a stored hit is on a face of a full-size voxel.
bool is_face(uvec4 stored)
{
    return is_hit(stored) && hit_level(stored) == 0;
}
Face face_at(ivec2 pixel, uvec4 stored)
{
    Face face;
    face.cell = hit_cell(stored);
    face.axis = hit_axis(stored);
    face.ray = ray_through(vec2(pixel) + 0.5);
    face.side = cell_side(face.cell, face.axis, face.ray[face.axis] < 0.0);
    return face;
}
// How many times as long as `ray` the way to the plane of a face is: endless if there is none.
float plane_depth(Face face, vec3 ray)
{
    float depth = face.side / ray[face.axis];
    return depth > 0.0 ? depth : endless;
}
// In how many cells from a face's own a ray passes its plane.
ivec3 cells_beside(Face face, vec3 ray)
{
    Level level = frame.levels[0];
    vec3 beside = ray * plane_depth(face, ray) / voxel_edge + level.camera_fraction;
    ivec3 cells = level.camera_cell + ivec3(floor(beside)) - face.cell;
    cells[face.axis] = 0;
    return cells;
}

// Whether a wall can be seen that joins two faces which look the same way, one behind the other.
// It can be too thin for a ray to have met it. O(1).
bool is_wall_visible(Face face, Face next)
{
    if (face.axis != next.axis || face.side == next.side) {
        return false;
    }
    bool is_front = plane_depth(face, next.ray) < plane_depth(next, next.ray);
    Face front = is_front ? face : next;
    vec3 back_ray = is_front ? next.ray : face.ray;
    // The wall looks towards where the ray to the back face passes the front one.
    return plane_depth(front, back_ray) < endless
        && any(lessThan(vec3(cells_beside(front, back_ray)) * back_ray, vec3(0.0)));
}
#endif
