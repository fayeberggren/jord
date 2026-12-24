// Follows a ray through the cells of a piece of ground.
#ifndef SEARCH_GLSL
#define SEARCH_GLSL
#include "pieces.glsl"
#include "rays.glsl"
#include "world.glsl"

// The way of a ray through a chunk, in cells from its lowest corner. Depths are metres along the
// camera's `forward`.
struct Line {
    vec3 start;              // At a depth of zero.
    vec3 way;                // For each metre of depth, never zero.
    vec3 slowness;
};
Line make_line(vec3 start, vec3 way)
{
    way = mix(way, vec3(1e-20), lessThan(abs(way), vec3(1e-20)));
    return Line(start, way, 1.0 / way);
}
// Between which depths a line is in the box of a piece, but for some cells more on every side.
vec2 box_crossing(Line line, uint least, uint most, float margin)
{
    vec3 low = (vec3(unpacked_cell(least)) - margin - line.start) * line.slowness;
    vec3 high = (vec3(unpacked_cell(most)) + margin - line.start) * line.slowness;
    vec3 enter = min(low, high);
    vec3 leave = max(low, high);
    return vec2(max(max(enter.x, 0.0), max(enter.y, enter.z)), min(leave.x, min(leave.y, leave.z)));
}

// Where a grid with a bend has what the straight one has at a way from the middle of its piece.
vec3 bent(Bend bend, vec3 way)
{
    return way - 0.5 * way.x * way.x * bend.xx - 0.5 * way.z * way.z * bend.zz
        - way.x * way.z * bend.xz - bend.rise * way.y * vec3(way.x, 0.5 * way.y, way.z);
}
// How a step from there changes with that.
vec3 bent_step(Bend bend, vec3 way, vec3 step_there)
{
    return step_there - way.x * step_there.x * bend.xx - way.z * step_there.z * bend.zz
        - (way.x * step_there.z + way.z * step_there.x) * bend.xz
        - bend.rise * vec3(way.y * step_there.x + step_there.y * way.x, way.y * step_there.y,
            way.y * step_there.z + step_there.y * way.z);
}
Bend bend_of(Placed piece)
{
    return Bends(piece.tree - uint64_t(piece.bend) * 8ul).bend;
}
vec3 middle_of(Placed piece)
{
    return 0.5 * vec3(unpacked_cell(piece.least) + unpacked_cell(piece.most));
}
// The way of a ray through a piece, whose `crossing` it finds. Where the grid is bent, that is the
// straight line between the cells where the ray really enters and leaves it.
Line line_through(Placed piece, vec2 place, out vec2 crossing)
{
    Line line = make_line(piece.eye, way_in(piece, place));
    crossing = box_crossing(line, piece.least, piece.most, margin_of(piece.kind));
    if ((piece.kind & is_bent) != 0u && crossing.x < crossing.y) {
        Bend bend = bend_of(piece);
        vec3 middle = middle_of(piece);
        vec3 enter = bent(bend, line.start + line.way * crossing.x - middle);
        vec3 leave = bent(bend, line.start + line.way * crossing.y - middle);
        vec3 way = (leave - enter) / (crossing.y - crossing.x);
        line = make_line(middle + enter - way * crossing.x, way);
        vec2 exact = box_crossing(line, piece.least, piece.most, margin_of(piece.kind & ~is_bent));
        crossing = vec2(max(crossing.x, exact.x), min(crossing.y, exact.y));
    }
    return line;
}

// The face of a voxel that a ray meets.
struct Meeting {
    float depth;
    ivec3 cell;              // In the chunk.
    int axis;                // Of the face.
    uint plane;              // Word offset of the plane of the cell's leaf in the tree, or zero.
};
// Steps that a ray may take through all pieces together. More than any needs: only an error would
// keep one going for longer.
const uint ample_steps = 1u << 14;

// Binary logarithm of how many cells wide the cube around a child is that is empty and can be
// crossed at once: the child, or all of the 2x2x2 or 4x4x4 around it. O(1).
int empty_cube(uvec2 occupied, uint child, int shift)
{
    uint corner = child & 42u;
    uint around = (corner < 32u ? occupied.x : occupied.y) >> (corner & 31u) & 0x00330033u;
    return shift + (occupied == uvec2(0u) ? 2 : around == 0u ? 1 : 0);
}

// The cell of a chunk that a line is in at some depth, or the closest one.
ivec3 cell_on(Line line, float depth)
{
    return clamp(ivec3(floor(line.start + line.way * depth)), 0, chunk_edge - 1);
}

// Finds the first solid cell of a chunk that a line meets between two depths. It is in `first` at
// the closer one. O(children of any size crossed).
bool find_solid(Placed piece, Line line, float begin, float end, ivec3 first, inout uint steps_left,
    out Meeting meeting)
{
    // All axes are mirrored so that the line never decreases a coordinate.
    bvec3 is_mirrored = lessThan(line.way, vec3(0.0));
    ivec3 mirror = mix(ivec3(0), ivec3(chunk_edge - 1), is_mirrored);
    uint flip = child_index(mirror, 0);
    vec3 start = mix(line.start, float(chunk_edge) - line.start, is_mirrored);
    vec3 speed = abs(line.way);
    vec3 slowness = abs(line.slowness);
    float depth = begin;
    ivec3 cell = first ^ mirror;
    // The node of 4x4x4 leaves around the cell, and the children there: 2^shift cells wide.
    Contents brick = Contents(uvec2(0u), uvec2(0u));
    uint leaves = 0u;
    uvec2 occupied = piece.occupied;
    int shift = 4;
    bool is_found = false;
    bool is_over = false;
    // With a single way out, so that nothing has to be copied for those that leave earlier.
    [[dont_unroll]] do {
        --steps_left;
        uint child = child_index(cell, shift) ^ flip;
        int size = empty_cube(occupied, child, shift);
        float limit = endless;
        bool is_empty = !has_bit(occupied, child);
        if (!is_empty) {
            uvec2 mixed = shift == 4 ? piece.mixed : brick.mixed;
            if (shift == 0 || !has_bit(mixed, child)) {
                is_found = true;
            } else if (shift == 2) {
                occupied = Words(piece.tree).at[leaves + rank(mixed, child)];
                shift = 0;
            } else {
                Node node = node_at(piece.tree, piece.children + rank(mixed, child) * 4u);
                brick = node.contents;
                leaves = node.children;
                occupied = brick.occupied;
                shift = 2;
                // Above the upper plane of its slab there is only air.
                vec3 normal = cone_normal(node.cone);
                normal = mix(normal, -normal, is_mirrored);
                float height = dot(normal, start + speed * depth - vec3((cell & ~15) + 8)) - node.slab.y;
                float fall = dot(normal, speed);
                is_empty = height > 0.0;
                size = 4;
                limit = fall < 0.0 ? depth - height / fall : endless;
            }
        }
        if (is_empty) {
            // On to where the line leaves the cube, or to the limit.
            ivec3 last = cell | ((1 << size) - 1);
            vec3 sides = (vec3(last + 1) - start) * slowness;
            float leave = min(sides.x, min(sides.y, sides.z));
            depth = min(leave, limit);
            // Never leave the cube sideways or backwards, whatever the rounding.
            ivec3 next = clamp(ivec3(start + speed * depth), cell, last);
            next = limit < leave ? next : mix(next, last + 1, equal(sides, vec3(leave)));
            uint changed = uint(cell.x ^ next.x | cell.y ^ next.y | cell.z ^ next.z);
            cell = next;
            bool is_up = changed >= 4u && shift == 0;
            occupied = changed >= 16u ? piece.occupied : is_up ? brick.occupied : occupied;
            shift = changed >= 16u ? 4 : is_up ? 2 : shift;
            is_over = depth >= end || changed >= uint(chunk_edge);
        }
    } while (!is_found && !is_over && steps_left > 0u);
    if (is_found) {
        ivec3 corner = cell & -1 << shift;
        vec3 sides = (vec3(corner) - start) * slowness;
        meeting.depth = max(begin, max(sides.x, max(sides.y, sides.z)));
        meeting.axis = sides.x >= max(sides.y, sides.z) ? 0 : sides.y >= sides.z ? 1 : 2;
        meeting.cell = cell ^ mirror;
        uint child = child_index(cell, 2) ^ flip;
        meeting.plane = shift > 0 ? 0u : leaves + rank(brick.mixed, child) + count_bits(brick.mixed);
    }
    return is_found;
}
#endif
