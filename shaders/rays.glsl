// The rays through the image, and the way they take over the flat map of the planet.
#ifndef RAYS_GLSL
#define RAYS_GLSL
#include "world.glsl"

// Distance to what a ray never meets, in metres.
const float endless = 1e30;

// The ray through a place in the image, in pixels. It reaches one metre deep into the scene, so
// it changes evenly from place to place.
vec3 ray_through(vec2 pixel)
{
    vec2 position = pixel / frame.image * 2.0 - 1.0;
    return frame.forward + position.x * frame.right - position.y * frame.up;
}
vec3 view_ray(vec2 pixel)
{
    return normalize(ray_through(pixel));
}

// Points in a plane are complex numbers.
vec2 product(vec2 a, vec2 b)
{
    return vec2(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x);
}
vec2 quotient(vec2 a, vec2 b)
{
    return vec2(dot(a, b), a.y * b.x - a.x * b.y) / dot(b, b);
}
// The square root that lies to the right. Jumps where numbers cross the negative ones.
vec2 root(vec2 a)
{
    float larger = sqrt(0.5 * (length(a) + abs(a.x)));
    float smaller = 0.5 * a.y / max(larger, 1e-30);
    return a.x >= 0.0 ? vec2(larger, smaller) : vec2(abs(smaller), a.y < 0.0 ? -larger : larger);
}

// Where a view ray is after some metres, as seen from the planet's centre.
struct Sight {
    float climb;             // By how much the square of the distance from there has grown.
    float distance;          // In metres.
    // In which direction it lies: the tangent of half the angle to the camera's, turned like the
    // ray.
    vec2 point;
};
// Of the square of the distance from there, how much is left at least. That is deeper than any
// voxels are, and leaves all numbers finite.
const float least_square = 1e-8;
Sight sight_at(vec3 direction, float t)
{
    float square = frame.distance * frame.distance;
    float climb = max(t * (2.0 * frame.distance * direction.y + t), (least_square - 1.0) * square);
    float distance = sqrt(square + climb);
    float below = max(distance + frame.distance + t * direction.y, 1e-6 * frame.distance);
    return Sight(climb, distance, t / below * direction.xz);
}

// The terms of the series around a corner, as CORNER in src/globe.rs, and of its slope.
const float corner_series[corner_terms] = float[](1.33333333, -0.164991582, 0.178819444,
    -0.261517607, 0.461303113, -0.898899893, 1.87039243, -4.0743934);
const float corner_share = 2.4748737341529163;

// Whether a point is so close to the camera that no corner matters.
bool is_plain(vec2 point)
{
    vec2 share = product(point, frame.corners[0].closeness);
    return frame.corner_count == 0u || dot(share, share) < path_reach * path_reach;
}
// The corner that is closest to a point. O(corners).
int closest_corner(vec2 point)
{
    int closest = 0;
    float least = endless;
    for (int i = 0; i < int(frame.corner_count); ++i) {
        vec2 way = frame.corners[i].point - point;
        float distance = dot(way, way) / (1.0 + frame.corners[i].size2);
        closest = distance < least ? i : closest;
        least = min(least, distance);
    }
    return closest;
}
// The corner that `place_at` and `slope_at` need for a point.
int corner_for(vec2 point)
{
    return is_plain(point) ? 0 : closest_corner(point);
}
// Whether another corner lies between the camera and what is close to this one.
bool is_behind(Corner corner, vec2 point)
{
    return dot(corner.gates[0], point) > 0.0 && dot(corner.gates[1], point) > 0.0;
}
// The way over the map from below the camera to a point that is plain, but for the caps.
// O(path_terms).
vec2 plain_way(vec2 point)
{
    vec2 share = product(point, frame.corners[0].closeness);
    vec2 way = frame.chart[path_terms - 1];
    [[unroll]] for (int i = path_terms - 2; i >= 0; --i) {
        way = product(way, share) + frame.chart[i];
    }
    return product(way, share);
}
// The way from a corner to a point that is closest to it, but for the cap. O(corner_terms).
vec2 way_from_corner(Corner corner, vec2 point)
{
    vec2 share = product(point, corner.closeness);
    vec2 seen = quotient(vec2(1.0, 0.0) - share, vec2(1.0, 0.0) + corner.size2 * share);
    vec2 cube = product(product(product(seen, seen), seen), corner.cube);
    vec2 way = vec2(corner_series[corner_terms - 1], 0.0);
    [[unroll]] for (int i = corner_terms - 2; i >= 0; --i) {
        way = product(way, cube) + vec2(corner_series[i], 0.0);
    }
    vec2 half_power = root(seen);
    return product(corner.scale, product(way, product(half_power, root(half_power))));
}

// The caps around corners, as `capped` in src/globe.rs: the sixth power of what a way from the
// corner is multiplied with, by its share of the cap, squared.
float cap_filling(float share)
{
    share = min(share, 1.0);
    return share * (3.0 - share * (3.0 - share));
}
float cap_share(vec2 way)
{
    return dot(way, way) / (frame.cap * frame.cap);
}
vec2 capped(vec2 way)
{
    return way * pow(cap_filling(cap_share(way)), 1.0 / 6.0);
}
// How a way from below the camera changes with the cap of the closest corner. Exact for short
// ways too.
vec2 capped_from_camera(vec2 way)
{
    float growth = dot(way, 2.0 * frame.from_corner + way) / (frame.cap * frame.cap);
    float before = cap_share(frame.from_corner);
    vec2 shares = vec2(before, before + growth);
    if (min(shares.x, shares.y) >= 1.0) {
        return way;
    }
    vec2 rest = max(1.0 - shares, 0.0);
    float fall = rest.x > 0.0 && rest.y > 0.0 ? growth : rest.x - rest.y;
    float filling = cap_filling(shares.x);
    float change = fall * (dot(rest, rest) + rest.x * rest.y) / filling;
    // (1 + change)^(1 / 6) - 1, which has too few digits for small changes.
    float more = abs(change) > 0.05 ? pow(1.0 + change, 1.0 / 6.0) - 1.0
        : change / 6.0 * (1.0 - change * (5.0 / 12.0) * (1.0 - change * (11.0 / 18.0)
            * (1.0 - change * (17.0 / 24.0) * (1.0 - change * (23.0 / 30.0)))));
    return pow(filling, 1.0 / 6.0) * (way + more * (way + frame.from_corner));
}

// The place on the map in a direction from the planet's centre, which lies closest to the corner
// with some index. O(corner_terms + path_terms).
vec2 place_at(vec2 point, int closest)
{
    if (is_plain(point)) {
        vec2 way = plain_way(point);
        return frame.corner_count == 0u ? way : capped_from_camera(way);
    }
    Corner corner = frame.corners[closest];
    vec2 place = corner.place + capped(way_from_corner(corner, point));
    return is_behind(corner, point) ? corner.pivot + product(corner.turn, place - corner.pivot)
        : place;
}

// How places on the map change with the point.
struct Slope {
    vec2 turn;               // First, ways are multiplied with this.
    vec2 stretch;            // Then they grow along this, by the square of its length.
};
// As for `place_at`. O(corner_terms + path_terms).
Slope slope_at(vec2 point, int closest)
{
    Slope slope;
    slope.stretch = vec2(0.0);
    vec2 way;
    vec2 turn = vec2(1.0, 0.0);
    if (is_plain(point)) {
        vec2 share = product(point, frame.corners[0].closeness);
        vec2 sum = float(path_terms) * frame.chart[path_terms - 1];
        [[unroll]] for (int i = path_terms - 2; i >= 0; --i) {
            sum = product(sum, share) + float(i + 1) * frame.chart[i];
        }
        slope.turn = product(sum, frame.corners[0].closeness);
        if (frame.corner_count == 0u) {
            return slope;
        }
        way = frame.from_corner + plain_way(point);
    } else {
        Corner corner = frame.corners[closest];
        vec2 share = product(point, corner.closeness);
        vec2 below = vec2(1.0, 0.0) + corner.size2 * share;
        vec2 seen = quotient(vec2(1.0, 0.0) - share, below);
        vec2 cube = product(product(product(seen, seen), seen), corner.cube);
        vec2 rest = vec2(1.0, 0.0) + corner_share * cube - product(cube, cube);
        slope.turn = quotient(-(1.0 + corner.size2) * product(corner.scale, corner.closeness),
            product(product(below, below), product(root(root(seen)), root(root(rest)))));
        way = way_from_corner(corner, point);
        if (is_behind(corner, point)) {
            turn = corner.turn;
        }
    }
    float share = cap_share(way);
    if (share < 1.0) {
        float filling = cap_filling(share);
        slope.turn *= pow(filling, 1.0 / 6.0);
        slope.stretch = way * ((1.0 - share) / (frame.cap * sqrt(filling)));
    }
    return Slope(product(slope.turn, turn), product(slope.stretch, turn));
}

// Where a view ray has got to.
struct Reached {
    float t;                 // Metres from the camera.
    Sight sight;
    int corner;              // The closest one of the cube, if the frame has any.
    // On the map, which shows the ground without a bend. Heights are logarithms, so voxels keep
    // their shape at any depth.
    vec3 position;
};
// O(1).
float height_at(Sight sight)
{
    // log(1 + growth) / 2 has too few digits where little grows.
    float square = frame.distance * frame.distance;
    float part = sight.climb / (2.0 * square + sight.climb);
    float part2 = part * part;
    float height = part2 < 0.03 ? part * (1.0 + part2 * (1.0 / 3.0 + part2 * 0.2))
        : 0.5 * log(1.0 + sight.climb / square);
    return frame.radius * height;
}
// O(corners + corner_terms + path_terms).
Reached reached_after(vec3 direction, float t)
{
    Sight sight = sight_at(direction, t);
    int corner = frame.corner_count == 0u ? 0 : closest_corner(sight.point);
    vec2 place = place_at(sight.point, corner);
    return Reached(t, sight, corner, vec3(place.x, height_at(sight), place.y));
}
// The position alone. O(corners + corner_terms + path_terms).
vec3 ray_path(vec3 direction, float t)
{
    Sight sight = sight_at(direction, t);
    vec2 place = place_at(sight.point, corner_for(sight.point));
    return vec3(place.x, height_at(sight), place.y);
}

// The map around a place, close enough to it that the planet is flat there.
struct Ground {
    vec3 up;                 // There, in the camera's directions.
    Slope slope;             // From metres along the ground, in the camera's directions, to voxels.
    float rise;              // Voxels per metre upwards.
};
// Around where a view ray has got to after some metres. O(corner_terms + path_terms).
Ground ground_at(vec3 direction, float t, Sight sight, int corner)
{
    Slope slope = slope_at(sight.point, corner);
    slope.turn *= 0.5 * (1.0 + dot(sight.point, sight.point)) / sight.distance;
    vec3 up = (t * direction + vec3(0.0, frame.distance, 0.0)) / sight.distance;
    return Ground(up, slope, frame.radius / sight.distance);
}
Ground ground_at(vec3 direction, Reached reached)
{
    return ground_at(direction, reached.t, reached.sight, reached.corner);
}
// O(corners + corner_terms + path_terms).
Ground ground_at(vec3 direction, float t)
{
    Sight sight = sight_at(direction, t);
    return ground_at(direction, t, sight, corner_for(sight.point));
}
// Splits a way through space into its parts upwards there, as y, and along the ground, which is
// turned against that below the camera, about an axis across the ray.
vec3 at_ground(Ground ground, vec3 way)
{
    float upward = dot(way, ground.up);
    vec2 along = way.xz - ground.up.xz * ((upward + way.y) / (1.0 + ground.up.y));
    return vec3(along.x, upward, along.y);
}
// Turns a way through space into one over the map there, from metres into voxels.
vec3 on_map(Ground ground, vec3 way)
{
    way = at_ground(ground, way);
    vec2 place = product(way.xz, ground.slope.turn);
    place += ground.slope.stretch * dot(ground.slope.stretch, place);
    return vec3(place.x, way.y * ground.rise, place.y);
}
// How far a direction leads the way that each face of the voxels there looks, as if these were
// cubes in the caps around corners too.
vec3 towards_faces(Ground ground, vec3 direction)
{
    direction = at_ground(ground, direction);
    vec2 along = product(direction.xz, normalize(ground.slope.turn));
    return vec3(along.x, direction.y, along.y);
}
// The most voxels that a metre in any direction can lead across.
float crowding(Slope slope)
{
    return length(slope.turn) * (1.0 + dot(slope.stretch, slope.stretch));
}
float crowding(Ground ground)
{
    return max(crowding(ground.slope), ground.rise);
}
// How many voxels upwards a rise of one metre for each along the ground is for each voxel along it:
// the mean of all ways in the caps around corners, where voxels are longer one way.
float steepness(Ground ground)
{
    Slope slope = ground.slope;
    return ground.rise / (length(slope.turn) * sqrt(1.0 + dot(slope.stretch, slope.stretch)));
}

// About the most voxels that a radian along the ground can lead across, at an angle from the
// closest corner of the cube.
float crowding_near_corner(float angle)
{
    return frame.cap / frame.cap_angle * min(0.9 * sqrt(sqrt(frame.cap_angle / angle)), 1.2);
}
// How far a ray can be followed as a straight line from somewhere on, onwards or back, in
// metres: so far that it leaves the line by no more than an eighth of a voxel of a level, or by
// some `pixels` where only the grid bends it. O(1).
float chord_from(Level level, vec3 direction, Reached from, bool is_onwards, float pixels)
{
    Sight sight = from.sight;
    float straight = level.chord * sight.distance;
    vec2 heading = is_onwards ? direction.xz : -direction.xz;
    if (frame.corner_count == 0u || dot(heading, heading) == 0.0) {
        return straight;
    }
    // The way to the closest corner, along the ray and across it.
    vec2 way = quotient(frame.corners[from.corner].point - sight.point, normalize(heading))
        * (2.0 * sight.distance / (1.0 + dot(sight.point, sight.point)));
    float distance2 = dot(way, way);
    // Voxels become narrower towards the corner, which bends the ray away from it: here, and
    // where it passes the corner. The steeper a ray is, the less it bends for its length. All of
    // this is relative to the planet's own bend, which `level.chord` takes into account.
    float across = max(abs(way.y), 1e-20);
    vec2 crowds = vec2(crowding_near_corner(sqrt(distance2) / sight.distance),
        crowding_near_corner(across / sight.distance));
    // 0.45 is the most that a test of rays around a corner has shown.
    vec2 bends = 0.45 * crowds * vec2(across / distance2, 1.0 / across) * sight.distance
        / frame.radius * dot(heading, heading);
    // Metres across a voxel.
    float edge = level.voxel * sight.distance / frame.radius;
    bends /= max(8.0 * pixels * frame.pixel * from.t / edge, 1.0);
    vec2 chords = straight * inversesqrt(sqrt(1.0 + bends * bends));
    float chord = way.x > 0.0 ? min(chords.x, max(0.5 * way.x, chords.y)) : chords.x;
    // A quarter of a voxel is straight enough even right at a corner.
    return max(chord, 0.25 * edge);
}
// Corrects how far a ray has got after about `t` metres: a straight line leads to the same
// places as the ray, but not quite as fast. `position` is where the line has got to on the map.
// O(corners + corner_terms + path_terms).
Reached corrected(vec3 direction, float t, vec3 position)
{
    Reached reached = reached_after(direction, t);
    if (frame.corner_count != 0u) {
        vec3 velocity = on_map(ground_at(direction, reached), direction);
        float more = dot(position - reached.position, velocity) / dot(velocity, velocity);
        reached.t += more;
        reached.position += more * velocity;
    }
    return reached;
}

// How far a ray gets through space before it may meet anything, in metres, or `endless` if it
// passes the planet. The same for all rays that are at most `width` away from it, relative to
// their length. O(1).
float way_through_space(vec3 direction, float width)
{
    // How far away and how far from the centre the closest place is.
    float closest = -direction.y * frame.distance;
    float height = length(direction.xz) * frame.distance;
    float top = frame.top + width * max(closest, 0.0);
    if (frame.distance <= top) {
        return 0.0;
    }
    return closest <= 0.0 || height >= top ? endless
        : max(closest - sqrt((top - height) * (top + height)), 0.0);
}
#endif
