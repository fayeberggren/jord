// The colour a pixel receives from the voxels it covers.
#ifndef SHADING_GLSL
#define SHADING_GLSL
#include "hit.glsl"
#include "lighting.glsl"
#include "material.glsl"
#include "openness.glsl"
#include "rays.glsl"
#include "relief.glsl"
#include "sky.glsl"
#include "world.glsl"

// The axis that the largest faces of a plane's voxels look along.
int tread_axis(vec3 normal)
{
    vec3 size = abs(normal);
    return size.y >= max(size.x, size.z) ? 1 : size.x >= size.z ? 0 : 2;
}

// Where on the map the light on a hit is measured: every face of a full-size voxel has a single
// such point. It lies on the voxels' plane if they have one, which leaves out their steps.
vec3 light_position(Hit hit, Plane plane)
{
    vec3 inside = hit.position;
    if (hit.level == 0) {
        inside = vec3(0.5);
        inside[hit.axis] = hit.position[hit.axis];
    }
    if (plane.normal != vec3(0.0)) {
        int axis = tread_axis(plane.normal);
        vec3 from_middle = vec3(hit.cell & 3) + inside - 2.0;
        inside[axis] += (plane.distance - dot(plane.normal, from_middle)) / plane.normal[axis];
    }
    Eye eye = frame.eyes[hit.eye];
    vec3 way = vec3(world_voxel(hit) - eye.voxel) + inside * float(1 << hit.level) - eye.fraction;
    way.xz = turned(eye.turn, way.xz);
    return way;
}

// The pixel filter is a tent this many pixels wide on either side: narrow enough to
// keep detail, wide enough to leave no moire.
const float filter_radius = 0.8;

// The part of a plane that a pixel covers, in full-size voxels.
struct Footprint {
    vec3 normal;
    ivec3 origin;            // The world voxel that positions count from.
    vec3 view;               // Direction of the pixel's ray.
    vec3 centre;             // Where the ray meets the plane.
    vec3 right;              // How far the pixel's filter reaches from there, to the right
    vec3 up;                 // and upwards.
    vec3 to_sun;             // As for `face_lights`.
};
// For a plane through `centre` that faces the ray, where that has met something.
Footprint make_footprint(vec3 normal, ivec3 origin, vec3 centre, vec3 view, Hit hit)
{
    float reach = hit.depth * filter_radius;
    float slant = min(dot(normal, view), -1e-6);
    vec3 right = hit.right * reach;
    vec3 up = hit.down * -reach;
    right -= view * (dot(normal, right) / slant);
    up -= view * (dot(normal, up) / slant);
    return Footprint(normal, origin, view, centre, right, up, hit.to_sun);
}

// How much of the slopes of a leaf's quarters is shown, at so many metres from the camera. All of it
// where the level borders on finer voxels, and nothing where it borders on coarser ones. These have
// quarters where this level has leaves, with the same slopes, so both sides of a border look alike.
// Borders are not further away from where they should be than by the first of these factors.
const vec2 quarters_reach = vec2(1.5, 2.0);
float quarters_shown(int level, float metres)
{
    float away = metres / (frame.reach * float(1 << level));
    return 1.0 - smoothstep(quarters_reach.x, quarters_reach.y, away);
}
// The same plane with the slopes that are shown on the quarter that a cell is in.
Plane bent_plane(Plane plane, ivec3 cell, float shown)
{
    vec2 side = vec2(cell.xz & 2) - 1.0;
    vec3 signs = vec3(side, side.x * side.y);
    vec2 slope = slope_of(plane.normal)
        + shown * vec2(dot(plane.bend_x, signs), dot(plane.bend_z, signs));
    plane.normal = vec3(-slope.x, 1.0, -slope.y) / (abs(slope.x) + 1.0 + abs(slope.y));
    return plane;
}

// Of the variance of what changes with waves of some width along the ground, the share that is left
// between pixels that each show its mean under their filter. It is what remains of single waves in
// all directions, but falls more slowly, as noise has wider ones too.
float variance_between(Footprint footprint, float waves)
{
    vec2 right = footprint.right.xz / waves;
    vec2 up = footprint.up.xz / waves;
    float across = right.x * up.y - right.y * up.x;
    // The factor fits the noise of the terrain.
    const float factor = 2.2;
    return inversesqrt(1.0 + factor * (dot(right, right) + dot(up, up))
        + factor * factor * across * across);
}

// The sides of the rectangle on the ground that averages like a pixel's filter: those of a tent
// that reaches as far as the footprint.
vec2 footprint_sides(Footprint footprint)
{
    vec2 right = footprint.right.xz;
    vec2 up = footprint.up.xz;
    float across = right.x * up.y - right.y * up.x;
    float half_sum = 0.5 * (dot(right, right) + dot(up, up));
    float apart = sqrt(max(half_sum * half_sum - across * across, 0.0));
    return sqrt(2.0 * max(vec2(half_sum + apart, half_sum - apart), 0.0));
}

// Light on the face a ray hit, times the grain of its voxel. O(1).
float face_light(Hit hit, float shade, float openness)
{
    return shade * face_lights(bvec3(hit.is_upper), hit.to_sun, openness)[hit.axis]
        * contact_light(hit.piece, hit.cell, hit.axis, hit.is_upper ? 1 : -1);
}

// Mean grain over a pixel on the face a ray hit. Beyond the face's sides, the grain of the
// voxels next to it counts, as if they lay in the same plane. O(1).
float face_grain(Hit hit, vec3 view)
{
    if (hit.level > 0) {
        return mean_grain;
    }
    vec3 normal = vec3(0.0);
    normal[hit.axis] = -sign(view[hit.axis]);
    ivec3 voxel = world_voxel(hit);
    Footprint footprint = make_footprint(normal, voxel, hit.position, view, hit);
    vec3 width = max(abs(footprint.right) + abs(footprint.up), vec3(1e-6));
    bvec3 is_upper = greaterThan(hit.position, vec3(0.5));
    vec3 to_side = mix(hit.position, 1.0 - hit.position, is_upper);
    vec3 beyond = max(0.5 - to_side / width, vec3(0.0));
    int u = face_axes(hit.axis).x;
    int v = face_axes(hit.axis).y;
    ivec3 beside_u = ivec3(0);
    ivec3 beside_v = ivec3(0);
    beside_u[u] = is_upper[u] ? 1 : -1;
    beside_v[v] = is_upper[v] ? 1 : -1;
    return mix(mix(grain(voxel), grain(voxel + beside_u), beyond[u]),
        mix(grain(voxel + beside_v), grain(voxel + beside_u + beside_v), beyond[u]), beyond[v]);
}

// Share of a tent of `radius` around zero that lies below `end`.
float tent_below(float end, float radius)
{
    float x = clamp(end / radius, -1.0, 1.0);
    return x < 0.0 ? 0.5 * (1.0 + x) * (1.0 + x) : 1.0 - 0.5 * (1.0 - x) * (1.0 - x);
}
// Second integral of stripes of `width` around every whole number plus a half.
float stripes_integral(float position, float width)
{
    float whole = floor(position);
    float inside = position - whole;
    float begin = max(inside - 0.5 + 0.5 * width, 0.0);
    float end = max(inside - 0.5 - 0.5 * width, 0.0);
    return whole * width * (0.5 * whole + inside) + 0.5 * (begin * begin - end * end);
}
// Share of a tent around `position` covered by stripes of `width` that are centred
// on every whole number plus a half.
float stripes(float position, float radius, float width)
{
    if (radius > 16.0) {
        return width;
    }
    radius = max(radius, 1e-3);
    position -= floor(position);
    float sum = stripes_integral(position + radius, width) - 2.0 * stripes_integral(position, width)
        + stripes_integral(position - radius, width);
    return clamp(sum / (radius * radius), 0.0, 1.0);
}

// The normal of the slope in front of a hill's edge, for one behind it that faces away. It shows
// as much of itself to the `view` as the slope behind hides.
vec3 slope_in_front(vec3 normal, vec3 view)
{
    normal -= 2.0 * dot(normal, view) * view;
    return normal / dot(abs(normal), vec3(1.0));
}

// The components of a vector along these axes.
vec3 along(vec3 vector, ivec3 axes)
{
    return vec3(vector[axes.x], vector[axes.y], vector[axes.z]);
}

// Mean grain of the voxels that approximate a footprint's plane. The first of the `axes` is the
// plane's tread axis. Four voxels stand for all under the filter, and deviate from the mean as
// little as the average of all would. O(1).
float footprint_grain(Footprint footprint, ivec3 axes)
{
    vec3 outward = along(footprint.normal, axes);
    vec3 centre = along(footprint.centre, axes);
    vec2 right = along(footprint.right, axes).yz;
    vec2 up = along(footprint.up, axes).yz;
    // The voxels under the filter: a tent averages like a box half as wide again as one of its
    // sides.
    float count = 1.5 * 1.5 * abs(right.x * up.y - right.y * up.x);
    // The mean of more than 256 voxels differs too little from that of all to be seen.
    float strength = min(1.0, sqrt(4.0) * inversesqrt(max(count, 1.0)))
        * (1.0 - smoothstep(64.0, 256.0, count));
    if (strength == 0.0) {
        return mean_grain;
    }
    const vec2 offsets[4] = vec2[](vec2(-0.35, -0.15), vec2(0.15, -0.35), vec2(0.35, 0.15),
        vec2(-0.15, 0.35));
    float sum = 0.0;
    for (int i = 0; i < 4; ++i) {
        vec2 beside = floor(centre.yz + right * offsets[i].x + up * offsets[i].y);
        float height = centre.x - dot(outward.yz, beside + 0.5 - centre.yz) / outward.x;
        ivec3 voxel;
        voxel[axes.x] = int(outward.x > 0.0 ? floor(height - 0.5) : ceil(height - 0.5));
        voxel[axes.y] = int(beside.x);
        voxel[axes.z] = int(beside.y);
        sum += grain(footprint.origin + voxel);
    }
    return mix(mean_grain, sum / 4.0, strength);
}

// The share of risers in what a `view` sees of the voxels on a plane, and the share of joints
// in those risers. The view and the plane's `outward` normal are given along its tread, run,
// and joint axes.
vec2 riser_and_joint_share(vec3 outward, vec3 view)
{
    vec3 share = abs(outward);
    vec3 facing = -view * sign(outward);     // Positive where the faces are visible.
    vec3 area = share * abs(view);

    // Projected areas that remain visible: faces turned away from the viewer hide an
    // equal area of those behind them.
    vec3 visible = mix(vec3(0.0), area, greaterThan(facing, vec3(0.0)));
    float hidden = dot(area - visible, vec3(1.0));
    if (hidden > 0.0 && facing.x > 0.0) {
        int beside = facing.y > 0.0 ? 1 : 2;
        int behind = 3 - beside;
        float of_side = 0.0;
        if (facing[beside] > 0.0) {
            float ratio = abs(view[beside]) / max(abs(view.x), 1e-6)
                * min(1.0, share[beside] / max(share[behind], 1e-6));
            float portion = ratio <= 1.0 ? 0.5 * ratio : 1.0 - 0.5 / ratio;
            of_side = clamp(hidden * portion, max(0.0, hidden - area.x),
                min(hidden, area[beside]));
        }
        visible[beside] = max(visible[beside] - of_side, 0.0);
        visible.x = max(visible.x - (hidden - of_side), 0.0);
    }
    float risers = visible.y + visible.z;
    return vec2(risers / max(risers + visible.x, 1e-6), visible.z / max(risers, 1e-6));
}

// The axes of a plane's treads, and of the more and the less of its risers.
ivec3 step_axes(vec3 normal)
{
    int tread = tread_axis(normal);
    int run = face_axes(tread).x;
    int joint = face_axes(tread).y;
    return abs(normal[joint]) > abs(normal[run]) ? ivec3(tread, joint, run)
        : ivec3(tread, run, joint);
}

// Mean light on the voxels that approximate a footprint's plane, times their grain.
//
// Such voxels form steps: treads facing the plane's main axis, and one voxel apart
// along it risers facing the other two. Risers form the same pattern again: long
// runs facing one axis, joined by single voxels facing the other. Both are stripes
// in some direction on the plane, whose average over a pixel has a closed form. It
// does not depend on the level a ray ended in, so levels cannot be told apart.
// O(risers under the pixel), at most six.
float plane_light(Footprint footprint, float openness)
{
    ivec3 axes = step_axes(footprint.normal);
    // From here on x is the tread, y the run, and z the joint axis.
    vec3 outward = along(footprint.normal, axes);
    vec3 view = along(footprint.view, axes);
    vec3 centre = along(footprint.centre, axes);
    vec3 right = along(footprint.right, axes);
    vec3 up = along(footprint.up, axes);
    vec3 light = along(face_lights(greaterThan(footprint.normal, vec3(0.0)), footprint.to_sun,
        openness) * mean_contact_light(footprint.normal), axes);
    vec2 shares = riser_and_joint_share(outward, view);
    float riser_share = shares.x;
    float joint_share = shares.y;

    float upwards = sign(outward.x);
    float height = centre.x * upwards;
    float radius = max(length(vec2(right.x, up.x)), 1e-3);
    float riser = stripes(height, radius, riser_share);

    // Average the joints riser by riser while single risers can be told apart.
    float joints = riser * joint_share;
    float detail = clamp(3.0 - 1.5 * radius, 0.0, 1.0);
    if (detail > 0.0 && joint_share > 0.0 && joint_share < 1.0) {
        vec2 slope = -outward.yz / abs(outward.x);
        float climb = dot(slope, view.yz);
        climb = climb < 0.0 ? min(climb, -1e-6) : max(climb, 1e-6);
        float across = view.y / climb;
        float joint_radius = length(vec2(right.y - across * right.x * upwards,
            up.y - across * up.x * upwards));
        float sum = 0.0;
        float half_share = 0.5 * riser_share;
        float level = floor(height - radius - half_share + 0.5) + 0.5;
        [[dont_unroll]] for (int i = 0; i < 6 && level - half_share < height + radius; ++i, level += 1.0) {
            float covered = tent_below(level + half_share - height, radius)
                - tent_below(level - half_share - height, radius);
            float place = centre.y - across * (height - level);
            sum += covered * stripes(place, joint_radius, joint_share);
        }
        joints = mix(joints, sum, detail);
    }

    return footprint_grain(footprint, axes)
        * (joints * light.z + max(riser - joints, 0.0) * light.y + (1.0 - riser) * light.x);
}

// Mean light on the voxels of ground that is rougher than its plane, times their grain. Single
// steps cannot be told apart there. The footprint's normal is that of `bent_plane`, and the more
// ground the pixel covers besides the quarter or leaf with that slope, the less it shows of it. O(1).
float rough_light(Footprint footprint, Hit hit, Plane plane, float shown, float openness)
{
    float cell = float(1 << hit.level);
    float known = mix(slopes_left(vec2(4.0 * cell)), slopes_left(vec2(2.0 * cell)), shown * shown);
    float slopes = min(slopes_left(footprint_sides(footprint)) / known, 1.0);
    float heights = variance_between(footprint, frame.broadest_waves);
    vec2 slope = slope_of(footprint.normal);
    // The slope is one of many that are spread like this along each axis, and all others count as
    // roughness. How rough the ground is depends on its height, which changes over the widest
    // waves: beyond them, a pixel shows the ground as rough as all of the planet.
    float variance = 0.5 * dot(slope, slope);
    vec2 rough = hit.steepness * vec2(frame.roughness, plane.roughness);
    // Of the slopes of the quarters, what is not shown.
    float bends = 0.5 * (dot(plane.bend_x, plane.bend_x) + dot(plane.bend_z, plane.bend_z))
        * (1.0 - shown * shown);
    float whole = mix(rough.x * rough.x, rough.y * rough.y + bends + variance, heights);
    // Rays meet slopes that face the view more often than others, on average by `variance` for each
    // unit that the view goes along the ground on its way down, less where hills hide others.
    vec2 along = footprint.view.xz;
    vec2 preferred = variance * along
        / sqrt(footprint.view.y * footprint.view.y + 0.64 * whole * dot(along, along));
    float kept = sqrt(slopes);
    return footprint_grain(footprint, step_axes(footprint.normal))
        * relief_light(kept * (slope - preferred) + slopes * preferred,
            sqrt(max(whole - slopes * variance, 0.0)), footprint.view, footprint.to_sun, openness);
}

// Offsets of a pixel's samples in units of `filter_radius`, spread so that each has
// the same weight under a tent and no two share a row or column.
const vec2 sample_offsets[8] = vec2[](
    vec2(-0.646, -0.134), vec2(-0.388, 0.646), vec2(-0.209, -0.388), vec2(-0.065, 0.209),
    vec2(0.065, -0.646), vec2(0.209, 0.388), vec2(0.388, -0.065), vec2(0.646, 0.065));

// The most voxels that a ray passes between the plane's highest and lowest steps. At the
// flattest angles in use, a few rays would pass more.
const int step_limit_of_samples = 32;

// As `plane_light`, but looks at the single voxels: it walks eight rays through the
// voxels that approximate the plane, which needs no memory reads.
// O(samples * voxels between the plane's highest and lowest steps).
float stepped_light(Footprint footprint, float openness)
{
    // Mirror the axes so that rays never decrease a coordinate.
    bvec3 is_mirrored = lessThan(footprint.view, vec3(0.0));
    vec3 flip = mix(vec3(1.0), vec3(-1.0), is_mirrored);
    vec3 normal = footprint.normal * flip;
    vec3 speed = max(footprint.view * flip, vec3(1e-6));
    vec3 slowness = 1.0 / speed;
    vec3 light = face_lights(is_mirrored, footprint.to_sun, openness);
    // Voxels are solid when their centre is not above the plane, so nothing solid
    // reaches further than half the sum of the normal's components.
    vec3 centre = footprint.centre * flip + speed * (0.5 / dot(footprint.normal, footprint.view));
    vec3 right = footprint.right * flip;
    vec3 up = footprint.up * flip;
    float distance = dot(footprint.normal, footprint.centre);

    float sum = 0.0;
    [[dont_unroll]] for (int i = 0; i < 8; ++i) {
        vec3 start = centre + right * sample_offsets[i].x + up * sample_offsets[i].y;
        vec3 cell = floor(start);
        vec3 sides = (cell + 1.0 - start) * slowness;
        float above = dot(normal, cell + 0.5) - distance;
        vec3 crossed = vec3(0.0, 1.0, 0.0);
        [[dont_unroll]] for (int step_index = 0; step_index < step_limit_of_samples && above > 0.0; ++step_index) {
            float side = min(sides.x, min(sides.y, sides.z));
            crossed = sides.x == side ? vec3(1.0, 0.0, 0.0)
                : sides.y == side ? vec3(0.0, 1.0, 0.0) : vec3(0.0, 0.0, 1.0);
            sides += crossed * slowness;
            cell += crossed;
            above += dot(crossed, normal);
        }
        // `contact_light`, with the plane deciding which cells are solid.
        float front = above - dot(crossed, normal);
        vec3 rises = abs(normal) * (1.0 - crossed);
        float both = dot(rises, vec3(1.0));
        float difference = 2.0 * max(rises.x, max(rises.y, rises.z)) - both;
        float count = dot(vec3(greaterThanEqual(rises, vec3(front))), vec3(1.0))
            + float(both >= front) + float(difference >= front);
        ivec3 voxel = footprint.origin + ivec3(mix(cell, -1.0 - cell, is_mirrored));
        sum += dot(crossed, light) * grain(voxel) * (1.0 - contact_strength / 8.0 * count);
    }
    return sum / 8.0;
}

// Which method draws a voxel. Where two limits stand together, one method fades into the next
// between them.
//
// By its width in pixels: below, single voxels cannot be told apart, and above, a pixel shows
// little more than one face.
const vec2 distinct_width = vec2(0.8, 1.1);
const vec2 single_face_width = vec2(2.5, 3.5);
// By how flat the view of its plane is, as the cosine to the plane's normal. At flatter angles
// a ray passes too many voxels to walk through them.
const vec2 stepped_slant = vec2(0.03, 0.05);
// Planes seen even flatter than these do not fill a pixel, or do not describe what can be seen
// of their voxels.
const float full_slant = 0.05;
const float visible_slant = 0.03;

// What a view ray sees that hit nothing.
vec3 colour_beyond(Hit hit, vec3 direction)
{
    return hit.is_buried ? vec3(0.0) : sky_colour(direction);
}
// What a pixel sees around the point its centre ray hit. Voxels a few pixels wide are
// looked up, smaller ones follow from the plane they approximate. `sharpness` is how much
// more rays through the pixel would improve the colour: not where a plane fills it.
vec3 surface_colour(Hit hit, vec3 direction, out float sharpness)
{
    sharpness = 0.0;
    if (!hit.is_found) {
        return colour_beyond(hit, direction);
    }
    float pixels = 1.0 / (hit.crowding * hit.depth * frame.pixel);
    float distinct = smoothstep(distinct_width.x, distinct_width.y, pixels);
    Plane plane = hit_plane(hit);
    float openness = openness_at(light_position(hit, plane));
    float shown = 0.0;
    if (plane.roughness > 0.0) {
        shown = quarters_shown(hit.level, hit.depth / dot(direction, frame.forward));
        plane = bent_plane(plane, hit.cell, shown);
    }
    vec3 view = normalize(hit.way);
    float slant = dot(plane.normal, view);
    float single_face = hit.level > 0 ? 0.0
        : smoothstep(single_face_width.x, single_face_width.y, pixels);
    // Where a plane faces away, it does not describe what can be seen of its voxels.
    single_face = max(single_face, distinct * smoothstep(-visible_slant, 0.0, slant));
    if (plane.normal == vec3(0.0)) {
        single_face = 1.0;
    }
    // Planes seen from their side fill a pixel only if the ground is perfectly flat.
    sharpness = max(single_face, smoothstep(-full_slant, 0.0, slant));
    float light = 0.0;
    if (single_face > 0.0) {
        light = single_face * face_light(hit, face_grain(hit, view), openness);
    }
    if (single_face < 1.0) {
        vec3 position = vec3(hit.cell & 3) + hit.position - 2.0;
        vec3 normal = plane.normal;
        if (slant < 0.0) {
            position += view * ((plane.distance - dot(normal, position)) / slant);
        } else {
            // The voxel stands out of the edge of a hill. Of what is that thin, the slope in
            // front can be seen, not the one behind.
            normal = slope_in_front(normal, view);
        }
        ivec3 origin = (hit.cell & ~3) + 2 << hit.level;
        Footprint footprint = make_footprint(normal, origin, position * float(1 << hit.level), view,
            hit);
        float stepped = distinct * smoothstep(stepped_slant.x, stepped_slant.y, abs(slant));
        if (stepped > 0.0) {
            light += (1.0 - single_face) * stepped * stepped_light(footprint, openness);
        }
        if (stepped < 1.0) {
            light += (1.0 - single_face) * (1.0 - stepped) * (plane.roughness > 0.0
                ? rough_light(footprint, hit, plane, shown, openness)
                : plane_light(footprint, openness));
        }
    }
    return light * base_colour();
}
#endif
