// The light of galaxies that are more than dots: that of all stars that are too faint to be drawn one
// by one, and what the dust in front of them leaves of it.
#ifndef GLOW_GLSL
#define GLOW_GLSL
#include "galaxy.glsl"
#include "wisps.glsl"

const int most_steps = 80;
// How long steps are in galaxies without a disc, relative to how far away their middle is.
const float steps_round = 0.3;
// Behind dust that leaves less than e^-most_taken, nothing can be seen.
const float most_taken = 7.0;
// Most of the young stars and dust around the sun is closer to the middle of the disc than that.
const float clouds_height = 60.0;
// No swirl is resolved that is smaller than that, relative to how far away it is.
const float finest_swirl = 0.02;
// On so many parsecs through a disc as thick as around the sun, denser and thinner places begin to even
// out.
const float uneven_way = 60.0;
// Less light than that is black.
const float darkest = 0.05;

// A ray through a galaxy: its direction, where it is closest to the middle, how far from the camera that
// is, and where it enters and leaves, counted from there.
struct Path {
    vec3 direction;
    vec3 closest;
    float distance;
    vec2 ends;
    float pixel;             // How wide a pixel is at distance one.
};
// What a galaxy sends along a ray, and how much light its dust takes away from what is behind it.
struct Passed {
    vec3 light;
    float taken;
};
#ifdef KEEPS_PARTS
// What the image `parts` gets, and how much each step adds to it.
vec4 part_sums[part_count];
float part_places[part_count];
float part_share = 0.0;
// Adds a step along a ray to the parts of its way. O(parts that it leads through).
void keep(vec4 met, float way, float away)
{
    if (part_share == 0.0) {
        return;
    }
    float at = max(away - 0.5 * way, 0.0);
    float end = away + 0.5 * way;
    for (int i = part_at(at); i < part_count && at < end; ++i) {
        float next = min(part_end(i), end);
        vec4 some = part_share * (next - at) / way * met;
        part_sums[i] += some;
        part_places[i] += clouds_of(vec4(part_unit * some.xyz, some.w)) * 0.5 * (at + next);
        at = next;
    }
}
#endif
// Adds a part of a ray to all of it that is closer to the camera, with so many stars and so much shining
// hydrogen, and dust that takes away so much light for each parsec. O(1).
void pass_through(uint galaxy, vec3 density, float dust, float way, float away, inout Passed all)
{
    // Of the light from there, this much is not that of stars bright enough to be drawn.
    density.xy /= 1.0 + pow(frame.galaxies[galaxy].resolved / max(away, 1e-3), vec2(1.4));
    float taken = max(dust * way, 1e-5);
    // The mean of what the dust in this part lets through.
    vec3 dimmed = taken * dimming;
    vec3 left = exp(-all.taken * dimming) * (1.0 - exp(-dimmed)) / dimmed;
    mat3 colours = mat3(frame.galaxies[galaxy].light[0], frame.galaxies[galaxy].light[1],
        frame.galaxies[galaxy].light[2]);
    all.light += colours * density * way * left;
    all.taken += taken;
#ifdef KEEPS_PARTS
    keep(vec4(density * way, taken), way, away);
#endif
}
// Goes through a galaxy without a disc. O(steps).
Passed pass_round(uint galaxy, Path path)
{
    float size = 0.05 * frame.galaxies[galaxy].bulge_size.x;
    Passed all = Passed(vec3(0.0), 0.0);
    float at = path.ends.x;
    for (int i = 0; i < most_steps && at < path.ends.y; ++i) {
        float way = steps_round * (length(path.closest + at * path.direction) + size);
        way = min(way, path.ends.y - at);
        at += 0.5 * way;
        float away = at + path.distance;
        // Nothing smaller than a pixel shows, or along the way than a step.
        float wide = max(way, path.pixel * away);
        vec3 place = path.closest + at * path.direction;
        pass_through(galaxy, vec3(round_stars(galaxy, place, wide), 0.0, 0.0), 0.0, way, away, all);
        at += 0.5 * way;
    }
    return all;
}
// Goes through a galaxy with a disc. O(steps).
//
// Everything is looked up on slices at right angles to an axis that have fixed places in the galaxy,
// so clouds stay the same while the camera moves. Slices are a power of two apart, about as far as
// `disc_step` wants. Where that grows, every second one becomes thinner, and has gone once the others
// are twice as far apart.
Passed pass_disc(uint galaxy, Path path, vec3 axis)
{
    float slope = dot(path.direction, axis);
    axis *= sign(slope);
    slope = abs(slope);
    float base = dot(path.closest, axis);
    Passed all = Passed(vec3(0.0), 0.0);
    // All of the ray up to here is done.
    float at = path.ends.x;
    vec3 place = path.closest + at * path.direction;
    float spacing = exp2(floor(0.5 + log2(slope * disc_step(galaxy, place, middle_at(galaxy, place.xy),
        path.direction, at + path.distance))));
    // The last slice behind the camera also stands for some of what is ahead.
    float height = base + slope * at - spacing;
    for (int i = 0; i < most_steps && at < path.ends.y && all.taken < most_taken; ++i) {
        float next = (floor(height / spacing) + 1.0) * spacing;
        float slice = (next - base) / slope;
        place = path.closest + slice * path.direction;
        vec2 middle = middle_at(galaxy, place.xy);
        float away = max(slice + path.distance, 0.0);
        float wanted = 0.5 + log2(slope * disc_step(galaxy, place, middle, path.direction, away));
        float wanted_spacing = exp2(floor(wanted));
        if (wanted_spacing < spacing) {
            // There are others before this one.
            spacing = wanted_spacing;
            continue;
        }
        height = next;
        float index = next / wanted_spacing;
        if (fract(index) != 0.0) {
            continue;
        }
        spacing = wanted_spacing;
        float more = fract(0.5 * index) == 0.0 ? fract(wanted) : -fract(wanted);
        float end = min(slice + 0.5 * spacing * (1.0 + more) / slope, path.ends.y);
        float way = end - at;
        if (way <= 0.0) {
            continue;
        }
        float wide = max(path.pixel * away, 1e-3);
        vec3 between = path.closest + 0.5 * (at + end) * path.direction;
        vec3 density = vec3(round_stars(galaxy, between, max(way, wide)), 0.0, 0.0);
        float dust = 0.0;
        // Most of what a long step meets in clouds is where it is closest to the middle of the disc.
        float drop = max(abs(path.direction.z), 1e-6);
        float cloud_way = min(way, 2.0 * clouds_height * middle.y / drop);
        float to_middle = clamp((middle.x - place.z) * sign(path.direction.z) / drop,
            at + 0.5 * cloud_way - slice, end - 0.5 * cloud_way - slice);
        vec3 cloud = place + to_middle * path.direction;
        float level = (between.z - middle.x) / middle.y;
        float rise = 0.5 * way * path.direction.z / middle.y;
        vec4 from = vec4(cloud, 1.0);
        // Only old stars are far from there.
        if (abs(cloud.z - middle.x) < 10.0 * clouds_height * middle.y) {
            from = moved(galaxy, cloud, max(finest_swirl * away, wide));
            level += (from.z - cloud.z) / middle.y;
        }
        vec3 layers = layers_between(thin_heights, level - rise, level + rise);
        float thick = exp(-abs(level) / thick_height);
        // Far from the disc, there is nothing else.
        if (layers.x + thick > 1e-5) {
            vec2 beside = normalize(vec2(-path.direction.y, path.direction.x) + vec2(1e-6, 0.0));
            vec4 columns = columns_at(galaxy, from.xy, (cloud_way + wide) * path.direction.xy,
                wide * beside) / middle.y;
            density += vec3(columns.x * dot(old_shares, vec2(layers.x, thick)),
                columns.y * layers.y, columns.w * layers.z);
            // A long way leads through both denser and thinner places.
            float uneven = inversesqrt(1.0 + cloud_way / (uneven_way * middle.y));
            dust = mix(1.0, from.w, uneven) * dust_between(columns.z, level - rise, level + rise);
        }
        pass_through(galaxy, density, dust, way, 0.5 * (at + end) + path.distance, all);
        at = end;
    }
    return all;
}
// Adds what a galaxy sends along a view ray, and what its dust takes away from all that is behind it.
// Pixels are so wide at distance one. O(steps).
void add_galaxy(uint galaxy, vec3 ray, float pixel, inout vec3 light, inout float taken)
{
    Path path;
    path.pixel = pixel;
    path.direction = vec3(dot(ray, frame.galaxies[galaxy].axes[0]),
        dot(ray, frame.galaxies[galaxy].axes[1]), dot(ray, frame.galaxies[galaxy].axes[2]));
    float half_way;
    if (!passes(galaxy, path.direction, path.closest, path.distance, half_way)) {
        return;
    }
    path.ends = vec2(max(-half_way, -path.distance), half_way);
    // Nothing ends all at once.
    float aside = length(path.closest) / frame.galaxies[galaxy].bounds;
    float share = frame.galaxies[galaxy].share * (1.0 - smoothstep(0.7, 1.0, aside));
    Passed all = Passed(vec3(0.0), 0.0);
    if (frame.galaxies[galaxy].reach > 0.0) {
        float shares[6] = slice_shares(path.direction);
        for (int i = 0; i < 6; ++i) {
            if (shares[i] > 0.0) {
#ifdef KEEPS_PARTS
                part_share = galaxy == frame.host ? share * shares[i] : 0.0;
#endif
                Passed some = pass_disc(galaxy, path, slice_axes[i]);
                all.light += shares[i] * some.light;
                all.taken += shares[i] * some.taken;
            }
        }
    } else {
        all = pass_round(galaxy, path);
    }
    light += exp(-taken * dimming) * share * all.light;
    taken += share * all.taken;
}
// How light is shown that can be of any brightness: its strongest colour never quite reaches the
// brightest one of the screen, and the others stay as much darker than that as they are.
vec3 shown_glow(vec3 light)
{
    float most = max(light.r, max(light.g, light.b));
    if (most <= 0.0) {
        return vec3(0.0);
    }
    float seen = most * most / (most + darkest);
    return light / most * (seen / (1.0 + seen));
}

// The other way around.
vec3 glow_behind(vec3 shown)
{
    float most = max(shown.r, max(shown.g, shown.b));
    if (most <= 0.0) {
        return vec3(0.0);
    }
    float seen = most / max(1.0 - most, 1e-4);
    return shown / most * (0.5 * (seen + sqrt(seen * (seen + 4.0 * darkest))));
}

// The glow in squares of pixels, in large ones first and then in small ones, as it is shown. The fourth
// number is one where any of the pixels that a square gives light to shows the sky, and zero elsewhere.
layout(set = 0, binding = 7, rgba16f) uniform writeonly image2D written_glow[2];
layout(set = 0, binding = 8) uniform sampler2D glow[2];
// How many pixels wide they are.
const int square_width[2] = int[](4, 2);

// The direction of a view ray along the axes that count for stars, of length one. O(1).
vec3 star_ray(vec2 place)
{
    vec2 aside = (place - 0.5 * frame.image) * frame.pixel * frame.pixel;
    return normalize(frame.star_axes[2] + aside.x * frame.star_axes[0]
        + aside.y * frame.star_axes[1]);
}
#endif
