// The colour a pixel receives from the voxels it covers.

// The axis that the largest faces of a plane's voxels look along.
int tread_axis(Plane plane)
{
    vec3 size = abs(plane.normal);
    return size.y >= max(size.x, size.z) ? 1 : size.x >= size.z ? 0 : 2;
}

// Where the light on a hit is measured, relative to the camera in metres: every face of a
// full-size voxel has a single such point. It lies on the voxels' plane if they have one,
// which leaves out their steps.
vec3 light_position(Hit hit, Plane plane)
{
    vec3 inside = hit.position;
    if (hit.level == 0) {
        inside = vec3(0.5);
        inside[hit.axis] = hit.position[hit.axis];
    }
    if (plane.normal != vec3(0.0)) {
        int axis = tread_axis(plane);
        vec3 from_middle = vec3(hit.cell & 3) + inside - 2.0;
        inside[axis] += (plane.distance - dot(plane.normal, from_middle)) / plane.normal[axis];
    }
    Level level = frame.levels[hit.level];
    return (vec3(hit.cell - level.camera_cell) + inside - level.camera_fraction) * level.voxel;
}

// Grain of the voxel a ray hit.
float point_grain(Hit hit)
{
    return hit.level == 0 ? grain(world_voxel(0, hit.cell)) : mean_grain;
}

// Colour of the exact point a ray hit, for a voxel of this grain: every voxel face has a
// single one.
vec3 point_colour(Hit hit, float shade, float openness)
{
    bool is_positive = hit.velocity[hit.axis] < 0.0;
    return base_colour() * (shade * face_lights(bvec3(is_positive), openness)[hit.axis]
        * contact_light(hit.level, hit.cell, hit.axis, is_positive ? 1 : -1));
}

// The pixel filter is a tent this many pixels wide on either side: narrow enough to
// keep detail, wide enough to leave no moire.
const float filter_radius = 0.8;

// How far a pixel's filter reaches to the right and upwards on the plane its ray meets
// after `t` metres, in full-size voxels.
struct Footprint {
    vec3 right;
    vec3 up;
};
Footprint footprint_on(vec3 normal, vec3 view, vec3 direction, float t)
{
    float reach = dot(direction, frame.forward) * t * filter_radius * 2.0 / voxel_edge;
    float slant = min(dot(normal, view), -1e-6);
    Footprint footprint;
    footprint.right = frame.right * (reach / frame.image.x);
    footprint.up = frame.up * (reach / frame.image.y);
    footprint.right -= view * (dot(normal, footprint.right) / slant);
    footprint.up -= view * (dot(normal, footprint.up) / slant);
    return footprint;
}

// Mean grain over a pixel on the face a ray hit. Beyond the face's sides, the grain of the
// voxels next to it counts, as if they lay in the same plane. O(1).
float face_grain(Hit hit, vec3 direction)
{
    if (hit.level > 0) {
        return mean_grain;
    }
    vec3 normal = vec3(0.0);
    normal[hit.axis] = -sign(hit.velocity[hit.axis]);
    Footprint footprint = footprint_on(normal, normalize(hit.velocity), direction, hit.t);
    vec3 width = max(abs(footprint.right) + abs(footprint.up), vec3(1e-6));
    bvec3 is_upper = greaterThan(hit.position, vec3(0.5));
    vec3 to_side = mix(hit.position, 1.0 - hit.position, is_upper);
    vec3 beyond = max(0.5 - to_side / width, vec3(0.0));
    int u = hit.axis == 0 ? 1 : 0;
    int v = hit.axis == 2 ? 1 : 2;
    ivec3 beside_u = ivec3(0);
    ivec3 beside_v = ivec3(0);
    beside_u[u] = is_upper[u] ? 1 : -1;
    beside_v[v] = is_upper[v] ? 1 : -1;
    ivec3 voxel = world_voxel(0, hit.cell);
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

// The slope in front of a hill's edge, for a plane behind it that faces away: it shows as much
// of itself to the `view` as the plane hides, and passes through the same `position`.
Plane slope_in_front(Plane behind, vec3 view, vec3 position)
{
    vec3 normal = behind.normal - 2.0 * dot(behind.normal, view) * view;
    normal /= dot(abs(normal), vec3(1.0));
    return Plane(normal, dot(normal, position));
}

// Mean grain over a pixel of the full-size voxels that approximate a plane. The pixel's
// filter reaches `right` and `up` around `point`, given in the plane's three `axes`, of
// which the first is its tread axis. Four voxels stand for all under the filter, and deviate
// from the mean as little as the average of all would. O(1).
float plane_grain(vec3 outward, vec3 point, vec2 right, vec2 up, ivec3 axes, ivec3 middle)
{
    float count = 2.25 * abs(right.x * up.y - right.y * up.x);
    float strength = min(1.0, 2.0 * inversesqrt(max(count, 1.0)))
        * (1.0 - smoothstep(64.0, 256.0, count));
    if (strength == 0.0) {
        return mean_grain;
    }
    const vec2 offsets[4] = vec2[](vec2(-0.35, -0.15), vec2(0.15, -0.35), vec2(0.35, 0.15),
        vec2(-0.15, 0.35));
    float sum = 0.0;
    for (int i = 0; i < 4; ++i) {
        vec2 beside = floor(point.yz + right * offsets[i].x + up * offsets[i].y);
        float height = point.x - dot(outward.yz, beside + 0.5 - point.yz) / outward.x;
        ivec3 voxel;
        voxel[axes.x] = int(outward.x > 0.0 ? floor(height - 0.5) : ceil(height - 0.5));
        voxel[axes.y] = int(beside.x);
        voxel[axes.z] = int(beside.y);
        sum += grain(middle + voxel);
    }
    return mix(mean_grain, sum / 4.0, strength);
}

// Light of the full-size voxels that approximate a plane facing the camera, averaged
// over the pixel.
//
// Such voxels form steps: treads facing the plane's main axis, and one voxel apart
// along it risers facing the other two. Risers form the same pattern again: long
// runs facing one axis, joined by single voxels facing the other. Both are stripes
// in some direction on the plane, whose average over a pixel has a closed form. It
// does not depend on the level a ray ended in, so levels cannot be told apart.
//
// `position` is relative to the plane's origin, in cells `scale` voxels wide. `middle` is
// the world voxel at that origin. O(risers under the pixel), at most six.
float plane_light(Plane plane, vec3 position, vec3 velocity, vec3 direction, float t, float scale,
    ivec3 middle, float openness)
{
    vec3 normal = plane.normal;
    vec3 size = abs(normal);
    int tread = tread_axis(plane);
    int run = tread == 0 ? 1 : 0;
    int joint = tread == 2 ? 1 : 2;
    if (size[joint] > size[run]) {
        int swapped = run;
        run = joint;
        joint = swapped;
    }
    // From here on x is the tread, y the run, and z the joint axis.
    vec3 outward = vec3(normal[tread], normal[run], normal[joint]);
    vec3 share = abs(outward);
    vec3 view = normalize(velocity);
    view = vec3(view[tread], view[run], view[joint]);
    vec3 facing = -view * sign(outward);     // Positive where the faces are visible.
    vec3 area = share * abs(view);
    vec3 light = face_lights(greaterThan(normal, vec3(0.0)), openness) * mean_contact_light(normal);
    light = vec3(light[tread], light[run], light[joint]);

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
    float riser_share = risers / max(risers + visible.x, 1e-6);
    float joint_share = visible.z / max(risers, 1e-6);

    // Where the view ray meets the plane, and where the next pixels' rays do, in
    // full-size voxels.
    float slant = min(dot(outward, view), -1e-6);
    vec3 start = vec3(position[tread], position[run], position[joint]);
    vec3 point = (start + view * ((plane.distance - dot(outward, start)) / slant)) * scale;
    Footprint footprint = footprint_on(normal, normalize(velocity), direction, t);
    vec3 right = vec3(footprint.right[tread], footprint.right[run], footprint.right[joint]);
    vec3 up = vec3(footprint.up[tread], footprint.up[run], footprint.up[joint]);

    float upwards = sign(outward.x);
    float height = point.x * upwards;
    float radius = max(length(vec2(right.x, up.x)), 1e-3);
    float riser = stripes(height, radius, riser_share);

    // Average the joints riser by riser while single risers can be told apart.
    float joints = riser * joint_share;
    float detail = clamp(3.0 - 1.5 * radius, 0.0, 1.0);
    if (detail > 0.0 && joint_share > 0.0 && joint_share < 1.0) {
        vec2 slope = -outward.yz / share.x;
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
            float along = point.y - across * (height - level);
            sum += covered * stripes(along, joint_radius, joint_share);
        }
        joints = mix(joints, sum, detail);
    }

    float shade = plane_grain(outward, point, right.yz, up.yz, ivec3(tread, run, joint), middle);
    return shade
        * (joints * light.z + max(riser - joints, 0.0) * light.y + (1.0 - riser) * light.x);
}

// Offsets of a pixel's samples in units of `filter_radius`, spread so that each has
// the same weight under a tent and no two share a row or column.
const vec2 sample_offsets[8] = vec2[](
    vec2(-0.646, -0.134), vec2(-0.388, 0.646), vec2(-0.209, -0.388), vec2(-0.065, 0.209),
    vec2(0.065, -0.646), vec2(0.209, 0.388), vec2(0.388, -0.065), vec2(0.646, 0.065));

// As `plane_light`, but looks at the single voxels: it walks eight rays through the
// voxels that approximate the plane, which needs no memory reads.
// O(samples * voxels between the plane's highest and lowest steps).
float stepped_light(Plane plane, vec3 position, vec3 velocity, vec3 direction, float t, float scale,
    ivec3 middle, float openness)
{
    vec3 view = normalize(velocity);
    float slant = dot(plane.normal, view);
    vec3 centre = (position
        + view * ((plane.distance - dot(plane.normal, position)) / slant)) * scale;
    Footprint footprint = footprint_on(plane.normal, view, direction, t);

    // Mirror the axes so that rays never decrease a coordinate.
    bvec3 is_mirrored = lessThan(view, vec3(0.0));
    vec3 flip = mix(vec3(1.0), vec3(-1.0), is_mirrored);
    vec3 normal = plane.normal * flip;
    vec3 speed = max(view * flip, vec3(1e-6));
    vec3 slowness = 1.0 / speed;
    vec3 light = face_lights(is_mirrored, openness);
    // Voxels are solid when their centre is not above the plane, so nothing solid
    // reaches further than half the sum of the normal's components.
    centre = centre * flip + speed * (0.5 / slant);
    vec3 right = footprint.right * flip;
    vec3 up = footprint.up * flip;

    float sum = 0.0;
    [[dont_unroll]] for (int i = 0; i < 8; ++i) {
        vec3 start = centre + right * sample_offsets[i].x + up * sample_offsets[i].y;
        vec3 cell = floor(start);
        vec3 sides = (cell + 1.0 - start) * slowness;
        float above = dot(normal, cell + 0.5) - plane.distance * scale;
        vec3 crossed = vec3(0.0, 1.0, 0.0);
        [[dont_unroll]] for (int step_index = 0; step_index < 32 && above > 0.0; ++step_index) {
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
        ivec3 voxel = middle + ivec3(mix(cell, -1.0 - cell, is_mirrored));
        sum += dot(crossed, light) * grain(voxel) * (1.0 - contact_strength / 8.0 * count);
    }
    return sum / 8.0;
}

// What a pixel sees around the point its centre ray hit. Voxels a few pixels wide are
// looked up, smaller ones follow from the plane they approximate. `sharpness` is how much
// more rays through the pixel would improve the colour: not where a plane fills it.
vec3 surface_colour(Hit hit, vec3 direction, out float sharpness)
{
    float pixels = voxel_edge / (hit.t * dot(direction, frame.forward) * frame.pixel);
    // Voxels narrower than this cannot be told apart.
    float distinct = smoothstep(0.8, 1.1, pixels);
    Plane plane = hit_plane(hit);
    vec3 view = normalize(hit.velocity);
    float slant = dot(plane.normal, view);
    float single_face = hit.level > 0 ? 0.0 : smoothstep(2.5, 3.5, pixels);
    // Where a plane faces away, it does not describe what can be seen of its voxels.
    single_face = max(single_face, distinct * smoothstep(-0.03, 0.0, slant));
    if (plane.normal == vec3(0.0)) {
        single_face = 1.0;
    }
    // Planes seen from their side fill a pixel only if the ground is perfectly flat.
    sharpness = max(single_face, smoothstep(-0.05, 0.0, slant));
    float openness = openness_at(light_position(hit, plane));
    vec3 colour = vec3(0.0);
    if (single_face > 0.0) {
        colour = single_face * point_colour(hit, face_grain(hit, direction), openness);
    }
    if (single_face < 1.0) {
        vec3 position = vec3(hit.cell & 3) + hit.position - 2.0;
        if (slant >= 0.0) {
            // The voxel stands out of the edge of a hill. Of what is that thin, the slope in
            // front can be seen, not the one behind.
            plane = slope_in_front(plane, view, position);
            slant = -slant;
        }
        float scale = float(1 << hit.level);
        ivec3 middle = world_voxel(hit.level, (hit.cell & ~3) + 2);
        float light = 0.0;
        // At flat angles a ray passes too many voxels to walk through them.
        float stepped = distinct * smoothstep(0.03, 0.05, -slant);
        if (stepped > 0.0) {
            light = stepped * stepped_light(plane, position, hit.velocity, direction, hit.t, scale,
                middle, openness);
        }
        if (stepped < 1.0) {
            light += (1.0 - stepped)
                * plane_light(plane, position, hit.velocity, direction, hit.t, scale, middle, openness);
        }
        colour += (1.0 - single_face) * light * base_colour();
    }
    return colour;
}
