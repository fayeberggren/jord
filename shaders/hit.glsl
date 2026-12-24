// What a view ray hit first: the face of a voxel.
#ifndef HIT_GLSL
#define HIT_GLSL
#include "image.glsl"
#include "rays.glsl"
#include "search.glsl"
#include "trace.glsl"
#include "world.glsl"

// What the ray through each pixel's centre hit, in 16 bytes: the number of the piece; the cell
// there, the axis of the voxel's face and whether that looks along it, and the kind of the piece;
// metres along the ray; and the word offset of the leaf's plane, or zero. All zero for the sky, and only the lowest
// bit of the second word for a ray that ends in solid ground.
layout(set = 0, binding = 1, rgba32ui) uniform uimage2D hits;

// Whether any pixel of a tile shows no voxel: one or zero.
layout(set = 0, binding = 12, r32ui) uniform uimage2D open_tiles;
// Whether any tile between two pixels does. O(tiles).
bool shows_sky(ivec2 first, ivec2 last)
{
    for (int y = first.y / tile; y <= last.y / tile; ++y) {
        for (int x = first.x / tile; x <= last.x / tile; ++x) {
            if (imageLoad(open_tiles, ivec2(x, y)).x != 0u) {
                return true;
            }
        }
    }
    return false;
}

uint packed_face(ivec3 cell, int axis, bool is_upper, uint kind)
{
    return uint(cell.x | cell.y << 6 | cell.z << 12 | axis << 18) | uint(is_upper) << 20
        | (kind & 255u) << 21 | 1u << 31;
}
// Of a ray that reaches one metre deep.
uvec4 packed_hit(Trail trail, vec3 ray, bool starts_inside)
{
    if (!trail.is_found || is_buried(trail, ray, starts_inside)) {
        return uvec4(0u, is_buried(trail, ray, starts_inside) ? 1u : 0u, 0u, 0u);
    }
    uint kind = frame.placed.at[trail.piece].kind;
    return uvec4(trail.piece,
        packed_face(trail.meeting.cell, trail.meeting.axis, trail.is_upper, kind),
        floatBitsToUint(trail.depth * length(ray)), trail.meeting.plane);
}
bool is_hit(uvec4 stored)
{
    return stored.y >> 31 != 0u;
}
uint hit_kind(uvec4 stored)
{
    return stored.y >> 21 & 255u;
}
int hit_level(uvec4 stored)
{
    return kind_level(hit_kind(stored));
}
// In its chunk.
ivec3 hit_cell(uvec4 stored)
{
    return ivec3(stored.y, stored.y >> 6, stored.y >> 12) & chunk_edge - 1;
}
int hit_axis(uvec4 stored)
{
    return int(stored.y >> 18 & 3u);
}
bool is_hit_upper(uvec4 stored)
{
    return (stored.y >> 20 & 1u) != 0u;
}
float hit_distance(uvec4 stored)
{
    return is_hit(stored) ? uintBitsToFloat(stored.z) : endless;
}

// How a ray and the pixels beside it lie at a face in a piece: ways are in cells for each metre of
// depth, and the camera is where it would be if the grid went on without a bend from there.
struct View {
    vec3 eye;                // In the chunk.
    vec3 way;                // Of the ray.
    vec3 right;              // What one pixel to the right adds to it,
    vec3 down;               // and one further down.
};
View view_of(Placed piece, vec2 pixel, float depth)
{
    vec2 place = pixel - 0.5 * frame.image;
    View view = View(piece.eye, way_in(piece, place), piece.right, piece.down);
    if ((piece.kind & is_bent) != 0u) {
        Bend bend = bend_of(piece);
        vec3 middle = middle_of(piece);
        vec3 way = view.eye + view.way * depth - middle;
        vec3 there = middle + bent(bend, way);
        view.way = bent_step(bend, way, view.way);
        view.right = bent_step(bend, way, view.right);
        view.down = bent_step(bend, way, view.down);
        view.eye = there - view.way * depth;
    }
    return view;
}

struct Hit {
    bool is_found;
    bool is_buried;          // Nothing was found because the ray ends in solid ground.
    uint piece;
    uint kind;
    int level;
    ivec3 inside;            // The cell in its chunk,
    ivec3 cell;              // and on its face of the cube.
    int axis;                // Of the voxel's face.
    bool is_upper;           // That looks along the axis, not against it.
    uint plane;              // Word offset of the leaf's plane in the tree, or zero.
    float depth;             // Metres along the camera's `forward`.
    vec3 position;           // Inside the cell, 0 to 1.
    // In full-size voxels for each metre of depth, as in `View`.
    vec3 way;
    vec3 right;
    vec3 down;
    int eye;                 // Where the map shows its face.
    vec3 to_sun;             // How far it leads the way that each face of the voxels there looks.
    float crowding;          // As in `Pose`.
    float steepness;
};

// Which `Eye` belongs to a face where a ray meets it. O(1).
int eye_on(uint face, vec3 ray)
{
    int first = int(face) * face_eyes;
    int eye = first;
    [[unroll]] for (int i = 1; i < face_eyes; ++i) {
        eye = dot(frame.eyes[first + i].side, ray) > 0.0 ? first + i : eye;
    }
    return eye;
}

Hit no_hit(bool is_buried)
{
    return Hit(false, is_buried, 0u, 0u, 0, ivec3(0), ivec3(0), 0, false, 0u, endless, vec3(0.0),
        vec3(0.0), vec3(0.0), vec3(0.0), 0, vec3(0.0), 0.0, 0.0);
}
// Of a face as `packed_face` stores it, that the ray through a place in the image meets.
Hit make_hit(uint index, uint packed, uint plane, vec2 pixel, float depth)
{
    uvec4 stored = uvec4(index, packed, 0u, plane);
    Placed piece = frame.placed.at[index];
    Pose pose = Poses(piece.pose).at[0];
    Hit hit;
    hit.is_found = true;
    hit.is_buried = false;
    hit.piece = index;
    hit.kind = piece.kind;
    hit.level = hit_level(stored);
    hit.inside = hit_cell(stored);
    hit.cell = piece.origin + hit.inside;
    hit.axis = hit_axis(stored);
    hit.is_upper = is_hit_upper(stored);
    hit.plane = plane;
    hit.depth = depth;
    View view = view_of(piece, pixel, depth);
    vec3 place = view.eye + view.way * depth;
    hit.position = clamp(place - vec3(hit.inside), 0.0, 1.0);
    hit.position[hit.axis] = hit.is_upper ? 1.0 : 0.0;
    float voxel = float(1 << hit.level);
    hit.way = view.way * voxel;
    hit.right = view.right * voxel;
    hit.down = view.down * voxel;
    vec3 ray = ray_through(pixel);
    hit.eye = eye_on(kind_face(hit.kind), ray);
    // Upwards is a little different there from the middle of the piece.
    vec3 up = normalize(frame.camera + ray * depth);
    vec3 x = normalize(pose.face_x - up * dot(pose.face_x, up));
    vec3 z = cross(x, up);
    float turn = dot(pose.twist, (place - middle_of(piece)).xz);
    x = normalize(x + turn * z);
    hit.to_sun = vec3(dot(x, frame.sun), dot(up, frame.sun), dot(cross(x, up), frame.sun));
    hit.crowding = pose.crowding;
    hit.steepness = pose.steepness;
    return hit;
}
Hit unpacked_hit(uvec4 stored, vec2 pixel)
{
    return is_hit(stored)
        ? make_hit(stored.x, stored.y, stored.w, pixel, hit_distance(stored) / length(ray_through(pixel)))
        : no_hit(stored.y != 0u);
}

// The plane that the voxel approximates, if any.
Plane hit_plane(Hit hit)
{
    if (hit.plane == 0u) {
        return Plane(vec3(0.0), 0.0, 0.0);
    }
    return read_plane(Words(frame.placed.at[hit.piece].tree), hit.plane);
}
// The voxel, for `grain`, or the lowest one of a coarse one.
ivec3 world_voxel(Hit hit)
{
    return hit.cell << hit.level;
}
#endif
