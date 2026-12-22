// Searches a straight line through one level for the first voxel, or the first air.
#ifndef SEARCH_GLSL
#define SEARCH_GLSL
#include "rays.glsl"
#include "world.glsl"

// A straight line through one level, in cells.
struct Line {
    ivec3 cell;
    vec3 fraction;           // Position inside the cell.
    vec3 velocity;           // Cells per metre, never zero.
    vec3 slowness;
};
// Starts at a position relative to the camera, in metres.
Line make_line(Level level, vec3 from, vec3 velocity)
{
    vec3 position = from / level.voxel + level.camera_fraction;
    vec3 whole = floor(position);
    Line line;
    line.cell = level.camera_cell + ivec3(whole);
    line.fraction = position - whole;
    line.velocity = mix(velocity, vec3(1e-20), lessThan(abs(velocity), vec3(1e-20)));
    line.slowness = 1.0 / line.velocity;
    return line;
}
// Metres along a line to where it enters and leaves a box of cells.
vec2 box_crossing(Line line, ivec3 minimum, ivec3 maximum)
{
    vec3 to_minimum = (vec3(minimum - line.cell) - line.fraction) * line.slowness;
    vec3 to_maximum = (vec3(maximum - line.cell) - line.fraction) * line.slowness;
    vec3 enter = min(to_minimum, to_maximum);
    vec3 leave = max(to_minimum, to_maximum);
    return vec2(max(enter.x, max(enter.y, enter.z)), min(leave.x, min(leave.y, leave.z)));
}

// The same line with its axes mirrored so that it never decreases a coordinate.
struct Chord {
    bvec3 is_mirrored;
    ivec3 mirror;            // Bits that differ in a mirrored cell of the level.
    ivec3 base;              // Cell at the start.
    vec3 start;              // Position inside it.
    vec3 speed;              // Cells per metre.
    vec3 slowness;
};
Chord make_chord(Line line)
{
    Chord chord;
    chord.is_mirrored = lessThan(line.velocity, vec3(0.0));
    chord.mirror = mix(ivec3(0), ivec3(cell_limit - 1), chord.is_mirrored);
    // Not by its bits, as a line may start outside the level.
    chord.base = mix(line.cell, cell_limit - 1 - line.cell, chord.is_mirrored);
    chord.start = mix(line.fraction, 1.0 - line.fraction, chord.is_mirrored);
    chord.speed = abs(line.velocity);
    chord.slowness = abs(line.slowness);
    return chord;
}
// Turns mirrored cells of the level into real ones and back.
ivec3 mirrored(Chord chord, ivec3 cell)
{
    return cell ^ chord.mirror;
}

// Word offset of the plane of the leaf around a cell. The planes follow the leaves of the
// node of 4x4x4 leaves, which is at the word offset `brick`. O(1).
uint plane_offset(uint64_t sector, uint brick, ivec3 cell)
{
    Node node = node_at(sector, brick);
    uvec2 mixed = node.contents.mixed;
    return node.children + rank(mixed, child_index(cell, 2)) + count_bits(mixed);
}

// Where a search has got to.
struct Walk {
    bool is_inside;          // Solid ground, which it first has to leave.
    uint steps;              // Taken so far, over all searches.
    ivec3 cell;              // Mirrored until the search ends.
    int shift;               // It is in a child 2^shift cells wide.
    uint64_t sector;
    uint brick;              // Word offset of the last node with children of 4 cells.
    // Where the line enters the child that the search ended in.
    float entry;             // Metres along it.
    int axis;                // Of the face.
};

// More than any chord needs: only an error would keep a search going for longer.
const uint step_limit = 1u << 14;

// Rays around a beam stay this close to it, relative to the widest child it stops at.
const float beam_spread = 0.6;

// Where a chord that has `reached` a node might find what it looks for, judged by the
// node's slab and its mirrored normal: metres along the chord. The same holds for
// everything as close to the chord as `spread`, which is its value at the chord's start and
// what it grows by per metre. O(1).
float clear_until(vec3 normal, vec2 slab, Chord chord, ivec3 cell, int shift, float reached,
    bool is_inside, vec2 spread)
{
    ivec3 middle = (cell & -4 << shift) + (2 << shift);
    float rise = dot(normal, chord.speed);
    float height = dot(normal, vec3(chord.base - middle) + chord.start) + rise * reached;
    float gap = (is_inside ? slab.x - height : height - slab.y) - spread.x - spread.y * reached;
    float approach = (is_inside ? rise : -rise) + spread.y;
    return gap <= 0.0 ? reached : approach > 0.0 ? reached + gap / approach : 1e30;
}

// Follows a chord from `walk.cell` to the first solid voxel, between `begin` and `end` in
// metres along it. Ends inside the largest child full of the same. O(children of any size
// crossed).
//
// If the search `is_inside` solid ground, it first passes that, up to the first aligned block
// of at least 4x4x4 cells of air, which lies outside the steps of a surface. If the camera
// `starts_inside`, surfaces that face away from it count as the ground's inside again.
//
// A beam ends sooner: where solid ground does, and in any child that holds what it looks for
// and is at most `width` cells wide there, which is its value at the chord's start and what it
// grows by per metre. If the camera `starts_inside`, a beam passes nodes in which every surface
// certainly faces away.
bool advance(const bool is_beam, vec2 width, int level, uint origin_slot, Chord chord,
    float begin, float end, bool starts_inside, inout Walk walk)
{
    uint child_flip = child_index(chord.mirror, 0);
    vec3 first_side = (1.0 - chord.start) * chord.slowness;
    float speed = length(chord.speed);
    bool is_inside = walk.is_inside;
    ivec3 cell = walk.cell;
    int shift = 8;
    uint64_t sector = 0ul;
    uint chunk = 0u;
    uint brick = 0u;
    uint leaf = 0u;
    uvec2 wanted = uvec2(0u);
    uvec2 mixed = uvec2(0u);
    uint children = 0u;
    bool is_new = true;
    bool is_facing_away = false;
    float reached = begin;
    bool found = false;
    uint step_index = 0u;
    [[dont_unroll]] for (; step_index < step_limit; ++step_index) {
        uint cone;
        vec2 slab;
        if (is_new && shift == 8) {
            Contents contents = read_group(level, mirrored(chord, cell));
            mixed = contents.mixed;
            wanted = is_inside ? ~contents.occupied | mixed : contents.occupied;
        } else if (is_new && shift == 0) {
            mixed = uvec2(0u);
            wanted = Words(sector).at[leaf];
        } else if (is_new) {
            uint offset = shift == 4 ? chunk : shift == 2 ? brick : 0u;
            Node node = node_at(sector, offset);
            Contents contents = node.contents;
            children = node.children;
            mixed = contents.mixed;
            wanted = !is_inside ? contents.occupied
                : ~contents.occupied | (shift == 2 ? uvec2(0u) : mixed);
            cone = node.cone;
            slab = node.slab;
        }
        uint child = child_index(cell, shift) ^ child_flip;
        // The table tells whether a sector is worth entering.
        bool is_entering = shift == 8 && has_bit(wanted & mixed, child);
        if (is_entering) {
            Sector entry = read_sector(level, origin_slot, mirrored(chord, cell));
            sector = entry.tree;
            cone = entry.cone;
            slab = unpacked_slab(entry.slab);
        }
        bool has_slab = is_entering || shift > 0 && shift < 8;
        // Nothing is wanted before this point of the chord.
        float clear = reached;
        if (has_slab && (is_entering || is_new)) {
            vec3 normal = cone_normal(cone);
            normal = mix(normal, -normal, chord.is_mirrored);
            clear = clear_until(normal, slab, chord, cell, min(shift, 6), reached, is_inside,
                is_beam ? beam_spread * width : vec2(0.0));
            is_facing_away = is_beam && starts_inside && dot(normal, chord.speed)
                > cone_spread(cone) * speed + beam_spread * width.y;
        }
        bool is_clear = clear > reached;
        bool is_turning = is_beam && starts_inside && !is_clear && is_facing_away && has_slab;
        if (is_turning) {
            // Beyond it, rays may be in the air.
            is_inside = false;
            is_clear = true;
            clear = 1e30;
        }
        bool is_stopping = !is_clear && has_bit(wanted, child);
        if (!is_stopping) {
            // Cross the child, or all of the 2x2x2 or 4x4x4 around it if none is wanted.
            uint corner = child & 42u;
            uint around = (corner < 32u ? wanted.x : wanted.y) >> (corner & 31u) & 0x00330033u;
            int size = shift + (is_entering ? 0
                : is_clear || wanted == uvec2(0u) ? 2 : around == 0u ? 1 : 0);
            ivec3 last = cell | ((1 << size) - 1);
            vec3 sides = fma(vec3(last - chord.base), chord.slowness, first_side);
            float t = min(sides.x, min(sides.y, sides.z));
            bool is_crossed = !is_clear || clear >= t;
            t = is_crossed ? t : clear;
            if (t >= end) {
                break;
            }
            reached = t;
            // Never leave the current cell sideways or backwards, whatever the rounding.
            ivec3 next = clamp(chord.base + ivec3(chord.start + chord.speed * t), cell, last);
            next = is_crossed ? mix(next, last + 1, equal(sides, vec3(t))) : next;
            int highest = findMSB(uint((cell.x ^ next.x) | (cell.y ^ next.y) | (cell.z ^ next.z)));
            cell = next;
            is_new = is_turning || highest >= shift + 2;
            shift = is_new ? min(highest & ~1, 8) : shift;
            if (is_entering && highest < 8) {
                // Still inside the sector: go on in its root.
                is_new = true;
                shift = 6;
            }
            child = child_index(cell, shift) ^ child_flip;
            // The next sector's slab has to be looked up first.
            is_stopping = !is_new && shift < 8 && has_bit(wanted, child);
        }
        if (is_stopping) {
            is_new = true;
            if (is_beam && float(1 << shift) <= width.x + width.y * reached
                || !has_bit(mixed, child)) {
                bool is_passed = is_inside;
                if (!is_beam && starts_inside && !is_inside && shift == 0) {
                    ivec3 real_cell = mirrored(chord, cell);
                    Plane plane = read_plane(Words(sector), plane_offset(sector, brick, real_cell));
                    vec3 velocity = mix(chord.speed, -chord.speed, chord.is_mirrored);
                    is_passed = dot(plane.normal, velocity) > 0.0;
                    shift = is_passed ? 2 : 0;
                }
                if (is_beam || !is_passed) {
                    found = true;
                    break;
                }
                // Look at the same place again, now for the opposite.
                is_inside = !is_inside;
                continue;
            }
            uint offset = shift == 8 ? 0u : child_offset(mixed, children, child, shift - 2);
            shift -= 2;
            chunk = shift == 4 ? offset : chunk;
            brick = shift == 2 ? offset : brick;
            leaf = offset;
        }
    }
    walk.is_inside = is_inside;
    walk.cell = cell;
    walk.shift = shift;
    walk.sector = sector;
    walk.brick = brick;
    walk.steps += step_index;
    return found;
}

// Searches a line from `first` to `end` as `advance` does. O(children of any size crossed).
bool search(const bool is_beam, vec2 width, int index, Level level, Line line, float first,
    float end, bool starts_inside, inout Walk walk)
{
    // Only these rows can end the search. The first solid one below all air is among them,
    // as the ray may come from that air.
    int lowest = walk.is_inside ? level.buried - 1 : level.lowest;
    int highest = level.highest;
    if (is_beam) {
        // It has to stop in children that reach beyond these rows.
        float greatest_width = max(1.0, width.x + max(width.y, 0.0) * end);
        int stop_size = 1 << (findMSB(int(greatest_width)) & ~1);
        lowest &= -stop_size;
        highest = (highest + stop_size - 1) & -stop_size;
    }
    vec2 rows = (vec2(lowest - line.cell.y, highest - line.cell.y) - line.fraction.y)
        * line.slowness.y;
    float begin = max(first, min(rows.x, rows.y));
    float finish = min(end, max(rows.x, rows.y));
    Chord chord = make_chord(line);
    walk.cell = chord.base;
    if (begin > 0.0) {
        walk.cell += ivec3(chord.start + chord.speed * begin);
    }
    if (begin > first) {
        walk.cell.y = chord.is_mirrored.y ? cell_limit - highest : lowest;
    }
    // Everything above the highest row is air.
    walk.is_inside = walk.is_inside && line.cell.y < highest;
    if (begin < finish && advance(is_beam, width, index, level.origin_slot, chord, begin,
        finish, starts_inside, walk)) {
        ivec3 corner = walk.cell & -1 << walk.shift;
        vec3 sides = (vec3(corner - chord.base) - chord.start) * chord.slowness;
        walk.entry = max(begin, max(sides.x, max(sides.y, sides.z)));
        walk.axis = sides.x >= max(sides.y, sides.z) ? 0 : sides.y >= sides.z ? 1 : 2;
        walk.cell = mirrored(chord, walk.cell);
        return true;
    }
    walk.is_inside = walk.is_inside && (chord.is_mirrored.y || finish >= end);
    return false;
}
#endif
