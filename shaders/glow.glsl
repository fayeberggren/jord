// The light of galaxies that are more than dots: that of all stars that are too faint to be drawn one
// by one, and what the dust in front of them leaves of it.
#ifndef GLOW_GLSL
#define GLOW_GLSL
#include "galaxy.glsl"

const int most_steps = 80;
// How long steps are in galaxies without a disc, relative to how far away their middle is.
const float steps_round = 0.3;
// Behind dust that leaves less than e^-most_taken, nothing can be seen.
const float most_taken = 7.0;
// Most of the young stars and dust around the sun is closer to the middle of the disc than that.
const float clouds_height = 60.0;
// Less light than that is black.
const float darkest = 0.05;

// Adds what a galaxy sends along a view ray, and what its dust takes away from all that is behind it.
// Pixels are so wide at distance one. O(steps).
void add_galaxy(uint galaxy, vec3 ray, float pixel, inout vec3 light, inout float taken)
{
    vec3 direction = vec3(dot(ray, frame.galaxies[galaxy].axes[0]),
        dot(ray, frame.galaxies[galaxy].axes[1]), dot(ray, frame.galaxies[galaxy].axes[2]));
    vec3 closest;
    float distance;
    float half_way;
    if (!passes(galaxy, direction, closest, distance, half_way)) {
        return;
    }
    mat3 colours = mat3(frame.galaxies[galaxy].light[0], frame.galaxies[galaxy].light[1],
        frame.galaxies[galaxy].light[2]);
    vec2 resolved = frame.galaxies[galaxy].resolved;
    bool has_disc = frame.galaxies[galaxy].reach > 0.0;
    float round_size = 0.05 * frame.galaxies[galaxy].bulge_size.x;
    float flat_way = length(direction.xy);
    vec2 beside = flat_way > 1e-6 ? vec2(-direction.y, direction.x) / flat_way : vec2(1.0, 0.0);
    vec3 own = vec3(0.0);
    float own_taken = 0.0;
    float at = max(-half_way, -distance);
    for (int i = 0; i < most_steps && at < half_way && own_taken < most_taken; ++i) {
        vec3 place = closest + at * direction;
        float away = at + distance;
        float way = has_disc
            ? disc_step(galaxy, place, middle_at(galaxy, place.xy), direction, away)
            : steps_round * (length(place) + round_size);
        way = i == most_steps - 1 ? half_way - at : min(way, half_way - at);
        place += 0.5 * way * direction;
        // Nothing smaller than a pixel shows, or along the way than a step.
        float wide = max(pixel * (away + 0.5 * way), 1e-3);
        vec3 density = vec3(round_stars(galaxy, place, max(way, wide)), 0.0, 0.0);
        float passed = 1e-5;
        if (has_disc) {
            vec2 middle = middle_at(galaxy, place.xy);
            float level = (place.z - middle.x) / middle.y;
            float rise = 0.5 * way * direction.z / middle.y;
            // Most of what a long step meets in clouds is where it is closest to the middle of the disc.
            float cloud_way = min(way, 2.0 * clouds_height * middle.y / max(abs(direction.z), 1e-6));
            float spare = 0.5 * (way - cloud_way);
            vec3 cloud = place;
            if (spare > 0.0) {
                cloud += clamp((middle.x - place.z) / direction.z, -spare, spare) * direction;
            }
            // Only old stars are far from there.
            vec4 from = vec4(cloud, 1.0);
            if (abs(cloud.z - middle.x) < 10.0 * clouds_height * middle.y) {
                from = moved(galaxy, cloud, max(0.3 * cloud_way, wide));
                level += (from.z - cloud.z) / middle.y;
            }
            vec3 layers = layers_between(thin_heights, level - rise, level + rise);
            float thick = exp(-abs(level) / thick_height);
            // Far from the disc, there is nothing else.
            if (layers.x + thick > 1e-5) {
                vec4 columns = columns_at(galaxy, from.xy, (cloud_way + wide) * direction.xy,
                    wide * beside) / middle.y;
                density += vec3(columns.x * dot(old_shares, vec2(layers.x, thick)),
                    columns.y * layers.y, columns.w * layers.z);
                float amount = from.w * dust_between(columns.z, level - rise, level + rise);
                passed = max(amount * way, passed);
            }
        }
        // Of the light from there, this much is not that of stars bright enough to be drawn.
        vec2 hidden = 1.0 / (1.0 + pow(resolved / max(away + 0.5 * way, 1e-3), vec2(1.4)));
        density.xy *= hidden;
        // The mean of what the dust in this step lets through.
        vec3 dimmed = passed * dimming;
        own += colours * density * way * exp(-own_taken * dimming) * (1.0 - exp(-dimmed)) / dimmed;
        own_taken += passed;
        at += way;
    }
    // Nothing ends all at once.
    float aside = length(closest) / frame.galaxies[galaxy].bounds;
    float share = frame.galaxies[galaxy].share * (1.0 - smoothstep(0.7, 1.0, aside));
    light += exp(-taken * dimming) * share * own;
    taken += share * own_taken;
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
