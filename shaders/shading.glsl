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

// Colour of the exact point a ray hit: every voxel face has a single one.
vec3 point_colour(Hit hit, float openness)
{
    bool is_positive = hit.velocity[hit.axis] < 0.0;
    float shade = hit.level == 0 ? grain(world_voxel(hit.level, hit.cell)) : mean_grain;
    return base_colour() * (shade * face_lights(bvec3(is_positive), openness)[hit.axis]
        * contact_light(hit.level, hit.cell, hit.axis, is_positive ? 1 : -1));
}

// The pixel filter is a tent this many pixels wide on either side: narrow enough to
// keep detail, wide enough to leave no moire.
const float filter_radius = 0.8;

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

// Light of small voxels on the edge of a hill, whose plane faces away from the camera.
// Where the treads on top can be seen, they hide most other faces.
float edge_light(Plane plane, Hit hit, float openness)
{
    int tread = tread_axis(plane);
    int axis = plane.normal[tread] * hit.velocity[tread] < 0.0 ? tread : hit.axis;
    return face_lights(lessThan(hit.velocity, vec3(0.0)), openness)[axis]
        * mean_contact_light(plane.normal)[axis];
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
// `position` is relative to the plane's origin, in cells `scale` voxels wide.
// O(risers under the pixel), at most six.
float plane_light(Plane plane, vec3 position, vec3 velocity, vec3 direction, float t, float scale,
    float openness)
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
    float reach = dot(direction, frame.forward) * t * filter_radius * 2.0 / voxel_edge;
    vec3 right = vec3(frame.right[tread], frame.right[run], frame.right[joint])
        * (reach / frame.image.x);
    vec3 up = vec3(frame.up[tread], frame.up[run], frame.up[joint]) * (reach / frame.image.y);
    right -= view * (dot(outward, right) / slant);
    up -= view * (dot(outward, up) / slant);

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

    return joints * light.z + max(riser - joints, 0.0) * light.y + (1.0 - riser) * light.x;
}

// Offsets of a pixel's samples in units of `filter_radius`, spread so that each has
// the same weight under a tent and no two share a row or column.
const vec2 sample_offsets[8] = vec2[](
    vec2(-0.646, -0.134), vec2(-0.388, 0.646), vec2(-0.209, -0.388), vec2(-0.065, 0.209),
    vec2(0.065, -0.646), vec2(0.209, 0.388), vec2(0.388, -0.065), vec2(0.646, 0.065));

// As `plane_light`, but looks at the single voxels: it walks eight rays through the
// voxels that approximate the plane, which needs no memory reads. `middle` is the world
// voxel at the plane's origin.
// O(samples * voxels between the plane's highest and lowest steps).
float stepped_light(Plane plane, vec3 position, vec3 velocity, vec3 direction, float t, float scale,
    ivec3 middle, float openness)
{
    vec3 view = normalize(velocity);
    float slant = dot(plane.normal, view);
    vec3 centre = (position
        + view * ((plane.distance - dot(plane.normal, position)) / slant)) * scale;
    float reach = dot(direction, frame.forward) * t * filter_radius * 2.0 / voxel_edge;
    vec3 right = frame.right * (reach / frame.image.x);
    vec3 up = frame.up * (reach / frame.image.y);
    right -= view * (dot(plane.normal, right) / slant);
    up -= view * (dot(plane.normal, up) / slant);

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
    right *= flip;
    up *= flip;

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
// looked up, smaller ones follow from the plane they approximate. `is_sharp` tells
// whether the colour belongs to that point alone.
vec3 surface_colour(Hit hit, vec3 direction, out bool is_sharp)
{
    float pixels = voxel_edge / (hit.t * dot(direction, frame.forward) * frame.pixel);
    float exact = hit.level > 0 ? 0.0 : smoothstep(2.5, 3.5, pixels);
    Plane plane = hit_plane(hit);
    if (plane.normal == vec3(0.0)) {
        exact = 1.0;
    }
    float slant = dot(plane.normal, normalize(hit.velocity));
    // Voxels narrower than this cannot be told apart.
    float distinct = smoothstep(0.8, 1.1, pixels);
    if (slant >= 0.0) {
        exact = max(exact, distinct);
    }
    is_sharp = exact > 0.0;
    float openness = openness_at(light_position(hit, plane));
    vec3 colour = vec3(0.0);
    if (exact > 0.0) {
        colour = exact * point_colour(hit, openness);
    }
    if (exact < 1.0) {
        vec3 position = vec3(hit.cell & 3) + hit.position - 2.0;
        float scale = float(1 << hit.level);
        float light = 0.0;
        if (slant >= 0.0) {
            light = edge_light(plane, hit, openness) * mean_grain;
        } else {
            // At flat angles a ray passes too many voxels to walk through them.
            float single = distinct * smoothstep(0.03, 0.05, -slant);
            if (single > 0.0) {
                ivec3 middle = world_voxel(hit.level, (hit.cell & ~3) + 2);
                light = single * stepped_light(plane, position, hit.velocity, direction, hit.t, scale,
                    middle, openness);
            }
            if (single < 1.0) {
                light += (1.0 - single) * mean_grain
                    * plane_light(plane, position, hit.velocity, direction, hit.t, scale, openness);
            }
        }
        colour += (1.0 - exact) * light * base_colour();
    }
    return colour;
}
