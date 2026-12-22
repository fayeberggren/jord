// Finds the first voxel along a view ray.
//
// The world is flat in logical space and wrapped around the planet when drawn,
// so a straight view ray is a curve in logical space. It is followed as chords
// short enough to stay within an eighth of a voxel of that curve. Each level is
// traced from where the ray leaves the next finer one.

struct Hit {
    bool found;
    int level;
    ivec3 cell;
    int axis;                // Face that was entered.
    float t;                 // Metres along the ray.
    vec3 position;           // Inside the cell, 0 to 1.
    vec3 velocity;           // Of the ray there, in cells per metre.
    uint plane;              // Word offset of the leaf's plane in the sector, or zero.
    uint steps;
};

// Position on a view ray relative to the camera, in logical metres.
vec3 ray_path(vec3 direction, float t)
{
    float centre = frame.planet_radius + frame.camera_height;
    float rise = t * direction.y;
    float radius = centre + rise;
    float y = t * (2.0 * centre * direction.y + t)
        / (sqrt(centre * centre + 2.0 * centre * rise + t * t) + centre);
    // The arc length R * atan(horizontal / radius), as a series.
    float horizontal2 = t * t * dot(direction.xz, direction.xz) / (radius * radius);
    float arc = t * frame.planet_radius / radius
        * (1.0 - horizontal2 * (1.0 / 3.0 - horizontal2 * 0.2));
    return vec3(direction.x * arc, y, direction.z * arc);
}

// A straight stretch of a ray through one level. The axes are mirrored so that it never
// decreases a coordinate.
struct Chord {
    bvec3 is_mirrored;
    ivec3 mirror;            // Bits that differ in a mirrored cell of the level.
    ivec3 base;              // Cell at the start.
    vec3 start;              // Position inside it.
    vec3 speed;              // Cells per metre.
    vec3 slowness;
};
Chord make_chord(ivec3 cell, vec3 fraction, vec3 velocity)
{
    Chord chord;
    chord.is_mirrored = lessThan(velocity, vec3(0.0));
    chord.mirror = mix(ivec3(0), ivec3(cell_limit - 1), chord.is_mirrored);
    // Not by its bits, as a chord may start outside the level.
    chord.base = mix(cell, cell_limit - 1 - cell, chord.is_mirrored);
    chord.start = mix(fraction, 1.0 - fraction, chord.is_mirrored);
    chord.speed = abs(velocity);
    chord.slowness = 1.0 / chord.speed;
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
    Node node = Node(sector + uint64_t(brick) * 8ul);
    uvec2 mixed = node.contents.mixed;
    return node.children + rank(mixed, child_index(cell, 2)) + count_bits(mixed);
}

// Where a search has got to.
struct Walk {
    ivec3 cell;              // Mirrored.
    int shift;               // The node's children are 2^shift cells wide.
    uint64_t sector;
    uint brick;              // Word offset of the last node with children of 4 cells.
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

// Follows a chord from `walk.cell` to the first solid voxel. A search that begins
// `is_inside` solid ground first passes it, up to the first aligned block of at least
// 4x4x4 cells of air, which lies outside the steps of a surface. If the camera
// `starts_inside`, surfaces that face away from it count as the ground's inside again.
// Ends inside the largest child full of the same. A beam ends sooner: where solid ground
// does, and in any child that holds what it looks for and is at most `width` cells wide
// there, which is its value at the chord's start and what it grows by per metre. If the
// camera `starts_inside`, it passes nodes in which every surface certainly faces away.
// Searches from `begin` to `end`, in metres along the chord. O(children of any size
// crossed).
bool advance(const bool is_beam, vec2 width, int level, uint origin_slot, Chord chord,
    float begin, float end, bool starts_inside, inout bool is_inside, inout Walk walk,
    inout uint steps)
{
    uint child_flip = child_index(chord.mirror, 0);
    vec3 first_side = (1.0 - chord.start) * chord.slowness;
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
            Node node = Node(sector + uint64_t(offset) * 8ul);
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
        // Nothing is wanted before this point of the chord.
        float clear = reached;
        if (is_entering || is_new && shift > 0 && shift < 8) {
            vec3 normal = cone_normal(cone);
            normal = mix(normal, -normal, chord.is_mirrored);
            clear = clear_until(normal, slab, chord, cell, min(shift, 6), reached, is_inside,
                is_beam ? beam_spread * width : vec2(0.0));
            is_facing_away = is_beam && starts_inside && dot(normal, chord.speed)
                > cone_spread(cone) * length(chord.speed) + beam_spread * width.y;
        }
        bool is_clear = clear > reached;
        bool is_turning = is_beam && starts_inside && !is_clear && is_facing_away
            && (is_entering || shift > 0 && shift < 8);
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
    walk.cell = cell;
    walk.shift = shift;
    walk.sector = sector;
    walk.brick = brick;
    steps += step_index;
    return found;
}

// Describes the voxel at which a search along a chord ended. The chord starts at
// `chord_start` and the search at `begin`, in metres along the ray and the chord. O(1).
void record_hit(int level, Chord chord, float begin, float chord_start, Walk walk, inout Hit hit)
{
    ivec3 corner = walk.cell & -1 << walk.shift;
    vec3 sides = (vec3(corner - chord.base) - chord.start) * chord.slowness;
    float entry = max(begin, max(sides.x, max(sides.y, sides.z)));
    vec3 local = vec3(chord.base - walk.cell) + chord.start + chord.speed * entry;
    hit.level = level;
    hit.cell = mirrored(chord, walk.cell);
    hit.axis = sides.x >= max(sides.y, sides.z) ? 0 : sides.y >= sides.z ? 1 : 2;
    hit.t = chord_start + entry;
    hit.position = clamp(mix(local, 1.0 - local, chord.is_mirrored), 0.0, 1.0);
    hit.velocity = mix(chord.speed, -chord.speed, chord.is_mirrored);
    hit.plane = 0u;
    if (walk.shift == 0) {
        hit.plane = plane_offset(walk.sector, walk.brick, hit.cell);
    }
}

// The plane that the voxel approximates, if any.
Plane hit_plane(Hit hit)
{
    if (hit.plane == 0u) {
        return Plane(vec3(0.0), 0.0);
    }
    uint64_t sector = read_sector(hit.level, frame.levels[hit.level].origin_slot, hit.cell).tree;
    return read_plane(Words(sector), hit.plane);
}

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

// Searches a line from `first` to `end` as `advance` does. The hit's distance counts from
// `line_start`.
bool search(const bool is_beam, vec2 width, int index, Level level, Line line, float first,
    float end, bool starts_inside, inout bool is_inside, float line_start, inout Hit hit)
{
    // Only these rows can end the search. The first solid one below all air is among them,
    // as the ray may come from that air.
    int lowest = is_inside ? level.buried - 1 : level.lowest;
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
    Chord chord = make_chord(line.cell, line.fraction, line.velocity);
    Walk walk;
    walk.cell = chord.base;
    if (begin > 0.0) {
        walk.cell += ivec3(chord.start + chord.speed * begin);
    }
    if (begin > first) {
        walk.cell.y = chord.is_mirrored.y ? cell_limit - highest : lowest;
    }
    // Everything above the highest row is air.
    is_inside = is_inside && line.cell.y < highest;
    if (begin < finish && advance(is_beam, width, index, level.origin_slot, chord, begin,
        finish, starts_inside, is_inside, walk, hit.steps)) {
        record_hit(index, chord, begin, line_start, walk, hit);
        hit.found = true;
        return true;
    }
    is_inside = is_inside && (chord.is_mirrored.y || finish >= end);
    return false;
}

// Traces a view ray between two distances from the camera, in metres. If the camera
// `starts_inside` solid ground, voxels stay invisible until the ray has reached air;
// `is_inside` tells whether it has yet to at `start`.
//
// A beam only finds how far the rays around it can go without seeing anything. It ends in
// the first child not empty that is up to `node_width` wide, relative to its distance.
// O(children of any size crossed).
Hit trace_ray(const bool is_beam, float node_width, vec3 direction, float start, float limit,
    bool starts_inside, bool is_inside)
{
    Hit hit;
    hit.found = false;
    hit.steps = 0u;
    hit.level = -1;
    float t = start;
    float lowest_point = -direction.y * (frame.planet_radius + frame.camera_height);
    // How deep the ray is when it leaves the largest box.
    float last_height = is_inside ? ray_path(direction, frame.range).y : 0.0;
    for (int index = 0; index < level_count; ++index) {
        if (frame.levels[index].loaded == 0u) {
            continue;
        }
        Level level = frame.levels[index];
        float scale = 1.0 / level.voxel;
        [[dont_unroll]] for (int i = 0; i < 64; ++i) {
            if (t >= limit) {
                return hit;
            }
            vec3 from = ray_path(direction, t);
            vec3 velocity = (ray_path(direction, t + level.chord) - from) * (scale / level.chord);
            // A ray that is still in the ground at its lowest point would only come out where
            // the planet curves away from it, up to hundreds of kilometres away.
            if (!is_beam && is_inside && direction.y < 0.0 && t > lowest_point) {
                return hit;
            }
            // Seen from here on, no solid or no air can follow. Rays only ever bend upwards.
            // A beam also stops beside them, up to its width away.
            float around = is_beam ? node_width * t : 0.0;
            float least_rise = is_beam ? node_width * scale : 0.0;
            if (is_inside ? max(from.y, last_height) + around < level.bedrock
                : from.y - around > level.summit && velocity.y >= least_rise) {
                return hit;
            }
            Line line = make_line(level, from, velocity);
            float leave = box_crossing(line, level.minimum, level.maximum).y;
            if (leave <= 0.0) {
                break;
            }
            float end = min(leave, level.chord);
            vec2 width = vec2(0.0);
            if (is_beam) {
                width = node_width * scale * vec2(t, 1.0);
                if (width.x + width.y * end >= 1024.0) {
                    // The largest children are too small to stop at.
                    hit.found = true;
                    hit.t = t;
                    return hit;
                }
            }
            if (search(is_beam, width, index, level, line, 0.0, end, starts_inside, is_inside,
                t, hit)) {
                return hit;
            }
            t += end;
            if (end == leave) {
                break;
            }
        }
    }
    return hit;
}

// Whether a position relative to the camera, in metres, is in solid ground at the finest
// level that is loaded there. O(levels).
bool is_solid_at(vec3 position)
{
    [[dont_unroll]] for (int index = 0; index < level_count; ++index) {
        if (frame.levels[index].loaded != 0u) {
            Level level = frame.levels[index];
            ivec3 cell = level.camera_cell
                + ivec3(floor(position / level.voxel + level.camera_fraction));
            if (all(greaterThanEqual(cell, level.minimum)) && all(lessThan(cell, level.maximum))) {
                return has_bit(read_leaf(index, level.origin_slot, cell), child_index(cell, 0));
            }
        }
    }
    return false;
}

// Finds the first voxel that is visible along a view ray between two distances from the
// camera, in metres. None lies closer than `start`. O(children of any size crossed).
Hit trace(vec3 direction, float start, float limit)
{
    bool starts_inside = results.is_camera_inside != 0u;
    bool is_inside = starts_inside && (start == 0.0 || is_solid_at(ray_path(direction, start)));
    return trace_ray(false, 0.0, direction, start, limit, starts_inside, is_inside);
}

// Where the rays around a beam last meet a surface, if that is further away than
// `nearest`: follows the beam back from where it leaves the largest box. O(children of any
// size crossed).
float last_contact(float node_width, vec3 direction, float nearest)
{
    int index = level_count - 1;
    while (index > 0 && frame.levels[index].loaded == 0u) {
        --index;
    }
    float t = frame.range;
    bool is_inside = ray_path(direction, t).y < frame.levels[index].bedrock;
    Hit hit;
    hit.steps = 0u;
    while (index >= 0) {
        Level level = frame.levels[index];
        float scale = 1.0 / level.voxel;
        int finer = index - 1;
        while (finer >= 0 && frame.levels[finer].loaded == 0u) {
            --finer;
        }
        [[dont_unroll]] for (int i = 0; i < 64; ++i) {
            if (t <= nearest) {
                return nearest;
            }
            float end = min(level.chord, t);
            vec3 from = ray_path(direction, t);
            vec3 velocity = (ray_path(direction, t - end) - from) * (scale / end);
            Line line = make_line(level, from, velocity);
            float first = max(box_crossing(line, level.minimum, level.maximum).x, 0.0);
            bool is_last = false;
            if (finer >= 0) {
                Level next = frame.levels[finer];
                vec2 crossing = box_crossing(make_line(next, from, velocity * (level.voxel / next.voxel)),
                    next.minimum, next.maximum);
                is_last = crossing.x < min(end, crossing.y);
                end = is_last ? max(crossing.x, 0.0) : end;
            }
            vec2 width = node_width * scale * vec2(t, -1.0);
            if (width.x >= 1024.0) {
                return t;
            }
            bool was_inside = is_inside;
            if (search(true, width, index, level, line, first, end, false, is_inside, 0.0, hit)) {
                return t - hit.t;
            }
            if (is_inside != was_inside) {
                return t;
            }
            t -= end;
            if (is_last) {
                break;
            }
        }
        index = finer;
    }
    return nearest;
}

// A hit in 16 bytes, all zero without one. What is left out follows from the ray.
uvec4 packed_hit(Hit hit)
{
    if (!hit.found) {
        return uvec4(0u);
    }
    uvec3 cell = uvec3(hit.cell);
    return uvec4(cell.x | cell.y << 14 | uint(hit.level) << 28,
        cell.z | uint(hit.axis) << 14 | 1u << 16, floatBitsToUint(hit.t), hit.plane);
}
Hit unpacked_hit(uvec4 stored, vec3 direction)
{
    Hit hit;
    hit.found = stored.y != 0u;
    hit.level = int(stored.x >> 28);
    hit.cell = ivec3(stored.x & 0x3fffu, stored.x >> 14 & 0x3fffu, stored.y & 0x3fffu);
    hit.axis = int(stored.y >> 14 & 3u);
    hit.t = uintBitsToFloat(stored.z);
    hit.plane = stored.w;
    Level level = frame.levels[hit.level];
    float scale = 1.0 / level.voxel;
    vec3 from = ray_path(direction, hit.t);
    hit.velocity = (ray_path(direction, hit.t + level.chord) - from) * (scale / level.chord);
    hit.position = clamp(from * scale + level.camera_fraction
        + vec3(level.camera_cell - hit.cell), 0.0, 1.0);
    hit.position[hit.axis] = hit.velocity[hit.axis] < 0.0 ? 1.0 : 0.0;
    hit.steps = 0u;
    return hit;
}
