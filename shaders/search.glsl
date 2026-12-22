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
    vec3 first_side;         // Metres to where it reaches the next cell along each axis.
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
    chord.first_side = (1.0 - chord.start) * chord.slowness;
    return chord;
}
// Turns mirrored cells of the level into real ones and back.
ivec3 mirrored(Chord chord, ivec3 cell)
{
    return cell ^ chord.mirror;
}

// A beam of rays, which a search stands for. Both values are given at the start of a line and
// by what they grow per metre along it, in cells.
struct Beam {
    vec2 width;              // Of the widest children to stop at.
    vec2 spread;             // How far from the line its rays may be.
};
const Beam single_ray = Beam(vec2(0.0), vec2(0.0));

// What a search along a ray keeps from one line to the next.
struct Walk {
    bool is_inside;          // In solid ground, which it first has to leave.
    uint steps_left;         // Before it gives up.
};
// More than any search needs: only an error would keep one going for longer.
const uint ample_steps = 1u << 14;
// Where a line enters the child that a search ended in.
struct Find {
    float entry;             // Metres along the line.
    int axis;                // Of the face that it goes through.
    ivec3 cell;
    uint plane;              // Word offset of the plane of the cell's leaf, or zero.
};

// Where a search is in the tree of a sector.
struct Spot {
    ivec3 cell;              // Mirrored like its chord.
    int shift;               // It is in a child 2^shift cells wide, which is a sector for 8.
    uint64_t sector;
    // Word offsets of the smallest nodes around it whose children are 16 and 4 cells wide, and
    // of its leaf.
    uint chunk;
    uint brick;
    uint leaf;
};
// The children among which a search is, all of them equally wide.
struct Children {
    uvec2 wanted;            // Those that hold what it looks for.
    uvec2 mixed;             // As in `Contents`.
    uint first;              // Word offset of the mixed ones.
};
// Where the surfaces in a node are, as in `Node`.
struct Bounds {
    uint cone;
    vec2 slab;
};

// Reads the children around a spot, and the bounds of their node if they have one. O(1).
Children read_children(int level, Chord chord, Spot spot, bool is_inside, inout Bounds bounds)
{
    if (spot.shift == 0) {
        return Children(Words(spot.sector).at[spot.leaf], uvec2(0u), 0u);
    }
    if (spot.shift == 8) {
        Contents contents = read_group(level, mirrored(chord, spot.cell));
        return Children(is_inside ? ~contents.occupied | contents.mixed : contents.occupied,
            contents.mixed, 0u);
    }
    uint offset = spot.shift == 4 ? spot.chunk : spot.shift == 2 ? spot.brick : 0u;
    Node node = node_at(spot.sector, offset);
    bounds = Bounds(node.cone, node.slab);
    Contents contents = node.contents;
    // Ground ends where at least a whole leaf is air.
    uvec2 airy = ~contents.occupied | (spot.shift == 2 ? uvec2(0u) : contents.mixed);
    return Children(is_inside ? airy : contents.occupied, contents.mixed, node.children);
}

// Moves a spot into a mixed child, to where that has its first own child.
void enter_child(Children children, uint child, inout Spot spot)
{
    uint offset = spot.shift == 8 ? 0u
        : child_offset(children.mixed, children.first, child, spot.shift - 2);
    spot.shift -= 2;
    spot.chunk = spot.shift == 4 ? offset : spot.chunk;
    spot.brick = spot.shift == 2 ? offset : spot.brick;
    spot.leaf = offset;
}

// Binary logarithm of how many cells wide the cube around a child is that holds nothing wanted
// and can be crossed at once: the child, or all of the 2x2x2 or 4x4x4 around it. O(1).
int empty_cube(Children children, uint child, int shift)
{
    uint corner = child & 42u;
    uint around = (corner < 32u ? children.wanted.x : children.wanted.y)
        >> (corner & 31u) & 0x00330033u;
    return shift + (children.wanted == uvec2(0u) ? 2 : around == 0u ? 1 : 0);
}

// Moves a cell along a chord to where that leaves the aligned cube of 2^size cells around it,
// or to `limit` metres along the chord if that comes first. Returns how far along that is.
float cross_cube(Chord chord, int size, float limit, inout ivec3 cell)
{
    ivec3 last = cell | ((1 << size) - 1);
    vec3 sides = fma(vec3(last - chord.base), chord.slowness, chord.first_side);
    float leave = min(sides.x, min(sides.y, sides.z));
    float t = min(leave, limit);
    // Never leave the cube sideways or backwards, whatever the rounding.
    ivec3 next = clamp(chord.base + ivec3(chord.start + chord.speed * t), cell, last);
    cell = limit < leave ? next : mix(next, last + 1, equal(sides, vec3(leave)));
    return t;
}

// Where a chord that has `reached` a node might find what it looks for, judged by the
// node's slab and its mirrored normal: metres along the chord. The same holds for
// everything within a beam's `spread`. O(1).
float clear_until(vec3 normal, vec2 slab, Chord chord, Spot spot, float reached, bool is_inside,
    vec2 spread)
{
    int size = min(spot.shift, 6);
    ivec3 middle = (spot.cell & -4 << size) + (2 << size);
    float rise = dot(normal, chord.speed);
    float height = dot(normal, vec3(chord.base - middle) + chord.start) + rise * reached;
    float gap = (is_inside ? slab.x - height : height - slab.y) - spread.x - spread.y * reached;
    float approach = (is_inside ? rise : -rise) + spread.y;
    return gap <= 0.0 ? reached : approach > 0.0 ? reached + gap / approach : endless;
}

// Word offset of the plane of the leaf around a cell. The planes follow the leaves of the
// node of 4x4x4 leaves, which is at the word offset `brick`. O(1).
uint plane_offset(uint64_t sector, uint brick, ivec3 cell)
{
    Node node = node_at(sector, brick);
    uvec2 mixed = node.contents.mixed;
    return node.children + rank(mixed, child_index(cell, 2)) + count_bits(mixed);
}
// Whether the surface of the voxel at a spot faces the way that a chord goes. O(1).
bool faces_away(Chord chord, Spot spot)
{
    uint offset = plane_offset(spot.sector, spot.brick, mirrored(chord, spot.cell));
    vec3 velocity = mix(chord.speed, -chord.speed, chord.is_mirrored);
    return dot(read_plane(Words(spot.sector), offset).normal, velocity) > 0.0;
}

// Follows a chord from `spot` to the first solid voxel, between `begin` and `end` in metres
// along it. Ends inside the largest child full of the same. O(children of any size crossed).
//
// If the walk is inside solid ground, it first passes that, up to the first aligned block of
// at least 4x4x4 cells of air, which lies outside the steps of a surface. If the camera
// `starts_inside`, surfaces that face away from it count as the ground's inside again.
//
// A beam ends sooner: where solid ground does, and in any child that holds what it looks for
// and is no wider than its width there. If the camera `starts_inside`, a beam passes nodes in
// which every surface certainly faces away.
bool advance(const bool is_beam, Beam beam, int level, uint origin_slot, Chord chord, float begin,
    float end, bool starts_inside, inout Walk walk, inout Spot spot)
{
    uint child_flip = child_index(chord.mirror, 0);
    float speed = length(chord.speed);
    Children children = Children(uvec2(0u), uvec2(0u), 0u);
    bool is_new = true;      // The spot is among other children.
    bool is_facing_away = false;
    float reached = begin;
    bool is_found = false;
    uint step_index = 0u;
    [[dont_unroll]] for (; step_index < walk.steps_left; ++step_index) {
        Bounds bounds;       // Only read right after reaching a node or sector.
        if (is_new) {
            children = read_children(level, chord, spot, walk.is_inside, bounds);
        }
        uint child = child_index(spot.cell, spot.shift) ^ child_flip;
        // The table tells whether a sector is worth entering.
        bool is_entering = spot.shift == 8 && has_bit(children.wanted & children.mixed, child);
        if (is_entering) {
            Sector entry = read_sector(level, origin_slot, mirrored(chord, spot.cell));
            spot.sector = entry.tree;
            bounds = Bounds(entry.cone, unpacked_slab(entry.slab));
        }
        bool has_bounds = is_entering || spot.shift > 0 && spot.shift < 8;
        // Nothing is wanted before this point of the chord.
        float clear = reached;
        if (has_bounds && (is_entering || is_new)) {
            vec3 normal = cone_normal(bounds.cone);
            normal = mix(normal, -normal, chord.is_mirrored);
            clear = clear_until(normal, bounds.slab, chord, spot, reached, walk.is_inside,
                beam.spread);
            is_facing_away = is_beam && starts_inside
                && dot(normal, chord.speed) > cone_spread(bounds.cone) * speed + beam.spread.y;
        }
        bool is_clear = clear > reached;
        bool is_turning = is_beam && starts_inside && !is_clear && is_facing_away && has_bounds;
        if (is_turning) {
            // Beyond it, rays may be in the air.
            walk.is_inside = false;
            is_clear = true;
            clear = endless;
        }
        bool is_stopping = !is_clear && has_bit(children.wanted, child);
        if (!is_stopping) {
            int size = is_entering ? spot.shift : is_clear ? spot.shift + 2
                : empty_cube(children, child, spot.shift);
            ivec3 cell = spot.cell;
            float t = cross_cube(chord, size, is_clear ? clear : endless, cell);
            if (t >= end) {
                break;
            }
            reached = t;
            ivec3 changed = spot.cell ^ cell;
            int highest = findMSB(uint(changed.x | changed.y | changed.z));
            spot.cell = cell;
            is_new = is_turning || highest >= spot.shift + 2;
            spot.shift = is_new ? min(highest & ~1, 8) : spot.shift;
            if (is_entering && highest < 8) {
                // Still inside the sector: go on in its root.
                is_new = true;
                spot.shift = 6;
            }
            child = child_index(cell, spot.shift) ^ child_flip;
            // The next sector's slab has to be looked up first.
            is_stopping = !is_new && spot.shift < 8 && has_bit(children.wanted, child);
        }
        if (is_stopping) {
            is_new = true;
            bool is_small = is_beam && float(1 << spot.shift) <= beam.width.x + beam.width.y * reached;
            if (!is_small && has_bit(children.mixed, child)) {
                enter_child(children, child, spot);
                continue;
            }
            bool is_passed = walk.is_inside;
            if (!is_beam && starts_inside && !walk.is_inside && spot.shift == 0) {
                is_passed = faces_away(chord, spot);
                spot.shift = is_passed ? 2 : 0;
            }
            if (is_beam || !is_passed) {
                is_found = true;
                break;
            }
            // Look at the same place again, now for the opposite.
            walk.is_inside = !walk.is_inside;
        }
    }
    walk.steps_left -= step_index;
    return is_found;
}

// Searches a line from `first` to `end` as `advance` does. `find` only holds something if the
// search succeeds. O(children of any size crossed).
bool search(const bool is_beam, Beam beam, int index, Level level, Line line, float first,
    float end, bool starts_inside, inout Walk walk, out Find find)
{
    // Only these rows can end the search. The first solid one below all air is among them,
    // as the ray may come from that air.
    int lowest = walk.is_inside ? level.buried - 1 : level.lowest;
    int highest = level.highest;
    if (is_beam) {
        // It has to stop in children that reach beyond these rows.
        float greatest_width = max(1.0, beam.width.x + max(beam.width.y, 0.0) * end);
        int stop_size = 1 << (findMSB(int(greatest_width)) & ~1);
        lowest &= -stop_size;
        highest = (highest + stop_size - 1) & -stop_size;
    }
    vec2 rows = (vec2(lowest - line.cell.y, highest - line.cell.y) - line.fraction.y)
        * line.slowness.y;
    float begin = max(first, min(rows.x, rows.y));
    float finish = min(end, max(rows.x, rows.y));
    Chord chord = make_chord(line);
    Spot spot = Spot(chord.base, 8, 0ul, 0u, 0u, 0u);
    if (begin > 0.0) {
        spot.cell += ivec3(chord.start + chord.speed * begin);
    }
    if (begin > first) {
        spot.cell.y = chord.is_mirrored.y ? cell_limit - highest : lowest;
    }
    // Everything above the highest row is air.
    walk.is_inside = walk.is_inside && line.cell.y < highest;
    if (begin < finish && advance(is_beam, beam, index, level.origin_slot, chord, begin,
        finish, starts_inside, walk, spot)) {
        ivec3 corner = spot.cell & -1 << spot.shift;
        vec3 sides = (vec3(corner - chord.base) - chord.start) * chord.slowness;
        find.entry = max(begin, max(sides.x, max(sides.y, sides.z)));
        find.axis = sides.x >= max(sides.y, sides.z) ? 0 : sides.y >= sides.z ? 1 : 2;
        find.cell = mirrored(chord, spot.cell);
        find.plane = is_beam || spot.shift > 0 ? 0u : plane_offset(spot.sector, spot.brick, find.cell);
        return true;
    }
    walk.is_inside = walk.is_inside && (chord.is_mirrored.y || finish >= end);
    return false;
}

#endif
