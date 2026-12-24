// Where the voxel face behind one pixel ends and what shows behind the next begins, worked out
// from the two faces alone.
//
// Places in the image are given in pixels from the middle of the pixel at hand. A line is given
// as (x, y, z): places with x * place.x + y * place.y + z > 0 are on its positive side.
#ifndef BORDERS_GLSL
#define BORDERS_GLSL
#include "hit.glsl"
#include "image.glsl"
#include "rays.glsl"
#include "world.glsl"

// What surrounds the middle of a pixel, as if the planet were flat there up to the camera: right at
// the face that the pixel shows, and good enough for the pixels next to it. Cells are full-size
// voxels, counted on a face of the cube.
struct Scene {
    ivec3 cell;              // The one that places count from.
    vec3 eye;                // Where the camera would be.
    vec2 pixel;              // The middle of the pixel,
    vec3 ray;                // and its ray, which reaches one metre deep.
    // From one pixel's ray to the next, to the right and downwards.
    vec3 step_right;
    vec3 step_down;
};
// The cell of a stored hit on its face of the cube.
ivec3 cell_of(uvec4 stored)
{
    return frame.placed.at[stored.x].origin + hit_cell(stored);
}
// For a stored hit on a face of a full-size voxel. O(1).
Scene scene_around(ivec2 pixel, uvec4 stored)
{
    vec2 middle = vec2(pixel) + 0.5;
    Placed piece = frame.placed.at[stored.x];
    View view = view_of(piece, middle, hit_distance(stored) / length(ray_through(middle)));
    ivec3 inside = hit_cell(stored);
    return Scene(piece.origin + inside, view.eye - vec3(inside), middle, view.way, view.right, view.down);
}

// A face of a full-size voxel.
struct Face {
    ivec3 cell;
    int axis;
    vec3 ray;                // Through the middle of the pixel that shows it.
    float side;              // Its place along `axis`, counted from the camera.
    uvec4 stored;
};

// A side of a cell along an axis, counted from the camera.
float cell_side(Scene scene, ivec3 cell, int axis, bool is_upper)
{
    return float(cell[axis] + (is_upper ? 1 : 0) - scene.cell[axis]) - scene.eye[axis];
}
// Whether a stored hit is on a face of a full-size voxel, and another as well, on the same face of
// the cube.
bool is_face(uvec4 stored)
{
    return is_hit(stored) && hit_level(stored) == 0;
}
bool are_faces(uvec4 stored, uvec4 next)
{
    return is_face(stored) && is_hit(next) && hit_kind(stored) == hit_kind(next);
}
Face face_at(Scene scene, ivec2 pixel, uvec4 stored)
{
    Face face;
    face.cell = cell_of(stored);
    face.axis = hit_axis(stored);
    vec2 step = vec2(pixel) + 0.5 - scene.pixel;
    face.ray = scene.ray + step.x * scene.step_right + step.y * scene.step_down;
    face.side = cell_side(scene, face.cell, face.axis, face.ray[face.axis] < 0.0);
    face.stored = stored;
    return face;
}
// How many times as long as `ray` the way to the plane of a face is: endless if there is none.
float plane_depth(Face face, vec3 ray)
{
    float depth = face.side / ray[face.axis];
    return depth > 0.0 ? depth : endless;
}
// In how many cells from a face's own a ray passes its plane.
ivec3 cells_beside(Scene scene, Face face, vec3 ray)
{
    vec3 beside = scene.eye + ray * plane_depth(face, ray);
    ivec3 cells = scene.cell + ivec3(floor(beside)) - face.cell;
    cells[face.axis] = 0;
    return cells;
}

// Whether a wall can join what two pixels show, going by their colours and stored hits: faces of
// full-size voxels that look the same way, one behind the other. O(1).
bool can_have_wall(vec4 colour, uvec4 stored, vec4 next_colour, uvec4 next)
{
    int axis = hit_axis(stored);
    return colour.a > 0.0 && next_colour.a > 0.0 && are_faces(stored, next)
        && axis == hit_axis(next) && is_hit_upper(stored) == is_hit_upper(next)
        && cell_of(stored)[axis] != cell_of(next)[axis];
}
// Whether that wall can be seen. It can be too thin for a ray to have met it. O(1).
bool is_wall_visible(Scene scene, Face face, Face next)
{
    bool is_front = plane_depth(face, next.ray) < plane_depth(next, next.ray);
    Face front = is_front ? face : next;
    vec3 back_ray = is_front ? next.ray : face.ray;
    // The wall looks towards where the ray to the back face passes the front one.
    return plane_depth(front, back_ray) < endless
        && any(lessThan(vec3(cells_beside(scene, front, back_ray)) * back_ray, vec3(0.0)));
}

struct Border {
    vec3 line;               // The pixel's own face is on its positive side.
    // Between the line and what the next pixel shows, there can be a wall that no ray has met.
    bool has_wall;
    vec3 wall_end;           // The wall is on the positive side.
    uvec4 wall;              // As a hit.
};
const int no_border = 0;
const int clear_border = 1;
// Something else lies between the two faces, and only a ray can tell what.
const int unclear_border = 2;

// The straight edge at `side` along one axis and at `other_side` along another, as the line that
// it is in the image. The middle of the pixel is on the positive side.
vec3 edge_line(Scene scene, vec3 ray, int axis, float side, int other_axis, float other_side)
{
    vec3 right = scene.step_right;
    vec3 down = scene.step_down;
    vec3 line = vec3(right[other_axis], down[other_axis], ray[other_axis]) * side
        - vec3(right[axis], down[axis], ray[axis]) * other_side;
    return line.z < 0.0 ? -line : line;
}
// How far inside of a line a place is, in units that depend on the line.
float inside_line(vec3 line, vec2 place)
{
    return dot(line, vec3(place, 1.0));
}

// The border between a pixel's face and that of the next, which is `step` away. O(1).
int border_between(Scene scene, Face face, Face next, ivec2 step, out Border border)
{
    border.has_wall = false;
    // Whether the plane of each face would hide the other face if it went on.
    bool hides = plane_depth(face, next.ray) < plane_depth(next, next.ray);
    bool is_hidden = plane_depth(next, face.ray) < plane_depth(face, face.ray);
    bool is_same_plane = face.axis == next.axis && face.side == next.side;
    if (hides == is_hidden && !is_same_plane) {
        if (face.axis == next.axis) {
            return unclear_border;
        }
        // Both end where their planes meet: at an edge of one voxel, or in a hollow, where the
        // cells in front of them are the same. Pixels next to each other can show cells that are
        // a few apart along the edge.
        ivec3 apart = face.cell - next.cell;
        if (!hides) {
            apart[face.axis] -= face.ray[face.axis] > 0.0 ? 1 : -1;
            apart[next.axis] += next.ray[next.axis] > 0.0 ? 1 : -1;
        }
        ivec3 greatest = ivec3(1);
        greatest[3 - face.axis - next.axis] = 3;
        border.line = edge_line(scene, face.ray, face.axis, face.side, next.axis, next.side);
        return inside_line(border.line, vec2(step)) < 0.0
            && all(lessThanEqual(abs(apart), greatest)) ? clear_border : unclear_border;
    }

    // The front face ends at a side of its cell. Which one follows from where the ray to the
    // back face passes it.
    Face front = is_hidden ? next : face;
    Face back = is_hidden ? face : next;
    ivec3 beside = cells_beside(scene, front, back.ray);
    int cells = abs(beside.x) + abs(beside.y) + abs(beside.z);
    if (is_same_plane ? cells == 0 : cells != 1) {
        return is_same_plane ? no_border : unclear_border;
    }
    // Of two sides, the one that is nearer to the pixel.
    float nearest = endless;
    int across = 0;
    float side = 0.0;
    for (int axis = 0; axis < 3; ++axis) {
        if (beside[axis] != 0) {
            float this_side = cell_side(scene, front.cell, axis, beside[axis] > 0);
            vec3 line = edge_line(scene, face.ray, front.axis, front.side, axis, this_side);
            float way = line.z / max(line.z - inside_line(line, vec2(step)), 1e-9);
            if (way < nearest) {
                nearest = way;
                across = axis;
                side = this_side;
                border.line = line;
            }
        }
    }
    if (inside_line(border.line, vec2(step)) >= 0.0) {
        return unclear_border;
    }
    if (is_same_plane || float(beside[across]) * back.ray[across] >= 0.0) {
        return clear_border;
    }
    // The wall under the edge can be seen. It is one voxel high if the back face is the ground
    // below it.
    if (back.axis != front.axis || abs(back.cell[front.axis] - front.cell[front.axis]) != 1) {
        return unclear_border;
    }
    border.has_wall = true;
    border.wall = front.stored;
    border.wall.y = packed_face(hit_cell(front.stored), across, beside[across] > 0, hit_kind(front.stored));
    vec3 foot = edge_line(scene, face.ray, back.axis, back.side, across, side);
    if (is_hidden) {
        // The wall stands between this face and the edge of the front one.
        border.wall_end = border.line;
        border.line = foot;
    } else {
        border.wall_end = inside_line(foot, vec2(step)) > 0.0 ? -foot : foot;
    }
    return clear_border;
}
#endif
