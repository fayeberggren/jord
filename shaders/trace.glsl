// Finds the first voxel along the ray through a place in the image, from the lists of the pieces of
// ground that may be on it.
//
// While the camera is in solid ground, voxels stay invisible until the ray has reached air. Pieces
// tell by themselves which of their parts are in the ground. A ray that has come out and met nothing
// since is in the air, whatever they say: where it gets into a piece, it may already be under the
// surface.
#ifndef TRACE_GLSL
#define TRACE_GLSL
#include "pieces.glsl"
#include "search.glsl"
#include "world.glsl"

// What a ray has met so far.
struct Trail {
    float depth;             // Nothing is looked for beyond that.
    bool is_found;
    uint piece;
    Meeting meeting;
    bool is_upper;           // The face looks along its axis, not against it.
    float outside;           // The first depth at which it is known to be in the air,
    float since;             // and the one from which on it has not been in the ground again.
};
Trail new_trail(float depth)
{
    return Trail(depth, false, 0u, Meeting(0.0, ivec3(0), 0, 0u), false, endless, endless);
}

// Whether the surface of a leaf faces the way that a line goes.
bool faces_away(Placed piece, Line line, uint plane)
{
    return plane != 0u && dot(read_plane(Words(piece.tree), plane).normal, line.way) > 0.0;
}

// The leaf around a cell of a chunk: its cells and the word offset of its plane, or zero.
uvec2 leaf_around(Placed piece, ivec3 cell, out uint plane)
{
    Place place = Place(piece.tree, Contents(piece.occupied, piece.mixed), piece.children, 4);
    descend(place, cell);
    uint child = child_index(cell, 2);
    plane = place.shift == 2 && has_bit(place.contents.mixed, child)
        ? place.children + rank(place.contents.mixed, child) + count_bits(place.contents.mixed) : 0u;
    return leaf_at(place, cell);
}
// Whether a line is in solid ground at some depth in a piece, where it is in a cell. The steps of a
// surface do not count as such, but only what lies below its plane.
bool is_in_ground(Placed piece, Line line, float depth, ivec3 cell)
{
    uint offset;
    uvec2 leaf = leaf_around(piece, cell, offset);
    if (offset != 0u) {
        Plane plane = read_plane(Words(piece.tree), offset);
        if (plane.normal != vec3(0.0)) {
            vec3 position = line.start + line.way * depth;
            return dot(plane.normal, position - vec3((cell & ~3) + 2)) < plane.distance;
        }
    }
    return has_bit(leaf, child_index(cell, 0));
}
// Whether there is only air in a cell right beside a piece: in its chunk, where nothing else may
// tell, or in the whole leaf there in a chunk beside it. That goes by the finest level from the
// piece's own on that is loaded there. O(levels).
bool is_air(Placed piece, ivec3 cell)
{
    if (all(equal(cell & -chunk_edge, ivec3(0)))) {
        uint plane;
        return !has_bit(leaf_around(piece, cell, plane), child_index(cell, 0));
    }
    uint face = kind_face(piece.kind);
    int level = kind_level(piece.kind);
    cell += piece.origin;
    go_beside(face, level, cell);
    [[dont_unroll]] for (; level < level_count; ++level, cell >>= 1) {
        uint64_t column = column_at(face, level, cell.xz >> sector_shift);
        if (column != 0ul) {
            return leaf_at(place_in(column, cell), cell) == uvec2(0u);
        }
    }
    return false;
}
// The depth from which on a line in a piece is no longer below the lower plane of its slab, where all
// is solid. `endless` if it does not get there. O(1).
float end_of_solid(Placed piece, Line line, float depth)
{
    Pose pose = Poses(piece.pose).at[0];
    // The node of solid ground lies before all trees.
    float solid = node_at(piece.tree - uint64_t(pose.tree) * 8ul, pose.node).slab.x;
    float height = dot(piece.normal, line.start + line.way * depth - float(chunk_edge / 2)) - solid;
    float rise = dot(piece.normal, line.way);
    return height >= 0.0 ? depth : rise > 0.0 ? depth - height / rise : endless;
}
// The depth at which a line in solid ground gets out of it, to a leaf that only holds air, and the
// cell where it does. That is `end` if there is air right behind the piece, and `endless` if the
// ground goes on there. Nobody needs to know that if the line is in the air before, from `outside`
// on. O(children crossed around the surface): the masks of nodes already tell which leaves are air.
float end_of_ground(Placed piece, Line line, float depth, float end, float outside,
    inout ivec3 cell, inout uint steps_left)
{
    float clear = end_of_solid(piece, line, depth);
    if (clear > depth && clear < end) {
        cell = cell_on(line, clear);
    }
    depth = clear;
    bvec3 is_mirrored = lessThan(line.way, vec3(0.0));
    ivec3 mirror = mix(ivec3(0), ivec3(chunk_edge - 1), is_mirrored);
    uint flip = child_index(mirror, 0);
    vec3 start = mix(line.start, float(chunk_edge) - line.start, is_mirrored);
    vec3 speed = abs(line.way);
    vec3 slowness = abs(line.slowness);
    ivec3 at = cell ^ mirror;
    uvec2 occupied = piece.occupied;
    int shift = 4;
    bool is_out = false;
    [[dont_unroll]] while (steps_left > 0u && depth < end && !is_out) {
        --steps_left;
        uint child = child_index(at, shift) ^ flip;
        is_out = !has_bit(occupied, child);
        if (shift == 4 && has_bit(piece.mixed, child)) {
            uint offset = piece.children + rank(piece.mixed, child) * 4u;
            occupied = node_at(piece.tree, offset).contents.occupied;
            shift = 2;
        } else if (!is_out) {
            ivec3 last = at | ((1 << shift) - 1);
            vec3 sides = (vec3(last + 1) - start) * slowness;
            depth = min(sides.x, min(sides.y, sides.z));
            ivec3 next = clamp(ivec3(start + speed * depth), at, last);
            next = mix(next, last + 1, equal(sides, vec3(depth)));
            uint changed = uint(at.x ^ next.x | at.y ^ next.y | at.z ^ next.z);
            at = next;
            shift = changed >= 16u ? 4 : shift;
            occupied = changed >= 16u ? piece.occupied : occupied;
            depth = changed >= uint(chunk_edge) ? endless : depth;
        }
    }
    if (is_out) {
        cell = at ^ mirror;
        return depth;
    }
    // The end lies a little outside of the piece.
    return outside > end && is_air(piece, ivec3(floor(line.start + line.way * end))) ? end : endless;
}

// Looks for a voxel in a piece that is closer than what a ray has met. There is none before the depth
// `begin`. O(children of any size crossed).
void look_into(uint index, Placed piece, vec2 place, float begin, bool starts_inside,
    inout Trail trail, inout uint steps_left)
{
    vec2 crossing;
    Line line = line_through(piece, place, crossing);
    crossing.x = max(crossing.x, begin);
    crossing.y = min(crossing.y, trail.depth);
    if (!starts_inside) {
        // Up to the slab around the surface there is only air.
        float height = dot(piece.normal, line.start - float(chunk_edge / 2)) - piece.air;
        float fall = dot(piece.normal, line.way);
        if (height + crossing.x * fall > 0.0) {
            crossing.x = fall < 0.0 ? max(crossing.x, -height / fall) : endless;
        }
    }
    if (crossing.x >= crossing.y) {
        return;
    }
    ivec3 cell = cell_on(line, crossing.x);
    bool is_inside = starts_inside && trail.since >= crossing.x
        && (end_of_solid(piece, line, crossing.x) > crossing.x
            || is_in_ground(piece, line, crossing.x, cell));
    // What was only taken for granted does not hold.
    trail.outside = is_inside && trail.outside == 0.0 ? endless : trail.outside;
    [[dont_unroll]] while (true) {
        if (is_inside) {
            trail.since = endless;
            crossing.x = end_of_ground(piece, line, crossing.x, crossing.y, trail.outside, cell,
                steps_left);
        }
        trail.outside = min(trail.outside, crossing.x);
        trail.since = min(trail.since, crossing.x);
        Meeting meeting;
        if (crossing.x >= crossing.y || steps_left == 0u
            || !find_solid(piece, line, crossing.x, crossing.y, cell, steps_left, meeting)) {
            break;
        }
        if (starts_inside && faces_away(piece, line, meeting.plane)) {
            // Its steps stand out into the air, but this is the ground's inside again.
            is_inside = true;
            crossing.x = meeting.depth;
            cell = meeting.cell;
            continue;
        }
        trail.is_found = true;
        trail.depth = meeting.depth;
        trail.piece = index;
        trail.meeting = meeting;
        trail.is_upper = line.way[meeting.axis] < 0.0;
        break;
    }
}

// The piece in a place of a block, or `no_block`.
uint piece_in(uint block, uint slot)
{
    if ((block & is_direct) != 0u) {
        uint entry = (block & ~is_direct) + slot / column_poses;
        return entry < frame.column_count && slot % column_poses < frame.columns.at[entry].pose_count
            ? entry * column_poses + slot % column_poses : no_block;
    }
    return slot < frame.ground_blocks.at[block].count ? frame.ground_blocks.at[block].pieces[slot]
        : no_block;
}
// Moves on to the next block, if there is one. Returns how close its pieces can be, in metres.
float next_block_of(inout uint block)
{
    if ((block & is_direct) != 0u) {
        block += ground_block_pieces / column_poses;
        uint entry = block & ~is_direct;
        if (entry >= frame.column_count) {
            block = no_block;
            return endless;
        }
        return frame.columns.at[entry].near;
    }
    float near = frame.ground_blocks.at[block].near_of_rest;
    block = frame.ground_blocks.at[block].next;
    return near;
}
// The first block of the area that a pixel is in.
uint block_around(ivec2 pixel)
{
    int across = (int(frame.image.x) + ground_area - 1) / ground_area;
    ivec2 of_area = pixel / ground_area;
    return uint(of_area.y * across + of_area.x);
}
const uint no_tile = 0xffffffffu;
// Looks into all pieces on the ray through a place in the image that may be closer than what it has
// met, which is `slant` metres long for each metre of depth. Those are in the list of a tile, if
// there is one, and then from a block on. O(pieces listed there).
void look_through(uint of_tile, uint block, vec2 place, float slant, float begin, bool starts_inside,
    inout Trail trail, inout uint steps_left)
{
    bool is_in_tile = of_tile != no_tile;
    uint slot = 0u;
    uint end = is_in_tile ? frame.tiles_ground.at[of_tile].count : ground_block_pieces;
    [[dont_unroll]] while (true) {
        if (slot >= end) {
            // On to the next list.
            float near = is_in_tile ? frame.tiles_ground.at[of_tile].near_of_rest : next_block_of(block);
            if (block == no_block || near >= trail.depth * slant) {
                break;
            }
            is_in_tile = false;
            slot = 0u;
            end = ground_block_pieces;
        }
        uint index = is_in_tile ? frame.tiles_ground.at[of_tile].pieces[slot] : piece_in(block, slot);
        ++slot;
        if (index != no_block) {
            look_into(index, frame.placed.at[index], place, begin, starts_inside, trail, steps_left);
        }
    }
}
// Whether a ray that has met nothing ends in solid ground. Beyond its lowest point, it would only
// come out where the planet curves away from it, up to hundreds of kilometres away.
bool is_buried(Trail trail, vec3 ray, bool starts_inside)
{
    float fall = -dot(ray, frame.camera);
    return starts_inside && (trail.outside == endless
        || fall > 0.0 && trail.outside * dot(ray, ray) > fall);
}
#endif
